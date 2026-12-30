//! What an agent may do alone, whom it has to ask for the rest, and whose word its proof is.
//!
//! An agent does its own work: it finishes what is assigned to it and creates issues. What belongs
//! to somebody else it suggests. The person who owns the agent can take the first part away with an
//! explicit `false` in its policy, and then [`gate`] stands in front of every write. No operation
//! writes that policy.
use crate::access::{
    Standing, Viewer, Why, accountable, because, canonical, concealed, db, json, object, resolve,
    standing, unjson, unwire, wire,
};
use crate::{Output, Principal, Tx};
use sqlx::Row;
use zack_proto::{ErrorCode::*, *};

mod asked;
mod passes;
pub use asked::{Ends, WEEK, may_ask, reads, says, sentences};
pub(crate) use asked::{asked, opened};
pub use passes::*;

/// Creating, and changing or withdrawing what the agent made itself.
pub const ACT: &[&str] = &["commit"];
/// Finishing what is assigned to it. `complete` is the narrower word, so it decides if both are set.
pub const FINISH: &[&str] = &["complete", "commit"];

/// An explicit grant for just this connection. A new installation starts without it.
pub fn pages(connection: Id) -> String {
    format!("pages:{connection}")
}

pub(crate) fn writes_pages(viewer: &Viewer) -> bool {
    viewer.allowed(ACT) && viewer.granted(&pages(viewer.connection))
}

/// The first of these words that a policy sets decides, and anything but `true` restricts.
pub fn allows(policy: &serde_json::Value, words: &[&str]) -> bool {
    words
        .iter()
        .find_map(|word| policy.get(word))
        .is_none_or(|set| *set == true)
}

// ---- The switch "Require my approval" ----

/// What is left to an agent whose person wants to approve what it does.
enum Rule {
    /// It talks, or it picks up what a person already said yes to. Nothing shared changes by that.
    Free,
    /// There is a card for this write, so it becomes a suggestion.
    Suggests,
    /// Nobody could approve it beforehand, so the person does it.
    Closed,
}
/// An operation that is not named here is closed, also one that is added later.
async fn rule(tx: &mut Tx<'_>, viewer: &Viewer, input: &Input) -> Result<Rule, ErrorCode> {
    let free = |yes| if yes { Rule::Free } else { Rule::Closed };
    Ok(match input {
        // The pull request for its own issue is what the person then looks at. On another issue it
        // would only bring in what nobody asked for, and a link cannot be undone.
        Input::IssueComment(v) if v.link_pr.is_some() => {
            if !assigned(tx, viewer, v.issue).await? {
                because(Why::Link);
                return Err(Forbidden);
            }
            Rule::Free
        }
        // Only its own question can be taken back, see `machine::step`.
        Input::IssueComment(_)
        | Input::RequestAsk(_)
        | Input::RequestAnswer(_)
        | Input::RequestStop(_) => Rule::Free,
        // Its person agreed to every word of it.
        Input::FeedbackSend(_) => Rule::Free,
        // What was said about a contact is a comment on it. An older note is not.
        Input::NoteSave(v) => free(v.expected == Rev::ZERO && v.archived != Some(true)),
        Input::CompanySave(_)
        | Input::DealSave(_)
        | Input::CrmSave(_)
        | Input::CrmMerge(_)
        | Input::CrmImport(_) => Rule::Closed,
        // Work and keys that a person released to it.
        Input::RequestDeliver(_)
        | Input::KeyRequest(_)
        | Input::KeyRedeem(_)
        | Input::KeyReceive(_) => Rule::Free,
        // The installation reports that it is there and what it has read.
        Input::SessionBeat(_) => Rule::Free,
        // Starting its own issue and handing it in are the exceptions, see `own_step`.
        Input::IssueCreate(_)
        | Input::IssueUpdate(_)
        | Input::IssueTransition(_)
        | Input::PageSave(_)
        | Input::ProjectSave(_)
        | Input::LabelSave(_) => Rule::Suggests,
        Input::EventUndo(v) => free(undoes_own_step(tx, viewer, v.event_id).await?),
        _ => Rule::Closed,
    })
}
/// The one gate in front of every write. `true`: the write has to become a suggestion.
pub async fn gate(tx: &mut Tx<'_>, viewer: &Viewer, input: &Input) -> Result<bool, ErrorCode> {
    if viewer.allowed(ACT) {
        return Ok(false);
    }
    match rule(tx, viewer, input).await? {
        Rule::Free => Ok(false),
        Rule::Suggests => Ok(true),
        Rule::Closed => {
            because(Why::Switch);
            Err(Forbidden)
        }
    }
}
/// Whether the issue is this agent's own now.
async fn assigned(tx: &mut Tx<'_>, viewer: &Viewer, issue: Id) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM issues WHERE workspace_id=$1 AND id=$2 AND assignee_id=$3)",
    )
    .bind(viewer.workspace)
    .bind(issue)
    .bind(viewer.actor)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}
