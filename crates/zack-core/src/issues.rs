//! Issues, their relations and comments, and the review of proposed changes.

use crate::access::{
    Cursor, Get, Viewer, accountable, actor_sees_issue, check_proof, concealed, db, json, now,
    object, page_size, person, redact, resolve, rows_by_id, taken, total, unjson, visible, wire,
    wrong,
};
use crate::access::{Why, because};
use crate::backlinks::refresh;
use crate::crm::{home, links};
use crate::rights::{self, Saved};
use crate::sync::{Audience, Frame, Origin, bump_epoch, diff};
use crate::{
    Call, Tx, company_visible, contact_visible, deal_visible, human_of, index, issue_blocked,
    issue_live, issue_ready, issue_visible, ready,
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
        archived: row.get::<bool, _>("archived").then_some(true),
        position: Some(row.get("place")).filter(|p| *p != 0.0),
        about: about(
            row.get("about_contacts"),
            row.get("about_companies"),
            row.get("about_deals"),
        ),
        task: row.maybe("task")?,
        due_time: row.get("due_time"),
    })
}
/// Nothing is left out as nothing.
pub(crate) fn about(contacts: Vec<Id>, companies: Vec<Id>, deals: Vec<Id>) -> Option<About> {
    let about = About {
        contacts: Some(contacts).filter(|c| !c.is_empty()),
        companies: Some(companies).filter(|c| !c.is_empty()),
        deals: Some(deals).filter(|d| !d.is_empty()),
    };
    (!about.is_empty()).then_some(about)
}
macro_rules! issue_columns {
    () => {
        concat!("i.id,i.rev,i.title,i.body,i.project_id,i.side,i.priority,i.assignee_id,i.parent_id,i.milestone_id,i.cycle_id,i.scope,
         i.stand,i.due_on,i.planned_on,i.number,i.status,i.creator_id,i.expires_at,i.updated_at,i.archived_at IS NOT NULL AS archived,
         i.position::float8 AS place,i.about_contacts,i.about_companies,i.about_deals,i.task,i.due_time,
         ARRAY(SELECT l.label_id FROM issue_labels l WHERE l.workspace_id=i.workspace_id AND l.issue_id=i.id ORDER BY l.label_id) AS labels,",
         issue_blocked!()," AS blocked,",issue_ready!()," AS ready")
    };
}

pub(crate) mod plan;

