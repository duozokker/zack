//! Issues, their relations and comments, and the review of proposed changes.

use crate::access::{
    Cursor, Get, Viewer, accountable, actor_sees_issue, check_proof, cited, concealed, db, json,
    now, object, page_size, person, redact, resolve, taken, total, unjson, veil, veil_filter,
    visible, wire, withheld, wrong,
};
use crate::access::{Why, because};
use crate::backlinks::{Around, refresh};
use crate::rights::{self, Saved};
use crate::sync::{Audience, Frame, Origin, bump_epoch, diff};
use crate::{
    Call, Tx, human_of, index, issue_asked, issue_blocked, issue_order, issue_ready, issue_visible,
    ready,
};
use sqlx::{Row, postgres::PgRow};
use zack_proto::{ErrorCode::*, fsm, *};

fn issue(row: &PgRow) -> Result<Issue, ErrorCode> {
    let labels: Vec<Id> = row.try_get("labels").map_err(db)?;
    Ok(Issue {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        title: row.get("title"),
        body: row.get("body"),
        project: row.get("project_id"),
        side: row.maybe("side")?,
        priority: row.maybe("priority")?,
        assignee: row.get("assignee_id"),
        parent: row.get("parent_id"),
        labels: (!labels.is_empty()).then_some(labels),
        milestone: row.get("milestone_id"),
        cycle: row.get("cycle_id"),
        scope: row.maybe("scope")?,
        stand: row.document("stand")?,
        due_on: row.get("due_on"),
        planned_on: row.get("planned_on"),
        number: u32::try_from(row.get::<i64, _>("number")).map_err(|_| Unavailable)?,
        status: row.code("status")?,
        creator: row.get("creator_id"),
        expires_at: row.get("expires_at"),
        updated_at: row.get("updated_at"),
        blocked: row.get::<bool, _>("blocked").then_some(true),
        ready: row.get::<bool, _>("ready").then_some(true),
        position: row.get("position"),
        archived: row.get::<bool, _>("archived").then_some(true),
    })
}
macro_rules! issue_columns {
    () => {
        concat!("i.id,i.rev,i.title,i.body,i.project_id,i.side,i.priority,i.assignee_id,i.parent_id,i.milestone_id,i.cycle_id,i.scope,
         i.stand,i.due_on,i.planned_on,i.number,i.status,i.creator_id,i.expires_at,i.updated_at,
         i.position,i.archived_at IS NOT NULL AS archived,
         ARRAY(SELECT l.label_id FROM issue_labels l WHERE l.workspace_id=i.workspace_id AND l.issue_id=i.id ORDER BY l.label_id) AS labels,",
         issue_blocked!()," AS blocked,",issue_ready!()," AS ready")
    };
}

/// A locked issue with the facts its guards need.
pub(crate) struct Loaded {
    pub issue: Issue,
    pub evidence: Option<serde_json::Value>,
    review_required: bool,
    /// The human accountable for the creator, who owns a private issue.
    pub owner: Id,
    assignee_owner: Option<Id>,
    /// Set by a move.
    moved: Option<Moved>,
}
/// How a move changed what stands right before an issue.
struct Moved {
    /// What stood there until now, whoever may see it. The undo needs it, and nobody reads it.
    from: Option<Id>,
    /// The same as everybody with access to the issue may hear it, and what stands there now. Where that
    /// sees no difference, the history says that the issue moved and names none.
    named: (Option<Id>, Option<Id>),
}
impl Loaded {
    /// The audited projection. It includes the proof, which the public record leaves out.
    pub fn snapshot(&self) -> Result<serde_json::Value, ErrorCode> {
        let mut value = json(&self.issue)?;
        // These follow from other records. Nobody changed them here, and an undo cannot set them.
        // The place is a number that means nothing later. A move says which issue it went behind.
        if let Some(fields) = value.as_object_mut() {
            fields.retain(|name, _| !matches!(name.as_str(), "blocked" | "ready" | "position"));
        }
        if let Some(proof) = &self.evidence {
            value["evidence"] = proof.clone();
        }
        Ok(value)
    }
    pub fn audience(&self) -> Audience {
        if self.issue.scope == Some(Scope::Private) {
            Audience::private(self.owner, self.owner)
        } else {
            Audience::workspace()
        }
    }
    /// People edit shared work. An agent edits its own work and that of its owner.
    fn editable(&self, viewer: &Viewer) -> bool {
        viewer.human
            || self.issue.assignee == Some(viewer.actor)
            || self.issue.creator == viewer.actor
            || self.owner == viewer.owner
            || self.assignee_owner == Some(viewer.owner)
    }
    /// People close shared work. An agent hands in and finishes what is assigned to itself.
    fn holds(&self, viewer: &Viewer) -> bool {
        viewer.human || self.issue.assignee == Some(viewer.actor)
    }
    fn completable(&self, viewer: &Viewer) -> bool {
        self.holds(viewer) && viewer.allowed(rights::FINISH)
    }
    /// An agent gives up alone only what it created itself, as long as nobody else has it. The rest
    /// was wanted by somebody, and they decide. Taking an issue first changes nothing about that.
    fn cancelable(&self, viewer: &Viewer) -> bool {
        viewer.human
            || self.issue.creator == viewer.actor
                && self.issue.assignee.is_none_or(|a| a == viewer.actor)
    }
    /// Whoever an agent has to ask before it takes the issue away from its assignee. Work of its
    /// own person it may take, but not what another agent is in the middle of.
    fn keeper(&self, viewer: &Viewer) -> Option<Id> {
        let side = self.assignee_owner.filter(|_| !viewer.human)?;
        let busy = self.issue.status == Status::InProgress
            && self
                .issue
                .assignee
                .is_some_and(|a| a != side && a != viewer.actor);
        (side != viewer.owner || busy).then_some(side)
    }
    /// Everybody with a stake in the issue, and the people behind them, except whoever is acting.
    fn affected(&self, acting: Id) -> Vec<Id> {
        let mut all: Vec<Id> = [Some(self.issue.creator), Some(self.owner)]
            .into_iter()
            .chain([self.issue.assignee, self.assignee_owner])
            .flatten()
            .filter(|id| *id != acting)
            .collect();
        all.sort();
        all.dedup();
        all
    }
    /// The acting owner of a backlog entry, if the viewer is one.
    fn holder(&self, viewer: &Viewer) -> Id {
        let own = [
            Some(self.issue.creator),
            self.issue.assignee,
            Some(self.owner),
            self.assignee_owner,
        ]
        .contains(&Some(viewer.actor));
        if own {
            viewer.actor
        } else {
            self.issue.creator
        }
    }
}

