//! Projects and the small records that structure issues.

use crate::access::{
    Cursor, Get, Viewer, accountable, db, json, object, page_size, person, rows_by_id, total, wire,
    wrong,
};
use crate::backlinks::Around;
use crate::issues::{Draft, propose};
use crate::rights::{self, Saved};
use crate::sync::{Audience, Frame, Origin, bump_epoch, diff};
use crate::{Call, Tx, company_visible, contact_visible, deal_visible};
use sqlx::{Row, postgres::PgRow};
use std::collections::BTreeSet;
use zack_proto::{ErrorCode::*, *};

fn project(row: &PgRow) -> Result<Project, ErrorCode> {
    Ok(Project {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        name: row.get("name"),
        slug: row.get("slug"),
        prefix: row.get("prefix"),
        tier: row.code("tier")?,
        side: row.maybe("side")?,
        goal: row.get("goal"),
        lead_id: row.get("lead_id"),
        start_date: row.get("start_date"),
        target_date: row.get("target_date"),
        health: row.code("health")?,
        archived: gone(row).is_some(),
        color: row.maybe("color")?,
    })
}
/// Set once a row is archived.
fn gone(row: &PgRow) -> Option<bool> {
    row.get::<Option<Time>, _>("archived_at").map(|_| true)
}
fn milestone(row: &PgRow) -> Result<Milestone, ErrorCode> {
    Ok(Milestone {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        project: row.get("project_id"),
        name: row.get("name"),
        due_on: row.get("due_on"),
        archived: gone(row),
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
        archived: gone(row),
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
        icon: row.get("icon"),
        display: row.document("display")?,
        archived: row
            .get::<Option<Time>, _>("archived_at")
            .is_some()
            .then_some(true),
        customers: row.document("customers")?,
    })
}