/// A locked issue with the facts its guards need.
pub(crate) struct Loaded {
    pub issue: Issue,
    pub evidence: Option<serde_json::Value>,
    review_required: bool,
    /// The human accountable for the creator, who owns a private issue.
    pub owner: Id,
    assignee_owner: Option<Id>,
}
impl Loaded {
    /// The audited projection. It includes the proof, which the public record leaves out.
    pub fn snapshot(&self) -> Result<serde_json::Value, ErrorCode> {
        let mut value = json(&self.issue)?;
        // These follow from other records. Nobody changed them here, and an undo cannot set them.
        if let Some(fields) = value.as_object_mut() {
            fields.retain(|name, _| !matches!(name.as_str(), "blocked" | "ready"));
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
    pub(crate) fn editable(&self, viewer: &Viewer) -> bool {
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
    let found = held(tx, viewer, id).await?;
    match found.issue.archived {
        None => Ok(found),
        Some(_) => Err(NotFound),
    }
}
/// The same for one that may be archived.
async fn held(tx: &mut Tx<'_>, viewer: &Viewer, id: Id) -> Result<Loaded, ErrorCode> {
    let row = sqlx::query(concat!(
        "SELECT ",
        issue_columns!(),
        ",i.evidence,i.review_required,",
        human_of!("i.workspace_id", "i.creator_id"),
        " AS owner,",
        human_of!("i.workspace_id", "i.assignee_id"),
        " AS assignee_owner FROM issues i WHERE i.workspace_id=$1 AND i.id=$5 AND NOT i.withdrawn AND ",
        issue_visible!(),
        " FOR UPDATE OF i"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(id)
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
    })
}

pub(crate) async fn issues(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<Issue>, ErrorCode> {
    let mut found = kept(tx, viewer, ids).await?;
    found.retain(|i| i.archived.is_none());
    Ok(found)
}
/// The same with the archived ones.
pub(crate) async fn kept(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<Issue>, ErrorCode> {
    sqlx::query(concat!(
        "SELECT ",
        issue_columns!(),
        " FROM issues i WHERE i.workspace_id=$1 AND i.id=ANY($5) AND NOT i.withdrawn AND ",
        issue_visible!(),
        " ORDER BY i.id"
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
    .map(issue)
    .collect()
}

/// Whether this viewer has the issue, archived or not.
pub(crate) async fn has(tx: &mut Tx<'_>, viewer: &Viewer, id: Id) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(concat!(
        "SELECT EXISTS(SELECT FROM issues i WHERE i.workspace_id=$1 AND i.id=$5 AND NOT i.withdrawn AND ",
        issue_visible!(),
        ")"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

/// Records as they are stored, for the frame of the running commit. Nothing here looks at a reader.
pub(crate) async fn stored_issues(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<Issue>, ErrorCode> {
    rows_by_id(
        tx,
        workspace,
        ids,
        concat!(
            "SELECT ",
            issue_columns!(),
            " FROM issues i WHERE i.workspace_id=$1 AND i.id=ANY($2) AND NOT i.withdrawn"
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
    let rows = rows_by_id(tx, workspace, ids, sql).await?;
    rows.iter().map(comment).collect()
}
pub(crate) async fn stored_proposals(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<Proposal>, ErrorCode> {
    let sql = "SELECT *,expires_at<=clock_timestamp() AS due FROM proposals WHERE workspace_id=$1 AND id=ANY($2)";
    let rows = rows_by_id(tx, workspace, ids, sql).await?;
    rows.iter().map(proposal).collect()
}
pub(crate) async fn stored_relations(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<(Id, Edge)>, ErrorCode> {
    let sql = "SELECT * FROM issue_relations WHERE workspace_id=$1 AND id=ANY($2)";
    let rows = rows_by_id(tx, workspace, ids, sql).await?;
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
    let rows = rows_by_id(tx, workspace, ids, sql).await?;
    rows.iter()
        .map(|row| {
            let (id, rev, link) = pr_link(row)?;
            Ok((id, rev, link, row.get("issue_id")))
        })
        .collect()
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
        edited_at: (row.get::<i64, _>("rev") > 1).then(|| row.get("updated_at")),
        external: (row
            .get::<Option<&str>, _>("github_origin")
            .is_some_and(|key| key.starts_with("in:"))
            || crate::rooms::handed_on(row.get("body")))
        .then_some(true),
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

/// A failing check or a request for changes wins over a positive report.
fn github_summary(states: &serde_json::Value, review: bool) -> Option<String> {
    let order: &[&str] = if review {
        &["changes_requested", "approved", "commented"]
    } else {
        &["failed", "pending", "passed", "skipped"]
    };
    let entries = states.as_object()?;
    order
        .iter()
        .find(|state| entries.values().any(|entry| entry["state"] == **state))
        .map(|s| (*s).into())
}

fn pr_link(row: &PgRow) -> Result<(Id, Rev, PrLink), ErrorCode> {
    Ok((
        row.get("id"),
        row.rev_of("rev")?,
        PrLink {
            issue: Some(row.get("issue_id")),
            draft: row.get("draft"),
            checks: github_summary(&row.get("checks"), false),
            review: github_summary(&row.get("reviews"), true),
            repo_id: row.get("repo_id"),
            number: u32::try_from(row.get::<i64, _>("pr_number")).map_err(|_| Unavailable)?,
            url: row.get("url"),
            state: row.code("state")?,
            head_sha: row.get("head_sha"),
        },
    ))
}
pub async fn pr_links(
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
    for (_, _, link) in pr_links(tx, viewer, "p.issue_id", &[id]).await? {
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
             AND (",$f,"->'projects' IS NULL OR ",$f,"->'projects' ? project_id::text)
             AND (",$f,"->'assignees' IS NULL OR ",$f,"->'assignees' ? assignee_id::text)
             AND (",$f,"->>'due' IS NULL OR status NOT IN ('done','canceled')
                   AND CASE ",$f,"->>'due' WHEN 'overdue' THEN due_on<current_date ELSE due_on BETWEEN current_date AND current_date+6 END)
             AND (",$f,"->'priority' IS NULL OR ",$f,"->'priority' ? priority)
             AND (",$f,"->'customers' IS NULL OR EXISTS(SELECT FROM (SELECT ARRAY(SELECT x::uuid FROM jsonb_array_elements_text(",$f,"->'customers') x) AS wanted) w
                   WHERE about_contacts && wanted OR about_companies && wanted OR about_deals && wanted
                     OR EXISTS(SELECT FROM contacts k WHERE k.workspace_id=$1 AND k.id=ANY(about_contacts) AND k.companies && wanted)
                     OR EXISTS(SELECT FROM deals d WHERE d.workspace_id=$1 AND d.id=ANY(about_deals) AND (d.companies && wanted OR d.contacts && wanted))))
             AND (",$f,"->'customer' IS NULL OR (",$f,"->>'customer')::boolean=(
                   EXISTS(SELECT FROM contacts k WHERE k.workspace_id=$1 AND k.id=ANY(about_contacts) AND k.archived_at IS NULL)
                   OR EXISTS(SELECT FROM companies c WHERE c.workspace_id=$1 AND c.id=ANY(about_companies) AND c.archived_at IS NULL)
                   OR EXISTS(SELECT FROM deals d WHERE d.workspace_id=$1 AND d.id=ANY(about_deals) AND d.archived_at IS NULL)))
             AND (",$f,"->'labels' IS NULL OR labels @> ARRAY(SELECT x::uuid FROM jsonb_array_elements_text(",$f,"->'labels') x))"
        )
    };
}

// Only materialize the body, stand and ordered labels for the requested page.
// The exact filtered total still needs all matching IDs.
const ISSUE_PAGE: &str = concat!(
    "WITH candidates AS (
       SELECT ",issue_columns!()," FROM issues i WHERE i.workspace_id=$1 AND ",issue_live!()," AND NOT $7 AND ",issue_visible!(),"
     ), found AS (
       SELECT id,number,COALESCE(NULLIF(place,0),number) AS seat,
         array_position(ARRAY['urgent','high','medium','low','none'],priority) AS rank,count(*) OVER () AS total
       FROM candidates WHERE ",filter_matches!("$5")," AND ",filter_matches!("$6"),"
     ), page AS (
       SELECT * FROM found WHERE $8::integer IS NULL OR (rank,seat,number,id)>($8,$12,$9,$10) ORDER BY rank,seat,number,id LIMIT $11
     )
     SELECT ",issue_columns!(),",page.rank,page.seat,page.total FROM page JOIN issues i ON i.workspace_id=$1 AND i.id=page.id
     ORDER BY page.rank,page.seat,page.number,page.id"
);

const LIST: &str = concat!(
    "WITH everything AS (
       SELECT ", issue_columns!(), " FROM issues i WHERE i.workspace_id=$1 AND ", issue_live!(), " AND ", issue_visible!(), "
       UNION ALL
       -- A pending draft has fields but no number and no revision yet. It may name a customer whom
       -- its reader may not see, and then no filter tells them about it.
       SELECT p.target_id,0,f->>'title',f->>'body',(f->>'project')::uuid,f->>'side',COALESCE(f->>'priority','none'),
         (f->>'assignee')::uuid,(f->>'parent')::uuid,(f->>'milestone')::uuid,(f->>'cycle')::uuid,COALESCE(f->>'scope','workspace'),
         f->'stand',(f->>'due_on')::date,(f->>'planned_on')::date,0,'triage',p.author_id,p.expires_at,p.updated_at,false,0::float8,
         ARRAY(SELECT k.id FROM jsonb_array_elements_text(COALESCE(f->'about'->'contacts','[]')) x JOIN contacts k ON k.workspace_id=$1 AND k.id=x::uuid
           WHERE ", contact_visible!(), "),
         ARRAY(SELECT c.id FROM jsonb_array_elements_text(COALESCE(f->'about'->'companies','[]')) x JOIN companies c ON c.workspace_id=$1 AND c.id=x::uuid
           WHERE ", company_visible!(), "),
         ARRAY(SELECT d.id FROM jsonb_array_elements_text(COALESCE(f->'about'->'deals','[]')) x JOIN deals d ON d.workspace_id=$1 AND d.id=x::uuid
           WHERE ", deal_visible!(), "),f->>'task',NULLIF(f->>'due_time',''),
         ARRAY(SELECT x::uuid FROM jsonb_array_elements_text(COALESCE(f->'labels','[]')) x ORDER BY x),false,false
       FROM proposals p CROSS JOIN LATERAL (SELECT p.frozen_input->'fields' AS f) fields
       WHERE $7 AND p.workspace_id=$1 AND p.kind='draft' AND p.op='issue.create' AND p.state='pending' AND p.expires_at>clock_timestamp()
         AND ($2 IN (p.author_id,p.reviewer_id) OR ($4 AND $3 IN (p.reviewer_id,", human_of!("p.workspace_id", "p.author_id"), ")))
     ), found AS (
       SELECT *,COALESCE(NULLIF(place,0),number) AS seat,
         array_position(ARRAY['urgent','high','medium','low','none'],priority) AS rank,count(*) OVER () AS total
       FROM everything WHERE ", filter_matches!("$5"), " AND ", filter_matches!("$6"), "
     )
     SELECT * FROM found WHERE $8::integer IS NULL OR (rank,seat,number,id)>($8,$12,$9,$10) ORDER BY rank,seat,number,id LIMIT $11"
);

pub async fn issue_list(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: IssueListInput,
) -> Result<IssueListOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let limit = page_size(input.limit)?;
    let saved = match input.view {
        Some(id) => Some(
            crate::projects::views(tx, &viewer, &[id])
                .await?
                .pop()
                // A deleted one is only there to be brought back, and one of customers has no issues.
                .filter(|v| v.archived.is_none() && v.customers.is_none())
                .ok_or(NotFound)?
                .filter,
        ),
        None => None,
    };
    let drafts = input
        .filter
        .as_ref()
        .and_then(|f| f.include_drafts)
        .or(saved.as_ref().and_then(|f| f.include_drafts))
        .unwrap_or(false);
    let filter = |f: &Option<Filter>| f.as_ref().map_or(Ok(serde_json::json!({})), json);
    let (own, view) = (filter(&input.filter)?, filter(&saved)?);
    let cursors = Cursor::new(call.auth, &("issue.list", &own, &view))?;
    let after: Option<(i32, i64, Id, f64)> = cursors.read(input.cursor.as_deref())?;
    let rows = sqlx::query(if drafts { LIST } else { ISSUE_PAGE })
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
        .bind(limit + 1)
        .bind(after.map(|a| a.3))
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
    let more = rows.len() as i64 > limit;
    let shown = &rows[..rows.len().min(limit as usize)];
    let mut items: Vec<Issue> = shown.iter().map(issue).collect::<Result<_, _>>()?;
    if drafts {
        for draft in items.iter_mut().filter(|i| i.number == 0) {
            unhide(tx, &viewer, &mut draft.about).await?;
        }
    }
    Ok(List {
        cursor: match shown.last() {
            Some(r) if more => Some(cursors.write(&(
                r.get::<i32, _>("rank"),
                r.get::<i64, _>("number"),
                r.get::<Id, _>("id"),
                r.get::<f64, _>("seat"),
            ))?),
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
        " ORDER BY i.number"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(id)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let live = concat!(
        "$5 && ARRAY[r.from_id,r.to_id] AND (i.id=ANY($5) OR ",
        issue_live!(),
        ")"
    );
    let relations = edges(tx, &viewer, live, &[id]).await?;
    let prs = pr_links(tx, &viewer, "p.issue_id", &[id]).await?;
    let comments = List {
        cursor: match items.last() {
            Some(c) if more => Some(cursors.write(&(c.at, c.id))?),
            _ => None,
        },
        items,
        total_count,
    };
    let relations = relations.into_iter().map(|r| r.1).collect();
    let prs = prs.into_iter().map(|p| p.2).collect();
    let proof = rights::vouched(tx, &viewer, id).await?;
    let on = crate::attachments::Subject::Issue(id);
    let files = crate::attachments::of(tx, viewer.workspace, on).await?;
    Ok(IssueDetail::new(
        i, relations, comments, children, prs, proof, files,
    ))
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
    match i.project {
        Some(id) => {
            let project = crate::projects::projects(tx, ws, &[id])
                .await?
                .pop()
                .ok_or(NotFound)?;
            if project.archived
                && changed(|i| i.project).is_some()
                && !crate::projects::quiet(tx, ws, id).await?
            {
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
    if let Some(id) = i.milestone {
        // An issue keeps the milestone and the cycle that somebody closed since.
        let named = old.is_some_and(|o| o.milestone == Some(id));
        let m = crate::projects::named_milestone(tx, ws, id, named).await?;
        if Some(m.ok_or(NotFound)?.project) != i.project {
            return Err(wrong("milestone"));
        }
    }
    if let Some(id) = i.cycle {
        let named = old.is_some_and(|o| o.cycle == Some(id));
        let c = crate::projects::named_cycle(tx, ws, id, named).await?;
        if c.ok_or(NotFound)?
            .project
            .is_some_and(|p| Some(p) != i.project)
        {
            return Err(wrong("cycle"));
        }
    }
    if let Some(ids) = &i.labels
        && crate::projects::labels(tx, ws, ids).await?.len() != ids.len()
    {
        return Err(NotFound);
    }
    if i.due_time.is_some() && i.due_on.is_none() {
        return Err(wrong("due_time"));
    }
    let shared = old.is_some_and(|o| o.scope != i.scope) && !private;
    if let Some(about) = &i.about
        && (shared || old.is_none_or(|o| o.about != i.about))
    {
        links::fits(tx, viewer, i.scope, about, "about").await?;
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
    if let Some(id) = i.parent {
        if id == i.id {
            return Err(InvalidTransition);
        }
        let mut parent = kept(tx, viewer, &[id]).await?;
        parent.retain(|p| p.archived.is_none() || changed(|i| i.parent).is_none());
        let parent = parent.pop().ok_or(NotFound)?;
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
    Origin {
        workspace: viewer.workspace,
        actor: viewer.actor,
        connection: Some(viewer.connection),
    }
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
async fn write(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    i: &Issue,
    evidence: Option<&serde_json::Value>,
) -> Result<Loaded, ErrorCode> {
    let had: Option<Id> =
        sqlx::query_scalar("SELECT assignee_id FROM issues WHERE workspace_id=$1 AND id=$2")
            .bind(viewer.workspace)
            .bind(i.id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db)?
            .flatten();
    let done = sqlx::query(
        "UPDATE issues SET title=$3,body=$4,project_id=$5,side=$6,priority=$7,assignee_id=$8,parent_id=$9,milestone_id=$10,
           cycle_id=$11,scope=$12,stand=$13,due_on=$14,planned_on=$15,status=$16,expires_at=$17,evidence=$18,
           review_at=CASE WHEN $16<>'in_review' THEN NULL WHEN status='in_review' THEN review_at ELSE clock_timestamp() END,
           archived_at=CASE WHEN $20 THEN COALESCE(archived_at,now()) END,position=$21,
           about_contacts=$22,about_companies=$23,about_deals=$24,task=$25,due_time=$26,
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
    .bind(i.archived == Some(true))
    .bind(i.position.unwrap_or(0.0))
    .bind(i.about.as_ref().map(About::contacts).unwrap_or_default())
    .bind(i.about.as_ref().map(About::companies).unwrap_or_default())
    .bind(i.about.as_ref().map(About::deals).unwrap_or_default())
    .bind(i.task.as_ref().map(wire))
    .bind(&i.due_time)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    if done.rows_affected() != 1 {
        return Err(StaleRevision);
    }
    if matches!(i.status, Status::Done | Status::Canceled) || i.archived == Some(true) {
        crate::time::let_go(tx, viewer, i.id, None).await?;
    } else if had.is_some() && had != i.assignee {
        crate::time::let_go(tx, viewer, i.id, had).await?;
    }
    set_labels(
        tx,
        viewer.workspace,
        i.id,
        i.labels.as_deref().unwrap_or_default(),
    )
    .await?;
    let saved = held(tx, viewer, i.id).await?;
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
    let about = f.about.clone().filter(|a| !a.is_empty());
    // A child without a project follows its parent, and work with a customer the customer.
    let project = match (f.project, f.parent, &about) {
        (Some(told), ..) => told,
        (None, Some(parent), _) => {
            let parent = issues(tx, viewer, &[parent]).await?.pop();
            parent.ok_or(NotFound)?.project
        }
        (None, None, Some(about)) => {
            let shared = f.scope != Some(Scope::Private);
            let new = home::New { id, about, shared };
            home::projects(tx, viewer.workspace, viewer.owner, &[new])
                .await?
                .remove(&id)
        }
        (None, None, None) => None,
    };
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
        archived: None,
        position: None,
        about,
        task: f.task,
        due_time: f.due_time.clone().and_then(Short::filled),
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
    sqlx::query(
        "INSERT INTO issues(workspace_id,id,number,title,creator_id,scope,rev) VALUES($1,$2,$3,$4,$5,$6,1)",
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
        && (old.status != after.status || old.scope != after.scope)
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
    record_with(tx, call, op, before, after, None).await
}
/// `more` is part of the history also where the issue itself does not show it.
async fn record_with(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    op: &str,
    before: Option<&Loaded>,
    after: &Loaded,
    more: Option<(&str, Option<serde_json::Value>, Option<serde_json::Value>)>,
) -> Result<(), ErrorCode> {
    let subject = object("issue", after.issue.id);
    let old = before.map(Loaded::snapshot).transpose()?;
    let mut changes = diff(&subject, old.as_ref(), Some(&after.snapshot()?));
    if let Some((field, before, after)) = more
        && !changes.iter().any(|c| c.field == field)
    {
        changes.push(Change {
            subject: subject.clone(),
            field: field.into(),
            before,
            after,
        });
    }
    // The stricter of both audiences keeps text written in private out of the shared history.
    let audience = match before {
        Some(b) if b.issue.scope == Some(Scope::Private) => b.audience(),
        _ => after.audience(),
    };
    let moved = |b: &Loaded| b.issue.scope != after.issue.scope;
    // Its comments and relations left the replicas that loaded meanwhile. They come back with it.
    let turned = before.is_some_and(|b| b.issue.archived != after.issue.archived);
    let (kind, id) = ("issue", after.issue.id);
    if before.is_some_and(moved)
        || turned
            && (after.issue.archived.is_none()
                || crate::access::cited(tx, call.auth.workspace, kind, id).await?)
    {
        bump_epoch(tx, call.auth.workspace).await?;
    }
    let mut frame = Frame::default();
    let undoable = ![crate::runner::LEFT, crate::account::PASSED].contains(&op);
    let event = frame.event(op, vec![subject.clone()], changes, undoable, audience);
    frame.upsert("issue", after.issue.id, after.issue.rev);
    if let Some(parent) = before.and_then(|b| b.issue.parent)
        && after.issue.parent != Some(parent)
    {
        ready::follow(tx, call.auth.workspace, &mut frame, &[parent], None).await?;
    }
    let at_work = |b: &Loaded| b.issue.status == Status::InProgress;
    if before.is_some_and(at_work) {
        let freed = crate::now::release(tx, call.auth.workspace, after.issue.id, &mut frame);
        Box::pin(freed).await?;
    }
    // Work that somebody else ended is news to whoever wanted it or was at it.
    let ended = |i: &Issue| i.status == Status::Canceled || i.archived.is_some();
    if ended(&after.issue) && before.is_some_and(|b| !ended(&b.issue)) {
        frame.signal(
            event,
            SignalKind::Outcome,
            subject,
            Some(match after.issue.archived {
                Some(_) => "archived".into(),
                None => wire(&after.issue.status),
            }),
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
        value: saved.issue.into(),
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
) -> Result<Issue, ErrorCode> {
    let mut i = old.issue.clone();
    macro_rules! take {
        ($($field:ident)*) => { $(if let Some(v) = &p.$field { i.$field = v.clone(); })* };
    }
    take!(body project side assignee parent milestone cycle stand due_on planned_on);
    if let Some(about) = &p.about {
        i.about = about.clone().filter(|a| !a.is_empty());
    }
    if let Some(task) = p.task {
        i.task = task;
    }
    if let Some(time) = &p.due_time {
        i.due_time = time.clone().and_then(Short::filled);
    } else if i.due_on.is_none() {
        // The time goes with its day.
        i.due_time = None;
    }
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
    if let Some(position) = p.position {
        if !position.is_finite() {
            return Err(wrong("position"));
        }
        i.position = Some(position).filter(|p| *p != 0.0);
    }
    if let Some(archived) = p.archived {
        i.archived = archived.then_some(true);
        if old.issue.archived.is_some() && !archived {
            fit(tx, viewer, &mut i).await?;
        }
    }
    check(tx, viewer, &i, Some(&old.issue), old.owner).await?;
    Ok(i)
}
/// An issue that comes back leaves behind what no longer fits. Nobody could change it until now.
async fn fit(tx: &mut Tx<'_>, viewer: &Viewer, i: &mut Issue) -> Result<(), ErrorCode> {
    let ws = viewer.workspace;
    if i.expires_at.is_some() {
        i.expires_at = Some(now(tx).await? + chrono::Duration::hours(168));
    }
    if let Some(parent) = i.parent {
        let fits = |q: &Issue| {
            q.project == i.project && (q.scope == i.scope || q.scope != Some(Scope::Private))
        };
        let parent = kept(tx, viewer, &[parent]).await?;
        i.parent = i.parent.filter(|_| parent.first().is_some_and(fits));
    }
    if let Some(id) = i.project {
        let project = crate::projects::projects(tx, ws, &[id]).await?.pop();
        let project = project.ok_or(ErrorCode::NotFound)?;
        if project.archived {
            return Err(wrong("archived"));
        }
        i.side = i.side.filter(|_| project.tier == Tier::Produkt);
    }
    if let Some(id) = i.cycle {
        // One that was closed meanwhile is still its cycle.
        let cycle = crate::projects::named_cycle(tx, ws, id, true).await?;
        let fits = |c: &Cycle| c.project.is_none() || c.project == i.project;
        i.cycle = i.cycle.filter(|_| cycle.as_ref().is_some_and(fits));
    }
    if let Some(id) = i.assignee.filter(|_| i.scope == Some(Scope::Private))
        && (person(tx, ws, id).await.is_err() || !actor_sees_issue(tx, ws, id, i.id).await?)
    {
        i.assignee = None;
    }
    if let Some(about) = i.about.take() {
        let about = links::fitting(tx, viewer, i.scope, &about).await?;
        i.about = Some(about).filter(|a| !a.is_empty());
    }
    Ok(())
}
async fn patched(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    old: &Loaded,
    p: &Patch,
) -> Result<Loaded, ErrorCode> {
    let issue = candidate(tx, viewer, viewer, old, p).await?;
    store(tx, viewer, &issue, old.evidence.as_ref()).await
}

pub async fn issue_update(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    mut input: IssueUpdateInput,
) -> Result<IssueUpdateOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let old = match input.patch.archived {
        Some(false) => held(tx, &viewer, input.id).await?,
        _ => lock(tx, &viewer, input.id).await?,
    };
    // The order is a person's word, as the archive is.
    if !viewer.human && (input.patch.archived.is_some() || input.patch.position.is_some()) {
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
    // Its own work ends with this, so a person hears of it before that. A colleague's yes is one.
    if moves && !viewer.human && decides.or(asked).is_none() {
        let runs = Box::pin(crate::runner::runs(tx, &viewer, input.id)).await?;
        decides = runs.then_some(viewer.owner);
    }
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
        value: saved.issue.into(),
    })
}

pub async fn issue_transition(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    mut input: IssueTransitionInput,
) -> Result<Saved<IssueTransitionOutput>, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let old = lock(tx, &viewer, input.id).await?;
    let closed = |s| matches!(s, Status::Done | Status::Canceled);
    let finishes = !viewer.human && input.status == Status::Done;
    let cancels = !viewer.human && input.status == Status::Canceled;
    // A person finishes what needs a review, and everything if they said so. Until then finishing
    // means handing in, with the proof.
    let review_required =
        old.review_required || !viewer.human && crate::runner::starts(tx, &viewer).await?;
    let reviewed = !viewer.human && (review_required || !viewer.allowed(rights::FINISH));
    let to_review = finishes && reviewed && old.issue.status != Status::InReview;
    let status = if to_review {
        Status::InReview
    } else {
        input.status
    };
    let event = fsm::issue::toward(old.issue.status, status);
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
        review_required,
        blocked,
        proof,
    };
    // The computer that had it does not answer, so this one begins it anew.
    let again = !viewer.human
        && (old.issue.status, status) == (Status::InProgress, Status::InProgress)
        && Box::pin(crate::runner::tasks(tx, &viewer))
            .await?
            .iter()
            .any(|(t, _)| t.id == input.id);
    let state = fsm::issue::State {
        status: if again {
            Status::Todo
        } else {
            old.issue.status
        },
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
    // This move brought its own proof. The history says so even if the words did not change.
    let cited = proves && input.evidence.is_some();
    let more = match cited {
        true => Some(("evidence", old.evidence.clone(), saved.evidence.clone())),
        false => again.then(|| ("status", None, Some("in_progress".into()))),
    };
    record_with(tx, call, "issue.transition", Some(&old), &saved, more).await?;
    if !viewer.human && status == Status::InProgress && (again || old.issue.status != status) {
        Box::pin(crate::runner::begin(tx, call, input.id)).await?;
    }
    if again {
        Box::pin(crate::runner::talk::ask_to_share(tx, call, input.id)).await;
    }
    if hands_in {
        // Whoever has a result has begun, also if its computer could not say so.
        crate::runner::arrived(tx, call.auth, input.id, None).await?;
    }
    Ok(Saved::Done(saved.issue))
}
/// Back to `todo` for the agent that a person gave it to. `Core::leave` checked who asks.
pub(crate) async fn hand_over(tx: &mut Tx<'_>, call: Call<'_>, id: Id) -> Result<(), ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let old = lock(tx, &viewer, id).await?;
    let mut issue = old.issue.clone();
    issue.status = Status::Todo;
    let saved = store(tx, &viewer, &issue, old.evidence.as_ref()).await?;
    record(tx, call, crate::runner::LEFT, Some(&old), &saved).await
}
/// To another agent of the same person, who allowed that. `Core::account` checked it.
pub(crate) async fn pass(tx: &mut Tx<'_>, call: Call<'_>, id: Id, to: Id) -> Result<(), ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let old = lock(tx, &viewer, id).await?;
    let mut issue = old.issue.clone();
    issue.assignee = Some(to);
    let saved = store(tx, &viewer, &issue, old.evidence.as_ref()).await?;
    record(tx, call, crate::account::PASSED, Some(&old), &saved).await
}
/// The person behind the new one said yes to what the agent `from` offered. It is the same as if they
/// had picked it.
pub(crate) async fn give(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    id: Id,
    [from, to]: [Id; 2],
) -> Result<(), ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let old = lock(tx, &viewer, id).await?;
    if old.issue.assignee != Some(from) || old.issue.status != Status::InProgress {
        return Err(InvalidTransition);
    }
    let input =
        serde_json::json!({ "id": id, "expected": old.issue.rev, "patch": { "assignee": to } });
    match issue_update(tx, call, unjson(input)?).await? {
        IssueOrProposal::Issue { .. } => Ok(()),
        // One yes is all there is on that card.
        IssueOrProposal::Proposal { .. } => Err(Forbidden),
    }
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

/// Put audited fields back. Every one of them must still hold what the event wrote.
pub(crate) async fn restore(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    id: Id,
    changes: &[Change],
) -> Result<(), ErrorCode> {
    let old = if changes.iter().any(|c| c.field == "archived") {
        held(tx, viewer, id).await?
    } else {
        lock(tx, viewer, id).await?
    };
    if !old.editable(viewer) {
        return Err(Forbidden);
    }
    let mut value = crate::audit::reverted(old.snapshot()?, changes)?;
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
    if old.issue.archived.is_some() && issue.archived.is_none() {
        fit(tx, viewer, &mut issue).await?;
    }
    check(tx, viewer, &issue, Some(&old.issue), old.owner).await?;
    let saved = store(tx, viewer, &issue, evidence.as_ref()).await?;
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
/// Everybody who reads the issue reads it, so the question was asked on a shared issue, and whoever
/// answered was told.
pub(crate) async fn leave_answer(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    frame: &mut Frame,
    issue: Id,
    request: Id,
    (question, answer): (&str, &str),
) -> Result<(), ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let on = match lock(tx, &viewer, issue).await {
        Ok(on) => on,
        Err(NotFound) => return Ok(()),
        Err(e) => return Err(e),
    };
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
    let place = (input.issue, on.issue.scope);
    crate::mentions::tell(tx, call, &mut frame, place, (input.id, &input.body)).await?;
    frame.stage(tx, call.auth).await?;
    Ok(saved)
}

/// Editing never replaces evidence or a pull request binding. Read through the same
/// projection as issue.get so a source that went private stays out of the reply.
pub async fn comment_edit(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: CommentEditInput,
) -> Result<Comment, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let mut saved = comments(tx, &viewer, &[input.id])
        .await?
        .pop()
        .ok_or(NotFound)?;
    let on = lock(tx, &viewer, saved.issue).await?;
    if saved.author != viewer.actor || saved.external == Some(true) {
        return Err(Forbidden);
    }
    if input.expected != saved.rev {
        return Err(StaleRevision);
    }
    if input.body.trim().is_empty() || input.body == saved.body {
        return Err(wrong("body"));
    }
    let before = json(&saved)?;
    let row = sqlx::query(
        "UPDATE comments SET body=$5,rev=rev+1,updated_at=clock_timestamp()
         WHERE workspace_id=$1 AND id=$2 AND author_id=$3 AND rev=$4 AND archived_at IS NULL
         RETURNING rev,updated_at",
    )
    .bind(viewer.workspace)
    .bind(saved.id)
    .bind(viewer.actor)
    .bind(input.expected.get())
    .bind(&input.body)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(StaleRevision)?;
    saved.rev = row.rev_of("rev")?;
    saved.edited_at = Some(row.get("updated_at"));
    saved.body = input.body;
    refresh(tx, call.auth.into(), EntityKind::Comment, saved.id).await?;

    let subject = object("comment", saved.id);
    let changes = diff(&subject, Some(&before), Some(&json(&saved)?));
    let mut frame = Frame::default();
    frame.upsert("comment", saved.id, saved.rev);
    crate::requests::correct_mentions(tx, viewer.workspace, &mut frame, &saved).await?;
    frame.event(
        "comment.edit",
        vec![subject, object("issue", saved.issue)],
        changes,
        false,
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
/// Leaves out of a draft the customers that went private since it was written. Once there is an issue,
/// they cannot go private under it, see `links::unnamed`.
async fn unhide(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    about: &mut Option<About>,
) -> Result<(), ErrorCode> {
    let Some(named) = about else {
        return Ok(());
    };
    let links = crate::sync::customer_links("issue", &serde_json::json!({ "about": json(named)? }));
    let found = crate::access::standings(tx, viewer, &links).await?;
    let hidden: Vec<Id> = links
        .iter()
        .zip(found)
        .filter(|(_, standing)| *standing == crate::access::Standing::Hidden)
        .map(|((_, id), _)| *id)
        .collect();
    if hidden.is_empty() {
        return Ok(());
    }
    for list in [&mut named.contacts, &mut named.companies, &mut named.deals] {
        *list = list.take().and_then(|mut ids| {
            ids.retain(|id| !hidden.contains(id));
            (!ids.is_empty()).then_some(ids)
        });
    }
    if *named == About::default() {
        *about = None;
    }
    Ok(())
}
/// The same for what a proposal would write.
async fn unhide_input(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    input: &mut TypedInput,
) -> Result<(), ErrorCode> {
    match input {
        TypedInput::IssueCreate(v) => unhide(tx, viewer, &mut v.fields.about).await,
        // Nothing left means that nothing changes there, and not that every link goes.
        TypedInput::IssueUpdate(v) => {
            if let Some(about @ Some(_)) = &mut v.patch.about {
                unhide(tx, viewer, about).await?;
                if about.is_none() {
                    v.patch.about = None;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
/// A proposal as its readers see it, without a proof they may not read.
pub(crate) async fn redact_proposal(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    p: &mut Proposal,
) -> Result<(), ErrorCode> {
    redact(tx, viewer, &mut p.evidence).await?;
    unhide_input(tx, viewer, &mut p.input).await?;
    redact(tx, viewer, frozen_proof(&mut p.input)).await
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
pub(crate) async fn proposals(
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
    // They approved what they read, and that names nothing hidden from them.
    let mut input = p.input;
    unhide_input(tx, &viewer, &mut input).await?;
    let applied = match *input {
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
        TypedInput::IssueUpdate(v) => {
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
