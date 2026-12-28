//! Questions, handoffs, takeovers and the inbox that carries them.

use crate::access::{
    Cursor, Get, Viewer, accountable, actor_sees_issue, check_proof, concealed, db, json, now,
    object, page_size, person, redact, resolve, total, unjson, visible, wire, withheld,
};
use crate::auth::{mac, process_key};
use crate::ready::issues_waiting;
use crate::sync::{Audience, Frame, Origin, batch_changed};
use crate::{Call, Core, Deadline, Tx, human_of, issue_acceptor, request_visible};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sqlx::{Row, postgres::PgRow};
use std::time::Duration;
use tokio::{sync::broadcast::error::RecvError, time::Instant};
use zack_proto::{ErrorCode::*, fsm::request as machine, *};

/// Private keys inside the stored body. The public body never carries them.
const WANTED: &str = "_key_batch";
/// What the options of a question by the server mean, in their order. People read the words.
const MEANS: &str = "_means";
/// The records such a question names. A yes counts for them alone.
const NAMES: &str = "_names";
const RELEASED: &str = "_released";
/// The question was asked on an issue that everybody could read, so its answer may stand there too.
const SHARED: &str = "_shared";

/// A deadline that passed before the sweep ran already counts for every reader.
macro_rules! effective {
    () => {
        "CASE WHEN r.deadline<=clock_timestamp() AND r.state IN ('pending','open','pending_release','released')
              THEN CASE WHEN r.kind='ask' AND r.body->>'fallback' IS NOT NULL THEN 'fallback' ELSE 'expired' END ELSE r.state END"
    };
}
macro_rules! columns {
    () => {
        concat!(
            "r.*,",
            effective!(),
            " AS effective,",
            human_of!("r.workspace_id", "r.requester_id"),
            " AS requester_owner,",
            human_of!("r.workspace_id", "r.target_id"),
            " AS target_owner,",
            human_of!("r.workspace_id", "r.claimed_by"),
            " AS claimant_owner,
             EXISTS(SELECT FROM requests h WHERE h.workspace_id=r.workspace_id AND h.key_batch_id=r.id AND h.id<>r.id
                AND h.kind='handoff' AND h.state IN ('open','pending_release')) AS linked"
        )
    };
}

/// One stored request with the facts its guards and its readers need.
#[derive(Debug, Clone)]
pub(crate) struct Record {
    pub id: Id,
    pub rev: Rev,
    pub kind: RequestKind,
    stored: RequestState,
    pub state: RequestState,
    pub requester: Id,
    requester_connection: Option<Id>,
    pub requester_owner: Id,
    pub target: Option<Id>,
    target_owner: Option<Id>,
    claimant: Option<Id>,
    claimant_connection: Option<Id>,
    claimant_owner: Option<Id>,
    parent: Option<Id>,
    issue: Option<Id>,
    body: serde_json::Value,
    outcome: Option<serde_json::Value>,
    deadline: Option<Time>,
    key_batch: Option<Id>,
    snoozed_until: Option<Time>,
    /// A key batch whose decision belongs to a handoff that is still waiting.
    linked: bool,
}
fn record(row: &PgRow) -> Result<Record, ErrorCode> {
    Ok(Record {
        id: row.get("id"),
        rev: row.rev_of("rev")?,
        kind: row.code("kind")?,
        stored: row.code("state")?,
        state: row.code("effective")?,
        requester: row.get("requester_id"),
        requester_connection: row.get("requester_connection_id"),
        requester_owner: row.get("requester_owner"),
        target: row.get("target_id"),
        target_owner: row.get("target_owner"),
        claimant: row.get("claimed_by"),
        claimant_connection: row.get("claimant_connection_id"),
        claimant_owner: row.get("claimant_owner"),
        parent: row.get("parent_id"),
        issue: row.get("issue_id"),
        body: row.get("body"),
        outcome: row.get("outcome"),
        deadline: row.get("deadline"),
        key_batch: row.get("key_batch_id"),
        snoozed_until: row.get("snoozed_until"),
        linked: row.get("linked"),
    })
}
fn live(state: RequestState) -> bool {
    matches!(
        state,
        RequestState::Pending
            | RequestState::Open
            | RequestState::PendingRelease
            | RequestState::Released
    )
}

impl Record {
    fn subject(&self) -> Ref {
        object("request", self.id)
    }
    fn body(&self) -> Result<RequestBody, ErrorCode> {
        let mut body = self.body.clone();
        if let Some(fields) = body.as_object_mut() {
            fields.remove(WANTED);
            fields.remove(RELEASED);
            fields.remove(SHARED);
            fields.remove(MEANS);
            fields.remove(NAMES);
        }
        unjson(body)
    }
    fn text(&self, field: &str) -> Option<&str> {
        self.body[field].as_str()
    }
    fn wanted(&self) -> Result<Option<HandoffKeyBatch>, ErrorCode> {
        self.body.get(WANTED).map(|v| unjson(v.clone())).transpose()
    }
    fn form(&self) -> Result<Option<Form>, ErrorCode> {
        self.body.get("form").map(|v| unjson(v.clone())).transpose()
    }

    /// Whether the viewer takes part in it. Before release a claimant only knows the exact tag
    /// unless the requester named them.
    fn involves(&self, v: &Viewer) -> bool {
        let released = self.body[RELEASED] == true;
        let own = |owner: Option<Id>| v.delegated && owner == Some(v.owner);
        self.requester == v.actor
            || self.target == Some(v.actor)
            || own(Some(self.requester_owner))
            || own(self.target_owner)
            || v.human && self.claimant_owner == Some(v.actor)
            || released && (self.claimant == Some(v.actor) || own(self.claimant_owner))
    }
    /// The same rule as an audience, for frames that are read later.
    fn involved(&self) -> Audience {
        let released = self.body[RELEASED] == true;
        Audience {
            workspace: false,
            owners: [
                Some(self.requester_owner),
                self.target_owner,
                self.claimant_owner.filter(|_| released),
            ]
            .into_iter()
            .flatten()
            .collect(),
            actors: [
                Some(self.requester),
                self.target,
                self.claimant_owner,
                self.claimant.filter(|_| released),
            ]
            .into_iter()
            .flatten()
            .collect(),
        }
    }
    /// Whether the viewer reads the content: a participant who may also read the linked issue.
    /// Whoever approves keys sees them in any case, only without the issue.
    async fn full(&self, tx: &mut Tx<'_>, v: &Viewer) -> Result<bool, ErrorCode> {
        Ok(self.involves(v) && !self.withheld(tx, v).await?)
    }
    /// Whether the linked issue closes the content to this viewer. Key requests stay open.
    async fn withheld(&self, tx: &mut Tx<'_>, v: &Viewer) -> Result<bool, ErrorCode> {
        match self.issue {
            Some(issue) if self.kind != RequestKind::Key => withheld(tx, v, "issue", issue).await,
            _ => Ok(false),
        }
    }
    /// Nobody decides about what is hidden from them. The issue can close without a new revision of
    /// the request, so every decision asks this under the workspace lock that it commits with.
    async fn decidable(&self, tx: &mut Tx<'_>, v: &Viewer) -> Result<(), ErrorCode> {
        if self.withheld(tx, v).await? {
            return Err(Forbidden);
        }
        Ok(())
    }
    fn audience(&self) -> Audience {
        Audience {
            workspace: false,
            owners: [
                Some(self.requester_owner),
                self.target_owner,
                self.claimant_owner,
            ]
            .into_iter()
            .flatten()
            .collect(),
            actors: [Some(self.requester), self.target, self.claimant]
                .into_iter()
                .flatten()
                .collect(),
        }
    }
    fn machine(&self) -> Result<machine::State, ErrorCode> {
        Ok(machine::State {
            kind: self.kind,
            state: if self.state == RequestState::Fallback {
                self.state
            } else {
                self.stored
            },
            requester: self.requester,
            target: self.target,
            claimant: self.claimant,
            deadline: self.deadline,
            fallback: self.text("fallback").is_some(),
            form: self.form()?,
        })
    }
    fn context(&self, v: &Viewer, now: Time, expected: Rev) -> machine::Ctx {
        machine::Ctx {
            receiving_owner: self.claimant_owner == Some(v.actor),
            requester_owner: self.requester_owner == v.actor,
            ..context(v.context(now, true, expected, self.rev))
        }
    }
    /// Who decides next. An open handoff by tag has nobody in particular.
    fn recipient(&self) -> Option<Id> {
        match (self.kind, self.state) {
            (RequestKind::Handoff, RequestState::PendingRelease) => self.claimant_owner,
            (RequestKind::Handoff, RequestState::Open) => self.target,
            (RequestKind::Handoff, _) => None,
            (RequestKind::Ask, RequestState::Fallback) => self.target,
            (RequestKind::Key, _) if self.linked => None,
            (_, RequestState::Pending) => self.target,
            _ => None,
        }
    }
}
fn context(auth: fsm::Context) -> machine::Ctx {
    machine::Ctx {
        auth,
        target_human: false,
        parent_released: false,
        has_capability: false,
        eligible: false,
        auto_release: false,
        receiving_owner: false,
        requester_owner: false,
        pending_child: false,
        proof_valid: false,
        batch_validated: false,
    }
}

async fn records(tx: &mut Tx<'_>, workspace: Id, ids: &[Id]) -> Result<Vec<Record>, ErrorCode> {
    sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM requests r WHERE r.workspace_id=$1 AND r.id=ANY($2) AND r.archived_at IS NULL ORDER BY array_position($2,r.id)"
    ))
    .bind(workspace)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(record)
    .collect()
}
async fn one(tx: &mut Tx<'_>, workspace: Id, id: Id) -> Result<Record, ErrorCode> {
    records(tx, workspace, &[id]).await?.pop().ok_or(NotFound)
}
async fn lock(tx: &mut Tx<'_>, viewer: &Viewer, id: Id) -> Result<Record, ErrorCode> {
    if !visible(tx, viewer, "request", id).await? {
        return Err(NotFound);
    }
    sqlx::query("SELECT id FROM requests WHERE workspace_id=$1 AND id=$2 FOR UPDATE")
        .bind(viewer.workspace)
        .bind(id)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    one(tx, viewer.workspace, id).await
}

pub(crate) async fn audience(
    tx: &mut Tx<'_>,
    workspace: Id,
    request: Id,
) -> Result<Audience, ErrorCode> {
    let mut found = one(tx, workspace, request).await?.audience();
    let target: Option<Id> = sqlx::query_scalar(
        "SELECT target_actor_id FROM key_batches WHERE workspace_id=$1 AND id=$2",
    )
    .bind(workspace)
    .bind(request)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    found.actors.extend(target);
    Ok(found)
}

// ---- Projection ----