/// The moves of its own issue that an agent makes behind the switch: it starts and hands in. It
/// finishes only if its person allowed exactly that.
pub(crate) fn moves_alone(viewer: &Viewer, to: Status) -> bool {
    matches!(to, Status::InProgress | Status::InReview)
        || to == Status::Done && viewer.allowed(FINISH)
}
/// Whether a write behind the switch did no more than such a move.
pub(crate) fn own_step(viewer: &Viewer, op: &str, output: &Output) -> bool {
    let Output::Public(value) = output else {
        return false;
    };
    let status = serde_json::from_value(value["status"].clone());
    op == "issue.transition"
        && value["assignee"] == viewer.actor.to_string()
        && status.is_ok_and(|to| moves_alone(viewer, to))
}
/// Whether the event is something that this agent did and may do behind the switch. An issue that
/// somebody else has by now is not its own any more.
async fn undoes_own_step(tx: &mut Tx<'_>, viewer: &Viewer, event: Id) -> Result<bool, ErrorCode> {
    let found: Option<(String, bool, Option<serde_json::Value>, bool)> = sqlx::query_as(
        "SELECT op,
            EXISTS(SELECT FROM jsonb_array_elements(safe_changes) c WHERE c->>'field'='text' AND c->'before' IS NULL),
            (SELECT c->'after' FROM jsonb_array_elements(safe_changes) c WHERE c->>'field'='status' LIMIT 1),
            EXISTS(SELECT FROM issues i WHERE i.workspace_id=$1 AND i.assignee_id=$3 AND 'issue:'||i.id=ANY(subjects))
         FROM audit_events WHERE workspace_id=$1 AND id=$2 AND actor_id=$3",
    )
    .bind(viewer.workspace)
    .bind(event)
    .bind(viewer.actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    Ok(match found {
        Some((op, new, to, holds)) => match op.as_str() {
            "issue.comment" => true,
            "note.save" => new,
            "issue.transition" => {
                let to = to.and_then(|to| serde_json::from_value(to).ok());
                holds && to.is_some_and(|to| moves_alone(viewer, to))
            }
            _ => false,
        },
        None => false,
    })
}

/// A write that a person has to agree to answers with the proposal instead of the record.
#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub enum Saved<T> {
    Done(T),
    /// Serialized like every other proposal, as `{"type":"proposal","value":…}`.
    Waiting(Box<IssueOrProposal>),
}
impl<T> Saved<T> {
    pub(crate) fn waiting(value: Proposal) -> Self {
        Self::Waiting(Box::new(IssueOrProposal::Proposal { value }))
    }
    /// For callers whose write must not turn into a question.
    pub fn done(self) -> Result<T, ErrorCode> {
        match self {
            Self::Done(value) => Ok(value),
            Self::Waiting(_) => Err(Forbidden),
        }
    }
}

// ---- Whom to ask ----

