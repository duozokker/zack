//! What an agent may do alone, whom it has to ask for the rest, and whose word its proof is.
//!
//! An agent does its own work: it finishes what is assigned to it and creates issues. What belongs
//! to somebody else it suggests. The person who owns the agent can take the first part away with an
//! explicit `false` in its policy. No operation writes that policy.
use crate::access::{Viewer, accountable, canonical, concealed, db, json, object, unjson, wire};
use crate::{Principal, Tx};
use sqlx::Row;
use zack_proto::{ErrorCode::*, *};

/// Creating, and changing or withdrawing what the agent made itself.
pub const ACT: &[&str] = &["commit"];
/// Finishing what is assigned to it. `complete` is the narrower word, so it decides if both are set.
pub const FINISH: &[&str] = &["complete", "commit"];

/// The first of these words that a policy sets decides, and anything but `true` restricts.
pub fn allows(policy: &serde_json::Value, words: &[&str]) -> bool {
    words
        .iter()
        .find_map(|word| policy.get(word))
        .is_none_or(|set| *set == true)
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
    if owner == Some(viewer.owner) && viewer.allowed(ACT) {
        return Ok(None);
    }
    let owner = owner.unwrap_or(viewer.owner);
    reviewer(tx, viewer, owner).await.map(Some)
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
pub async fn vouched(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    issue: Id,
) -> Result<Option<Vouched>, ErrorCode> {
    // What an issue was created on, or a note on the way, proves nothing about its end. A proof came
    // with the very move that handed the issue in or closed it, and the history tells them apart.
    // An undo puts back what was there and is nobody's word.
    let row = sqlx::query(
        "SELECT i.evidence,
            (SELECT EXISTS(SELECT FROM jsonb_array_elements(e.safe_changes) c
                 WHERE c->>'field'='status' AND c->>'after' IN ('in_review','done','canceled'))
               FROM audit_events e WHERE e.workspace_id=$1 AND e.subjects @> ARRAY['issue:'||$2::text]
               AND e.safe_changes @> '[{\"field\":\"evidence\"}]' ORDER BY e.sync_seq DESC,e.id DESC LIMIT 1) AS brought,
            (SELECT a.kind='human' FROM audit_events e JOIN actors a ON a.workspace_id=e.workspace_id AND a.id=e.actor_id
               WHERE e.workspace_id=$1 AND e.subjects @> ARRAY['issue:'||$2::text] AND e.op<>'event.undo'
               AND e.safe_changes @> jsonb_build_array(jsonb_build_object('field','status','after',i.status))
               ORDER BY e.sync_seq DESC,e.id DESC LIMIT 1) AS moved_by_person
         FROM issues i WHERE i.workspace_id=$1 AND i.id=$2 AND i.evidence IS NOT NULL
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
    if concealed(tx, viewer, &proof.source_ref).await? {
        return Ok(None);
    }
    let person = row.get::<Option<bool>, _>("moved_by_person") == Some(true);
    let merge = merged(tx, viewer, issue, &proof.source_ref).await?;
    let by = if merge == Some(true) {
        VouchedBy::PullRequest
    } else if person || merge.is_none() && said_by_people(tx, viewer, issue, &proof).await? {
        VouchedBy::Person
    } else {
        VouchedBy::Agent
    };
    Ok(Some(Vouched {
        by,
        note: proof.note,
        source_ref: proof.source_ref,
        quote: proof.quote,
    }))
}
/// Whether the source is the comment that linked a pull request, and if so, whether GitHub has
/// reported that as merged. Only a signed delivery sets this state.
async fn merged(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    issue: Id,
    source: &Ref,
) -> Result<Option<bool>, ErrorCode> {
    sqlx::query_scalar(
        "SELECT bool_or(p.state='merged' AND p.archived_at IS NULL) FROM audit_events e
         CROSS JOIN jsonb_array_elements(e.safe_changes) c
         JOIN pr_links p ON p.workspace_id=e.workspace_id AND 'pr_link:'||p.id::text=c->>'subject'
         WHERE e.workspace_id=$1 AND e.op='issue.comment' AND e.subjects @> ARRAY[$2] AND p.issue_id=$3",
    )
    .bind(viewer.workspace)
    .bind(source.to_string())
    .bind(issue)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}
/// Whether a person said it about this very issue, in a comment or as an answer, and only people
/// passed it on. What they wrote elsewhere says nothing about this work, whoever cites it.
async fn said_by_people(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    issue: Id,
    proof: &Proof,
) -> Result<bool, ErrorCode> {
    let chain = chain(tx, viewer, &proof.source_ref).await?;
    for (kind, id) in &chain {
        let author = match kind.as_str() {
            // An answer that was left on the issue quotes the question, which is the asker's word.
            "comment" => {
                "SELECT c.author_id FROM comments c LEFT JOIN requests r ON r.workspace_id=c.workspace_id AND r.id=c.id
                 WHERE c.workspace_id=$1 AND c.id=$2 AND c.issue_id=$3
                   AND (r.id IS NULL OR $4::text IS NULL OR position($4 IN r.outcome->>'text')>0)"
            }
            "fact" | "memory_fact" => {
                "SELECT author_id FROM memory_facts WHERE workspace_id=$1 AND id=$2"
            }
            // The question is the asker's word. Only the answer is the person's.
            "request" => {
                "SELECT target_id FROM requests WHERE workspace_id=$1 AND id=$2 AND issue_id=$3
                   AND kind='ask' AND state='answered' AND ($4::text IS NULL OR position($4 IN outcome->>'text')>0)"
            }
            _ => return Ok(false),
        };
        // An unused parameter needs a type, so every statement sees all four.
        let human: Option<bool> = sqlx::query_scalar(&format!(
            "WITH _ AS (SELECT $3::uuid,$4::text)
             SELECT kind='human' FROM actors WHERE workspace_id=$1 AND id=({author})"
        ))
        .bind(viewer.workspace)
        .bind(id)
        .bind(issue)
        .bind(&proof.quote)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?;
        if human != Some(true) {
            return Ok(false);
        }
    }
    Ok(!chain.is_empty())
}

// ---- The same suggestion twice ----

/// Whether an open proposal was made for a version of its record that is gone. Nobody can accept it
/// then.
pub async fn outdated(tx: &mut Tx<'_>, workspace: Id, proposal: Id) -> Result<bool, ErrorCode> {
    let found: Option<bool> = sqlx::query_scalar(
        "SELECT p.base_rev<>COALESCE(CASE p.op
             WHEN 'page.save' THEN (SELECT rev FROM pages r WHERE r.workspace_id=$1 AND r.id=p.target_id)
             WHEN 'project.save' THEN (SELECT rev FROM projects r WHERE r.workspace_id=$1 AND r.id=p.target_id)
             WHEN 'label.save' THEN (SELECT rev FROM labels r WHERE r.workspace_id=$1 AND r.id=p.target_id)
             ELSE (SELECT rev FROM issues r WHERE r.workspace_id=$1 AND r.id=p.target_id) END,0)
         FROM proposals p WHERE p.workspace_id=$1 AND p.id=$2 AND p.state='pending'",
    )
    .bind(workspace)
    .bind(proposal)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    Ok(found == Some(true))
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