/// The current decision and leases of a key batch, without locking anything.
pub(crate) async fn batch(tx: &mut Tx<'_>, workspace: Id, id: Id) -> Result<Batch, ErrorCode> {
    let row = sqlx::query(
        "SELECT b.*,r.requester_id,r.target_id FROM key_batches b
         JOIN requests r ON r.workspace_id=b.workspace_id AND r.id=b.id WHERE b.workspace_id=$1 AND b.id=$2",
    )
    .bind(workspace)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(NotFound)?;
    let leases = sqlx::query(
        "SELECT *,CASE WHEN revoked_at IS NOT NULL THEN 'revoked' WHEN state='active' AND expires_at<=clock_timestamp() THEN 'expired'
              ELSE state END AS effective
         FROM key_leases WHERE workspace_id=$1 AND batch_id=$2 ORDER BY id=root_id DESC,id",
    )
    .bind(workspace)
    .bind(id)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(|l| {
        Ok(Lease {
            id: l.get("id"),
            rev: l.rev_of("rev")?,
            batch_id: id,
            root_id: l.get("root_id"),
            target: Target {
                actor: l.get("target_actor_id"),
                connection: l.get("target_connection_id"),
            },
            refs: l.document("refs")?.unwrap_or_default(),
            state: l.code("effective")?,
            expires_at: l.get("expires_at"),
            used_at: l.get("used_at"),
        })
    })
    .collect::<Result<Vec<_>, ErrorCode>>()?;
    let mut state: BatchState = row.code("state")?;
    let expires_at: Time = row.get("deadline");
    match (state, leases.first().map(|l| l.state)) {
        (BatchState::Pending, _) if expires_at <= now(tx).await? => state = BatchState::Expired,
        (BatchState::Approved, Some(LeaseState::Expired)) => state = BatchState::Expired,
        (BatchState::Approved, Some(LeaseState::Revoked)) => state = BatchState::Revoked,
        _ => {}
    }
    let mut batch = Batch {
        id,
        rev: row.rev_of("rev")?,
        state,
        refs: row.document("refs")?.unwrap_or_default(),
        target: Target {
            actor: row.get("target_actor_id"),
            connection: row.get("target_connection_id"),
        },
        minutes: Minutes::try_from(
            u16::try_from(row.get::<i32, _>("minutes")).map_err(|_| Unavailable)?,
        )?,
        reason: row.get("reason"),
        issue: row.get("issue_id"),
        expires_at,
        card: None,
        leases,
    };
    if batch.state == BatchState::Pending {
        batch.card = Some(key_card(
            &batch,
            row.get("requester_id"),
            row.get("target_id"),
        ));
    }
    Ok(batch)
}
const HIDDEN_REASON: &str = "For a private issue";
/// A batch for one reader. A hidden issue goes, and with it the reason written about it.
pub(crate) async fn masked(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    mut batch: Batch,
) -> Result<Batch, ErrorCode> {
    if let Some(issue) = batch.issue
        && withheld(tx, viewer, "issue", issue).await?
    {
        batch.issue = None;
        batch.reason = HIDDEN_REASON.into();
        batch.card = batch
            .card
            .take()
            .map(|c| key_card(&batch, c.requester, c.recipient));
    }
    Ok(batch)
}
/// Whether an undecided handoff carries this batch. Its owner then decides about both at once.
pub(crate) async fn decided_by_handoff(
    tx: &mut Tx<'_>,
    workspace: Id,
    batch: Id,
) -> Result<bool, ErrorCode> {
    Ok(records(tx, workspace, &[batch])
        .await?
        .iter()
        .any(|r| r.linked))
}
fn access(batch: &Batch) -> serde_json::Value {
    serde_json::json!({"refs":batch.refs,"minutes":batch.minutes,"target":batch.target,"issue":batch.issue})
}
fn key_card(batch: &Batch, requester: Id, recipient: Id) -> Card {
    let subject = object("request", batch.id);
    Card {
        id: batch.id,
        rev: batch.rev,
        kind: CardKind::Key,
        requester,
        recipient,
        summary: batch.reason.clone(),
        changes: vec![Change {
            subject: subject.clone(),
            field: "access".into(),
            before: None,
            after: Some(access(batch)),
        }],
        subject,
        target: Some(batch.target),
        expires_at: Some(batch.expires_at),
        waiting: None,
        url: format!("/requests/{}", batch.id),
    }
}

/// The card of a request for one recipient, live or as history.
///
/// Without a reader this is the complete card, as a commit frame keeps it.
async fn card(
    tx: &mut Tx<'_>,
    workspace: Id,
    reader: Option<&Viewer>,
    r: &Record,
    recipient: Id,
) -> Result<Card, ErrorCode> {
    let subject = r.subject();
    let change = |field: &str, after: serde_json::Value| Change {
        subject: subject.clone(),
        field: field.into(),
        before: None,
        after: Some(after),
    };
    let mut target = None;
    let full = match reader {
        Some(viewer) => r.full(tx, viewer).await?,
        None => true,
    };
    let (kind, summary, changes) = if !full {
        let (kind, summary) = match (r.kind, r.text("capability")) {
            (RequestKind::Handoff, Some(tag)) => (CardKind::Handoff, format!("Handoff for {tag}")),
            (RequestKind::Handoff, None) => (CardKind::Handoff, "Handoff".into()),
            (RequestKind::Takeover, _) => (CardKind::Takeover, "Takeover".into()),
            (RequestKind::Ask, _) => (CardKind::Question, "Question about a private issue".into()),
            _ => (CardKind::Approval, "Approval".into()),
        };
        (kind, summary, vec![])
    } else {
        match r.body()? {
            RequestBody::Ask {
                question,
                options,
                recommended,
                fallback,
            } => {
                let mut changes = vec![];
                if let Some(options) = options {
                    changes.push(change("options", json(&options)?));
                }
                for (field, text) in [("recommended", recommended), ("fallback", fallback)] {
                    changes.extend(text.map(|t| change(field, t.into())));
                }
                (CardKind::Question, question, changes)
            }
            RequestBody::Takeover {
                instruction,
                r#where,
                ..
            } => (
                CardKind::Takeover,
                instruction,
                vec![change("where", r#where.into())],
            ),
            RequestBody::Approval { changes } => {
                (CardKind::Approval, "Approve this change".into(), changes)
            }
            RequestBody::Handoff {
                need,
                reason,
                success,
                form,
                ..
            } => {
                let mut changes = vec![
                    change("reason", reason.into()),
                    change("success", success.into()),
                    change("form", json(&form)?),
                ];
                if let Some(claimant) = r.claimant {
                    changes.push(change("claimant", json(&claimant)?));
                }
                if let Some(wanted) = r.wanted()? {
                    let linked = match r.key_batch {
                        Some(id) => Some(batch(tx, workspace, id).await?),
                        None => None,
                    };
                    changes.push(change(
                        "access",
                        match &linked {
                            Some(b) => {
                                let mut value = access(b);
                                value["batch"] = json(&b.id)?;
                                value["state"] = json(&b.state)?;
                                value
                            }
                            None => json(&wanted)?,
                        },
                    ));
                    target = linked.map(|b| b.target);
                }
                (CardKind::Handoff, need, changes)
            }
            RequestBody::Key { batch_id } => {
                let mut b = batch(tx, workspace, batch_id).await?;
                if let Some(viewer) = reader {
                    b = masked(tx, viewer, b).await?;
                }
                return Ok(key_card(&b, r.requester, recipient));
            }
            RequestBody::Restricted { .. } => return Err(Unavailable),
        }
    };
    Ok(Card {
        id: r.id,
        rev: r.rev,
        kind,
        subject,
        requester: r.requester,
        recipient,
        summary,
        changes,
        target,
        expires_at: r.deadline,
        waiting: None,
        url: format!("/requests/{}", r.id),
    })
}

/// Whether an actor may read the metadata of a key.
fn key_member() -> &'static str {
    "SELECT s.current_version FROM key_collections c JOIN secrets s ON s.workspace_id=c.workspace_id AND s.collection_id=c.id
     WHERE c.workspace_id=$1 AND c.slug=$2 AND s.name=$3 AND c.archived_at IS NULL AND s.archived_at IS NULL
       AND ARRAY[$4,$5] <@ (c.owner_id||c.visible_to||c.writers||c.approvers)"
}
async fn key_version(
    tx: &mut Tx<'_>,
    r: &Record,
    workspace: Id,
    key: &KeyRef,
    locked: bool,
) -> Result<Option<i64>, ErrorCode> {
    let (slug, name) = key.r#ref.parts();
    let lock = if locked { " FOR SHARE OF c,s" } else { "" };
    sqlx::query_scalar(&format!("{}{lock}", key_member()))
        .bind(workspace)
        .bind(slug)
        .bind(name)
        .bind(r.requester)
        .bind(r.claimant.unwrap_or(r.requester))
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)
}

async fn result(tx: &mut Tx<'_>, viewer: &Viewer, r: &Record) -> Result<Outcome, ErrorCode> {
    if !r.full(tx, viewer).await? {
        return Ok(bare(r));
    }
    let mut out = whole_result(tx, viewer.workspace, r).await?;
    veil(tx, viewer, &mut out).await?;
    Ok(out)
}
fn bare(r: &Record) -> Outcome {
    Outcome {
        id: r.id,
        state: r.state,
        text: None,
        key_ref: None,
        evidence: None,
        one_use: None,
        unavailable: None,
        batch: None,
    }
}
/// Take out of an outcome what rests on a source this viewer may not read.
async fn veil(tx: &mut Tx<'_>, viewer: &Viewer, out: &mut Outcome) -> Result<(), ErrorCode> {
    redact(tx, viewer, &mut out.evidence).await?;
    if let Some(b) = out.batch.take() {
        out.batch = Some(masked(tx, viewer, b).await?);
    }
    Ok(())
}
async fn whole_result(tx: &mut Tx<'_>, workspace: Id, r: &Record) -> Result<Outcome, ErrorCode> {
    let mut out = bare(r);
    if r.kind == RequestKind::Key {
        out.batch = Some(batch(tx, workspace, r.id).await?);
        return Ok(out);
    }
    let field = |name: &str| r.outcome.as_ref().and_then(|o| o.get(name)).cloned();
    out.text = field("text").map(unjson).transpose()?;
    if out.text.is_none() && r.state == RequestState::Fallback {
        out.text = r.text("fallback").map(str::to_owned);
    }
    out.evidence = field("evidence").map(unjson).transpose()?;
    if r.state != RequestState::Revoked {
        out.one_use = field("one_use").map(unjson).transpose()?;
    }
    if let Some(key) = field("key_ref") {
        let key: KeyRef = unjson(key)?;
        if key_version(tx, r, workspace, &key, false).await? == Some(key.version.get()) {
            out.key_ref = Some(key);
        } else {
            out.unavailable = Some(true);
        }
    }
    Ok(out)
}
pub(crate) async fn outcome(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    request: Id,
) -> Result<Option<Outcome>, ErrorCode> {
    if !visible(tx, viewer, "request", request).await? {
        return Ok(None);
    }
    let r = one(tx, viewer.workspace, request).await?;
    Ok(Some(result(tx, viewer, &r).await?))
}