/// Who has to agree before this caller saves a project or a label. None means nobody.
///
/// A project belongs to the person who leads it, otherwise to the one who made it. If the history
/// does not say who that was, the agent's own person decides.
pub(crate) async fn asks(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    waits: bool,
    record: &Ref,
    exists: bool,
    lead: Option<Id>,
) -> Result<Option<Id>, ErrorCode> {
    if viewer.human {
        return Ok(None);
    }
    let owner = match lead {
        _ if !exists => Some(viewer.owner),
        Some(lead) => Some(accountable(tx, viewer.workspace, lead).await?),
        None => maker(tx, viewer.workspace, record).await?,
    };
    if owner == Some(viewer.owner) && !waits {
        return Ok(None);
    }
    let owner = owner.unwrap_or(viewer.owner);
    reviewer(tx, viewer, owner).await.map(Some)
}
/// Whether this caller may change a contact, a company or a deal with this owner. An agent works on
/// those of its own person and on those nobody looks after. There is no card for the others, but it
/// can leave a note on them.
pub(crate) async fn keeps(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    owner: Option<Id>,
) -> Result<bool, ErrorCode> {
    Ok(match owner {
        Some(owner) if !viewer.human => {
            accountable(tx, viewer.workspace, owner).await? == viewer.owner
        }
        _ => true,
    })
}
/// The person behind whoever created a record.
async fn maker(tx: &mut Tx<'_>, workspace: Id, record: &Ref) -> Result<Option<Id>, ErrorCode> {
    sqlx::query_scalar(
        "SELECT CASE WHEN a.kind='agent' THEN a.owner_id ELSE a.id END FROM audit_events e
         JOIN actors a ON a.workspace_id=e.workspace_id AND a.id=e.actor_id
         WHERE e.workspace_id=$1 AND e.subjects @> ARRAY[$2] AND EXISTS(SELECT FROM jsonb_array_elements(e.safe_changes) c
           WHERE c->>'subject'=$2 AND c->>'field'='name' AND c->'before' IS NULL)
         ORDER BY e.sync_seq DESC LIMIT 1",
    )
    .bind(workspace)
    .bind(record.to_string())
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)
}
/// Whoever is asked has to be there to answer. Otherwise the agent's own person is.
pub(crate) async fn reviewer(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    preferred: Id,
) -> Result<Id, ErrorCode> {
    let here: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM actors WHERE workspace_id=$1 AND id=$2 AND kind='human' AND enabled AND archived_at IS NULL)",
    )
    .bind(viewer.workspace)
    .bind(preferred)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    Ok(if here { preferred } else { viewer.owner })
}

/// Everybody whose write set one of these fields, and whether that is a person. Empty when the
/// record is older than the history.
async fn writers(
    tx: &mut Tx<'_>,
    workspace: Id,
    record: &Ref,
    fields: &[&str],
) -> Result<Vec<(Id, bool)>, ErrorCode> {
    sqlx::query_as(
        "SELECT DISTINCT a.id,a.kind='human' FROM audit_events e
         JOIN actors a ON a.workspace_id=e.workspace_id AND a.id=e.actor_id
         WHERE e.workspace_id=$1 AND e.subjects @> ARRAY[$2] AND EXISTS(SELECT FROM jsonb_array_elements(e.safe_changes) c
           WHERE c->>'subject'=$2 AND c->>'field'=ANY($3))",
    )
    .bind(workspace)
    .bind(record.to_string())
    .bind(fields)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)
}
/// Whether title and text of an issue are this caller's own words and nobody else's. A draft that a
/// person accepted counts as theirs.
pub(crate) async fn own_words(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    issue: Id,
) -> Result<bool, ErrorCode> {
    let by = writers(
        tx,
        viewer.workspace,
        &object("issue", issue),
        &["title", "body"],
    )
    .await?;
    Ok(!by.is_empty() && by.iter().all(|(actor, _)| *actor == viewer.actor))
}

// ---- Proof ----