pub(crate) async fn projects(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<Project>, ErrorCode> {
    let sql = "SELECT * FROM projects WHERE workspace_id=$1 AND id=ANY($2) ORDER BY id";
    let rows = rows_by_id(tx, workspace, ids, sql).await?;
    rows.iter().map(project).collect()
}
/// Whether the sweep archived it. Such a project takes new work, and comes back with it.
pub(crate) async fn quiet(tx: &mut Tx<'_>, workspace: Id, id: Id) -> Result<bool, ErrorCode> {
    sqlx::query_scalar("SELECT quiet_at IS NOT NULL FROM projects WHERE workspace_id=$1 AND id=$2")
        .bind(workspace)
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)
}
/// The first change in a quiet project brings it back. `next_seq` calls this for every commit. Everybody
/// sees that it is back, so a private contact or deal, or a note about one, does not do it.
pub(crate) async fn wake(tx: &mut Tx<'_>, workspace: Id) -> Result<(), ErrorCode> {
    let back: Vec<(Id, i64)> = sqlx::query_as(
        "WITH t AS MATERIALIZED (SELECT t->>'kind' AS kind,(t->>'id')::uuid AS id
           FROM workspaces w JOIN sync_log l ON l.workspace_id=w.id AND l.sync_seq=w.sync_seq+1,jsonb_array_elements(l.mutations) t
           WHERE w.id=$1 AND NOT COALESCE((t->>'follows')::bool,false)),
         i AS MATERIALIZED (SELECT id FROM t WHERE kind='issue'
           UNION ALL SELECT c.issue_id FROM comments c JOIN t USING (id) WHERE c.workspace_id=$1 AND t.kind='comment'
           UNION ALL SELECT r.issue_id FROM requests r JOIN t USING (id) WHERE r.workspace_id=$1 AND t.kind='request'
           UNION ALL SELECT l.issue_id FROM pr_links l JOIN t USING (id) WHERE l.workspace_id=$1 AND t.kind='pr_link')
         UPDATE projects p SET archived_at=NULL,quiet_at=NULL,quiet_from=now(),rev=rev+1,updated_at=now()
         WHERE p.workspace_id=$1 AND p.quiet_at IS NOT NULL AND p.id IN (
           SELECT project_id FROM issues JOIN i USING (id) WHERE workspace_id=$1
           UNION ALL SELECT project_id FROM pages JOIN t USING (id) WHERE workspace_id=$1 AND t.kind='page'
           UNION ALL SELECT p.project_id FROM memory_facts f JOIN t USING (id)
             JOIN pages p ON p.workspace_id=$1 AND p.id=f.page_id WHERE f.workspace_id=$1 AND t.kind='fact'
           UNION ALL SELECT project_id FROM milestones JOIN t USING (id) WHERE workspace_id=$1 AND t.kind='milestone'
           UNION ALL SELECT project_id FROM cycles JOIN t USING (id) WHERE workspace_id=$1 AND t.kind='cycle'
           UNION ALL SELECT project_id FROM contacts JOIN t USING (id) WHERE workspace_id=$1 AND t.kind='contact' AND scope='workspace'
           UNION ALL SELECT k.project_id FROM contact_notes n JOIN t USING (id)
             JOIN contacts k ON k.workspace_id=$1 AND k.id=ANY(n.contacts) WHERE n.workspace_id=$1 AND t.kind='contact_note'
               AND NOT EXISTS(SELECT FROM contacts x WHERE x.workspace_id=$1 AND x.id=ANY(n.contacts) AND x.scope='private')
               AND NOT EXISTS(SELECT FROM companies x WHERE x.workspace_id=$1 AND x.id=ANY(n.companies) AND x.scope='private')
               AND NOT EXISTS(SELECT FROM deals x WHERE x.workspace_id=$1 AND x.id=ANY(n.deals) AND x.scope='private')
           UNION ALL SELECT project_id FROM deals JOIN t USING (id) WHERE workspace_id=$1 AND t.kind='deal' AND scope='workspace'
           UNION ALL SELECT project_id FROM time_entries JOIN t USING (id) WHERE workspace_id=$1 AND t.kind='time_entry')
         RETURNING p.id,p.rev",
    )
    .bind(workspace)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut frame = Frame::default();
    for (id, rev) in back {
        zack_memory::index::refresh(tx, workspace, EntityKind::Project, id).await?;
        frame.upsert("project", id, Rev::new(rev)?);
    }
    let origin = Origin {
        workspace,
        actor: Id::nil(),
        connection: None,
    };
    frame.stage_any(tx, origin).await
}
/// One row whether it was archived or not. Reads leave archived ones out. This is for the save that
/// brings one back, and for what an issue already names.
async fn stored(
    tx: &mut Tx<'_>,
    workspace: Id,
    table: &str,
    id: Id,
) -> Result<Option<PgRow>, ErrorCode> {
    sqlx::query(&format!(
        "SELECT * FROM {table} WHERE workspace_id=$1 AND id=$2"
    ))
    .bind(workspace)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)
}
/// With `named` a closed one counts as well.
pub(crate) async fn named_milestone(
    tx: &mut Tx<'_>,
    workspace: Id,
    id: Id,
    named: bool,
) -> Result<Option<Milestone>, ErrorCode> {
    let row = stored(tx, workspace, "milestones", id).await?;
    let found = row.as_ref().map(milestone).transpose()?;
    Ok(found.filter(|m| named || m.archived.is_none()))
}
/// The same for a cycle.
pub(crate) async fn named_cycle(
    tx: &mut Tx<'_>,
    workspace: Id,
    id: Id,
    named: bool,
) -> Result<Option<Cycle>, ErrorCode> {
    let row = stored(tx, workspace, "cycles", id).await?;
    let found = row.as_ref().map(cycle).transpose()?;
    Ok(found.filter(|c| named || c.archived.is_none()))
}