/// Whether this viewer currently reads more than the restricted stub.
pub(crate) async fn open_to(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    request: Id,
) -> Result<bool, ErrorCode> {
    match records(tx, viewer.workspace, &[request]).await?.pop() {
        Some(r) => r.full(tx, viewer).await,
        None => Ok(false),
    }
}
/// An earlier answer again. It stays as it was while the caller may read it, otherwise the caller
/// gets what is left for them now.
pub(crate) async fn replayed(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    mut saved: Request,
) -> Result<Request, ErrorCode> {
    if !open_to(tx, viewer, saved.id).await? {
        return answer(tx, viewer, saved.id).await;
    }
    if let Some(issue) = saved.issue
        && !visible(tx, viewer, "issue", issue).await?
    {
        saved.issue = None;
    }
    if let Some(done) = saved.outcome.take() {
        saved.outcome = Some(replayed_outcome(tx, viewer, done).await?);
    }
    Ok(saved)
}
pub(crate) async fn replayed_outcome(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    mut saved: Outcome,
) -> Result<Outcome, ErrorCode> {
    if !open_to(tx, viewer, saved.id).await? {
        return outcome(tx, viewer, saved.id).await?.ok_or(NotFound);
    }
    veil(tx, viewer, &mut saved).await?;
    Ok(saved)
}