/// The source and, through facts, everything it rests on. The last one is where the words come from.
async fn chain(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    source: &Ref,
) -> Result<Vec<(String, Id)>, ErrorCode> {
    let mut found: Vec<(String, Id)> = vec![];
    let mut next = Some(source.clone());
    while let Some(reference) = next.take() {
        let link = match canonical(tx, viewer, &reference).await {
            Ok(link) => link,
            Err(NotFound) => break,
            Err(e) => return Err(e),
        };
        if found.contains(&link) {
            break;
        }
        if matches!(link.0.as_str(), "fact" | "memory_fact") {
            let on: Option<String> = sqlx::query_scalar(
                "SELECT source_ref FROM memory_facts WHERE workspace_id=$1 AND id=$2",
            )
            .bind(viewer.workspace)
            .bind(link.1)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db)?;
            next = on.map(|r| r.parse()).transpose()?;
        }
        found.push(link);
    }
    Ok(found)
}
/// An issue is no proof of itself, also not through a fact somebody took from it.
pub(crate) async fn proves_itself(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    issue: Id,
    proof: &Proof,
) -> Result<bool, ErrorCode> {
    let chain = chain(tx, viewer, &proof.source_ref).await?;
    Ok(chain
        .last()
        .is_some_and(|(kind, id)| kind == "issue" && *id == issue))
}

/// The proof an issue was handed in, finished or canceled on, and whose word that is.
///
/// Only what is certain counts. Whoever made the move gave their word, and an agent that cites a
/// person is still an agent. What it cites stands beside it, so everybody can judge for themselves.
pub async fn vouched(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    issue: Id,
) -> Result<Option<Vouched>, ErrorCode> {
    // What an issue was created on, or a note on the way, proves nothing about its end. A proof came
    // with the very move that handed the issue in or closed it, and the history tells them apart.
    // An undo puts back what was there and is nobody's word.
    let row = sqlx::query(
        "SELECT i.evidence,moved.id AS who,moved.human,
            (SELECT EXISTS(SELECT FROM jsonb_array_elements(e.safe_changes) c
                 WHERE c->>'field'='status' AND c->>'after' IN ('in_review','done','canceled'))
               FROM audit_events e WHERE e.workspace_id=$1 AND e.subjects @> ARRAY['issue:'||$2::text]
               AND e.safe_changes @> '[{\"field\":\"evidence\"}]' ORDER BY e.sync_seq DESC,e.id DESC LIMIT 1) AS brought
         FROM issues i LEFT JOIN LATERAL (SELECT a.id,a.kind='human' AS human FROM audit_events e
               JOIN actors a ON a.workspace_id=e.workspace_id AND a.id=e.actor_id
               WHERE e.workspace_id=$1 AND e.subjects @> ARRAY['issue:'||$2::text] AND e.op<>'event.undo'
               AND e.safe_changes @> jsonb_build_array(jsonb_build_object('field','status','after',i.status))
               ORDER BY e.sync_seq DESC,e.id DESC LIMIT 1) moved ON true
         WHERE i.workspace_id=$1 AND i.id=$2 AND i.evidence IS NOT NULL
           AND i.status IN ('in_review','done','canceled')",
    )
    .bind(viewer.workspace)
    .bind(issue)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let Some(row) = row else { return Ok(None) };
    if row.get::<Option<bool>, _>("brought") != Some(true) {
        return Ok(None);
    }
    let proof: Proof = unjson(row.get("evidence"))?;
    // Without the source nobody could judge the rest.
    let Some(source) = cited(tx, viewer, Some(issue), &proof.source_ref).await? else {
        return Ok(None);
    };
    let by = if merged(tx, viewer, issue, &proof.source_ref).await? {
        VouchedBy::PullRequest
    } else if row.get::<Option<bool>, _>("human") == Some(true) {
        VouchedBy::Person
    } else {
        VouchedBy::Agent
    };
    Ok(Some(Vouched {
        by,
        who: row.get("who"),
        note: proof.note,
        source_ref: proof.source_ref,
        quote: proof.quote,
        cites: Some(source.text),
    }))
}
/// Whether the source is the comment that linked a pull request to this issue, and GitHub reported
/// that one as merged since the issue was last opened again. Only a signed delivery sets this.
async fn merged(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    issue: Id,
    source: &Ref,
) -> Result<bool, ErrorCode> {
    let merged: Option<bool> = sqlx::query_scalar(
        "SELECT bool_or(p.state='merged' AND p.archived_at IS NULL AND p.merged_at>coalesce((
             SELECT max(r.created_at) FROM audit_events r WHERE r.workspace_id=$1 AND r.subjects @> ARRAY['issue:'||$3::text]
               AND EXISTS(SELECT FROM jsonb_array_elements(r.safe_changes) s WHERE s->>'field'='status'
                 AND s->>'before' IN ('done','canceled') AND s->>'after' NOT IN ('done','canceled'))
               AND NOT EXISTS(SELECT FROM audit_events u WHERE u.workspace_id=$1 AND u.inverse_of=r.id)),'-infinity'))
         FROM pr_links p WHERE p.workspace_id=$1 AND p.issue_id=$3::uuid AND
           ('pr_link:'||p.id::text=$2 OR EXISTS (
             SELECT FROM audit_events e CROSS JOIN jsonb_array_elements(e.safe_changes) c
             WHERE e.workspace_id=$1 AND e.op='issue.comment' AND e.subjects @> ARRAY[$2]
               AND 'pr_link:'||p.id::text=c->>'subject'))",
    )
    .bind(viewer.workspace)
    .bind(source.to_string())
    .bind(issue)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    Ok(merged == Some(true))
}