pub(crate) async fn lock(tx: &mut Tx<'_>, viewer: &Viewer, id: Id) -> Result<Loaded, ErrorCode> {
    held(tx, viewer, id, false).await
}
/// With `archived` it finds an issue that was put away as well. Only bringing one back, and the
/// write that puts one away, may ask for that.
async fn held(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    id: Id,
    archived: bool,
) -> Result<Loaded, ErrorCode> {
    let row = sqlx::query(concat!(
        "SELECT ",
        issue_columns!(),
        ",i.evidence,i.review_required,",
        human_of!("i.workspace_id", "i.creator_id"),
        " AS owner,",
        human_of!("i.workspace_id", "i.assignee_id"),
        " AS assignee_owner FROM issues i WHERE i.workspace_id=$1 AND i.id=$5 AND ($6 OR i.archived_at IS NULL) AND ",
        issue_visible!(),
        " FOR UPDATE OF i"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(id)
    .bind(archived)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(NotFound)?;
    Ok(Loaded {
        issue: issue(&row)?,
        evidence: row.get("evidence"),
        review_required: row.get("review_required"),
        owner: row.get("owner"),
        assignee_owner: row.get("assignee_owner"),
        moved: None,
    })
}

pub(crate) async fn issues(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<Issue>, ErrorCode> {
    seen(tx, viewer, ids, false).await
}
/// With `archived` also those that were put away, for whoever only names one.
async fn seen(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
    archived: bool,
) -> Result<Vec<Issue>, ErrorCode> {
    sqlx::query(concat!(
        "SELECT ",
        issue_columns!(),
        " FROM issues i WHERE i.workspace_id=$1 AND i.id=ANY($5) AND ($6 OR i.archived_at IS NULL) AND ",
        issue_visible!(),
        " ORDER BY i.id"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ids)
    .bind(archived)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(issue)
    .collect()
}

/// Records as they are stored, for the frame of the running commit. Nothing here looks at a reader.
pub(crate) async fn stored_issues(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<Issue>, ErrorCode> {
    stored(
        tx,
        workspace,
        ids,
        concat!(
            "SELECT ",
            issue_columns!(),
            " FROM issues i WHERE i.workspace_id=$1 AND i.id=ANY($2) AND i.archived_at IS NULL"
        ),
    )
    .await?
    .iter()
    .map(issue)
    .collect()
}
pub(crate) async fn stored_comments(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<Comment>, ErrorCode> {
    let sql = "SELECT * FROM comments WHERE workspace_id=$1 AND id=ANY($2) AND archived_at IS NULL";
    let rows = stored(tx, workspace, ids, sql).await?;
    rows.iter().map(comment).collect()
}
pub(crate) async fn stored_proposals(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<Proposal>, ErrorCode> {
    let sql = "SELECT *,expires_at<=clock_timestamp() AS due FROM proposals WHERE workspace_id=$1 AND id=ANY($2)";
    let rows = stored(tx, workspace, ids, sql).await?;
    rows.iter().map(proposal).collect()
}
pub(crate) async fn stored_relations(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<(Id, Edge)>, ErrorCode> {
    let sql = "SELECT * FROM issue_relations WHERE workspace_id=$1 AND id=ANY($2)";
    let rows = stored(tx, workspace, ids, sql).await?;
    rows.iter()
        .map(|row| Ok((row.get("id"), edge(row)?)))
        .collect()
}
/// With the issue each link belongs to, which the public record leaves out.
pub(crate) async fn stored_pr_links(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<(Id, Rev, PrLink, Id)>, ErrorCode> {
    let sql = "SELECT * FROM pr_links WHERE workspace_id=$1 AND id=ANY($2) AND archived_at IS NULL";
    let rows = stored(tx, workspace, ids, sql).await?;
    rows.iter()
        .map(|row| {
            let (id, rev, link) = pr_link(row)?;
            Ok((id, rev, link, row.get("issue_id")))
        })
        .collect()
}
async fn stored(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
    sql: &str,
) -> Result<Vec<PgRow>, ErrorCode> {
    sqlx::query(sql)
        .bind(workspace)
        .bind(ids)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)
}

fn comment(row: &PgRow) -> Result<Comment, ErrorCode> {
    Ok(Comment {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        issue: row.get("issue_id"),
        author: row.get("author_id"),
        body: row.get("body"),
        evidence: row.document("evidence")?,
        at: row.get("created_at"),
    })
}
pub(crate) async fn comments(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<Comment>, ErrorCode> {
    let rows = sqlx::query(concat!(
        "SELECT c.* FROM comments c JOIN issues i ON i.workspace_id=c.workspace_id AND i.id=c.issue_id
         WHERE c.workspace_id=$1 AND c.id=ANY($5) AND c.archived_at IS NULL AND i.archived_at IS NULL AND ",
        issue_visible!(),
        " ORDER BY c.id"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    quoted(tx, viewer, rows.iter()).await
}
/// Comments of a visible issue. What they quote keeps the rights of its source.
async fn quoted(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    rows: impl Iterator<Item = &PgRow>,
) -> Result<Vec<Comment>, ErrorCode> {
    let mut out = vec![];
    for row in rows {
        let mut c = comment(row)?;
        redact(tx, viewer, &mut c.evidence).await?;
        out.push(c);
    }
    Ok(out)
}

fn edge(row: &PgRow) -> Result<Edge, ErrorCode> {
    Ok(Edge {
        from: row.get("from_id"),
        to: row.get("to_id"),
        relation: row.code("relation")?,
        removed: false,
    })
}
/// Relations where both ends are visible, by row id or by either end.
async fn edges(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    column: &str,
    ids: &[Id],
) -> Result<Vec<(Id, Edge)>, ErrorCode> {
    sqlx::query(&format!(
        "SELECT r.id,r.from_id,r.to_id,r.relation FROM issue_relations r
         JOIN issues i ON i.workspace_id=r.workspace_id AND i.id IN (r.from_id,r.to_id) AND i.archived_at IS NULL AND {}
         WHERE r.workspace_id=$1 AND {column} GROUP BY r.id,r.from_id,r.to_id,r.relation HAVING count(*)=2 ORDER BY r.id",
        issue_visible!()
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
    .map(|row| Ok((row.get("id"), edge(row)?)))
    .collect()
}
pub(crate) async fn relations(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<(Id, Edge)>, ErrorCode> {
    edges(tx, viewer, "r.id=ANY($5)", ids).await
}

fn pr_link(row: &PgRow) -> Result<(Id, Rev, PrLink), ErrorCode> {
    Ok((
        row.get("id"),
        row.rev_of("rev")?,
        PrLink {
            repo_id: row.get("repo_id"),
            number: u32::try_from(row.get::<i64, _>("pr_number")).map_err(|_| Unavailable)?,
            url: row.get("url"),
            state: row.code("state")?,
            head_sha: row.get("head_sha"),
        },
    ))
}
async fn links(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    column: &str,
    ids: &[Id],
) -> Result<Vec<(Id, Rev, PrLink)>, ErrorCode> {
    sqlx::query(&format!(
        "SELECT p.* FROM pr_links p JOIN issues i ON i.workspace_id=p.workspace_id AND i.id=p.issue_id AND i.archived_at IS NULL AND {}
         WHERE p.workspace_id=$1 AND {column}=ANY($5) AND p.archived_at IS NULL ORDER BY p.created_at,p.id",
        issue_visible!()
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
    .map(pr_link)
    .collect()
}
pub(crate) async fn pr_links(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<(Id, Rev, PrLink)>, ErrorCode> {
    links(tx, viewer, "p.id", ids).await
}

/// Finished work as the person who accepts it sees it: the state it is in, where it is, and the
/// proof together with the name of whoever gave it. Nothing here says that Zack checked it.
pub(crate) async fn review_card(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    id: Id,
) -> Result<Option<Card>, ErrorCode> {
    let Some(i) = issues(tx, viewer, &[id]).await?.pop() else {
        return Ok(None);
    };
    // Moves that were taken back do not count.
    let by: Option<Id> = sqlx::query_scalar(
        "SELECT e.actor_id FROM audit_events e
         WHERE e.workspace_id=$1 AND e.subjects[1]='issue:'||$2::text
           AND e.safe_changes @> '[{\"field\":\"status\"}]'::jsonb
           AND e.safe_changes @> '[{\"field\":\"status\",\"after\":\"in_review\"}]'::jsonb AND e.op<>'event.undo'
           AND NOT EXISTS(SELECT FROM audit_events u WHERE u.workspace_id=$1 AND u.inverse_of=e.id)
         ORDER BY e.sync_seq DESC LIMIT 1",
    )
    .bind(viewer.workspace)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let proof = rights::vouched(tx, viewer, id).await?;
    let subject = object("issue", i.id);
    let mut changes = vec![Change {
        subject: subject.clone(),
        field: "status".into(),
        before: Some(json(&i.status)?),
        after: Some(json(&Status::Done)?),
    }];
    let mut add = |field: &str, value: serde_json::Value| {
        changes.push(Change {
            subject: subject.clone(),
            field: field.into(),
            before: None,
            after: Some(value),
        });
    };
    if let Some(stand) = &i.stand {
        add("stand", json(stand)?);
    }
    if let Some(proof) = &proof {
        add("proof", json(proof)?);
    }
    for (_, _, link) in links(tx, viewer, "p.issue_id", &[id]).await? {
        add("pr", json(&link)?);
    }
    Ok(Some(Card {
        id: i.id,
        rev: i.rev,
        kind: CardKind::Review,
        subject,
        requester: by.or(i.assignee).unwrap_or(i.creator),
        recipient: viewer.actor,
        summary: i.title,
        changes,
        target: None,
        expires_at: None,
        waiting: None,
        url: format!("/issues/{}", Ref::Issue(i.number)),
    }))
}

// ---- Reads ----

/// One typed filter as JSON. An absent field matches everything, labels must all be present.
macro_rules! filter_matches {
    ($f:literal) => {
        concat!(
            "(",$f,"->>'project' IS NULL OR project_id=(",$f,"->>'project')::uuid)
             AND (",$f,"->>'assignee' IS NULL OR assignee_id=(",$f,"->>'assignee')::uuid)
             AND (",$f,"->>'assignee_kind' IS NULL OR EXISTS(SELECT FROM actors a WHERE a.workspace_id=$1 AND a.id=assignee_id
                   AND a.kind=",$f,"->>'assignee_kind'))
             AND (",$f,"->>'parent' IS NULL OR parent_id=(",$f,"->>'parent')::uuid)
             AND (",$f,"->>'milestone' IS NULL OR milestone_id=(",$f,"->>'milestone')::uuid)
             AND (",$f,"->>'cycle' IS NULL OR cycle_id=(",$f,"->>'cycle')::uuid)
             AND (",$f,"->>'scope' IS NULL OR scope=",$f,"->>'scope')
             AND (",$f,"->>'side' IS NULL OR side=",$f,"->>'side')
             AND (",$f,"->'ready' IS NULL OR ready=(",$f,"->>'ready')::boolean)
             AND (",$f,"->'status' IS NULL OR ",$f,"->'status' ? status)
             AND (",$f,"->'priority' IS NULL OR ",$f,"->'priority' ? priority)
             AND (",$f,"->'labels' IS NULL OR labels @> ARRAY(SELECT x::uuid FROM jsonb_array_elements_text(",$f,"->'labels') x))"
        )
    };
}

// Only materialize the body, stand and ordered labels for the requested page.
// The exact filtered total still needs all matching IDs.
macro_rules! issue_page {
    ($archived:literal) => {
        concat!(
            "WITH candidates AS (
       SELECT ",
            issue_columns!(),
            " FROM issues i WHERE i.workspace_id=$1 AND i.archived_at ",
            $archived,
            " AND NOT $7 AND ",
            issue_visible!(),
            "
     ), found AS (
       SELECT id,priority,position,number,count(*) OVER () AS total
       FROM candidates WHERE ",
            filter_matches!("$5"),
            " AND ",
            filter_matches!("$6"),
            "
     ), page AS (
       SELECT * FROM found WHERE $8::integer IS NULL OR (",
            issue_order!("found"),
            ")>($8,$9,$10,$11) ORDER BY ",
            issue_order!("found"),
            " LIMIT $12
     )
     SELECT ",
            issue_columns!(),
            ",page.total FROM page JOIN issues i ON i.workspace_id=$1 AND i.id=page.id
     ORDER BY ",
            issue_order!("i")
        )
    };
}
const ISSUE_PAGE: &str = issue_page!("IS NULL");
const ARCHIVED_PAGE: &str = issue_page!("IS NOT NULL");

const LIST: &str = concat!(
    "WITH everything AS (
       SELECT ", issue_columns!(), " FROM issues i WHERE i.workspace_id=$1 AND i.archived_at IS NULL AND ", issue_visible!(), "
       UNION ALL
       -- A pending draft has fields but no number and no revision yet.
       SELECT p.target_id,0,f->>'title',f->>'body',(f->>'project')::uuid,f->>'side',COALESCE(f->>'priority','none'),
         (f->>'assignee')::uuid,(f->>'parent')::uuid,(f->>'milestone')::uuid,(f->>'cycle')::uuid,COALESCE(f->>'scope','workspace'),
         f->'stand',(f->>'due_on')::date,(f->>'planned_on')::date,0,'triage',p.author_id,p.expires_at,p.updated_at,
         NULL,false,
         ARRAY(SELECT x::uuid FROM jsonb_array_elements_text(COALESCE(f->'labels','[]')) x ORDER BY x),false,false
       FROM proposals p CROSS JOIN LATERAL (SELECT p.frozen_input->'fields' AS f) fields
       WHERE $7 AND p.workspace_id=$1 AND p.kind='draft' AND p.op='issue.create' AND p.state='pending' AND p.expires_at>clock_timestamp()
         AND ($2 IN (p.author_id,p.reviewer_id) OR ($4 AND $3 IN (p.reviewer_id,", human_of!("p.workspace_id", "p.author_id"), ")))
     ), found AS (
       SELECT *,count(*) OVER () AS total FROM everything WHERE ", filter_matches!("$5"), " AND ", filter_matches!("$6"), "
     )
     SELECT * FROM found WHERE $8::integer IS NULL OR (", issue_order!("found"), ")>($8,$9,$10,$11) ORDER BY ", issue_order!("found"), " LIMIT $12"
);

pub async fn issue_list(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    mut input: IssueListInput,
) -> Result<IssueListOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    // An archived issue or a draft may have a parent that is hidden by now. To filter by that one finds
    // as little as to filter by an id that nothing has.
    if let Some(filter) = &mut input.filter {
        veil_filter(tx, &viewer, filter).await?;
    }
    let limit = page_size(input.limit)?;
    let saved = match input.view {
        Some(id) => Some(
            crate::projects::views(tx, &viewer, &[id])
                .await?
                .pop()
                .ok_or(NotFound)?
                .filter,
        ),
        None => None,
    };
    let archived = input.archived == Some(true);
    // Nobody can archive a draft.
    let drafts = !archived
        && input
            .filter
            .as_ref()
            .and_then(|f| f.include_drafts)
            .or(saved.as_ref().and_then(|f| f.include_drafts))
            .unwrap_or(false);
    let filter = |f: &Option<Filter>| f.as_ref().map_or(Ok(serde_json::json!({})), json);
    let (own, view) = (filter(&input.filter)?, filter(&saved)?);
    let cursors = Cursor::new(call.auth, &("issue.list", &own, &view, archived))?;
    // The cursor names the last issue and neither its priority nor its place, so the list goes on
    // behind it wherever it is by now. Nobody can change either of a draft.
    let last: Option<Id> = cursors.read(input.cursor.as_deref())?;
    let after: Option<(i32, f64, i64, Id)> = match last {
        None => None,
        Some(id) => sqlx::query_as(concat!(
            "SELECT ",
            issue_order!("i"),
            " FROM (SELECT id,priority,position,number FROM issues WHERE workspace_id=$1 AND id=$2
               UNION ALL SELECT target_id,COALESCE(frozen_input->'fields'->>'priority','none'),NULL,0 FROM proposals
                 WHERE workspace_id=$1 AND target_id=$2 AND op='issue.create') i ORDER BY i.number DESC LIMIT 1"
        ))
        .bind(viewer.workspace)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?
        .map(Some)
        .ok_or(Unavailable)?,
    };
    let page = if archived {
        ARCHIVED_PAGE
    } else if drafts {
        LIST
    } else {
        ISSUE_PAGE
    };
    let rows = sqlx::query(page)
        .bind(viewer.workspace)
        .bind(viewer.actor)
        .bind(viewer.owner)
        .bind(viewer.delegated)
        .bind(own)
        .bind(view)
        .bind(drafts)
        .bind(after.map(|a| a.0))
        .bind(after.map(|a| a.1))
        .bind(after.map(|a| a.2))
        .bind(after.map(|a| a.3))
        .bind(limit + 1)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
    let more = rows.len() as i64 > limit;
    let shown = &rows[..rows.len().min(limit as usize)];
    let mut items: Vec<Issue> = shown.iter().map(issue).collect::<Result<_, _>>()?;
    // The parent of an issue that is here cannot turn private. The one of an archived issue or of a
    // draft can, because neither of them holds it.
    for i in &mut items {
        if (i.archived.is_some() || i.number == 0)
            && let Some(parent) = i.parent
            && withheld(tx, &viewer, "issue", parent).await?
        {
            i.parent = None;
        }
    }
    Ok(List {
        cursor: match shown.last() {
            Some(r) if more => Some(cursors.write(&r.get::<Id, _>("id"))?),
            _ => None,
        },
        items,
        total_count: total(&rows)?,
    })
}

pub async fn issue_get(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: IssueGetInput,
) -> Result<IssueGetOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let limit = page_size(input.limit)?;
    let (kind, id) = resolve(tx, &viewer, &input.r#ref).await?;
    if kind != "issue" {
        return Err(NotFound);
    }
    let i = issues(tx, &viewer, &[id]).await?.pop().ok_or(NotFound)?;
    let cursors = Cursor::new(call.auth, &("issue.get", id))?;
    let after: Option<(Time, Id)> = cursors.read(input.cursor.as_deref())?;
    let rows = sqlx::query(
        "WITH found AS (SELECT *,count(*) OVER () AS total FROM comments WHERE workspace_id=$1 AND issue_id=$2 AND archived_at IS NULL)
         SELECT * FROM found WHERE $3::timestamptz IS NULL OR (created_at,id)>($3,$4) ORDER BY created_at,id LIMIT $5",
    )
    .bind(viewer.workspace)
    .bind(id)
    .bind(after.map(|a| a.0))
    .bind(after.map(|a| a.1))
    .bind(limit + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let total_count = if rows.is_empty() && after.is_some() {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM comments WHERE workspace_id=$1 AND issue_id=$2 AND archived_at IS NULL",
        )
        .bind(viewer.workspace)
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
        u32::try_from(n).map_err(|_| Unavailable)?
    } else {
        total(&rows)?
    };
    let more = rows.len() as i64 > limit;
    let items = quoted(tx, &viewer, rows.iter().take(limit as usize)).await?;
    let children = sqlx::query_scalar(concat!(
        "SELECT i.id FROM issues i WHERE i.workspace_id=$1 AND i.parent_id=$5 AND i.archived_at IS NULL AND ",
        issue_visible!(),
        " ORDER BY ",
        issue_order!("i")
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(id)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let relations = edges(tx, &viewer, "(r.from_id=ANY($5) OR r.to_id=ANY($5))", &[id]).await?;
    let prs = links(tx, &viewer, "p.issue_id", &[id]).await?;
    Ok(IssueDetail {
        id: i.id,
        rev: i.rev,
        title: i.title,
        body: i.body,
        project: i.project,
        side: i.side,
        priority: i.priority,
        assignee: i.assignee,
        parent: i.parent,
        labels: i.labels,
        milestone: i.milestone,
        cycle: i.cycle,
        scope: i.scope,
        stand: i.stand,
        due_on: i.due_on,
        planned_on: i.planned_on,
        number: i.number,
        status: i.status,
        creator: i.creator,
        expires_at: i.expires_at,
        updated_at: i.updated_at,
        blocked: i.blocked,
        ready: i.ready,
        position: i.position,
        relations: relations.into_iter().map(|r| r.1).collect(),
        comments: List {
            cursor: match items.last() {
                Some(c) if more => Some(cursors.write(&(c.at, c.id))?),
                _ => None,
            },
            items,
            total_count,
        },
        children,
        prs: prs.into_iter().map(|p| p.2).collect(),
        proof: rights::vouched(tx, &viewer, id).await?,
    })
}

// ---- Writes ----

fn titled(title: &str) -> bool {
    !title.trim().is_empty() && title.chars().count() <= 180
}
/// Every reference an issue carries has to agree with the others, whichever field changed.
async fn check(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    i: &Issue,
    old: Option<&Issue>,
    owner: Id,
) -> Result<(), ErrorCode> {
    let ws = viewer.workspace;
    if !titled(&i.title) {
        return Err(wrong("title"));
    }
    let changed = |field: fn(&Issue) -> Option<Id>| {
        field(i).filter(|_| old.is_none_or(|o| field(o) != field(i)))
    };
    let private = i.scope == Some(Scope::Private);
    // What an issue already names may be archived by now, so only a new reference has to be open.
    // The old ones are looked at again when what they have to agree with changes.
    let moved = old.is_none_or(|o| o.project != i.project);
    let back = old.is_some_and(|o| o.archived.is_some()) && i.archived.is_none();
    match i.project {
        Some(id) => {
            let project = crate::projects::projects(tx, ws, &[id])
                .await?
                .pop()
                .ok_or(NotFound)?;
            // Work in a quiet project is welcome and brings it back.
            if project.archived && moved && project.quiet.is_none() {
                return Err(wrong("project"));
            }
            if i.side.is_some() && project.tier != Tier::Produkt {
                return Err(wrong("side"));
            }
        }
        None if i.side.is_some() => return Err(wrong("side")),
        None if i.milestone.is_some() => return Err(wrong("milestone")),
        None => {}
    }
    if let Some(id) = i.milestone
        && (moved || changed(|i| i.milestone).is_some())
    {
        let named = changed(|i| i.milestone).is_none();
        let m = crate::projects::named_milestone(tx, ws, id, named).await?;
        if Some(m.ok_or(NotFound)?.project) != i.project {
            return Err(wrong("milestone"));
        }
    }
    if let Some(id) = i.cycle
        && (moved || changed(|i| i.cycle).is_some())
    {
        let named = changed(|i| i.cycle).is_none();
        let c = crate::projects::named_cycle(tx, ws, id, named).await?;
        if c.ok_or(NotFound)?
            .project
            .is_some_and(|p| Some(p) != i.project)
        {
            return Err(wrong("cycle"));
        }
    }
    let worn = old.and_then(|o| o.labels.as_deref()).unwrap_or_default();
    let added: Vec<Id> = i
        .labels
        .iter()
        .flatten()
        .copied()
        .filter(|id| !worn.contains(id))
        .collect();
    if !added.is_empty() && crate::projects::labels(tx, ws, &added).await?.len() != added.len() {
        return Err(NotFound);
    }
    if let Some(id) = i.assignee
        && (changed(|i| i.assignee).is_some() || private)
    {
        let assignee = person(tx, ws, id).await?;
        // Assignment never widens who can read a private issue.
        if private && assignee.owner != owner {
            return Err(Forbidden);
        }
    }
    if let Some(id) = i.parent
        && (moved
            || back
            || changed(|i| i.parent).is_some()
            || old.is_some_and(|o| o.scope != i.scope))
    {
        if id == i.id {
            return Err(InvalidTransition);
        }
        // One that was archived stays named, and nobody can pick it anew.
        let named = changed(|i| i.parent).is_none();
        let parent = seen(tx, viewer, &[id], named)
            .await?
            .pop()
            .ok_or(NotFound)?;
        if parent.project != i.project {
            return Err(wrong("parent"));
        }
        if parent.scope == Some(Scope::Private)
            && (!private || accountable(tx, ws, parent.creator).await? != owner)
        {
            return Err(Forbidden);
        }
        if changed(|i| i.parent).is_some() {
            acyclic(tx, ws, i.id, id, None).await?;
        }
    }
    if let Some(old) = old
        && (old.project != i.project || old.scope != i.scope)
    {
        // Whether there is a sub-issue in the way, and whether one of those is known to the viewer.
        let conflict: Option<bool> = sqlx::query_scalar(concat!(
            "SELECT bool_or(",
            issue_visible!(),
            ") FROM issues i WHERE i.workspace_id=$1 AND i.parent_id=$5 AND i.archived_at IS NULL
               AND (i.project_id IS DISTINCT FROM $6 OR ($7 AND i.scope='workspace'))"
        ))
        .bind(ws)
        .bind(viewer.actor)
        .bind(viewer.owner)
        .bind(viewer.delegated)
        .bind(i.id)
        .bind(i.project)
        .bind(private)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
        if let Some(known) = conflict {
            let field = if old.project != i.project {
                "project"
            } else {
                "scope"
            };
            let refused = wrong(field);
            if known {
                because(Why::Children(field));
            }
            return Err(refused);
        }
    }
    Ok(())
}

/// Reject `from -> to` when `to` already reaches `from`. The workspace lock keeps the walk current.
async fn acyclic(
    tx: &mut Tx<'_>,
    workspace: Id,
    from: Id,
    to: Id,
    relation: Option<Relation>,
) -> Result<(), ErrorCode> {
    let (table, start, end, filter) = match relation {
        None => (
            "issues",
            "id",
            "parent_id",
            "$4::text IS NULL AND x.parent_id IS NOT NULL",
        ),
        Some(_) => ("issue_relations", "from_id", "to_id", "x.relation=$4"),
    };
    let reached: Vec<(Id, Id)> = sqlx::query_as(&format!(
        "WITH RECURSIVE walk(a,b) AS (
           SELECT x.{start},x.{end} FROM {table} x WHERE x.workspace_id=$1 AND x.{start}=$2 AND x.{start}<>$3 AND {filter}
           UNION SELECT x.{start},x.{end} FROM {table} x JOIN walk w ON x.{start}=w.b WHERE x.workspace_id=$1 AND {filter})
         SELECT a,b FROM walk"
    ))
    .bind(workspace)
    .bind(to)
    .bind(from)
    .bind(relation.as_ref().map(wire))
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    fsm::issue::check_cycle(from, to, reached)
}

async fn set_labels(
    tx: &mut Tx<'_>,
    workspace: Id,
    issue: Id,
    labels: &[Id],
) -> Result<(), ErrorCode> {
    sqlx::query(
        "DELETE FROM issue_labels WHERE workspace_id=$1 AND issue_id=$2 AND NOT label_id=ANY($3)",
    )
    .bind(workspace)
    .bind(issue)
    .bind(labels)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    sqlx::query(
        "INSERT INTO issue_labels(workspace_id,issue_id,label_id) SELECT $1,$2,unnest($3::uuid[]) ON CONFLICT DO NOTHING",
    )
    .bind(workspace)
    .bind(issue)
    .bind(labels)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

fn origin(viewer: &Viewer) -> Origin {
    viewer.into()
}
/// Write an issue whose references were checked, and bring its search document along.
pub(crate) async fn store(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    i: &Issue,
    evidence: Option<&serde_json::Value>,
) -> Result<Loaded, ErrorCode> {
    let saved = write(tx, viewer, i, evidence).await?;
    refresh(tx, origin(viewer), EntityKind::Issue, i.id).await?;
    Ok(saved)
}
/// Where a move puts an issue: right behind another one, or before all others.
type Behind = Option<Id>;
/// The same for a change that may also put the issue away, bring it back or move it.
async fn settle(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    old: &Loaded,
    mut i: Issue,
    evidence: Option<&serde_json::Value>,
    to: Option<Behind>,
) -> Result<Loaded, ErrorCode> {
    let mut moved = None;
    if let Some(behind) = to {
        let private = [&old.issue, &i]
            .iter()
            .any(|i| i.scope == Some(Scope::Private));
        let (ws, owner) = (viewer.workspace, private.then_some(old.owner));
        let from = predecessor(tx, ws, &old.issue).await?;
        let was = neighbor(tx, ws, &old.issue, owner).await?;
        place(tx, viewer, &mut i, behind).await?;
        if predecessor(tx, ws, &i).await? != from {
            let is = neighbor(tx, ws, &i, owner).await?;
            let named = if was == is { (None, None) } else { (was, is) };
            moved = Some(Moved { from, named });
        }
    }
    let mut saved = if i.archived == old.issue.archived {
        store(tx, viewer, &i, evidence).await?
    } else {
        shelve(tx, viewer, &i, evidence).await?
    };
    saved.moved = moved;
    Ok(saved)
}
/// Write an issue that goes away or comes back, with everything that finds it.
async fn shelve(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    i: &Issue,
    evidence: Option<&serde_json::Value>,
) -> Result<Loaded, ErrorCode> {
    let archived = i.archived.is_some();
    // The answer would have nowhere to go.
    if archived && question(tx, viewer.workspace, i.id).await?.is_some() {
        return Err(InvalidTransition);
    }
    let comments: Vec<Id> = sqlx::query_scalar(
        "SELECT id FROM comments WHERE workspace_id=$1 AND issue_id=$2 AND archived_at IS NULL",
    )
    .bind(viewer.workspace)
    .bind(i.id)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let all = [&[i.id][..], &comments].concat();
    let around = Around::read(tx, viewer.workspace, all, true).await?;
    let saved = write(tx, viewer, i, evidence).await?;
    if cited(tx, viewer.workspace, "issue", i.id).await? {
        bump_epoch(tx, viewer.workspace).await?;
    }
    if archived {
        index::forget(tx, viewer.workspace, "issue", i.id).await?;
    }
    index::shelve(tx, viewer.workspace, i.id, &comments, archived).await?;
    if !archived {
        zack_memory::index::refresh(tx, viewer.workspace, EntityKind::Issue, i.id).await?;
    }
    around.stage(tx, origin(viewer), false).await?;
    Ok(saved)
}
/// The number of an issue that somebody still waits for an answer on.
pub async fn question(tx: &mut Tx<'_>, workspace: Id, issue: Id) -> Result<Option<i64>, ErrorCode> {
    sqlx::query_scalar(concat!(
        "SELECT i.number FROM issues i WHERE i.workspace_id=$1 AND i.id=$2 AND ",
        issue_asked!()
    ))
    .bind(workspace)
    .bind(issue)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)
}

/// The issue right before this one in the line of the whole workspace, which is what `place` works on.
/// One that no list shows there today, because it is archived or has another priority, can be the
/// neighbor in one tomorrow. So this is where an undo goes back to.
async fn predecessor(tx: &mut Tx<'_>, workspace: Id, i: &Issue) -> Result<Option<Id>, ErrorCode> {
    sqlx::query_scalar(
        "SELECT id FROM issues WHERE workspace_id=$1 AND id<>$2 AND position<$3 ORDER BY position DESC,number DESC LIMIT 1",
    )
    .bind(workspace)
    .bind(i.id)
    .bind(i.position)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)
}
/// The issue right before this one in the list, for the history that others read. Everybody who reads
/// this issue may hear of it: it is shared, or it belongs to the person whose private issue this is.
async fn neighbor(
    tx: &mut Tx<'_>,
    workspace: Id,
    i: &Issue,
    owner: Option<Id>,
) -> Result<Option<Id>, ErrorCode> {
    sqlx::query_scalar(concat!(
        "SELECT i.id FROM issues i WHERE i.workspace_id=$1 AND i.id<>$2 AND i.priority=$3 AND i.position<$4 AND i.archived_at IS NULL
           AND (i.scope='workspace' OR ",
        human_of!("i.workspace_id", "i.creator_id"),
        "=$5) ORDER BY i.position DESC,i.number DESC LIMIT 1"
    ))
    .bind(workspace)
    .bind(i.id)
    .bind(wire(&i.priority.unwrap_or(Priority::None)))
    .bind(i.position)
    .bind(owner)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)
}
/// The same for what a suggestion says about a move, which others read: the neighbor it names, or the
/// nearest one before that which everybody who reads the issue may hear of. Without any, the issue goes
/// to the top. This is asked again whenever somebody reads the suggestion and when it is carried out,
/// because an issue can turn private in between.
pub(crate) async fn known_place(
    tx: &mut Tx<'_>,
    workspace: Id,
    issue: Id,
    p: &mut Patch,
) -> Result<(), ErrorCode> {
    let Some(behind) = p.after else {
        return Ok(());
    };
    p.after = sqlx::query_scalar(concat!(
        "SELECT i.id FROM issues t JOIN issues a ON a.workspace_id=t.workspace_id AND a.id=$3
           JOIN issues i ON i.workspace_id=t.workspace_id AND i.id<>t.id AND (i.id=a.id
             OR i.archived_at IS NULL AND i.priority=COALESCE($4,t.priority) AND (i.position,i.number)<(a.position,a.number))
         WHERE t.workspace_id=$1 AND t.id=$2 AND (i.scope='workspace' OR t.scope='private' AND ",
        human_of!("i.workspace_id", "i.creator_id"),
        "=",
        human_of!("t.workspace_id", "t.creator_id"),
        ") ORDER BY i.id=a.id DESC,i.position DESC,i.number DESC LIMIT 1"
    ))
    .bind(workspace)
    .bind(issue)
    .bind(behind)
    .bind(p.priority.as_ref().map(wire))
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    if p.after.is_none() {
        p.first = Some(true);
    }
    Ok(())
}
/// Put an issue where a move wants it. All issues of a workspace stand in one line, archived ones
/// included. So a neighbor that is away or has another priority by now still says where: behind
/// whatever comes before it.
///
/// Halving the same gap again and again ends somewhere. Then as many of the next ones move up as it
/// takes to make room. The caller holds the workspace lock.
async fn place(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    i: &mut Issue,
    behind: Behind,
) -> Result<(), ErrorCode> {
    let Some(behind) = behind else {
        let first: Option<f64> =
            sqlx::query_scalar("SELECT min(position) FROM issues WHERE workspace_id=$1 AND id<>$2")
                .bind(viewer.workspace)
                .bind(i.id)
                .fetch_one(&mut **tx)
                .await
                .map_err(db)?;
        i.position = first.map(|p| p - 1.0).or(i.position);
        return Ok(());
    };
    let (from, next): (f64, Option<f64>) = sqlx::query_as(
        "SELECT a.position,(SELECT min(position) FROM issues WHERE workspace_id=$1 AND id<>$3 AND position>a.position)
         FROM issues a WHERE a.workspace_id=$1 AND a.id=$2",
    )
    .bind(viewer.workspace)
    .bind(behind)
    .bind(i.id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(NotFound)?;
    // The smallest step between two numbers of this size.
    let step = from.abs().max(1.0) * f64::EPSILON;
    match next {
        None => {
            i.position = Some(from + 1.0);
            return Ok(());
        }
        Some(next) if next - from > step * 64.0 => {
            i.position = Some(from + (next - from) / 2.0);
            return Ok(());
        }
        Some(_) => {}
    }
    let moved: Vec<(Id, i64, bool, f64)> = sqlx::query_as(
        "WITH line AS (
           SELECT id,position,row_number() OVER (ORDER BY position,number,id) AS n
           FROM issues WHERE workspace_id=$1 AND id<>$3 AND position>$2
         ), stays AS (
           -- The nearest one with enough room before it. Without any, all of them move up.
           SELECT n,position FROM line WHERE position-$2>n*$4 ORDER BY n LIMIT 1
         ), room AS (
           SELECT (SELECT n FROM stays) AS n,coalesce((SELECT (position-$2)/(n+1) FROM stays),1) AS step
         )
         UPDATE issues i SET position=$2+(line.n+1)*room.step FROM line,room
         WHERE i.workspace_id=$1 AND i.id=line.id AND (room.n IS NULL OR line.n<room.n)
         RETURNING i.id,i.rev,i.archived_at IS NOT NULL,room.step",
    )
    .bind(viewer.workspace)
    .bind(from)
    .bind(i.id)
    .bind(step * f64::from(1 << 20))
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut frame = Frame::default();
    for (id, rev, archived, step) in moved {
        i.position = Some(from + step);
        if !archived {
            frame.follow("issue", id, Rev::new(rev)?, Audience::workspace());
        }
    }
    frame.stage_any(tx, origin(viewer)).await
}

async fn write(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    i: &Issue,
    evidence: Option<&serde_json::Value>,
) -> Result<Loaded, ErrorCode> {
    let done = sqlx::query(
        "UPDATE issues SET title=$3,body=$4,project_id=$5,side=$6,priority=$7,assignee_id=$8,parent_id=$9,milestone_id=$10,
           cycle_id=$11,scope=$12,stand=$13,due_on=$14,planned_on=$15,status=$16,expires_at=$17,evidence=$18,
           review_at=CASE WHEN $16<>'in_review' THEN NULL WHEN status='in_review' THEN review_at ELSE clock_timestamp() END,
           archived_at=CASE WHEN $20 THEN COALESCE(archived_at,clock_timestamp()) END,position=COALESCE($21,position),
           rev=rev+1,updated_at=clock_timestamp() WHERE workspace_id=$1 AND id=$2 AND rev=$19",
    )
    .bind(viewer.workspace)
    .bind(i.id)
    .bind(&i.title)
    .bind(&i.body)
    .bind(i.project)
    .bind(i.side.as_ref().map(wire))
    .bind(wire(&i.priority.unwrap_or(Priority::None)))
    .bind(i.assignee)
    .bind(i.parent)
    .bind(i.milestone)
    .bind(i.cycle)
    .bind(wire(&i.scope.unwrap_or(Scope::Workspace)))
    .bind(i.stand.as_ref().map(json).transpose()?)
    .bind(i.due_on)
    .bind(i.planned_on)
    .bind(wire(&i.status))
    .bind(i.expires_at)
    .bind(evidence)
    .bind(i.rev.get())
    .bind(i.archived.is_some())
    .bind(i.position)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    if done.rows_affected() != 1 {
        return Err(StaleRevision);
    }
    set_labels(
        tx,
        viewer.workspace,
        i.id,
        i.labels.as_deref().unwrap_or_default(),
    )
    .await?;
    let saved = held(tx, viewer, i.id, i.archived.is_some()).await?;
    if let Some(assignee) = saved.issue.assignee
        && saved.issue.archived.is_none()
        && saved.issue.scope == Some(Scope::Private)
        && !actor_sees_issue(tx, viewer.workspace, assignee, i.id).await?
    {
        return Err(Forbidden);
    }
    Ok(saved)
}

fn unique(labels: Option<Vec<Id>>) -> Option<Vec<Id>> {
    let mut labels = labels?;
    labels.sort();
    labels.dedup();
    (!labels.is_empty()).then_some(labels)
}

async fn from_fields(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    id: Id,
    creator: Id,
    f: &Fields,
) -> Result<Issue, ErrorCode> {
    // A child without a project follows its parent.
    let mut project = f.project;
    if let (None, Some(parent)) = (project, f.parent) {
        project = issues(tx, viewer, &[parent])
            .await?
            .pop()
            .ok_or(NotFound)?
            .project;
    }
    Ok(Issue {
        id,
        rev: Rev::from(1),
        title: f.title.clone(),
        body: f.body.clone().filter(|b| !b.is_empty()),
        project,
        side: f.side,
        priority: Some(f.priority.unwrap_or(Priority::None)),
        assignee: f.assignee,
        parent: f.parent,
        labels: unique(f.labels.clone()),
        milestone: f.milestone,
        cycle: f.cycle,
        scope: Some(f.scope.unwrap_or(Scope::Workspace)),
        stand: f.stand.clone(),
        due_on: f.due_on,
        planned_on: f.planned_on,
        number: 0,
        status: Status::Triage,
        creator,
        expires_at: None,
        updated_at: now(tx).await?,
        blocked: None,
        ready: None,
        position: None,
        archived: None,
    })
}

/// Allocate the next number and insert. The number exists only once the issue does.
async fn insert(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    issue: &Issue,
    evidence: Option<&Proof>,
) -> Result<Loaded, ErrorCode> {
    let number: i64 = sqlx::query_scalar(
        "UPDATE workspaces SET next_issue_number=next_issue_number+1 WHERE id=$1 RETURNING next_issue_number-1",
    )
    .bind(viewer.workspace)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    // It comes last, also where somebody moved another one behind its number.
    sqlx::query(
        "INSERT INTO issues(workspace_id,id,number,title,creator_id,scope,rev,position)
         SELECT $1,$2,$3,$4,$5,$6,1,greatest($3,max(position)+1) FROM issues WHERE workspace_id=$1",
    )
    .bind(viewer.workspace)
    .bind(issue.id)
    .bind(number)
    .bind(&issue.title)
    .bind(issue.creator)
    .bind(wire(&issue.scope.unwrap_or(Scope::Workspace)))
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    // The reviewer of an agent's private draft is its owner, so the row is visible to both.
    let mut saved = write(tx, viewer, issue, evidence.map(json).transpose()?.as_ref()).await?;
    // Creation and its fields are one revision.
    sqlx::query("UPDATE issues SET rev=1 WHERE workspace_id=$1 AND id=$2")
        .bind(viewer.workspace)
        .bind(issue.id)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    saved.issue.rev = Rev::from(1);
    refresh(tx, origin(viewer), EntityKind::Issue, issue.id).await?;
    Ok(saved)
}

async fn announce(
    tx: &mut Tx<'_>,
    workspace: Id,
    event: Id,
    before: Option<&Issue>,
    after: &Issue,
) -> Result<(), ErrorCode> {
    if before.is_some_and(|b| b.scope != after.scope) && after.scope == Some(Scope::Private) {
        index::redact_cards(tx, workspace, event, after.id).await?;
    }
    if before.and_then(|b| b.assignee) != after.assignee {
        index::announce_issue(tx, workspace, event, "issue.assigned", after).await?;
    }
    if let Some(old) = before
        && (old.status != after.status
            || old.scope != after.scope
            || old.archived != after.archived)
    {
        let name = if old.status != after.status && after.status == Status::Done {
            "issue.done"
        } else {
            "edit"
        };
        index::announce_issue(tx, workspace, event, name, after).await?;
    }
    Ok(())
}

/// Stage the audited change of one issue.
async fn record(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    op: &str,
    before: Option<&Loaded>,
    after: &Loaded,
) -> Result<(), ErrorCode> {
    record_with(tx, call, op, before, after, false).await
}
/// `cited`: this move brought its own proof. The history says so even if the words did not change.
async fn record_with(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    op: &str,
    before: Option<&Loaded>,
    after: &Loaded,
    cited: bool,
) -> Result<(), ErrorCode> {
    let subject = object("issue", after.issue.id);
    let old = before.map(Loaded::snapshot).transpose()?;
    let mut changes = diff(&subject, old.as_ref(), Some(&after.snapshot()?));
    if let Some(Moved { named, .. }) = &after.moved {
        changes.push(Change {
            subject: subject.clone(),
            field: "after".into(),
            before: named.0.map(|id| json(&id)).transpose()?,
            after: named.1.map(|id| json(&id)).transpose()?,
        });
    }
    if cited && !changes.iter().any(|c| c.field == "evidence") {
        changes.push(Change {
            subject: subject.clone(),
            field: "evidence".into(),
            before: before.and_then(|b| b.evidence.clone()),
            after: after.evidence.clone(),
        });
    }
    // The stricter of both audiences keeps text written in private out of the shared history.
    let audience = match before {
        Some(b) if b.issue.scope == Some(Scope::Private) => b.audience(),
        _ => after.audience(),
    };
    if before.is_some_and(|b| b.issue.scope != after.issue.scope) {
        bump_epoch(tx, call.auth.workspace).await?;
    }
    let mut frame = Frame::default();
    let event = frame.event(op, vec![subject.clone()], changes, true, audience.clone());
    frame.came_from(event, after.moved.as_ref().and_then(|m| m.from));
    let was = before.is_some_and(|b| b.issue.archived.is_some());
    let gone = after.issue.archived.is_some();
    if gone {
        frame.remove("issue", after.issue.id, after.issue.rev, audience.clone());
    } else {
        frame.upsert("issue", after.issue.id, after.issue.rev);
    }
    if was != gone {
        let (ws, id) = (call.auth.workspace, after.issue.id);
        belongings(tx, ws, &mut frame, id, &audience, gone).await?;
    }
    if let Some(parent) = before.and_then(|b| b.issue.parent)
        && after.issue.parent != Some(parent)
    {
        ready::follow(tx, call.auth.workspace, &mut frame, &[parent], None).await?;
    }
    // Work that somebody else ended is news to whoever wanted it or was at it.
    let ended = |i: &Issue| i.status == Status::Canceled;
    if ended(&after.issue) && before.is_some_and(|b| !ended(&b.issue)) {
        frame.signal(
            event,
            SignalKind::Outcome,
            subject,
            Some(wire(&after.issue.status)),
            after.affected(call.auth.actor),
            None,
        );
    }
    frame.stage(tx, call.auth).await?;
    announce(
        tx,
        call.auth.workspace,
        event,
        before.map(|b| &b.issue),
        &after.issue,
    )
    .await
}

/// What only shows together with an issue leaves every replica with it and comes back with it. A
/// relation comes back once both its ends are there. Sessions and requests stay, and only the issue
/// they name goes and comes back.
async fn belongings(
    tx: &mut Tx<'_>,
    workspace: Id,
    frame: &mut Frame,
    issue: Id,
    audience: &Audience,
    gone: bool,
) -> Result<(), ErrorCode> {
    let rows: Vec<(String, Id, i64, Option<Id>)> = sqlx::query_as(concat!(
        "SELECT 'comment',id,rev,NULL::uuid FROM comments WHERE workspace_id=$1 AND issue_id=$2 AND archived_at IS NULL
         UNION ALL SELECT 'pr_link',id,rev,NULL FROM pr_links WHERE workspace_id=$1 AND issue_id=$2 AND archived_at IS NULL
         UNION ALL SELECT 'agent_session',id,rev,NULL FROM agent_sessions WHERE workspace_id=$1 AND issue_id=$2 AND archived_at IS NULL
         UNION ALL SELECT 'request',id,rev,NULL FROM requests WHERE workspace_id=$1 AND issue_id=$2 AND archived_at IS NULL
         UNION ALL SELECT 'issue_relation',r.id,1,CASE WHEN o.scope='private' THEN ",
        human_of!("o.workspace_id", "o.creator_id"),
        " END FROM issue_relations r
           JOIN issues o ON o.workspace_id=$1 AND o.id=CASE WHEN r.from_id=$2 THEN r.to_id ELSE r.from_id END
           WHERE r.workspace_id=$1 AND $2 IN (r.from_id,r.to_id) AND o.archived_at IS NULL"
    ))
    .bind(workspace)
    .bind(issue)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for (kind, id, rev, other) in rows {
        let rev = Rev::new(rev)?;
        // Whoever cannot see the other end of a relation never knew of it, and learns nothing now.
        let audience = match other {
            Some(owner) if audience.workspace => Audience::private(owner, owner),
            Some(owner) if !audience.owners.contains(&owner) => continue,
            _ => audience.clone(),
        };
        if gone && !matches!(kind.as_str(), "agent_session" | "request") {
            frame.remove(&kind, id, rev, audience);
        } else {
            frame.follow(&kind, id, rev, audience);
        }
    }
    Ok(())
}

/// Who has to agree before work lands on this assignee. None means nobody else does.
async fn consent(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    assignee: Option<Id>,
) -> Result<Option<Id>, ErrorCode> {
    let Some(assignee) = assignee else {
        return Ok(None);
    };
    let assignee = person(tx, viewer.workspace, assignee).await?;
    let open = assignee.policy["work_from"] == "anyone";
    let needed = assignee.owner != viewer.owner && !open && (!viewer.human || !assignee.human);
    Ok(needed.then_some(assignee.owner))
}

/// Who has to agree before an agent puts an issue under this parent. A sub-issue holds its parent in
/// the project and in sight, so that is up to whoever the parent belongs to.
async fn above(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    parent: Option<Id>,
    private: bool,
) -> Result<Option<Id>, ErrorCode> {
    let Some(parent) = parent.filter(|_| !viewer.human) else {
        return Ok(None);
    };
    let parent = lock(tx, viewer, parent).await?;
    if parent.editable(viewer) {
        return Ok(None);
    }
    // They could not see what they are asked about.
    if private {
        return Err(wrong("parent"));
    }
    Ok(Some(parent.owner))
}

pub(crate) struct Draft {
    pub kind: ProposalKind,
    pub op: ProposalOp,
    pub target: Id,
    pub base: Rev,
    pub reviewer: Id,
    pub input: TypedInput,
    pub evidence: Option<Proof>,
    /// The target is private, so its proof may be too.
    pub private: bool,
}
pub(crate) async fn propose(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    mut d: Draft,
) -> Result<Proposal, ErrorCode> {
    let mut proof = check_proof(tx, viewer, d.evidence.as_mut(), d.private).await?;
    if let Some(cited) = &d.evidence {
        // Nobody can agree to what they may not read, and the approval would fail on it.
        let decides = viewer.as_person(d.reviewer);
        if proof == Some(true) && concealed(tx, &decides, &cited.source_ref).await? {
            proof = Some(false);
        }
        *frozen_proof(&mut d.input) = Some(cited.clone());
    }
    if proof == Some(false) || !viewer.human && proof.is_none() {
        return Err(wrong("evidence"));
    }
    let ctx = fsm::proposal::Ctx {
        auth: viewer.context(now(tx).await?, true, Rev::ZERO, Rev::ZERO),
        target_rev: d.base,
        evidence: proof,
        author_is_agent: !viewer.human,
    };
    let event = fsm::proposal::Event::Submit {
        kind: d.kind,
        reviewer: d.reviewer,
    };
    let (state, _) = fsm::proposal::step(None, event, ctx)?;
    let id = Id::new_v4();
    sqlx::query(
        "INSERT INTO proposals(workspace_id,id,kind,target_id,base_rev,op,frozen_input,evidence,author_id,reviewer_id,expires_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(viewer.workspace)
    .bind(id)
    .bind(wire(&d.kind))
    .bind(d.target)
    .bind(state.base_rev.get())
    .bind(wire(&d.op))
    .bind(json(&d.input)?)
    .bind(d.evidence.as_ref().map(json).transpose()?)
    .bind(viewer.actor)
    .bind(d.reviewer)
    .bind(state.expires_at)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    let proposal = proposals(tx, viewer, &[id])
        .await?
        .pop()
        .ok_or(Unavailable)?;
    let mut frame = Frame::default();
    let op = call_op(d.op);
    proposal_staged(tx, call.auth, &mut frame, op, &proposal).await?;
    frame.stage(tx, call.auth).await?;
    Ok(proposal)
}
fn call_op(op: ProposalOp) -> &'static str {
    match op {
        ProposalOp::IssueCreate => "issue.create",
        ProposalOp::IssueUpdate => "issue.update",
        ProposalOp::IssueTransition => "issue.transition",
        ProposalOp::PageSave => "page.save",
        ProposalOp::ProjectSave => "project.save",
        ProposalOp::LabelSave => "label.save",
    }
}

/// Address the review card of a fresh proposal. Memory uses it for page suggestions too.
pub(crate) async fn proposal_staged(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    frame: &mut Frame,
    op: &str,
    p: &Proposal,
) -> Result<(), ErrorCode> {
    let subject = object("proposal", p.id);
    let owner = accountable(tx, auth.workspace, p.author).await?;
    let audience = Audience {
        workspace: false,
        owners: vec![owner, p.reviewer],
        actors: vec![p.author, p.reviewer],
    };
    let event = frame.event(op, vec![subject.clone()], vec![], false, audience);
    frame.upsert("proposal", p.id, p.rev);
    frame.signal(
        event,
        SignalKind::Approval,
        subject,
        None,
        vec![p.reviewer],
        None,
    );
    Ok(())
}

pub async fn issue_create(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    mut input: IssueCreateInput,
) -> Result<IssueCreateOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let held: Option<Option<Id>> = sqlx::query_scalar(
        "SELECT NULL::uuid FROM issues WHERE workspace_id=$1 AND id=$2
         UNION ALL SELECT id FROM proposals WHERE workspace_id=$1 AND target_id=$2 AND kind='draft' AND state='pending' LIMIT 1",
    )
    .bind(viewer.workspace)
    .bind(input.id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    match held {
        None => {}
        Some(None) => return Err(taken(tx, &viewer, "issue", input.id).await),
        Some(Some(draft)) if visible(tx, &viewer, "proposal", draft).await? => {
            return Err(StaleRevision);
        }
        Some(Some(_)) => return Err(NotFound),
    }
    let issue = from_fields(tx, &viewer, input.id, viewer.actor, &input.fields).await?;
    check(tx, &viewer, &issue, None, viewer.owner).await?;
    let private = issue.scope == Some(Scope::Private);
    let mut asked = consent(tx, &viewer, issue.assignee).await?;
    if let Some(above) = above(tx, &viewer, issue.parent, private).await? {
        if asked.is_some_and(|a| a != above) {
            return Err(wrong("parent"));
        }
        asked = Some(above);
    }
    // Without the private grant an agent could not read back what it is about to write, so that
    // stays a draft. An explicit grant asked for the direct way and gets the refusal below.
    let alone = !call.waits && (!private || viewer.delegated || viewer.granted("commit"));
    if input.mode == Mode::Draft || asked.is_some() || !alone {
        let evidence = input.evidence.clone();
        let reviewer = rights::reviewer(tx, &viewer, asked.unwrap_or(viewer.owner)).await?;
        let proposal = propose(
            tx,
            call,
            &viewer,
            Draft {
                kind: ProposalKind::Draft,
                op: ProposalOp::IssueCreate,
                target: input.id,
                base: Rev::ZERO,
                reviewer,
                input: TypedInput::IssueCreate(input),
                evidence,
                private,
            },
        )
        .await?;
        return Ok(IssueOrProposal::Proposal { value: proposal });
    }
    // The installation could not read back what it is about to write.
    if private && !viewer.delegated {
        return Err(Forbidden);
    }
    let proof = check_proof(tx, &viewer, input.evidence.as_mut(), private).await?;
    if proof == Some(false) {
        return Err(wrong("evidence"));
    }
    let auth = viewer.context(now(tx).await?, true, Rev::ZERO, Rev::ZERO);
    fsm::issue::step(
        None,
        fsm::issue::Event::Create,
        fsm::issue::Ctx {
            auth,
            owner: viewer.owner,
            review_required: false,
            blocked: false,
            proof,
        },
    )?;
    let saved = insert(tx, &viewer, &issue, input.evidence.as_ref()).await?;
    record(tx, call, "issue.create", None, &saved).await?;
    Ok(IssueOrProposal::Issue {
        value: Box::new(saved.issue),
    })
}

/// The issue after a partial change. An explicit null clears, an absent field stays.
///
/// A suggestion goes through this as well, before anybody sees it: nobody should be asked for a yes
/// that cannot be carried out. `decider` is whoever says that yes, and the fields are checked with the
/// eyes of the author.
async fn candidate(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    decider: &Viewer,
    old: &Loaded,
    p: &Patch,
) -> Result<(Issue, Option<Behind>), ErrorCode> {
    let mut i = old.issue.clone();
    macro_rules! take {
        ($($field:ident)*) => { $(if let Some(v) = &p.$field { i.$field = v.clone(); })* };
    }
    take!(body project side assignee parent milestone cycle stand due_on planned_on);
    if let Some(title) = &p.title {
        i.title.clone_from(title);
    }
    if let Some(priority) = p.priority {
        i.priority = Some(priority);
    }
    if let Some(labels) = &p.labels {
        i.labels = unique(labels.clone());
    }
    if let Some(scope) = p.scope
        && i.scope != Some(scope)
    {
        // Only the person who owns a record decides who else may read it.
        if !decider.decides_audience(old.owner) {
            return Err(Forbidden);
        }
        i.scope = Some(scope);
    }
    let to = match (p.after, p.first) {
        (None, None) => None,
        (None, Some(true)) => Some(None),
        (None, _) => return Err(wrong("first")),
        // A neighbor that was archived since still says where.
        (Some(id), None) if id != i.id => {
            seen(tx, viewer, &[id], true).await?.pop().ok_or(NotFound)?;
            Some(Some(id))
        }
        _ => return Err(wrong("after")),
    };
    if let Some(archived) = p.archived {
        i.archived = archived.then_some(true);
    }
    if p.renew_backlog == Some(true) {
        let ctx = fsm::issue::Ctx {
            auth: decider.context(now(tx).await?, true, i.rev, i.rev),
            owner: old.holder(decider),
            review_required: false,
            blocked: false,
            proof: None,
        };
        let state = fsm::issue::State {
            status: i.status,
            expires_at: i.expires_at,
        };
        let (next, _) = fsm::issue::step(Some(state), fsm::issue::Event::RenewBacklog, ctx)?;
        i.expires_at = next.expires_at;
    }
    check(tx, viewer, &i, Some(&old.issue), old.owner).await?;
    Ok((i, to))
}
async fn patched(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    old: &Loaded,
    p: &Patch,
) -> Result<Loaded, ErrorCode> {
    let (issue, to) = candidate(tx, viewer, viewer, old, p).await?;
    settle(tx, viewer, old, issue, old.evidence.as_ref(), to).await
}

pub async fn issue_update(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    mut input: IssueUpdateInput,
) -> Result<IssueUpdateOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let back = input.patch.archived == Some(false);
    let old = held(tx, &viewer, input.id, back).await?;
    if input.patch.archived.is_some() && !viewer.human {
        return Err(Forbidden);
    }
    if old.issue.rev != input.expected {
        return Err(StaleRevision);
    }
    if json(&input.patch)?.as_object().is_none_or(|p| p.is_empty()) {
        return Err(wrong("patch"));
    }
    if input.patch.title.as_ref().is_some_and(|t| !titled(t)) {
        return Err(wrong("title"));
    }
    let private = old.issue.scope == Some(Scope::Private);
    let asked = match input.patch.assignee {
        Some(Some(id)) if Some(id) != old.issue.assignee => consent(tx, &viewer, Some(id)).await?,
        _ => None,
    };
    // Words stay as their author wrote them. An agent corrects its own, and those of its person
    // only with an explicit grant.
    let rewords = !viewer.human
        && (input.patch.title.is_some() || input.patch.body.is_some())
        && !(viewer.granted("commit") && old.owner == viewer.owner)
        && !(old.owner == viewer.owner && rights::own_words(tx, &viewer, input.id).await?);
    // Taking work from somebody and finishing it would be a way around the assignment.
    let moves = matches!(input.patch.assignee, Some(to) if to != old.issue.assignee);
    let keeper = old.keeper(&viewer).filter(|_| moves);
    // The whole patch waits for review, no part of it applies early.
    let protected = !viewer.human && !old.editable(&viewer) || rewords || keeper.is_some();
    let mut decides = protected.then_some(keeper.unwrap_or(old.owner));
    let parent = input.patch.parent.flatten();
    let parent = parent.filter(|_| input.patch.parent != Some(old.issue.parent));
    let hidden = private || input.patch.scope == Some(Scope::Private);
    let above = above(tx, &viewer, parent, hidden).await?;
    for (who, field) in [(asked, "assignee"), (above, "parent")] {
        let Some(who) = who else { continue };
        // One card has one reader. What somebody else decides needs a card of its own.
        if decides.is_some_and(|d| d != who) {
            return Err(wrong(field));
        }
        decides = Some(who);
    }
    if let Some(who) = decides.or(call.waits.then_some(viewer.owner)) {
        let who = rights::reviewer(tx, &viewer, who).await?;
        candidate(tx, &viewer, &viewer.as_person(who), &old, &input.patch).await?;
        known_place(tx, viewer.workspace, input.id, &mut input.patch).await?;
        let evidence = input.evidence.clone();
        let proposal = propose(
            tx,
            call,
            &viewer,
            Draft {
                kind: ProposalKind::Suggestion,
                op: ProposalOp::IssueUpdate,
                target: input.id,
                base: old.issue.rev,
                reviewer: who,
                input: TypedInput::IssueUpdate(input),
                evidence,
                private,
            },
        )
        .await?;
        return Ok(IssueOrProposal::Proposal { value: proposal });
    }
    let proof = check_proof(tx, &viewer, input.evidence.as_mut(), private).await?;
    let saved = patched(tx, &viewer, &old, &input.patch).await?;
    // After the fields: whoever sent a wrong one hears of that first. Nothing is committed yet.
    if proof == Some(false) {
        return Err(wrong("evidence"));
    }
    record(tx, call, "issue.update", Some(&old), &saved).await?;
    Ok(IssueOrProposal::Issue {
        value: Box::new(saved.issue),
    })
}

pub async fn issue_transition(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    mut input: IssueTransitionInput,
) -> Result<Saved<IssueTransitionOutput>, ErrorCode> {
    use fsm::issue::Event;
    let viewer = Viewer::load(tx, call.auth).await?;
    let old = lock(tx, &viewer, input.id).await?;
    let closed = |s| matches!(s, Status::Done | Status::Canceled);
    let finishes = !viewer.human && input.status == Status::Done;
    let cancels = !viewer.human && input.status == Status::Canceled;
    // A person finishes what needs a review, and everything if they said so. Until then finishing
    // means handing in, with the proof.
    let reviewed = !viewer.human && (old.review_required || !viewer.allowed(rights::FINISH));
    let to_review = finishes && reviewed && old.issue.status != Status::InReview;
    let status = if to_review {
        Status::InReview
    } else {
        input.status
    };
    let event = match (old.issue.status, status) {
        (from, Status::Todo) if closed(from) => Event::Reopen,
        (_, Status::Done) => Event::Finish,
        (_, Status::Canceled) => Event::Cancel,
        (_, to) => Event::Move(to),
    };
    let blocked = ready::blocked(tx, viewer.workspace, input.id).await?;
    let private = old.issue.scope == Some(Scope::Private);
    // Whoever stops the work of somebody else could take the issue next. That is one act. Finishing
    // it is refused to them anyway.
    let stopped = old.keeper(&viewer).filter(|_| {
        old.issue.status == Status::InProgress
            && !matches!(status, Status::InProgress | Status::Done)
            && !cancels
    });
    // Behind the switch only starting and handing in its own issue is left to an agent.
    let waits = stopped.is_some()
        || call.waits
            && status != Status::Done
            && !(old.holds(&viewer) && rights::moves_alone(&viewer, status));
    let proof = check_proof(tx, &viewer, input.evidence.as_mut(), private).await?;
    // Whichever way it asks: an agent hands in only what is assigned to it. Where a person has to
    // finish, it says why. For a proof that has to be more than the issue it is about.
    let hands_in = !viewer.human && status == Status::InReview;
    if hands_in && !old.holds(&viewer) {
        return Err(Forbidden);
    }
    if (hands_in && reviewed || cancels) && proof != Some(true) {
        return Err(wrong("evidence"));
    }
    if !viewer.human
        && matches!(status, Status::Done | Status::InReview)
        && let Some(cited) = &input.evidence
        && rights::proves_itself(tx, &viewer, input.id, cited).await?
    {
        return Err(wrong("evidence"));
    }
    let ctx = fsm::issue::Ctx {
        auth: viewer.context(
            now(tx).await?,
            // Anybody may suggest to cancel. What an agent does not hold ends as a proposal below,
            // and so does every other move that has to wait.
            cancels
                || waits
                || old.editable(&viewer) && (status != Status::Done || old.completable(&viewer)),
            input.expected,
            old.issue.rev,
        ),
        owner: old.holder(&viewer),
        review_required: old.review_required,
        blocked,
        proof,
    };
    let state = fsm::issue::State {
        status: old.issue.status,
        expires_at: old.issue.expires_at,
    };
    // The only input it judges is the proof.
    let (next, _) = fsm::issue::step(Some(state), event, ctx).map_err(|code| match code {
        InvalidInput => wrong("evidence"),
        code => code,
    })?;
    if waits || cancels && !old.cancelable(&viewer) {
        // Its own person says yes to what the agent could have done alone, otherwise the owner.
        let decides = if let Some(keeper) = stopped {
            keeper
        } else if cancels || !old.editable(&viewer) {
            old.owner
        } else {
            viewer.owner
        };
        let draft = Draft {
            kind: ProposalKind::Suggestion,
            op: ProposalOp::IssueTransition,
            target: input.id,
            base: old.issue.rev,
            reviewer: rights::reviewer(tx, &viewer, decides).await?,
            evidence: input.evidence.clone(),
            input: TypedInput::IssueTransition(input),
            private,
        };
        return Ok(Saved::waiting(propose(tx, call, &viewer, draft).await?));
    }
    let mut issue = old.issue.clone();
    issue.status = next.status;
    issue.expires_at = next.expires_at;
    // Handing in and closing need a proof of their own. Only what was handed in for review still
    // counts when somebody accepts it. Moves between open states keep what was recorded.
    let accepts = old.issue.status == Status::InReview && status == Status::Done;
    let proves = closed(status) || status == Status::InReview;
    let evidence = match &input.evidence {
        Some(proof) => Some(json(proof)?),
        None if accepts || !proves && !closed(old.issue.status) => old.evidence.clone(),
        None => None,
    };
    let saved = store(tx, &viewer, &issue, evidence.as_ref()).await?;
    let cited = proves && input.evidence.is_some();
    record_with(tx, call, "issue.transition", Some(&old), &saved, cited).await?;
    Ok(Saved::Done(saved.issue))
}

pub async fn issue_relate(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: IssueRelateInput,
) -> Result<IssueRelateOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    if input.id == input.to {
        return Err(InvalidInput);
    }
    let source = lock(tx, &viewer, input.id).await?;
    let target = lock(tx, &viewer, input.to).await?;
    if source.issue.rev != input.expected {
        return Err(StaleRevision);
    }
    if !source.editable(&viewer) {
        return Err(Forbidden);
    }
    let (from, to) = match input.relation {
        Relation::Relates => fsm::issue::relates(input.id, input.to)?,
        _ => (input.id, input.to),
    };
    let kind = wire(&input.relation);
    let mut frame = Frame::default();
    let audience = if source.audience().workspace {
        target.audience()
    } else {
        source.audience()
    };
    let row = if input.remove {
        sqlx::query_scalar("DELETE FROM issue_relations WHERE workspace_id=$1 AND from_id=$2 AND to_id=$3 AND relation=$4 RETURNING id")
    } else {
        if input.relation != Relation::Relates {
            acyclic(tx, viewer.workspace, from, to, Some(input.relation)).await?;
        }
        // An existing edge, or a second canonical issue for a duplicate, returns no row.
        sqlx::query_scalar("INSERT INTO issue_relations(workspace_id,from_id,to_id,relation) VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING RETURNING id")
    }
    .bind(viewer.workspace)
    .bind(from)
    .bind(to)
    .bind(&kind)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let id: Id = row.ok_or(if input.remove {
        NotFound
    } else {
        InvalidTransition
    })?;
    let rev: i64 = sqlx::query_scalar(
        "UPDATE issues SET rev=rev+1,updated_at=clock_timestamp() WHERE workspace_id=$1 AND id=$2 RETURNING rev",
    )
    .bind(viewer.workspace)
    .bind(input.id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let edge = Edge {
        from,
        to,
        relation: input.relation,
        removed: input.remove,
    };
    let subject = object("issue_relation", id);
    let change = Change {
        subject,
        field: "relation".into(),
        before: input
            .remove
            .then(|| serde_json::json!({"from":from,"to":to,"relation":kind})),
        after: (!input.remove).then(|| serde_json::json!({"from":from,"to":to,"relation":kind})),
    };
    let subjects = vec![object("issue", input.id), object("issue", input.to)];
    frame.event(
        "issue.relate",
        subjects,
        vec![change],
        true,
        audience.clone(),
    );
    if input.remove {
        frame.remove("issue_relation", id, Rev::from(1), audience);
    } else {
        frame.upsert("issue_relation", id, Rev::from(1));
    }
    frame.upsert("issue", input.id, Rev::new(rev)?);
    if input.remove && input.relation == Relation::Blocks {
        ready::follow(tx, viewer.workspace, &mut frame, &[to], None).await?;
    }
    frame.stage(tx, call.auth).await?;
    Ok(edge)
}

/// Put audited fields back. Every one of them must still hold what the event wrote. A move goes back
/// behind the neighbor of then, wherever that one is by now.
pub(crate) async fn restore(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    id: Id,
    changes: &[Change],
    to: Option<Behind>,
) -> Result<(), ErrorCode> {
    let shelved = changes.iter().any(|c| c.field == "archived");
    let old = held(tx, viewer, id, shelved).await?;
    if !old.editable(viewer) || shelved && !viewer.human {
        return Err(Forbidden);
    }
    let fields = changes.iter().filter(|c| c.field != "after");
    let changes: Vec<_> = fields.cloned().collect();
    let mut value = crate::audit::reverted(old.snapshot()?, &changes)?;
    let evidence = value
        .as_object_mut()
        .and_then(|v| v.remove("evidence"))
        .filter(|v| !v.is_null());
    let mut issue: Issue = unjson(value)?;
    // Undoing takes work away like any other write.
    let stops = old.issue.status == Status::InProgress && issue.status != Status::InProgress;
    let takes = stops || issue.assignee != old.issue.assignee;
    if takes && old.keeper(viewer).is_some()
        || issue.scope != old.issue.scope && !viewer.decides_audience(old.owner)
        || issue.status == Status::Done
            && old.issue.status != Status::Done
            && !old.completable(viewer)
    {
        return Err(Forbidden);
    }
    // Undo is no way around a blocker that was added since.
    if issue.status == Status::InProgress
        && old.issue.status != Status::InProgress
        && ready::blocked(tx, viewer.workspace, id).await?
    {
        return Err(InvalidTransition);
    }
    // A backlog entry comes back with a full week, never with a deadline that already ran out.
    let time = now(tx).await?;
    let week = time + chrono::Duration::hours(168);
    issue.expires_at = (issue.status == Status::Backlog).then(|| {
        issue
            .expires_at
            .filter(|t| old.issue.status == Status::Backlog && *t > time)
            .unwrap_or(week)
    });
    check(tx, viewer, &issue, Some(&old.issue), old.owner).await?;
    let saved = settle(tx, viewer, &old, issue, evidence.as_ref(), to).await?;
    record(tx, call, "event.undo", Some(&old), &saved).await
}
/// Tombstone an issue nobody built on. Its number stays taken.
pub(crate) async fn withdraw(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    id: Id,
) -> Result<(), ErrorCode> {
    let old = lock(tx, viewer, id).await?;
    if !old.editable(viewer) {
        return Err(Forbidden);
    }
    let used: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM issues WHERE workspace_id=$1 AND parent_id=$2 AND archived_at IS NULL)
             OR EXISTS(SELECT FROM comments WHERE workspace_id=$1 AND issue_id=$2 AND archived_at IS NULL)
             OR EXISTS(SELECT FROM issue_relations WHERE workspace_id=$1 AND $2 IN (from_id,to_id))
             OR EXISTS(SELECT FROM pr_links WHERE workspace_id=$1 AND issue_id=$2 AND archived_at IS NULL)
             OR EXISTS(SELECT FROM requests WHERE workspace_id=$1 AND issue_id=$2 AND archived_at IS NULL)
             OR EXISTS(SELECT FROM proposals WHERE workspace_id=$1 AND target_id=$2 AND state='pending')",
    )
    .bind(viewer.workspace)
    .bind(id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    if used || old.issue.rev != Rev::from(1) {
        return Err(StaleRevision);
    }
    crate::audit::archive(tx, call, "issue", id, old.audience(), &old.snapshot()?).await
}
/// Turn a relation change around, under the same guards as the original.
pub(crate) async fn unrelate(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    source: Id,
    change: &Change,
) -> Result<(), ErrorCode> {
    let edge = change
        .before
        .as_ref()
        .or(change.after.as_ref())
        .ok_or(Unavailable)?;
    let (from, to): (Id, Id) = (unjson(edge["from"].clone())?, unjson(edge["to"].clone())?);
    let expected = lock(tx, viewer, source).await?.issue.rev;
    if change.after.is_some() {
        // The same relation, removed and drawn again, is somebody's later decision.
        let held: Option<Id> = sqlx::query_scalar(
            "SELECT id FROM issue_relations WHERE workspace_id=$1 AND from_id=$2 AND to_id=$3 AND relation=$4",
        )
        .bind(viewer.workspace)
        .bind(from)
        .bind(to)
        .bind(edge["relation"].as_str())
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?;
        if held.map(|id| object("issue_relation", id)).as_ref() != Some(&change.subject) {
            return Err(StaleRevision);
        }
    }
    let input = IssueRelateInput {
        id: source,
        expected,
        to: if from == source { to } else { from },
        relation: unjson(edge["relation"].clone())?,
        remove: change.after.is_some(),
    };
    match issue_relate(tx, call, input).await {
        Ok(_) => Ok(()),
        // Somebody already changed this edge.
        Err(NotFound | InvalidTransition) => Err(StaleRevision),
        Err(e) => Err(e),
    }
}

/// The provider has not reported yet, so any delivery is newer than this link.
const UNREPORTED: Time = Time::UNIX_EPOCH;

async fn link_pr(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    issue: &Issue,
    pr: &PrTarget,
) -> Result<Id, ErrorCode> {
    let connector = crate::connectors::connectors(tx, viewer.workspace, &[pr.connector])
        .await?
        .pop()
        .ok_or(NotFound)?;
    let Config::Github {
        repo_id, project, ..
    } = &connector.config
    else {
        return Err(TargetMismatch);
    };
    if !connector.enabled
        || *repo_id != pr.repo_id
        || Some(*project) != issue.project
        || pr.number == 0
    {
        return Err(TargetMismatch);
    }
    // Repository ids are numeric at the provider. The first delivery replaces this with the page.
    let url = if pr.repo_id.contains('/') {
        format!("https://github.com/{}/pull/{}", pr.repo_id, pr.number)
    } else {
        format!(
            "https://api.github.com/repositories/{}/pulls/{}",
            pr.repo_id, pr.number
        )
    };
    sqlx::query_scalar(
        "INSERT INTO pr_links(workspace_id,connector_id,repo_id,pr_number,issue_id,state,url,head_sha,provider_updated_at)
         VALUES($1,$2,$3,$4,$5,'open',$6,'',$7)
         ON CONFLICT(workspace_id,connector_id,repo_id,pr_number,issue_id) DO UPDATE SET archived_at=NULL RETURNING id",
    )
    .bind(viewer.workspace)
    .bind(pr.connector)
    .bind(&pr.repo_id)
    .bind(i64::from(pr.number))
    .bind(issue.id)
    .bind(url)
    .bind(UNREPORTED)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

/// Whether everybody in the workspace reads this issue.
pub(crate) async fn shared(tx: &mut Tx<'_>, workspace: Id, id: Id) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM issues WHERE workspace_id=$1 AND id=$2 AND scope='workspace')",
    )
    .bind(workspace)
    .bind(id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}
/// Write one comment whose issue, id and proof were checked.
async fn remark(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    frame: &mut Frame,
    input: &IssueCommentInput,
) -> Result<(Comment, Vec<Change>), ErrorCode> {
    let row = sqlx::query(
        "INSERT INTO comments(workspace_id,id,issue_id,author_id,body,evidence,created_at)
         VALUES($1,$2,$3,$4,$5,$6,clock_timestamp()) RETURNING *",
    )
    .bind(call.auth.workspace)
    .bind(input.id)
    .bind(input.issue)
    .bind(call.auth.actor)
    .bind(&input.body)
    .bind(input.evidence.as_ref().map(json).transpose()?)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let saved = comment(&row)?;
    refresh(tx, call.auth.into(), EntityKind::Comment, saved.id).await?;
    let changes = diff(&object("comment", saved.id), None, Some(&json(&saved)?));
    frame.upsert("comment", saved.id, saved.rev);
    Ok((saved, changes))
}
/// Leave an answered question on its issue, where the next one at work looks. The comment carries
/// the id of the request, so there is one per question and `rights` can tell the two voices apart.
///
/// A comment is read by everybody who reads the issue. `shared` says that the question was asked on
/// a shared issue. If it was not, its answer only goes to an issue that is still private.
pub(crate) async fn leave_answer(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    frame: &mut Frame,
    issue: Id,
    request: Id,
    shared: bool,
    (question, answer): (&str, &str),
) -> Result<(), ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let on = match lock(tx, &viewer, issue).await {
        Ok(on) => on,
        Err(NotFound) => return Ok(()),
        Err(e) => return Err(e),
    };
    if !shared && on.issue.scope != Some(Scope::Private) {
        return Ok(());
    }
    let taken: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT FROM comments WHERE workspace_id=$1 AND id=$2)")
            .bind(viewer.workspace)
            .bind(request)
            .fetch_one(&mut **tx)
            .await
            .map_err(db)?;
    if taken {
        return Ok(());
    }
    let input = IssueCommentInput {
        id: request,
        issue,
        body: quoting(question, answer),
        evidence: None,
        link_pr: None,
    };
    let (saved, changes) = remark(tx, call, frame, &input).await?;
    frame.event(
        "issue.comment",
        vec![object("comment", saved.id), object("issue", issue)],
        changes,
        true,
        on.audience(),
    );
    Ok(())
}
/// The question as a quote above its answer, within the length of a comment. The answer stays whole.
fn quoting(question: &str, answer: &str) -> String {
    const LONGEST: usize = 4000;
    let quote = format!("> {}", question.trim().replace('\n', "\n> "));
    let room = LONGEST.saturating_sub(answer.len() + 2);
    if quote.len() <= room {
        return format!("{quote}\n\n{answer}");
    }
    let Some(cut) = room.checked_sub('…'.len_utf8()).filter(|n| *n > 2) else {
        return answer.into();
    };
    format!("{}…\n\n{answer}", &quote[..quote.floor_char_boundary(cut)])
}

pub async fn issue_comment(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    mut input: IssueCommentInput,
) -> Result<IssueCommentOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let on = lock(tx, &viewer, input.issue).await?;
    let private = on.issue.scope == Some(Scope::Private);
    let proof = check_proof(tx, &viewer, input.evidence.as_mut(), private).await?;
    if input.body.trim().is_empty() {
        return Err(wrong("body"));
    }
    if proof == Some(false) {
        return Err(wrong("evidence"));
    }
    let held: Option<Id> =
        sqlx::query_scalar("SELECT id FROM comments WHERE workspace_id=$1 AND id=$2")
            .bind(viewer.workspace)
            .bind(input.id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db)?;
    if held.is_some() {
        return Err(taken(tx, &viewer, "comment", input.id).await);
    }
    let mut frame = Frame::default();
    let (saved, mut changes) = remark(tx, call, &mut frame, &input).await?;
    let subject = object("comment", saved.id);
    if let Some(pr) = &input.link_pr {
        if !on.editable(&viewer) {
            return Err(Forbidden);
        }
        let link = link_pr(tx, &viewer, &on.issue, pr).await?;
        changes.push(Change {
            subject: object("pr_link", link),
            field: "pr".into(),
            before: None,
            after: Some(json(pr)?),
        });
        frame.upsert("pr_link", link, Rev::from(1));
    }
    // A provider binding is external state, so a comment that made one stays.
    frame.event(
        "issue.comment",
        vec![subject, object("issue", input.issue)],
        changes,
        input.link_pr.is_none(),
        on.audience(),
    );
    frame.stage(tx, call.auth).await?;
    Ok(saved)
}

// ---- Proposals ----

fn proposal(row: &PgRow) -> Result<Proposal, ErrorCode> {
    let op: ProposalOp = row.code("op")?;
    let frozen: serde_json::Value = row.get("frozen_input");
    let mut state: ProposalState = row.code("state")?;
    if state == ProposalState::Pending && row.get::<bool, _>("due") {
        state = ProposalState::Expired;
    }
    Ok(Proposal {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        kind: row.code("kind")?,
        state,
        author: row.get("author_id"),
        reviewer: row.get("reviewer_id"),
        op,
        // The stored op names the type. Guessing from the fields could pick another one.
        input: Box::new(match op {
            ProposalOp::IssueCreate => TypedInput::IssueCreate(unjson(frozen)?),
            ProposalOp::IssueUpdate => TypedInput::IssueUpdate(unjson(frozen)?),
            ProposalOp::IssueTransition => TypedInput::IssueTransition(unjson(frozen)?),
            ProposalOp::PageSave => TypedInput::PageSave(unjson(frozen)?),
            ProposalOp::ProjectSave => TypedInput::ProjectSave(unjson(frozen)?),
            ProposalOp::LabelSave => TypedInput::LabelSave(unjson(frozen)?),
        }),
        evidence: row.document("evidence")?,
        expires_at: row.get("expires_at"),
    })
}
/// The frozen input repeats the proof of its proposal.
fn frozen_proof(input: &mut TypedInput) -> &mut Option<Proof> {
    match input {
        TypedInput::IssueCreate(v) => &mut v.evidence,
        TypedInput::IssueUpdate(v) => &mut v.evidence,
        TypedInput::IssueTransition(v) => &mut v.evidence,
        TypedInput::PageSave(v) => &mut v.evidence,
        TypedInput::ProjectSave(v) => &mut v.evidence,
        TypedInput::LabelSave(v) => &mut v.evidence,
    }
}
/// A proposal as its readers see it: without a proof they may not read, and without naming an issue
/// that is not for them. One that turned private reads as an id of nothing. So whoever shows the
/// suggestion can tell that there is something it cannot say, and offers no approval.
pub(crate) async fn redact_proposal(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    p: &mut Proposal,
) -> Result<(), ErrorCode> {
    redact(tx, viewer, &mut p.evidence).await?;
    redact(tx, viewer, frozen_proof(&mut p.input)).await?;
    let named = match &mut *p.input {
        TypedInput::IssueCreate(v) => [v.fields.parent.as_mut(), None],
        TypedInput::IssueUpdate(v) => {
            known_place(tx, viewer.workspace, v.id, &mut v.patch).await?;
            let parent = v.patch.parent.as_mut().and_then(Option::as_mut);
            [parent, v.patch.after.as_mut()]
        }
        _ => [None, None],
    };
    for id in named.into_iter().flatten() {
        veil(tx, viewer, "issue", id).await?;
    }
    Ok(())
}
async fn reviewed(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    rows: impl Iterator<Item = &PgRow>,
) -> Result<Vec<Proposal>, ErrorCode> {
    let mut out = vec![];
    for row in rows {
        let mut p = proposal(row)?;
        redact_proposal(tx, viewer, &mut p).await?;
        out.push(p);
    }
    Ok(out)
}
macro_rules! proposal_visible {
    () => {
        concat!(
            "($2 IN (p.author_id,p.reviewer_id) OR ($4 AND $3 IN (p.reviewer_id,",
            human_of!("p.workspace_id", "p.author_id"),
            ")))"
        )
    };
}
/// Those of the given proposals that are for this viewer. Every reader of one comes through here.
pub async fn proposals(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<Proposal>, ErrorCode> {
    let rows = sqlx::query(concat!(
        "SELECT p.*,p.expires_at<=clock_timestamp() AS due FROM proposals p WHERE p.workspace_id=$1 AND p.id=ANY($5) AND ",
        proposal_visible!(),
        " ORDER BY p.id"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    reviewed(tx, viewer, rows.iter()).await
}

pub async fn proposal_list(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: ProposalListInput,
) -> Result<ProposalListOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let limit = page_size(input.limit)?;
    // A draft reserves an id that no record has yet, so an object reference needs no lookup.
    let (own, target) = match &input.subject {
        None => (None, None),
        Some(Ref::Object { kind, id }) if kind == "proposal" => (Some(*id), None),
        Some(Ref::Object { id, .. }) => (None, Some(*id)),
        Some(alias) => (None, Some(resolve(tx, &viewer, alias).await?.1)),
    };
    let cursors = Cursor::new(call.auth, &("proposal.list", &input.subject, input.state))?;
    let after: Option<Id> = cursors.read(input.cursor.as_deref())?;
    let rows = sqlx::query(concat!(
        "WITH found AS (SELECT p.*,p.expires_at<=clock_timestamp() AS due,count(*) OVER () AS total FROM proposals p
           WHERE p.workspace_id=$1 AND ",
        proposal_visible!(),
        " AND ($5::uuid IS NULL OR p.id=$5) AND ($6::uuid IS NULL OR p.target_id=$6)
           AND ($7::text IS NULL OR $7=CASE WHEN p.state='pending' AND p.expires_at<=clock_timestamp() THEN 'expired' ELSE p.state END))
         SELECT * FROM found WHERE $8::uuid IS NULL OR id>$8 ORDER BY id LIMIT $9"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(own)
    .bind(target)
    .bind(input.state.as_ref().map(wire))
    .bind(after)
    .bind(limit + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let items = reviewed(tx, &viewer, rows.iter().take(limit as usize)).await?;
    Ok(List {
        cursor: match items.last() {
            Some(p) if rows.len() as i64 > limit => Some(cursors.write(&p.id)?),
            _ => None,
        },
        items,
        total_count: total(&rows)?,
    })
}

pub async fn proposal_resolve(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: ProposalResolveInput,
) -> Result<ProposalResolveOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    if !visible(tx, &viewer, "proposal", input.id).await? {
        return Err(NotFound);
    }
    let row = sqlx::query(
        "SELECT p.*,false AS due FROM proposals p WHERE p.workspace_id=$1 AND p.id=$2 FOR UPDATE",
    )
    .bind(viewer.workspace)
    .bind(input.id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let p = proposal(&row)?;
    let target: Id = row.get("target_id");
    let (kind, table) = rights::target_of(p.op);
    // What this person may not see looks missing, whatever happened to it since.
    let aim = rights::Aim {
        kind,
        id: target,
        base: row.get("base_rev"),
    };
    if input.decision == Review::Approve
        && p.state == ProposalState::Pending
        && !rights::aim_shown(tx, &viewer, &aim).await?
    {
        return Err(NotFound);
    }
    let current: Option<i64> = sqlx::query_scalar(&format!(
        "SELECT rev FROM {table} WHERE workspace_id=$1 AND id=$2"
    ))
    .bind(viewer.workspace)
    .bind(target)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let author_kind: String =
        sqlx::query_scalar("SELECT kind FROM actors WHERE workspace_id=$1 AND id=$2")
            .bind(viewer.workspace)
            .bind(p.author)
            .fetch_one(&mut **tx)
            .await
            .map_err(db)?;
    let ctx = fsm::proposal::Ctx {
        auth: viewer.context(now(tx).await?, true, input.expected, p.rev),
        target_rev: Rev::new(current.unwrap_or(0))?,
        // Privacy of the source was settled at submission. Here it only has to still exist.
        evidence: check_proof(tx, &viewer, p.evidence.clone().as_mut(), true).await?,
        author_is_agent: author_kind == "agent",
    };
    let state = fsm::proposal::State {
        kind: p.kind,
        state: p.state,
        reviewer: p.reviewer,
        base_rev: row.rev_of("base_rev")?,
        expires_at: p.expires_at,
    };
    let event = match input.decision {
        Review::Approve => fsm::proposal::Event::Approve,
        Review::Reject => fsm::proposal::Event::Reject,
    };
    let (next, _) = fsm::proposal::step(Some(state), event, ctx)?;
    sqlx::query(
        "UPDATE proposals SET state=$3,rev=rev+1,updated_at=clock_timestamp() WHERE workspace_id=$1 AND id=$2",
    )
    .bind(viewer.workspace)
    .bind(p.id)
    .bind(wire(&next.state))
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    let resolved = proposals(tx, &viewer, &[p.id])
        .await?
        .pop()
        .ok_or(Unavailable)?;

    let subject = object("proposal", p.id);
    let owner = accountable(tx, viewer.workspace, p.author).await?;
    let mut frame = Frame::default();
    let decision = frame.event(
        "proposal.resolve",
        vec![subject.clone()],
        vec![Change {
            subject: subject.clone(),
            field: "state".into(),
            before: Some(json(&p.state)?),
            after: Some(json(&resolved.state)?),
        }],
        false,
        Audience {
            workspace: false,
            owners: vec![owner, p.reviewer],
            actors: vec![p.author, p.reviewer],
        },
    );
    frame.upsert("proposal", p.id, resolved.rev);
    frame.signal(
        decision,
        SignalKind::Outcome,
        subject,
        Some(wire(&resolved.state)),
        vec![p.author],
        None,
    );
    frame.stage(tx, call.auth).await?;
    if resolved.state != ProposalState::Accepted {
        return Ok(Resolution {
            proposal: resolved,
            applied: None,
        });
    }

    // The author has to be a member still. A removed agent gets nothing through a waiting card.
    person(tx, viewer.workspace, p.author)
        .await
        .map_err(|_| Forbidden)?;
    let applied = match *p.input {
        TypedInput::IssueCreate(v) => {
            let issue = from_fields(tx, &viewer, v.id, p.author, &v.fields).await?;
            check(tx, &viewer, &issue, None, owner).await?;
            let saved = insert(tx, &viewer, &issue, p.evidence.as_ref()).await?;
            record(tx, call, "issue.create", None, &saved).await?;
            VersionedRef {
                r#ref: object("issue", saved.issue.id),
                rev: saved.issue.rev,
            }
        }
        TypedInput::IssueUpdate(mut v) => {
            // It goes where the card said.
            known_place(tx, viewer.workspace, v.id, &mut v.patch).await?;
            let old = lock(tx, &viewer, v.id).await?;
            let saved = patched(tx, &viewer, &old, &v.patch).await?;
            record(tx, call, "issue.update", Some(&old), &saved).await?;
            VersionedRef {
                r#ref: object("issue", saved.issue.id),
                rev: saved.issue.rev,
            }
        }
        // From here on it is the reviewer's own write, with their rights and their name.
        TypedInput::IssueTransition(v) => {
            let saved = issue_transition(tx, call, v).await?.done()?;
            VersionedRef {
                r#ref: object("issue", saved.id),
                rev: saved.rev,
            }
        }
        TypedInput::ProjectSave(v) => {
            let saved = crate::projects::project_save(tx, call, v).await?.done()?;
            VersionedRef {
                r#ref: object("project", saved.id),
                rev: saved.rev,
            }
        }
        TypedInput::LabelSave(v) => {
            let saved = crate::projects::label_save(tx, call, v).await?.done()?;
            VersionedRef {
                r#ref: object("label", saved.id),
                rev: saved.rev,
            }
        }
        TypedInput::PageSave(v) => {
            let write = Input::PageSave(Box::new(v));
            let seen = crate::sync::before(tx, call.auth, &write).await?;
            let Input::PageSave(v) = write else {
                return Err(Unavailable);
            };
            let page = match zack_memory::pages::save(tx, call.auth, *v).await? {
                PageOrProposal::Page { value } => value,
                PageOrProposal::Proposal { .. } => return Err(Forbidden),
            };
            let applied = VersionedRef {
                r#ref: object("page", page.id),
                rev: page.rev,
            };
            let output = crate::Output::Public(json(&PageOrProposal::Page { value: page })?);
            crate::sync::after(tx, call.auth, seen, &output).await?;
            applied
        }
    };
    Ok(Resolution {
        proposal: resolved,
        applied: Some(applied),
    })
}