/// A request as one commit left it, complete, with everybody who could know it and everybody who
/// could read its content back then. The latter must be in every one of the audiences.
pub(crate) struct Version {
    pub request: Request,
    pub known: Audience,
    pub read: Vec<Audience>,
}
pub(crate) async fn versions(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<Vec<Version>, ErrorCode> {
    let mut out = vec![];
    for r in records(tx, workspace, ids).await? {
        let mut known = r.audience();
        if r.stored == RequestState::Open && r.target.is_none() {
            known.actors.extend(eligible(tx, workspace, &r).await?);
        }
        let mut read = vec![r.involved()];
        if let Some(issue) = r.issue
            && r.kind != RequestKind::Key
        {
            read.push(crate::sync::audience_of(tx, workspace, &[object("issue", issue)]).await?);
        }
        out.push(Version {
            request: whole(tx, workspace, None, &r).await?,
            known,
            read,
        });
    }
    Ok(out)
}
/// That version for one reader who may know it. `read` says whether they could read it then. They
/// also have to be able to read it now.
pub(crate) async fn versioned(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    mut saved: Request,
    read: bool,
) -> Result<Request, ErrorCode> {
    if !read || !open_to(tx, viewer, saved.id).await? {
        let capability = match saved.body {
            RequestBody::Handoff { capability, .. } | RequestBody::Restricted { capability } => {
                capability
            }
            _ => None,
        };
        return Ok(Request {
            key_batch_id: None,
            snoozed_until: None,
            issue: None,
            body: RequestBody::Restricted { capability },
            card: None,
            outcome: None,
            ..saved
        });
    }
    if saved.card.as_ref().map(|c| c.recipient) != Some(viewer.actor) {
        saved.snoozed_until = None;
    }
    if let Some(issue) = saved.issue
        && !visible(tx, viewer, "issue", issue).await?
    {
        if saved.kind == RequestKind::Key
            && withheld(tx, viewer, "issue", issue).await?
            && let Some(card) = &mut saved.card
        {
            // The same words as in `masked`.
            card.summary = HIDDEN_REASON.into();
            for access in card.changes.iter_mut().filter_map(|c| c.after.as_mut()) {
                access["issue"] = serde_json::Value::Null;
            }
        }
        saved.issue = None;
    }
    if let Some(done) = &mut saved.outcome {
        veil(tx, viewer, done).await?;
    }
    Ok(saved)
}

async fn project(tx: &mut Tx<'_>, viewer: &Viewer, r: &Record) -> Result<Request, ErrorCode> {
    whole(tx, viewer.workspace, Some(viewer), r).await
}
/// Without a reader nothing is left out.
async fn whole(
    tx: &mut Tx<'_>,
    workspace: Id,
    reader: Option<&Viewer>,
    r: &Record,
) -> Result<Request, ErrorCode> {
    let full = match reader {
        Some(viewer) => r.full(tx, viewer).await?,
        None => true,
    };
    let issue = match (r.issue, reader) {
        (Some(id), Some(viewer)) if full && visible(tx, viewer, "issue", id).await? => Some(id),
        (id, None) => id,
        _ => None,
    };
    let recipient = r.recipient().filter(|_| full);
    Ok(Request {
        key_batch_id: r.key_batch.filter(|_| full),
        snoozed_until: r
            .snoozed_until
            .filter(|_| reader.is_none_or(|v| recipient == Some(v.actor))),
        id: r.id,
        rev: r.rev,
        kind: r.kind,
        state: r.state,
        from: r.requester,
        to: r.target,
        issue,
        deadline: r.deadline,
        body: if full {
            r.body()?
        } else {
            RequestBody::Restricted {
                capability: r.text("capability").map(str::to_owned),
            }
        },
        card: match recipient {
            Some(recipient) => Some(card(tx, workspace, reader, r, recipient).await?),
            None => None,
        },
        outcome: if full && !live(r.state) {
            Some(match reader {
                Some(viewer) => result(tx, viewer, r).await?,
                None => whole_result(tx, workspace, r).await?,
            })
        } else {
            None
        },
        url: format!("/requests/{}", r.id),
    })
}
pub(crate) async fn requests(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<Request>, ErrorCode> {
    let mut out = vec![];
    for r in records(tx, viewer.workspace, ids).await? {
        if visible(tx, viewer, "request", r.id).await? {
            out.push(project(tx, viewer, &r).await?);
        }
    }
    Ok(out)
}
async fn answer(tx: &mut Tx<'_>, viewer: &Viewer, id: Id) -> Result<Request, ErrorCode> {
    let r = one(tx, viewer.workspace, id).await?;
    project(tx, viewer, &r).await
}

/// Requests addressed to this session after its acknowledged position, latest first.
pub(crate) async fn unread(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    session: Option<Id>,
) -> Result<Vec<Id>, ErrorCode> {
    let found: Vec<String> = sqlx::query_scalar(
        "SELECT s->>'subject' FROM sync_log l,jsonb_array_elements(l.signals) s
         WHERE l.workspace_id=$1 AND l.sync_seq>COALESCE((SELECT max(acked_seq) FROM agent_sessions
                 WHERE workspace_id=$1 AND connection_id=$3 AND ($4::uuid IS NULL OR session_id=$4)),0)
           AND l.signals @> jsonb_build_array(jsonb_build_object('to',jsonb_build_array($2::text)))
           AND s->'to' ? $2::text AND COALESCE(s->>'connection',$3::text)=$3::text AND s->>'subject' LIKE 'request:%'
         GROUP BY 1 ORDER BY max(l.sync_seq) DESC,1 LIMIT 64",
    )
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.connection)
    .bind(session)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut out = vec![];
    for subject in found {
        if let Ref::Object { id, .. } = subject.parse()?
            && visible(tx, viewer, "request", id).await?
        {
            out.push(id);
        }
        if out.len() > 8 {
            break;
        }
    }
    Ok(out)
}

// ---- Lists ----

type Keyset = (Time, Id);

pub async fn inbox_list(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: InboxListInput,
) -> Result<InboxListOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let limit = page_size(input.limit)?;
    let resolved = input.resolved.unwrap_or(false);
    let cursors = Cursor::new(call.auth, &("inbox.list", "waiting", resolved))?;
    let after: Option<(i64, Time, Id)> = cursors.read(input.cursor.as_deref())?;
    let rows = sqlx::query(concat!(
        "WITH mine AS (
           SELECT r.*,",
        effective!(),
        " AS effective,",
        human_of!("r.workspace_id", "r.claimed_by"),
        " AS claimant_owner FROM requests r WHERE r.workspace_id=$1 AND r.archived_at IS NULL
         ), cards AS (
           SELECT 'request' AS source,m.id,m.created_at AS at,m.issue_id AS issue FROM mine m WHERE
             NOT (m.kind='key' AND EXISTS(SELECT FROM requests h WHERE h.workspace_id=$1 AND h.key_batch_id=m.id AND h.id<>m.id
                    AND h.kind='handoff' AND h.state IN ('open','pending_release')))
             AND (($3 AND (m.target_id=$2 OR $4 AND m.claimant_owner=$2))
               OR ((m.snoozed_until IS NULL OR m.snoozed_until<=clock_timestamp() OR $3) AND CASE m.kind
                 WHEN 'ask' THEN m.target_id=$2 AND m.effective IN ('pending','fallback')
                 WHEN 'takeover' THEN m.target_id=$2 AND m.effective='pending' AND EXISTS(SELECT FROM requests p
                    WHERE p.workspace_id=$1 AND p.id=m.parent_id AND p.state='released' AND p.deadline>clock_timestamp())
                 WHEN 'handoff' THEN m.effective='pending_release' AND $4 AND m.claimant_owner=$2
                   OR m.effective='open' AND (m.target_id=$2 OR m.target_id IS NULL AND m.requester_id<>$2 AND m.body->>'capability'=ANY($5))
                 ELSE m.target_id=$2 AND m.effective='pending' END))
           UNION ALL
           SELECT 'proposal',p.id,p.created_at,p.target_id FROM proposals p WHERE p.workspace_id=$1 AND p.reviewer_id=$2
             AND ($3 OR p.state='pending' AND p.expires_at>clock_timestamp())
           UNION ALL
           SELECT 'issue',i.id,i.expires_at-interval '24 hours',i.id FROM issues i
           WHERE i.workspace_id=$1 AND i.status='backlog' AND i.archived_at IS NULL
             AND i.expires_at>clock_timestamp() AND i.expires_at<=clock_timestamp()+interval '24 hours'
             AND (COALESCE(i.assignee_id,i.creator_id)=$2 OR $4 AND (SELECT a.owner_id FROM actors a
                    WHERE a.workspace_id=$1 AND a.id=COALESCE(i.assignee_id,i.creator_id))=$2)
           UNION ALL
           SELECT 'review',i.id,i.review_at,i.id FROM issues i
           WHERE i.workspace_id=$1 AND i.review_at IS NOT NULL AND i.archived_at IS NULL AND $4
             AND (i.scope='workspace' OR $10) AND ",
        issue_acceptor!(),
        "=$2
         ), counted AS (SELECT *,count(*) OVER () AS total,",
        // What holds up the most comes first.
        issues_waiting!("cards.issue"),
        " AS waiting FROM cards)
         SELECT * FROM counted WHERE $6::timestamptz IS NULL OR (waiting,at,id)<($9,$6,$7)
         ORDER BY waiting DESC,at DESC,id DESC LIMIT $8"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(resolved)
    .bind(viewer.human)
    .bind(&viewer.capabilities)
    .bind(after.map(|a| a.1))
    .bind(after.map(|a| a.2))
    .bind(limit + 1)
    .bind(after.map(|a| a.0))
    .bind(viewer.delegated)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut items: Vec<Card> = vec![];
    let mut last = None;
    for row in rows.iter().take(limit as usize) {
        let id: Id = row.get("id");
        let waiting: i64 = row.get("waiting");
        last = Some((waiting, row.get::<Time, _>("at"), id));
        let known = items.len();
        match row.get::<&str, _>("source") {
            "request" => {
                let r = one(tx, viewer.workspace, id).await?;
                items.push(card(tx, viewer.workspace, Some(&viewer), &r, viewer.actor).await?);
            }
            "proposal" => items.extend(
                crate::issues::proposals(tx, &viewer, &[id])
                    .await?
                    .iter()
                    .map(proposal_card)
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            "review" => items.extend(crate::issues::review_card(tx, &viewer, id).await?),
            _ => items.extend(
                crate::issues::issues(tx, &viewer, &[id])
                    .await?
                    .iter()
                    .map(|i| Card {
                        id: i.id,
                        rev: i.rev,
                        kind: CardKind::Decay,
                        subject: object("issue", i.id),
                        requester: i.creator,
                        recipient: viewer.actor,
                        summary: i.title.clone(),
                        changes: vec![Change {
                            subject: object("issue", i.id),
                            field: "status".into(),
                            before: Some("backlog".into()),
                            after: Some("canceled".into()),
                        }],
                        target: None,
                        expires_at: i.expires_at,
                        waiting: None,
                        url: format!("/issues/{}", Ref::Issue(i.number)),
                    }),
            ),
        }
        for card in &mut items[known..] {
            card.waiting = u32::try_from(waiting).ok().filter(|n| *n > 0);
        }
    }
    Ok(List {
        cursor: match last {
            Some(last) if rows.len() as i64 > limit => Some(cursors.write(&last)?),
            _ => None,
        },
        items,
        total_count: total(&rows)?,
    })
}
/// The frozen fields a reviewer decides about, exactly as submitted.
fn proposal_card(p: &Proposal) -> Result<Card, ErrorCode> {
    let (subject, summary, fields) = match &*p.input {
        TypedInput::IssueCreate(v) => (
            object("issue", v.id),
            v.fields.title.clone(),
            json(&v.fields)?,
        ),
        TypedInput::IssueUpdate(v) => (
            object("issue", v.id),
            "Suggested change".to_owned(),
            json(&v.patch)?,
        ),
        TypedInput::IssueTransition(v) => (
            object("issue", v.id),
            "Suggested to cancel".to_owned(),
            json(v)?,
        ),
        TypedInput::PageSave(v) => (object("page", v.id), v.title.clone(), json(v)?),
        TypedInput::ProjectSave(v) => (object("project", v.id), v.name.clone(), json(v)?),
        TypedInput::LabelSave(v) => (object("label", v.id), v.name.clone(), json(v)?),
    };
    let bookkeeping = ["id", "expected", "evidence", "mode"];
    Ok(Card {
        id: p.id,
        rev: p.rev,
        kind: CardKind::Proposal,
        requester: p.author,
        recipient: p.reviewer,
        summary,
        changes: fields
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(field, _)| !bookkeeping.contains(&field.as_str()))
            .map(|(field, value)| Change {
                subject: subject.clone(),
                field: field.clone(),
                before: None,
                after: Some(value.clone()),
            })
            .collect(),
        subject,
        target: None,
        expires_at: Some(p.expires_at),
        waiting: None,
        url: format!("/requests/{}", p.id),
    })
}

pub async fn request_list(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: RequestListInput,
) -> Result<RequestListOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let limit = page_size(input.limit)?;
    let available = input.available.unwrap_or(false);
    let cursors = Cursor::new(
        call.auth,
        &("request.list", input.id, input.state, available),
    )?;
    let after: Option<Keyset> = cursors.read(input.cursor.as_deref())?;
    let rows = sqlx::query(concat!(
        "WITH found AS (SELECT r.id,r.created_at,count(*) OVER () AS total FROM requests r
           WHERE r.workspace_id=$1 AND r.archived_at IS NULL AND ",
        request_visible!(),
        " AND ($5::uuid IS NULL OR r.id=$5) AND ($6::text IS NULL OR $6=",
        effective!(),
        ") AND (NOT $7 OR r.kind='handoff' AND r.state='open' AND r.deadline>clock_timestamp() AND r.requester_id<>$2
                AND (r.target_id=$2 OR r.target_id IS NULL AND r.body->>'capability'=ANY($8))))
         SELECT * FROM found WHERE $9::timestamptz IS NULL OR (created_at,id)<($9,$10)
         ORDER BY created_at DESC,id DESC LIMIT $11"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(input.id)
    .bind(input.state.as_ref().map(wire))
    .bind(available)
    .bind(&viewer.capabilities)
    .bind(after.map(|a| a.0))
    .bind(after.map(|a| a.1))
    .bind(limit + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let page: Vec<Keyset> = rows
        .iter()
        .take(limit as usize)
        .map(|r| (r.get("created_at"), r.get("id")))
        .collect();
    let ids: Vec<Id> = page.iter().map(|p| p.1).collect();
    Ok(List {
        cursor: match page.last() {
            Some(last) if rows.len() as i64 > limit => Some(cursors.write(last)?),
            _ => None,
        },
        items: requests(tx, &viewer, &ids).await?,
        total_count: total(&rows)?,
    })
}

// ---- Mutations ----

struct New {
    id: Id,
    kind: RequestKind,
    target: Option<Id>,
    issue: Option<Id>,
    parent: Option<Id>,
    body: serde_json::Value,
    deadline: Option<Time>,
}
async fn insert(
    tx: &mut Tx<'_>,
    by: impl Into<Origin>,
    new: New,
    state: RequestState,
) -> Result<Record, ErrorCode> {
    let by = by.into();
    sqlx::query(
        "INSERT INTO requests(workspace_id,id,created_at,kind,requester_id,requester_connection_id,target_id,issue_id,parent_id,state,body,deadline)
         VALUES($1,$2,clock_timestamp(),$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(by.workspace)
    .bind(new.id)
    .bind(wire(&new.kind))
    .bind(by.actor)
    .bind(by.connection)
    .bind(new.target)
    .bind(new.issue)
    .bind(new.parent)
    .bind(wire(&state))
    .bind(new.body)
    .bind(new.deadline)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    one(tx, by.workspace, new.id).await
}
/// Write the mutable columns as one new revision.
async fn save(tx: &mut Tx<'_>, workspace: Id, r: &Record) -> Result<Record, ErrorCode> {
    let done = sqlx::query(
        "UPDATE requests SET state=$3,claimed_by=$4,claimant_connection_id=$5,body=$6,outcome=$7,key_batch_id=$8,
           snoozed_until=$9,rev=rev+1,updated_at=clock_timestamp() WHERE workspace_id=$1 AND id=$2 AND rev=$10",
    )
    .bind(workspace)
    .bind(r.id)
    .bind(wire(&r.state))
    .bind(r.claimant)
    .bind(r.claimant_connection)
    .bind(&r.body)
    .bind(&r.outcome)
    .bind(r.key_batch)
    .bind(r.snoozed_until)
    .bind(r.rev.get())
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    if done.rows_affected() != 1 {
        return Err(StaleRevision);
    }
    one(tx, workspace, r.id).await
}
/// Audit the state change. Texts stay in the request, where the reader's rights are checked.
fn moved(
    frame: &mut Frame,
    op: &str,
    before: Option<RequestState>,
    r: &Record,
    mut more: Vec<Change>,
) -> Result<Id, ErrorCode> {
    let subject = r.subject();
    if before != Some(r.state) {
        more.insert(
            0,
            Change {
                subject: subject.clone(),
                field: "state".into(),
                before: before.as_ref().map(json).transpose()?,
                after: Some(json(&r.state)?),
            },
        );
    }
    let event = frame.event(op, vec![subject], more, false, r.audience());
    frame.upsert("request", r.id, r.rev);
    Ok(event)
}
async fn message(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    request: Id,
    reply: serde_json::Value,
    evidence: Option<&Proof>,
    key: Option<&KeyRef>,
) -> Result<(), ErrorCode> {
    let seq = crate::sync::pending_seq(tx, viewer.workspace).await?;
    sqlx::query(
        "INSERT INTO request_messages(workspace_id,request_id,author_id,reply,evidence,key_ref,sync_seq) VALUES($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(viewer.workspace)
    .bind(request)
    .bind(viewer.actor)
    .bind(reply)
    .bind(evidence.map(json).transpose()?)
    .bind(key.map(json).transpose()?)
    .bind(seq.get())
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}
/// Installations whose actor could claim an open handoff.
async fn eligible(tx: &mut Tx<'_>, workspace: Id, r: &Record) -> Result<Vec<Id>, ErrorCode> {
    if let Some(target) = r.target {
        return Ok(vec![target]);
    }
    sqlx::query_scalar(
        "SELECT a.id FROM actors a LEFT JOIN actors o ON o.workspace_id=a.workspace_id AND o.id=a.owner_id
         WHERE a.workspace_id=$1 AND a.enabled AND a.archived_at IS NULL AND a.id<>$2 AND $3=ANY(a.capabilities)
           AND (a.kind='human' OR o.enabled) ORDER BY a.id",
    )
    .bind(workspace)
    .bind(r.requester)
    .bind(r.text("capability"))
    .fetch_all(&mut **tx)
    .await
    .map_err(db)
}

/// End what hangs on a request that is over: open children, undecided keys and, when the work was
/// stopped, access that was already granted.
async fn close(
    tx: &mut Tx<'_>,
    workspace: Id,
    frame: &mut Frame,
    event: Id,
    r: &Record,
    revoke: bool,
) -> Result<(), ErrorCode> {
    let children: Vec<(Id, i64, Id)> = sqlx::query_as(
        "UPDATE requests SET state='withdrawn',rev=rev+1,updated_at=clock_timestamp()
         WHERE workspace_id=$1 AND parent_id=$2 AND state='pending' RETURNING id,rev,target_id",
    )
    .bind(workspace)
    .bind(r.id)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for (id, rev, target) in children {
        frame.upsert("request", id, Rev::new(rev)?);
        frame.signal(
            event,
            SignalKind::Outcome,
            object("request", id),
            None,
            vec![target],
            None,
        );
    }
    if let Some(batch) = r.key_batch {
        end_batch(tx, workspace, frame, event, batch, revoke).await?;
    }
    Ok(())
}
async fn end_batch(
    tx: &mut Tx<'_>,
    workspace: Id,
    frame: &mut Frame,
    event: Id,
    batch: Id,
    revoke: bool,
) -> Result<(), ErrorCode> {
    let ended = sqlx::query(
        "UPDATE key_batches SET state='revoked',rev=rev+1,updated_at=clock_timestamp()
         WHERE workspace_id=$1 AND id=$2 AND (state='pending' OR $3 AND state='approved')",
    )
    .bind(workspace)
    .bind(batch)
    .bind(revoke)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    if ended.rows_affected() == 1 {
        // The request revision stays in lockstep with the batch it carries.
        let rev: Option<i64> = sqlx::query_scalar(
            "UPDATE requests SET state=CASE state WHEN 'approved' THEN 'revoked' ELSE 'withdrawn' END,rev=rev+1,updated_at=clock_timestamp()
             WHERE workspace_id=$1 AND id=$2 AND state IN ('pending','approved') RETURNING rev",
        )
        .bind(workspace)
        .bind(batch)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?;
        if let Some(rev) = rev {
            frame.upsert("request", batch, Rev::new(rev)?);
        }
    }
    if revoke {
        let leases: Vec<(Id, Id)> = sqlx::query_as(
            "UPDATE key_leases SET state='revoked',revoked_at=clock_timestamp(),rev=rev+1,updated_at=clock_timestamp()
             WHERE workspace_id=$1 AND batch_id=$2 AND state='active' AND revoked_at IS NULL RETURNING target_actor_id,target_connection_id",
        )
        .bind(workspace)
        .bind(batch)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
        for (actor, connection) in leases {
            frame.signal(
                event,
                SignalKind::Lease,
                object("request", batch),
                None,
                vec![actor],
                Some(connection),
            );
        }
    }
    Ok(())
}

pub async fn request_ask(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: RequestAskInput,
) -> Result<RequestAskOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let options = input.options.as_deref().unwrap_or_default();
    if input.question.trim().is_empty()
        || options.iter().any(|o| o.trim().is_empty())
        || input
            .recommended
            .as_ref()
            .is_some_and(|r| !options.contains(r))
        || input.fallback.as_ref().is_some_and(|f| f.trim().is_empty())
    {
        return Err(InvalidInput);
    }
    let to = person(tx, viewer.workspace, input.to).await?;
    let mut shared = false;
    if let Some(issue) = input.issue {
        resolve(tx, &viewer, &object("issue", issue)).await?;
        shared = crate::issues::shared(tx, viewer.workspace, issue).await?;
        if !actor_sees_issue(tx, viewer.workspace, to.id, issue).await? {
            return Err(Forbidden);
        }
    }
    let ctx = machine::Ctx {
        target_human: to.human,
        ..context(viewer.context(now(tx).await?, true, Rev::ZERO, Rev::ZERO))
    };
    let event = machine::Event::Open {
        kind: RequestKind::Ask,
        target: Some(to.id),
        deadline: Some(input.deadline),
        fallback: input.fallback.is_some(),
        form: None,
    };
    let (next, _) = machine::step(None, event, ctx)?;
    let body = RequestBody::Ask {
        question: input.question,
        options: input.options,
        recommended: input.recommended,
        fallback: input.fallback,
    };
    let mut body = json(&body)?;
    if shared {
        body[SHARED] = true.into();
    }
    let new = New {
        id: input.id,
        kind: next.kind,
        target: next.target,
        issue: input.issue,
        parent: None,
        body,
        deadline: next.deadline,
    };
    let r = insert(tx, &viewer, new, next.state).await?;
    opened(tx, call.auth, "request.ask", &r, to.id).await?;
    project(tx, &viewer, &r).await
}
/// A question that the server has itself. It stands under the person who answers it, because nobody
/// else asked. `options` are what each one means and what it says. Without an answer the last holds.
/// `names` are the records it is about.
pub(crate) async fn ask_owner(
    tx: &mut Tx<'_>,
    by: Origin,
    question: String,
    options: [(&str, &str); 2],
    names: &[Id],
    deadline: Time,
) -> Result<Id, ErrorCode> {
    let body = RequestBody::Ask {
        question,
        options: Some(options.map(|o| o.1.to_owned()).to_vec()),
        recommended: None,
        fallback: Some(options[1].1.into()),
    };
    let mut body = json(&body)?;
    body[MEANS] = json(&options.map(|o| o.0))?;
    body[NAMES] = json(&names)?;
    let new = New {
        id: Id::new_v4(),
        kind: RequestKind::Ask,
        target: Some(by.actor),
        issue: None,
        parent: None,
        body,
        deadline: Some(deadline),
    };
    let r = insert(tx, by, new, RequestState::Pending).await?;
    opened(tx, by, "sweep.ask", &r, by.actor).await?;
    Ok(r.id)
}
/// Where a question of the server stands.
pub(crate) struct Asked {
    pub open: bool,
    /// The person it went to. Nobody else can answer it.
    pub to: Option<Id>,
    /// What the chosen option means. None while it is open, and for an answer in other words.
    pub choice: Option<String>,
    pub names: Vec<Id>,
    pub at: Time,
}
pub(crate) async fn asked(tx: &mut Tx<'_>, workspace: Id, id: Id) -> Result<Asked, ErrorCode> {
    let r = one(tx, workspace, id).await?;
    let list = |field: &str| r.body[field].as_array().cloned().unwrap_or_default();
    let said = r.outcome.as_ref().map(|o| &o["text"]);
    let chosen = list("options").iter().position(|o| Some(o) == said);
    let at = "SELECT updated_at FROM requests WHERE workspace_id=$1 AND id=$2";
    Ok(Asked {
        open: r.stored == RequestState::Pending,
        to: r.target,
        choice: chosen.and_then(|n| Some(list(MEANS).get(n)?.as_str()?.to_owned())),
        names: list(NAMES)
            .into_iter()
            .map(unjson)
            .collect::<Result<_, _>>()?,
        at: sqlx::query_scalar(at)
            .bind(workspace)
            .bind(id)
            .fetch_one(&mut **tx)
            .await
            .map_err(db)?,
    })
}
/// Take back an open question of the server.
pub(crate) async fn unask(tx: &mut Tx<'_>, workspace: Id, id: Id) -> Result<(), ErrorCode> {
    let mut r = one(tx, workspace, id).await?;
    let before = r.stored;
    r.state = RequestState::Withdrawn;
    let r = save(tx, workspace, &r).await?;
    let mut frame = Frame::default();
    moved(&mut frame, "sweep.request", Some(before), &r, vec![])?;
    let origin = Origin {
        workspace,
        actor: r.requester,
        connection: None,
    };
    frame.stage(tx, origin).await
}
/// Address a fresh card to one person.
async fn opened(
    tx: &mut Tx<'_>,
    by: impl Into<Origin>,
    op: &str,
    r: &Record,
    recipient: Id,
) -> Result<(), ErrorCode> {
    let mut frame = Frame::default();
    let event = moved(&mut frame, op, None, r, vec![])?;
    frame.signal(
        event,
        SignalKind::Approval,
        r.subject(),
        None,
        vec![recipient],
        None,
    );
    frame.stage(tx, by).await
}

/// Ask for the keys of a handoff in the requester's name, bound to one installation.
async fn request_keys(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    r: &Record,
    wanted: &HandoffKeyBatch,
    target: Target,
) -> Result<Batch, ErrorCode> {
    let root = call.core.root.as_ref().ok_or(Unavailable)?;
    let requester = AuthContext {
        workspace: call.auth.workspace,
        actor: r.requester,
        connection: r.requester_connection.ok_or(TargetMismatch)?,
        private: false,
    };
    let key = format!(
        "handoff:{}:{}:{}:{}",
        r.id,
        r.rev,
        u16::from(wanted.minutes),
        target.connection
    );
    let input = KeyRequestInput {
        refs: wanted.refs.clone(),
        target,
        minutes: wanted.minutes,
        reason: r.text("reason").unwrap_or_default().to_owned(),
        issue: r.issue,
    };
    zack_vault::leases::request(tx, root, requester, &key, input).await
}

pub async fn request_handoff(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: RequestHandoffInput,
) -> Result<RequestHandoffOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    if [&input.domain, &input.need, &input.reason, &input.success]
        .iter()
        .any(|t| t.trim().is_empty())
        || input
            .capability
            .as_ref()
            .is_some_and(|c| c.trim().is_empty())
        || input.target == Some(viewer.actor)
    {
        return Err(InvalidInput);
    }
    if let Some(target) = input.target {
        let target = person(tx, viewer.workspace, target).await?;
        if let Some(tag) = &input.capability
            && !target.capabilities.contains(tag)
        {
            return Err(InvalidInput);
        }
    }
    if let Some(issue) = input.issue {
        resolve(tx, &viewer, &object("issue", issue)).await?;
    }
    let ctx = machine::Ctx {
        has_capability: input.capability.is_some(),
        ..context(viewer.context(now(tx).await?, true, Rev::ZERO, Rev::ZERO))
    };
    let event = machine::Event::Open {
        kind: RequestKind::Handoff,
        target: input.target,
        deadline: Some(input.deadline),
        fallback: false,
        form: Some(input.form),
    };
    let (next, _) = machine::step(None, event, ctx)?;
    let mut body = json(&RequestBody::Handoff {
        target: input.target,
        capability: input.capability,
        domain: input.domain,
        need: input.need,
        reason: input.reason,
        success: input.success,
        form: input.form,
    })?;
    if let Some(wanted) = &input.key_batch {
        if call.core.root.is_none() {
            return Err(Unavailable);
        }
        body[WANTED] = json(wanted)?;
    }
    let new = New {
        id: input.id,
        kind: next.kind,
        target: next.target,
        issue: input.issue,
        parent: None,
        body,
        deadline: next.deadline,
    };
    let mut r = insert(tx, &viewer, new, next.state).await?;
    let addressed = eligible(tx, viewer.workspace, &r).await?;
    if let Some(wanted) = &input.key_batch {
        // The likely installation shows the approver a real target. A claim from elsewhere replaces it.
        let likely: Option<(Id, Id)> = sqlx::query_as(
            "SELECT c.actor_id,c.id FROM connections c WHERE c.workspace_id=$1 AND c.actor_id=ANY($2)
               AND c.revoked_at IS NULL AND c.archived_at IS NULL
             ORDER BY (SELECT max(s.last_seen) FROM agent_sessions s WHERE s.workspace_id=c.workspace_id AND s.connection_id=c.id)
               DESC NULLS LAST,c.created_at DESC,c.id LIMIT 1",
        )
        .bind(viewer.workspace)
        .bind(&addressed)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?;
        if let Some((actor, connection)) = likely {
            let linked = request_keys(tx, call, &r, wanted, Target { actor, connection }).await?;
            sqlx::query("UPDATE requests SET key_batch_id=$3 WHERE workspace_id=$1 AND id=$2")
                .bind(viewer.workspace)
                .bind(r.id)
                .bind(linked.id)
                .execute(&mut **tx)
                .await
                .map_err(db)?;
            r = one(tx, viewer.workspace, r.id).await?;
        }
    }
    let mut frame = Frame::default();
    let event = moved(&mut frame, "request.handoff", None, &r, vec![])?;
    if let Some(batch) = r.key_batch {
        frame.upsert("request", batch, Rev::from(1));
    }
    frame.signal(
        event,
        SignalKind::Handoff,
        r.subject(),
        None,
        addressed,
        None,
    );
    frame.stage(tx, call.auth).await?;
    project(tx, &viewer, &r).await
}

pub async fn request_claim(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: RequestClaimInput,
) -> Result<RequestClaimOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let mut r = lock(tx, &viewer, input.id).await?;
    let before = r.state;
    let wanted = r.wanted()?;
    let mut ctx = r.context(&viewer, now(tx).await?, input.expected);
    ctx.eligible = viewer.actor != r.requester
        && r.text("capability")
            .is_none_or(|tag| viewer.capabilities.iter().any(|c| c == tag));
    // Release without a card needs the receiving owner's standing word. Keys always get a card.
    ctx.auto_release = wanted.is_none()
        && (viewer.human
            || r.requester == viewer.owner
            || r.requester_owner == viewer.owner && viewer.granted("auto_release"));
    let (next, _) = machine::step(Some(r.machine()?), machine::Event::Claim, ctx)?;
    let addressed = eligible(tx, viewer.workspace, &r).await?;
    r.state = next.state;
    r.claimant = next.claimant;
    r.claimant_connection = Some(viewer.connection);
    r.snoozed_until = None;
    let released = r.state == RequestState::Released;
    if released {
        // A claim that needs no card is the release itself.
        r.decidable(tx, &viewer).await?;
        r.body[RELEASED] = true.into();
    }

    let mut frame = Frame::default();
    let here = Target {
        actor: viewer.actor,
        connection: viewer.connection,
    };
    let mut replaced = None;
    if let Some(wanted) = &wanted {
        let linked = match r.key_batch {
            Some(id) => Some(batch(tx, viewer.workspace, id).await?),
            None => None,
        };
        let fits = |b: &Batch| b.target == here && b.state == BatchState::Pending;
        if !linked.as_ref().is_some_and(fits) {
            replaced = r.key_batch.take();
            // A key that moved on must not block the work. The card then offers release without it.
            r.key_batch = match request_keys(tx, call, &r, wanted, here).await {
                Ok(b) => Some(b.id),
                Err(KeyChanged | NotFound | Forbidden | TargetMismatch) => None,
                Err(e) => return Err(e),
            };
        }
    }
    let r = save(tx, viewer.workspace, &r).await?;
    let claimant = Change {
        subject: r.subject(),
        field: "claimant".into(),
        before: None,
        after: Some(json(&viewer.actor)?),
    };
    let event = moved(
        &mut frame,
        "request.claim",
        Some(before),
        &r,
        vec![claimant],
    )?;
    if let Some(old) = replaced {
        end_batch(tx, viewer.workspace, &mut frame, event, old, false).await?;
    }
    if let Some(batch) = r.key_batch {
        frame.upsert("request", batch, Rev::from(1));
    }
    let others: Vec<Id> = addressed
        .into_iter()
        .filter(|a| *a != viewer.actor)
        .collect();
    if !others.is_empty() {
        frame.remove("request", r.id, r.rev, Audience::actors(others));
    }
    let owner = r.claimant_owner.ok_or(Unavailable)?;
    if !released {
        frame.signal(
            event,
            SignalKind::Approval,
            r.subject(),
            None,
            vec![owner],
            None,
        );
    }
    frame.stage(tx, call.auth).await?;
    project(tx, &viewer, &r).await
}

async fn parent_released(tx: &mut Tx<'_>, workspace: Id, r: &Record) -> Result<bool, ErrorCode> {
    Ok(match r.parent {
        Some(parent) => one(tx, workspace, parent).await?.state == RequestState::Released,
        None => false,
    })
}

pub async fn request_answer(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: RequestAnswerInput,
) -> Result<RequestAnswerOutput, ErrorCode> {
    use machine::Event;
    let viewer = Viewer::load(tx, call.auth).await?;
    let mut r = lock(tx, &viewer, input.id).await?;
    r.decidable(tx, &viewer).await?;
    let time = now(tx).await?;
    if let Reply::Snooze { until } = input.reply {
        return snooze(tx, call, &viewer, r, input.expected, time, until).await;
    }
    let before = r.state;
    let reply = json(&input.reply)?;
    let mut ctx = r.context(&viewer, time, input.expected);
    ctx.parent_released = parent_released(tx, viewer.workspace, &r).await?;
    let event = match &input.reply {
        Reply::Progress { text } | Reply::Answer { text } if text.trim().is_empty() => {
            return Err(InvalidInput);
        }
        Reply::Progress { .. } => Event::Progress,
        Reply::Answer { .. } => Event::Answer,
        Reply::Approve {} => Event::Approve,
        Reply::Reject {} => Event::Reject,
        Reply::ReleaseWithKey { .. } | Reply::ReleaseWithoutKey => {
            if r.kind != RequestKind::Handoff {
                return Err(InvalidTransition);
            }
            Event::Approve
        }
        Reply::Snooze { .. } => return Err(InvalidInput),
    };
    // Only key.grant decides about keys.
    if r.kind == RequestKind::Key {
        return Err(InvalidTransition);
    }
    let (next, _) = machine::step(Some(r.machine()?), event, ctx)?;
    r.state = next.state;
    r.snoozed_until = None;
    let released = before != RequestState::Released && r.state == RequestState::Released;
    if released {
        r.body[RELEASED] = true.into();
    }
    if let Reply::Answer { text } = &input.reply {
        r.outcome = Some(serde_json::json!({ "text": text }));
    }

    let mut frame = Frame::default();
    let mut replaced = None;
    let mut granted = None;
    if let Reply::ReleaseWithKey { minutes } = &input.reply {
        let mut wanted = r.wanted()?.ok_or(InvalidInput)?;
        let root = call.core.root.as_ref().ok_or(Unavailable)?;
        let target = Target {
            actor: r.claimant.ok_or(InvalidTransition)?,
            connection: r.claimant_connection.ok_or(TargetMismatch)?,
        };
        let mut linked = match r.key_batch {
            Some(id) => Some(batch(tx, viewer.workspace, id).await?),
            None => None,
        };
        match linked.as_ref().map(|b| b.state) {
            None | Some(BatchState::Pending) => {}
            Some(BatchState::Expired) => return Err(Expired),
            Some(_) => return Err(KeyChanged),
        }
        let minutes = minutes.unwrap_or(match &linked {
            Some(b) => b.minutes,
            None => wanted.minutes,
        });
        // Another duration is another payload, so it replaces the batch before the grant.
        if linked.as_ref().is_none_or(|b| b.minutes != minutes) {
            replaced = linked.take().map(|b| b.id);
            wanted.minutes = minutes;
        }
        let b = match linked {
            Some(b) => b,
            None => request_keys(tx, call, &r, &wanted, target).await?,
        };
        if b.target != target {
            return Err(TargetMismatch);
        }
        let grant = KeyGrantInput {
            id: b.id,
            expected: b.rev,
            decision: Review::Approve,
            target,
            minutes,
        };
        let b = zack_vault::leases::grant(tx, root, call.auth, grant).await?;
        r.key_batch = Some(b.id);
        granted = Some(b);
    }

    let r = save(tx, viewer.workspace, &r).await?;
    message(tx, &viewer, r.id, reply, None, None).await?;
    let event = moved(&mut frame, "request.answer", Some(before), &r, vec![])?;
    if let Some(old) = replaced {
        end_batch(tx, viewer.workspace, &mut frame, event, old, false).await?;
    }
    if let Some(b) = &granted {
        batch_changed(tx, viewer.workspace, &mut frame, "key.grant", b).await?;
    }
    match &input.reply {
        Reply::ReleaseWithoutKey => {
            if let Some(b) = r.key_batch {
                end_batch(tx, viewer.workspace, &mut frame, event, b, false).await?;
            }
        }
        // The keys were not part of this decision and now ask for their own.
        Reply::Approve {} if released => {
            if let Some(id) = r.key_batch {
                let b = batch(tx, viewer.workspace, id).await?;
                if b.state == BatchState::Pending {
                    batch_changed(tx, viewer.workspace, &mut frame, "key.request", &b).await?;
                }
            }
        }
        Reply::Reject {} => close(tx, viewer.workspace, &mut frame, event, &r, false).await?,
        Reply::Answer { text } => {
            if let (Some(issue), Some(question)) = (r.issue, r.text("question")) {
                let shared = r.body[SHARED] == true;
                let said = (question, text.as_str());
                crate::issues::leave_answer(tx, call, &mut frame, issue, r.id, shared, said)
                    .await?;
            }
        }
        _ => {}
    }
    if released {
        let claimant = r.claimant.ok_or(Unavailable)?;
        frame.signal(
            event,
            SignalKind::Handoff,
            r.subject(),
            None,
            vec![claimant],
            None,
        );
    } else {
        let (kind, text) = match input.reply {
            Reply::Progress { text } => (SignalKind::Progress, Some(text)),
            Reply::Answer { text } => (SignalKind::Answer, Some(text)),
            _ => (SignalKind::Outcome, None),
        };
        let mut to = vec![r.requester];
        if r.kind == RequestKind::Handoff && r.state == RequestState::Rejected {
            to.extend(r.claimant);
        }
        frame.signal(event, kind, r.subject(), text, to, None);
    }
    frame.stage(tx, call.auth).await?;
    project(tx, &viewer, &r).await
}
async fn snooze(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    viewer: &Viewer,
    mut r: Record,
    expected: Rev,
    time: Time,
    until: Time,
) -> Result<Request, ErrorCode> {
    if expected != r.rev {
        return Err(StaleRevision);
    }
    if !live(r.state) && r.state != RequestState::Fallback {
        return Err(InvalidTransition);
    }
    if r.recipient() != Some(viewer.actor) {
        return Err(Forbidden);
    }
    if until <= time {
        return Err(InvalidInput);
    }
    // Sleeping on a question may not turn an unswept fallback into a stored one.
    r.state = r.stored;
    r.snoozed_until = Some(until);
    let saved = save(tx, viewer.workspace, &r).await?;
    if r.kind == RequestKind::Key {
        sqlx::query("UPDATE key_batches SET rev=$3 WHERE workspace_id=$1 AND id=$2")
            .bind(viewer.workspace)
            .bind(r.id)
            .bind(saved.rev.get())
            .execute(&mut **tx)
            .await
            .map_err(db)?;
    }
    let change = Change {
        subject: saved.subject(),
        field: "snoozed_until".into(),
        before: None,
        after: Some(json(&until)?),
    };
    let mut frame = Frame::default();
    frame.event(
        "request.answer",
        vec![saved.subject()],
        vec![change],
        false,
        Audience::actors([viewer.actor]),
    );
    frame.upsert("request", saved.id, saved.rev);
    frame.stage(tx, call.auth).await?;
    project(tx, viewer, &saved).await
}

async fn pending_child(tx: &mut Tx<'_>, workspace: Id, parent: Id) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM requests WHERE workspace_id=$1 AND parent_id=$2 AND state='pending')",
    )
    .bind(workspace)
    .bind(parent)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

pub async fn request_takeover(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: RequestTakeoverInput,
) -> Result<RequestTakeoverOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    if input.instruction.trim().is_empty()
        || input.r#where.trim().is_empty()
        || input.id == input.parent
    {
        return Err(InvalidInput);
    }
    let parent = lock(tx, &viewer, input.parent).await?;
    let time = now(tx).await?;
    let mut ctx = parent.context(&viewer, time, parent.rev);
    ctx.pending_child = pending_child(tx, viewer.workspace, parent.id).await?;
    machine::step(Some(parent.machine()?), machine::Event::Takeover, ctx)?;
    let ctx = machine::Ctx {
        target_human: true,
        parent_released: true,
        ..context(viewer.context(time, true, Rev::ZERO, Rev::ZERO))
    };
    let event = machine::Event::Open {
        kind: RequestKind::Takeover,
        target: Some(viewer.owner),
        deadline: None,
        fallback: false,
        form: None,
    };
    let (next, _) = machine::step(None, event, ctx)?;
    let body = RequestBody::Takeover {
        parent: parent.id,
        instruction: input.instruction,
        r#where: input.r#where,
    };
    let new = New {
        id: input.id,
        kind: next.kind,
        target: next.target,
        issue: parent.issue,
        parent: Some(parent.id),
        body: json(&body)?,
        deadline: None,
    };
    let r = insert(tx, &viewer, new, next.state).await?;
    opened(tx, call.auth, "request.takeover", &r, viewer.owner).await?;
    project(tx, &viewer, &r).await
}

pub async fn request_deliver(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    mut input: RequestDeliverInput,
) -> Result<RequestDeliverOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let mut r = lock(tx, &viewer, input.id).await?;
    let before = r.state;
    // Work on a private issue may prove itself with that issue.
    let private = match r.issue {
        Some(id) => crate::issues::issues(tx, &viewer, &[id])
            .await?
            .iter()
            .any(|i| i.scope == Some(Scope::Private)),
        None => false,
    };
    let mut ctx = r.context(&viewer, now(tx).await?, input.expected);
    ctx.pending_child = pending_child(tx, viewer.workspace, r.id).await?;
    ctx.proof_valid =
        check_proof(tx, &viewer, Some(&mut input.evidence), private).await? == Some(true);
    // The proof is for whoever asked, or the person behind them. Another request they may not read
    // tells them nothing.
    if let Ref::Object { kind, id } = &input.evidence.source_ref
        && kind == "request"
        && *id != r.id
    {
        let asked = Viewer {
            actor: r.requester,
            owner: accountable(tx, viewer.workspace, r.requester).await?,
            delegated: true,
            ..viewer.clone()
        };
        ctx.proof_valid &= !concealed(tx, &asked, &input.evidence.source_ref).await?;
    }
    let form = match input.result {
        Delivery::Text { .. } => Form::Text,
        Delivery::Credential { .. } => Form::Credential,
    };
    let state = r.machine()?;
    // Name the missing proof before the state machine calls it an illegal move.
    if r.stored == RequestState::Released && r.claimant == Some(viewer.actor) && !ctx.proof_valid {
        return Err(InvalidInput);
    }
    let (next, _) = machine::step(Some(state), machine::Event::Deliver(form), ctx)?;
    let mut saved = serde_json::json!({ "evidence": input.evidence });
    let mut key = None;
    let reply = match input.result {
        Delivery::Text { text, key_ref } => {
            if text.trim().is_empty() {
                return Err(InvalidInput);
            }
            if let Some(k) = &key_ref {
                match key_version(tx, &r, viewer.workspace, k, true).await? {
                    None => return Err(NotFound),
                    Some(v) if v != k.version.get() => return Err(KeyChanged),
                    Some(_) => saved["key_ref"] = json(k)?,
                }
            }
            saved["text"] = text.as_str().into();
            key = key_ref;
            serde_json::json!({"type":"text","text":text})
        }
        Delivery::Credential { value } => {
            let root = call.core.root.as_ref().ok_or(Unavailable)?;
            let one_use = zack_vault::one_use::store_one_use(
                tx,
                root,
                call.auth,
                r.id,
                r.requester_connection.ok_or(TargetMismatch)?,
                value,
                r.deadline.ok_or(Unavailable)?,
            )
            .await?;
            saved["one_use"] = json(&one_use)?;
            serde_json::json!({"type":"credential"})
        }
    };
    r.state = next.state;
    r.outcome = Some(saved);
    let r = save(tx, viewer.workspace, &r).await?;
    message(
        tx,
        &viewer,
        r.id,
        reply,
        Some(&input.evidence),
        key.as_ref(),
    )
    .await?;
    let mut frame = Frame::default();
    let event = moved(&mut frame, "request.deliver", Some(before), &r, vec![])?;
    close(tx, viewer.workspace, &mut frame, event, &r, false).await?;
    frame.signal(
        event,
        SignalKind::Outcome,
        r.subject(),
        None,
        vec![r.requester],
        None,
    );
    frame.stage(tx, call.auth).await?;
    result(tx, &viewer, &r).await
}