/// A table, and how a row of it is read.
type Kept<T> = (&'static str, fn(&PgRow) -> Result<T, ErrorCode>);
/// The record a save is about. Only a person closes one or brings it back, and until then a closed
/// one is not there for anybody else.
async fn held<T>(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    (table, read): Kept<T>,
    id: Id,
    archived: Option<bool>,
) -> Result<Option<T>, ErrorCode> {
    if archived.is_some() && !Viewer::load(tx, call.auth).await?.human {
        return Err(Forbidden);
    }
    match stored(tx, call.auth.workspace, table, id).await? {
        Some(row) if gone(&row).is_some() && archived != Some(false) => Err(NotFound),
        Some(row) => read(&row).map(Some),
        // Nothing is made only to be put away.
        None if archived == Some(true) => Err(NotFound),
        None => Ok(None),
    }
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
    let sql = "SELECT * FROM labels WHERE workspace_id=$1 AND id=ANY($2) AND archived_at IS NULL ORDER BY id";
    let rows = rows_by_id(tx, workspace, ids, sql).await?;
    rows.iter().map(label).collect()
}
pub(crate) async fn views(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<View>, ErrorCode> {
    sqlx::query(
        "SELECT * FROM saved_views WHERE workspace_id=$1 AND id=ANY($2)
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
    let sql = "SELECT * FROM saved_views WHERE workspace_id=$1 AND id=ANY($2)";
    let rows = rows_by_id(tx, workspace, ids, sql).await?;
    rows.iter().map(view).collect()
}

pub async fn project_list(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: ProjectListInput,
) -> Result<ProjectListOutput, ErrorCode> {
    let workspace = call.auth.workspace;
    let limit = page_size(input.limit)?;
    let said = input.sources == Some(true);
    if said && input.id.is_none() {
        return Err(wrong("sources"));
    }
    let query = (input.id, input.archived, said);
    let cursors = Cursor::new(call.auth, &("project.list", query))?;
    // With the sources of one project the cursor stands among them, otherwise in the list.
    let after: Option<Id> = match said {
        true => None,
        false => cursors.read(input.cursor.as_deref())?,
    };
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
    let mut sources = match ids[..] {
        [id] if said => {
            let cursor = input.cursor.as_deref();
            Some(crate::sources::lines(tx, workspace, id, &cursors, cursor, limit).await?)
        }
        _ => None,
    };
    let milestones = milestones(tx, workspace, &[], &ids).await?;
    let off = crate::parts::off(tx, workspace).await?;
    let cycles = match off.contains(&zack_proto::parts::Part::Cycles) {
        true => vec![],
        false => cycles(tx, workspace, &[], &ids).await?,
    };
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
                prefix: p.prefix,
                tier: p.tier,
                side: p.side,
                health: p.health,
                archived: p.archived,
                sources: sources.take(),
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
    // An archived project stays on every replica and carries the flag. The rest leaves.
    if saved.kind != "project" && after["archived"] == true {
        frame.remove(saved.kind, saved.id, rev, saved.audience.clone());
    } else {
        frame.upsert(saved.kind, saved.id, rev);
    }
    frame.event(saved.op, vec![subject], changes, true, saved.audience);
    frame.stage(tx, call.auth).await
}

pub async fn project_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    mut input: ProjectSaveInput,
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
    if let Some(Some(prefix)) = &mut input.prefix {
        prefix.make_ascii_uppercase();
        if !valid_issue_prefix(prefix) {
            return Err(wrong("prefix"));
        }
        let taken: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM project_prefixes WHERE workspace_id=$1 AND prefix=$2 AND project_id<>$3)",
        )
        .bind(workspace)
        .bind(&*prefix)
        .bind(input.id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
        if taken {
            return Err(wrong("prefix"));
        }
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
    let prefix = input
        .prefix
        .unwrap_or_else(|| before.as_ref().and_then(|p| p.prefix.clone()));
    let color = match input.color {
        Some(color) => color,
        None => before.as_ref().and_then(|p| p.color),
    };
    let slugs: Vec<&str> = before
        .iter()
        .map(|p| p.slug.as_str())
        .chain([input.slug.as_str()])
        .collect();
    let around = Around::project(tx, workspace, input.id, &slugs).await?;
    let row = sqlx::query(
        "INSERT INTO projects(workspace_id,id,name,slug,tier,side,goal,lead_id,start_date,target_date,health,archived_at,color,prefix)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,CASE WHEN $12 THEN now() END,$13,$14)
         ON CONFLICT(workspace_id,id) DO UPDATE SET name=excluded.name,slug=excluded.slug,prefix=excluded.prefix,tier=excluded.tier,side=excluded.side,
           goal=excluded.goal,lead_id=excluded.lead_id,start_date=excluded.start_date,target_date=excluded.target_date,
           health=excluded.health,color=excluded.color,archived_at=CASE WHEN $12 THEN COALESCE(projects.archived_at,now()) END,quiet_at=NULL,
           quiet_from=CASE WHEN projects.archived_at IS NULL THEN projects.quiet_from ELSE now() END,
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
    .bind(color.as_ref().map(wire))
    .bind(prefix)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let saved = project(&row)?;
    zack_memory::index::refresh(tx, workspace, EntityKind::Project, saved.id).await?;
    let mut pages = Frame::default();
    if before.as_ref().and_then(|p| p.prefix.as_ref()) != saved.prefix.as_ref() {
        follow_keys(tx, workspace, saved.id, &mut pages).await?;
    }
    around.touch(tx, workspace, &mut pages, false).await?;
    let was = before.as_ref().map(|b| b.archived);
    if was.is_some_and(|was| was != saved.archived) {
        crate::ready::follow(tx, workspace, &mut pages, &[], Some(saved.id)).await?;
    }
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

/// A prefix changes what the replica shows, without editing any of the issues.
async fn follow_keys(
    tx: &mut Tx<'_>,
    workspace: Id,
    project: Id,
    frame: &mut Frame,
) -> Result<(), ErrorCode> {
    let rows: Vec<(Id, i64, Option<Id>)> = sqlx::query_as(concat!(
        "SELECT i.id,i.rev,CASE WHEN i.scope='private' THEN ",
        crate::human_of!("i.workspace_id", "i.creator_id"),
        " END FROM issues i JOIN issue_keys k ON k.workspace_id=i.workspace_id AND k.issue_id=i.id
          WHERE i.workspace_id=$1 AND k.project_id=$2 AND NOT i.withdrawn ORDER BY i.id"
    ))
    .bind(workspace)
    .bind(project)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let ids = rows.iter().map(|(id, ..)| *id).collect();
    let around = Around::read(tx, workspace, ids, false).await?;
    zack_memory::index::revisit_project_keys(tx, workspace, project).await?;
    around.touch(tx, workspace, frame, false).await?;
    for (id, rev, owner) in rows {
        let audience = owner.map_or_else(Audience::workspace, |id| Audience::private(id, id));
        frame.follow("issue", id, Rev::new(rev)?, audience);
    }
    Ok(())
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
    let table: Kept<Milestone> = ("milestones", milestone);
    let before = held(tx, call, table, input.id, input.archived).await?;
    guard(input.expected, before.as_ref().map(|m| m.rev))?;
    // Issues point at (project, milestone) together, so a used milestone cannot change project.
    let row = sqlx::query(
        "INSERT INTO milestones(workspace_id,id,project_id,name,due_on) VALUES($1,$2,$3,$4,$5)
         ON CONFLICT(workspace_id,id) DO UPDATE SET project_id=excluded.project_id,name=excluded.name,due_on=excluded.due_on,
           archived_at=CASE WHEN $6 THEN now() END,rev=milestones.rev+1,updated_at=now() RETURNING *",
    )
    .bind(workspace)
    .bind(input.id)
    .bind(input.project)
    .bind(&input.name)
    .bind(input.due_on)
    .bind(input.archived == Some(true))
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
    let table: Kept<Cycle> = ("cycles", cycle);
    let before = held(tx, call, table, input.id, input.archived).await?;
    guard(input.expected, before.as_ref().map(|c| c.rev))?;
    let row = sqlx::query(
        "INSERT INTO cycles(workspace_id,id,project_id,name,start_date,end_date) VALUES($1,$2,$3,$4,$5,$6)
         ON CONFLICT(workspace_id,id) DO UPDATE SET project_id=excluded.project_id,name=excluded.name,
           start_date=excluded.start_date,end_date=excluded.end_date,
           archived_at=CASE WHEN $7 THEN now() END,rev=cycles.rev+1,updated_at=now() RETURNING *",
    )
    .bind(workspace)
    .bind(input.id)
    .bind(input.project)
    .bind(&input.name)
    .bind(input.start)
    .bind(input.end)
    .bind(input.archived == Some(true))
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

/// A shared view names no private customer, and nobody learns here that there is one: it is refused
/// like one that never was. What the view named for the same readers before stays.
async fn named(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    input: &ViewSaveInput,
    old: Option<&View>,
) -> Result<(), ErrorCode> {
    let held = old.filter(|v| v.visibility == input.visibility);
    let held = held.and_then(|v| v.filter.customers.as_ref());
    let new: BTreeSet<Id> = input.filter.customers.iter().flatten().copied().collect();
    let new: Vec<Id> = new
        .into_iter()
        .filter(|id| !held.is_some_and(|h| h.contains(id)))
        .collect();
    if new.is_empty() {
        return Ok(());
    }
    let there: i64 = sqlx::query_scalar(concat!(
        "SELECT (SELECT count(*) FROM contacts k WHERE k.workspace_id=$1 AND k.id=ANY($5) AND (k.scope='workspace' OR $6 AND ",
        contact_visible!(),
        "))+(SELECT count(*) FROM companies c WHERE c.workspace_id=$1 AND c.id=ANY($5) AND (c.scope='workspace' OR $6 AND ",
        company_visible!(),
        "))+(SELECT count(*) FROM deals d WHERE d.workspace_id=$1 AND d.id=ANY($5) AND (d.scope='workspace' OR $6 AND ",
        deal_visible!(),
        "))"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(&new)
    .bind(input.visibility == Scope::Private)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    if there != new.len() as i64 {
        return Err(wrong("filter"));
    }
    Ok(())
}

pub async fn view_save(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: ViewSaveInput,
) -> Result<ViewSaveOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    if input
        .icon
        .iter()
        .flatten()
        .any(|i| i.is_empty() || i.len() > 40)
    {
        return Err(wrong("icon"));
    }
    if !viewer.human && input.archived == Some(true) {
        return Err(Forbidden);
    }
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
    let kept = before.as_ref();
    named(tx, &viewer, &input, kept).await?;
    let icon = input
        .icon
        .unwrap_or_else(|| kept.and_then(|v| v.icon.clone()));
    let display = input
        .display
        .unwrap_or_else(|| kept.and_then(|v| v.display.clone()));
    let archived = input.archived.or(kept.and_then(|v| v.archived));
    let shown = kept.and_then(|v| v.customers.as_ref());
    let customers = match input.customers {
        Some(Some(new)) if Some(&new) != shown => {
            Some(crate::crm::setup::shows(tx, viewer.workspace, shown, new).await?)
        }
        Some(new) => new,
        None => shown.cloned(),
    };
    if customers.is_some() && !input.filter.is_empty() {
        return Err(wrong("filter"));
    }
    let row = sqlx::query(
        "INSERT INTO saved_views(workspace_id,id,owner_id,name,filter,layout,visibility,icon,display,archived_at,customers)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,CASE WHEN $10 THEN now() END,$11)
         ON CONFLICT(workspace_id,id) DO UPDATE SET name=excluded.name,filter=excluded.filter,layout=excluded.layout,
           visibility=excluded.visibility,icon=excluded.icon,display=excluded.display,archived_at=excluded.archived_at,
           customers=excluded.customers,rev=saved_views.rev+1,updated_at=now() RETURNING *",
    )
    .bind(viewer.workspace)
    .bind(input.id)
    .bind(viewer.actor)
    .bind(&input.name)
    .bind(json(&input.filter)?)
    .bind(wire(&input.layout))
    .bind(wire(&input.visibility))
    .bind(icon)
    .bind(display.as_ref().map(json).transpose()?)
    .bind(archived == Some(true))
    .bind(customers.as_ref().map(json).transpose()?)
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