/// A source as this viewer may read it.
pub struct Cited {
    /// What it is, by whom, and its text.
    pub text: String,
    /// Where a person reads it on the web.
    pub path: Option<String>,
}
/// What a reference names, in words. None unless the viewer may open it and all it rests on. This
/// is the only place that turns a source into text, so nobody has to ask that again. `on` is the
/// issue that everybody looking at this already sees.
pub async fn cited(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    on: Option<Id>,
    source: &Ref,
) -> Result<Option<Cited>, ErrorCode> {
    if concealed(tx, viewer, source).await? {
        return Ok(None);
    }
    let (kind, id) = match resolve(tx, viewer, source).await {
        Ok(found) => found,
        Err(NotFound) => return Ok(None),
        Err(e) => return Err(e),
    };
    // A name can mean another record today than it did then.
    if concealed(tx, viewer, &object(&kind, id)).await? {
        return Ok(None);
    }
    let sql = match kind.as_str() {
        "issue" => {
            "SELECT 'Z-'||number||' '||title,'/issues/'||id FROM issues WHERE workspace_id=$1 AND id=$2"
        }
        "pr_link" => {
            "SELECT 'Pull request #'||pr_number,CASE WHEN url LIKE 'https://github.com/%' THEN url END FROM pr_links WHERE workspace_id=$1 AND id=$2"
        }
        "comment" => {
            "SELECT 'a comment by '||a.name||CASE WHEN i.id=$3 THEN '' ELSE ' on Z-'||i.number END||': '||c.body,'/issues/'||i.id
             FROM comments c JOIN issues i ON i.workspace_id=$1 AND i.id=c.issue_id
             JOIN actors a ON a.workspace_id=$1 AND a.id=c.author_id WHERE c.workspace_id=$1 AND c.id=$2"
        }
        "request" => {
            "SELECT 'a question by '||q.name||': '||concat_ws(' ',r.body->>'question',r.body->>'need')
                 ||CASE WHEN r.kind='ask' AND r.state='answered' THEN ' '||a.name||' answered: '||(r.outcome->>'text') ELSE '' END,'/issues/'||r.issue_id
             FROM requests r JOIN actors q ON q.workspace_id=$1 AND q.id=r.requester_id
             LEFT JOIN actors a ON a.workspace_id=$1 AND a.id=r.target_id WHERE r.workspace_id=$1 AND r.id=$2"
        }
        "fact" | "memory_fact" => {
            "SELECT 'a fact by '||a.name||': '||f.text,'/wiki/'||p.id FROM memory_facts f JOIN actors a ON a.workspace_id=$1 AND a.id=f.author_id
             JOIN pages p ON p.workspace_id=$1 AND p.id=f.page_id WHERE f.workspace_id=$1 AND f.id=$2"
        }
        "page" => {
            "SELECT 'the page '||title,'/wiki/'||id FROM pages WHERE workspace_id=$1 AND id=$2"
        }
        "contact" => {
            "SELECT 'the contact '||name,NULL FROM contacts WHERE workspace_id=$1 AND id=$2"
        }
        "company" => "SELECT 'the company '||name,NULL FROM companies WHERE workspace_id=$1 AND id=$2",
        "deal" => "SELECT 'the deal '||name,NULL FROM deals WHERE workspace_id=$1 AND id=$2",
        "contact_note" => {
            "SELECT 'a note by '||a.name||' on '||coalesce(k.name,c.name,d.name,n.kind)||': '||concat_ws(' ',n.title,n.text),NULL FROM contact_notes n
             LEFT JOIN contacts k ON k.workspace_id=$1 AND k.id=coalesce(n.contact_id,n.contacts[1])
             LEFT JOIN companies c ON c.workspace_id=$1 AND c.id=n.companies[1]
             LEFT JOIN deals d ON d.workspace_id=$1 AND d.id=n.deals[1]
             JOIN actors a ON a.workspace_id=$1 AND a.id=n.author_id WHERE n.workspace_id=$1 AND n.id=$2"
        }
        _ => {
            return Ok(Some(Cited {
                text: source.to_string(),
                path: None,
            }));
        }
    };
    let row: Option<(String, Option<String>)> =
        sqlx::query_as(&format!("WITH _ AS (SELECT $3::uuid) {sql}"))
            .bind(viewer.workspace)
            .bind(id)
            .bind(on)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db)?;
    Ok(row.map(|(text, path)| Cited {
        text: match text.char_indices().nth(300) {
            Some((at, _)) => format!("{}…", &text[..at]),
            None => text,
        },
        path,
    }))
}