pub async fn request_stop(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: RequestStopInput,
) -> Result<RequestStopOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    if input.reason.trim().is_empty() {
        return Err(InvalidInput);
    }
    let mut r = lock(tx, &viewer, input.id).await?;
    let before = r.state;
    let ctx = r.context(&viewer, now(tx).await?, input.expected);
    let (next, _) = machine::step(Some(r.machine()?), machine::Event::Stop, ctx)?;
    r.state = next.state;
    r.snoozed_until = None;
    let r = save(tx, viewer.workspace, &r).await?;
    if r.state == RequestState::Revoked {
        sqlx::query(
            "UPDATE one_use_secrets SET revoked_at=clock_timestamp(),updated_at=clock_timestamp(),rev=rev+1,wrapped_dek=NULL,ciphertext=NULL
             WHERE workspace_id=$1 AND request_id=$2 AND consumed_at IS NULL AND revoked_at IS NULL",
        )
        .bind(viewer.workspace)
        .bind(r.id)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    }
    let mut frame = Frame::default();
    let reason = Change {
        subject: r.subject(),
        field: "reason".into(),
        before: None,
        after: Some(input.reason.into()),
    };
    let event = moved(&mut frame, "request.stop", Some(before), &r, vec![reason])?;
    close(tx, viewer.workspace, &mut frame, event, &r, true).await?;
    let told: Vec<Id> = [Some(r.requester), r.target, r.claimant]
        .into_iter()
        .flatten()
        .filter(|a| *a != viewer.actor)
        .collect();
    frame.signal(event, SignalKind::Outcome, r.subject(), None, told, None);
    frame.stage(tx, call.auth).await?;
    answer(tx, &viewer, r.id).await
}

/// Close one overdue request under the workspace lock. Returns false when nothing was due.
pub(crate) async fn sweep(
    tx: &mut Tx<'_>,
    workspace: Id,
    id: Id,
    time: Time,
) -> Result<bool, ErrorCode> {
    let mut r = one(tx, workspace, id).await?;
    let before = r.stored;
    let system = fsm::Context {
        now: time,
        actor: r.requester,
        human: false,
        authorized: true,
        expected: r.rev,
        current: r.rev,
    };
    let state = machine::State {
        state: r.stored,
        ..r.machine()?
    };
    let next = match machine::step(Some(state), machine::Event::Sweep, context(system)) {
        Ok((next, _)) => next,
        Err(InvalidTransition) => return Ok(false),
        Err(e) => return Err(e),
    };
    r.state = next.state;
    if r.state == RequestState::Fallback {
        r.outcome = r.text("fallback").map(|t| serde_json::json!({ "text": t }));
    }
    let r = save(tx, workspace, &r).await?;
    if r.kind == RequestKind::Key {
        sqlx::query(
            "UPDATE key_batches SET state='expired',rev=rev+1,updated_at=clock_timestamp() WHERE workspace_id=$1 AND id=$2 AND state='pending'",
        )
        .bind(workspace)
        .bind(r.id)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    }
    let mut frame = Frame::default();
    let event = moved(&mut frame, "sweep.request", Some(before), &r, vec![])?;
    if r.state == RequestState::Expired {
        close(tx, workspace, &mut frame, event, &r, false).await?;
    }
    let mut to = vec![r.requester];
    to.extend(r.claimant);
    frame.signal(event, SignalKind::Outcome, r.subject(), None, to, None);
    let origin = crate::sync::Origin {
        workspace,
        actor: r.requester_owner,
        connection: None,
    };
    frame.stage(tx, origin).await?;
    Ok(true)
}