// ---- The same suggestion twice ----

/// What stands behind an open proposal.
pub struct Aim {
    pub kind: &'static str,
    pub id: Id,
    /// The revision it was made for. Zero creates the record.
    pub base: i64,
}
/// Whether this viewer may know the record that a proposal would change.
pub(crate) async fn aim_shown(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    aim: &Aim,
) -> Result<bool, ErrorCode> {
    Ok(aim.base == 0 || standing(tx, viewer, aim.kind, aim.id).await? != Standing::Hidden)
}
/// Whether an open proposal was made for a version of its record that is gone. Nobody can accept it
/// then. A record that is not for this viewer gives no answer, so nobody learns that it changed.
pub async fn outdated(tx: &mut Tx<'_>, viewer: &Viewer, proposal: Id) -> Result<bool, ErrorCode> {
    let found: Option<(String, Id, i64)> = sqlx::query_as(
        "SELECT op,target_id,base_rev FROM proposals WHERE workspace_id=$1 AND id=$2 AND state='pending'",
    )
    .bind(viewer.workspace)
    .bind(proposal)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let Some((op, id, base)) = found else {
        return Ok(false);
    };
    let (kind, table) = target_of(unwire(&op)?);
    if !aim_shown(tx, viewer, &Aim { kind, id, base }).await? {
        return Ok(false);
    }
    let rev: Option<i64> = sqlx::query_scalar(&format!(
        "SELECT rev FROM {table} WHERE workspace_id=$1 AND id=$2"
    ))
    .bind(viewer.workspace)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    Ok(rev.unwrap_or(0) != base)
}
/// The kind of record an operation writes, and its table.
pub(crate) fn target_of(op: ProposalOp) -> (&'static str, &'static str) {
    match op {
        ProposalOp::PageSave => ("page", "pages"),
        ProposalOp::ProjectSave => ("project", "projects"),
        ProposalOp::LabelSave => ("label", "labels"),
        ProposalOp::IssueCreate | ProposalOp::IssueUpdate | ProposalOp::IssueTransition => {
            ("issue", "issues")
        }
    }
}