// ---- Waiting ----

const WAIT_DEFAULT: u64 = 8;
const WAIT_MAX: u64 = 12;

/// Receipts outlive a restart only when the deployment has a root key.
fn receipt_keys(core: &Core) -> Vec<[u8; 32]> {
    match &core.root {
        Some(root) => std::iter::once(*root.key_bytes())
            .chain(root.previous_keys.iter().map(|(_, k)| *k))
            .collect(),
        None => vec![*process_key()],
    }
}
fn receipt_mac(
    key: &[u8; 32],
    auth: AuthContext,
    session: Id,
    span: &str,
) -> hmac::Hmac<sha2::Sha256> {
    mac(
        key,
        &[
            b"request.wait",
            auth.workspace.as_bytes(),
            auth.actor.as_bytes(),
            auth.connection.as_bytes(),
            session.as_bytes(),
            span.as_bytes(),
        ],
    )
}

pub(crate) async fn own_session(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    session: Id,
) -> Result<Seq, ErrorCode> {
    let acked: i64 = sqlx::query_scalar(
        "SELECT acked_seq FROM agent_sessions WHERE workspace_id=$1 AND connection_id=$2 AND session_id=$3 AND archived_at IS NULL",
    )
    .bind(viewer.workspace)
    .bind(viewer.connection)
    .bind(session)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(NotFound)?;
    Seq::new(acked)
}