/// What makes two suggestions the same: author, operation, source and title.
pub struct Outline {
    op: ProposalOp,
    /// None while the record does not exist yet, since every attempt brings a new id.
    target: Option<Id>,
    /// Once the record moved on, nobody can accept the older suggestion, so it blocks nothing.
    base: Rev,
    title: String,
    source: Ref,
}
impl Outline {
    /// The record does not exist yet.
    pub fn creates(&self) -> bool {
        self.base == Rev::ZERO
    }
}
/// None for a write that cites nothing, and for one that never waits for review.
pub fn outline(input: &Input) -> Option<Outline> {
    let plain = |title: &str| title.trim().to_lowercase();
    let known = |id: Id, expected: Rev| (expected != Rev::ZERO).then_some(id);
    let (op, target, base, title, proof) = match input {
        Input::IssueCreate(v) => (
            ProposalOp::IssueCreate,
            None,
            Rev::ZERO,
            plain(&v.fields.title),
            &v.evidence,
        ),
        Input::IssueUpdate(v) => {
            // Without a title the change itself has to be the same.
            let title = match &v.patch.title {
                Some(title) => plain(title),
                None => json(&v.patch).ok()?.to_string(),
            };
            (
                ProposalOp::IssueUpdate,
                Some(v.id),
                v.expected,
                title,
                &v.evidence,
            )
        }
        Input::IssueTransition(v) => (
            ProposalOp::IssueTransition,
            Some(v.id),
            v.expected,
            wire(&v.status),
            &v.evidence,
        ),
        Input::PageSave(v) => (
            ProposalOp::PageSave,
            known(v.id, v.expected),
            v.expected,
            plain(&v.title),
            &v.evidence,
        ),
        Input::ProjectSave(v) => (
            ProposalOp::ProjectSave,
            known(v.id, v.expected),
            v.expected,
            plain(&v.name),
            &v.evidence,
        ),
        Input::LabelSave(v) => (
            ProposalOp::LabelSave,
            known(v.id, v.expected),
            v.expected,
            plain(&v.name),
            &v.evidence,
        ),
        _ => return None,
    };
    Some(Outline {
        op,
        target,
        base,
        title,
        source: proof.as_ref()?.source_ref.clone(),
    })
}
/// The open proposal of this caller that already says the same.
pub async fn twin(
    tx: &mut Tx<'_>,
    caller: Principal,
    wanted: &Outline,
) -> Result<Option<Id>, ErrorCode> {
    let viewer = Viewer::load(tx, caller).await?;
    let source = match canonical(tx, &viewer, &wanted.source).await {
        Ok(found) => found,
        Err(NotFound) => return Ok(None),
        Err(e) => return Err(e),
    };
    // The page text can be long and decides nothing here, so it stays in the database.
    let rows = sqlx::query(
        "SELECT id,frozen_input-'markdown' AS input,evidence->>'source_ref' AS source FROM proposals
         WHERE workspace_id=$1 AND author_id=$2 AND op=$3 AND state='pending' AND expires_at>clock_timestamp()
           AND base_rev=$5 AND ($4::uuid IS NULL OR target_id=$4) ORDER BY created_at,id",
    )
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(wire(&wanted.op))
    .bind(wanted.target)
    .bind(wanted.base.get())
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for row in rows {
        let input: serde_json::Value = row.get("input");
        let title = match wanted.op {
            ProposalOp::IssueCreate => &input["fields"]["title"],
            ProposalOp::IssueUpdate => &input["patch"]["title"],
            ProposalOp::IssueTransition => &input["status"],
            ProposalOp::PageSave => &input["title"],
            ProposalOp::ProjectSave | ProposalOp::LabelSave => &input["name"],
        };
        let title = match title.as_str() {
            Some(title) => title.trim().to_lowercase(),
            None => json(&unjson::<Patch>(input["patch"].clone())?)?.to_string(),
        };
        let Some(cited) = row.get::<Option<&str>, _>("source") else {
            continue;
        };
        if title == wanted.title
            && canonical(tx, &viewer, &cited.parse()?).await.ok() == Some(source.clone())
        {
            return Ok(Some(row.get("id")));
        }
    }
    Ok(None)
}