/// One consistent look. The flag says that a filtered request needs no further waiting.
async fn look(
    tx: &mut Tx<'_>,
    core: &Core,
    viewer: &Viewer,
    auth: AuthContext,
    input: &RequestWaitInput,
) -> Result<(WaitPage, bool), ErrorCode> {
    if input.since > viewer.head {
        return Err(CursorExpired);
    }
    let acked = match input.session_id {
        Some(session) => Some(own_session(tx, viewer, session).await?),
        None => None,
    };
    let groups = page_size(input.limit)? as usize;
    let mut since = input.since;
    if since < viewer.retained_from {
        // The log no longer reaches back to here. A session that says so by starting at zero gets
        // what it missed from the requests themselves. Everybody else has to start over.
        let (Some(acked), Some(session), None) = (acked, input.session_id, input.id) else {
            return Err(CursorExpired);
        };
        if since != Seq::ZERO && since <= acked {
            return Err(CursorExpired);
        }
        if acked < viewer.retained_from {
            let gap = (since.max(acked), viewer.retained_from);
            let (items, cursor, more) = recovery(tx, viewer, gap, groups).await?;
            // Only the last page proves that the whole gap was read.
            let receipt = (!more).then(|| signed(core, viewer, auth, session, acked, cursor));
            let page = WaitPage {
                items,
                cursor,
                more,
                current: None,
                receipt,
            };
            return Ok((page, true));
        }
        since = acked;
    }
    let current = match input.id {
        Some(id) => Some(outcome(tx, viewer, id).await?.ok_or(NotFound)?),
        None => None,
    };
    let (items, cursor, more) = crate::sync::signals(tx, viewer, since, input.id, groups).await?;
    let receipt = input
        .session_id
        .filter(|_| input.id.is_none())
        .map(|session| signed(core, viewer, auth, session, since, cursor));
    let settled = !items.is_empty() || current.as_ref().is_some_and(|c| !live(c.state));
    Ok((
        WaitPage {
            items,
            cursor,
            more,
            current,
            receipt,
        },
        settled,
    ))
}

/// Proof that this session was shown everything between two positions.
fn signed(
    core: &Core,
    viewer: &Viewer,
    auth: AuthContext,
    session: Id,
    start: Seq,
    end: Seq,
) -> String {
    use hmac::Mac;
    let span = format!("{start}.{end}.{}", viewer.epoch);
    let tag = receipt_mac(&receipt_keys(core)[0], auth, session, &span).finalize();
    format!("{span}.{}", URL_SAFE_NO_PAD.encode(tag.into_bytes()))
}

/// What is still relevant to this installation from commits whose frames are gone, oldest first.
///
/// The audit log dates every request. Its current record says what is left to do or to know. A
/// request that moved on after the gap is left to the frames that still exist.
async fn recovery(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    (since, end): (Seq, Seq),
    groups: usize,
) -> Result<(Vec<Signal>, Seq, bool), ErrorCode> {
    let rows = sqlx::query(concat!(
        "WITH mine AS (
           SELECT 'request' AS kind,r.id FROM requests r WHERE r.workspace_id=$1 AND r.archived_at IS NULL AND (",
        request_visible!(),
        " OR EXISTS(SELECT FROM key_batches b WHERE b.workspace_id=$1 AND b.id=r.id AND b.target_connection_id=$5))
           UNION ALL SELECT 'proposal',p.id FROM proposals p WHERE p.workspace_id=$1
             AND (p.author_id=$2 AND p.state<>'pending' OR p.reviewer_id=$2 AND p.state='pending' AND p.expires_at>clock_timestamp())
         )
         SELECT m.kind,m.id,e.seq,e.event,
           (SELECT t.reply->>'text' FROM request_messages t WHERE t.workspace_id=$1 AND t.request_id=m.id AND t.reply->>'type'='progress'
              AND t.sync_seq>$6 AND t.sync_seq<=$7 ORDER BY t.sync_seq DESC,t.id LIMIT 1) AS progress
         FROM mine m CROSS JOIN LATERAL (
           SELECT max(a.sync_seq) AS seq,(array_agg(a.id ORDER BY a.sync_seq DESC,a.id))[1] AS event FROM audit_events a
           WHERE a.workspace_id=$1 AND a.subjects @> ARRAY[m.kind||':'||m.id] AND a.sync_seq>$6 AND a.sync_seq<=$7) e
         WHERE e.seq IS NOT NULL AND NOT EXISTS(SELECT FROM audit_events a WHERE a.workspace_id=$1
             AND a.subjects @> ARRAY[m.kind||':'||m.id] AND a.sync_seq>$7
             AND jsonb_path_exists(a.safe_changes,'$[*].field ? (@==\"state\" || @==\"access\" || @==\"lease\")'))
         ORDER BY e.seq,m.kind DESC,m.id"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(viewer.connection)
    .bind(since.get())
    .bind(end.get())
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut items: Vec<Signal> = vec![];
    let (mut found, mut cursor) = (0, since);
    for row in rows {
        let seq = Seq::new(row.get("seq"))?;
        let id: Id = row.get("id");
        let kind: &str = row.get("kind");
        let left = if kind == "request" {
            remaining(tx, viewer, id, row.get("progress")).await?
        } else {
            crate::issues::proposals(tx, viewer, &[id])
                .await?
                .pop()
                .map(|p| match p.state {
                    ProposalState::Pending => (SignalKind::Approval, None, None),
                    state => (SignalKind::Outcome, Some(wire(&state)), None),
                })
        };
        let Some((what, text, outcome)) = left else {
            continue;
        };
        if items.last().is_none_or(|last| last.seq != seq) {
            if found == groups {
                return Ok((items, cursor, true));
            }
            found += 1;
        }
        cursor = seq;
        // Beyond every position in a real frame, and the same on each repetition.
        let tail = id.as_bytes();
        items.push(Signal {
            seq,
            ordinal: 0x8000_0000 | u32::from_be_bytes([tail[12], tail[13], tail[14], tail[15]]),
            event_id: row.get("event"),
            kind: what,
            subject: object(kind, id),
            text,
            outcome,
        });
    }
    Ok((items, end, false))
}

type Remaining = (SignalKind, Option<String>, Option<Outcome>);
/// What one request still asks of this installation, or tells it.
async fn remaining(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    id: Id,
    progress: Option<String>,
) -> Result<Option<Remaining>, ErrorCode> {
    let r = one(tx, viewer.workspace, id).await?;
    let me = Some(viewer.actor);
    if r.kind == RequestKind::Key {
        let b = batch(tx, viewer.workspace, id).await?;
        if b.state == BatchState::Approved && b.target.connection == viewer.connection {
            let known = outcome(tx, viewer, id).await?;
            return Ok(Some((SignalKind::Lease, None, known)));
        }
    }
    let invited = r.kind == RequestKind::Handoff
        && r.state == RequestState::Open
        && r.requester != viewer.actor
        && (r.target == me
            || r.target.is_none()
                && r.text("capability")
                    .is_some_and(|tag| viewer.capabilities.iter().any(|c| c == tag)));
    let working =
        r.kind == RequestKind::Handoff && r.state == RequestState::Released && r.claimant == me;
    if invited || working {
        return Ok(Some((SignalKind::Handoff, None, None)));
    }
    if r.recipient() == me {
        return Ok(Some((SignalKind::Approval, None, None)));
    }
    if live(r.state) {
        // Still open, so only news about it is left.
        let news = progress.filter(|_| r.requester == viewer.actor);
        return Ok(match news {
            Some(text) if r.full(tx, viewer).await? => {
                Some((SignalKind::Progress, Some(text), None))
            }
            _ => None,
        });
    }
    let stopped = matches!(r.state, RequestState::Withdrawn | RequestState::Revoked);
    if r.requester != viewer.actor && r.claimant != me && !(stopped && r.target == me) {
        return Ok(None);
    }
    let known = result(tx, viewer, &r).await?;
    Ok(Some(if r.state == RequestState::Answered {
        (SignalKind::Answer, known.text.clone(), Some(known))
    } else {
        (SignalKind::Outcome, None, Some(known))
    }))
}

/// Long poll without a transaction between looks. Listening starts before the first look, so a
/// commit in between always wakes the next one.
pub(crate) async fn wait(
    core: &Core,
    auth: AuthContext,
    input: RequestWaitInput,
    deadline: Deadline,
) -> Result<WaitPage, ErrorCode> {
    let mut hints = core.subscribe_hints();
    let asked = Duration::from_secs(input.seconds.map_or(WAIT_DEFAULT, u64::from).min(WAIT_MAX));
    let start = Instant::now();
    let budget = deadline
        .saturating_duration_since(start)
        .saturating_sub(Duration::from_secs(1));
    let end = start + asked.min(budget);
    loop {
        let last = Instant::now() >= end;
        let slot = crate::read_slot().await;
        let mut tx = core.read(auth).await?;
        let viewer = Viewer::load(&mut tx, auth).await?;
        let (page, settled) = look(&mut tx, core, &viewer, auth, &input).await?;
        tx.commit().await.map_err(db)?;
        drop(slot);
        if settled || last {
            return Ok(page);
        }
        loop {
            match tokio::time::timeout_at(end, hints.recv()).await {
                // Hints carry no workspace. Anything at or below this head was already read.
                Ok(Ok(hint)) if hint.through <= viewer.head => {}
                Ok(Ok(_) | Err(RecvError::Lagged(_))) => break,
                Ok(Err(RecvError::Closed)) => tokio::time::sleep_until(end).await,
                Err(_) => break,
            }
        }
    }
}

/// The same page without waiting, for callers that already hold a transaction.
pub async fn request_wait(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: RequestWaitInput,
) -> Result<RequestWaitOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    Ok(look(tx, call.core, &viewer, call.auth, &input).await?.0)
}

pub async fn request_ack(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: RequestAckInput,
) -> Result<RequestAckOutput, ErrorCode> {
    use hmac::Mac;
    let viewer = Viewer::load(tx, call.auth).await?;
    let acked = own_session(tx, &viewer, input.session_id).await?;
    let (span, tag) = input.receipt.rsplit_once('.').ok_or(InvalidInput)?;
    let tag = URL_SAFE_NO_PAD.decode(tag).map_err(|_| InvalidInput)?;
    if !receipt_keys(call.core).iter().any(|key| {
        receipt_mac(key, call.auth, input.session_id, span)
            .verify_slice(&tag)
            .is_ok()
    }) {
        return Err(InvalidInput);
    }
    let mut parts = span.split('.').map(str::parse::<Seq>);
    let mut part = || parts.next().ok_or(InvalidInput)?;
    let (start, end, epoch) = (part()?, part()?, part()?);
    if epoch != viewer.epoch {
        return Err(CursorExpired);
    }
    // A page that starts behind a gap would acknowledge signals nobody read.
    if start > acked || input.through > end {
        return Err(InvalidInput);
    }
    let through: i64 = sqlx::query_scalar(
        "UPDATE agent_sessions SET acked_seq=greatest(acked_seq,$4),updated_at=now()
         WHERE workspace_id=$1 AND connection_id=$2 AND session_id=$3 RETURNING acked_seq",
    )
    .bind(viewer.workspace)
    .bind(viewer.connection)
    .bind(input.session_id)
    .bind(input.through.get())
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    Ok(Ack {
        session_id: input.session_id,
        through: Seq::new(through)?,
    })
}
