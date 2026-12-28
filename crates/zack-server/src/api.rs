//! The REST adapter, and the one path every adapter dispatches through.
use crate::{
    App, AppRef, Problem,
    auth::{self, Caller, Needs},
    db, json,
    keys::{b64, sha256, unb64},
    problem, read, text,
};
use axum::{
    Router,
    body::Bytes,
    extract::{Path, Query, Request, State},
    response::Response,
    routing,
};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeSet, sync::Arc, time::Duration};
use zack_core::{
    Deadline, Envelope, Output,
    access::{Viewer, Why, why, wrong_field},
    audit,
    rights::{self, Outline},
};
use zack_proto::{
    ApiError, ApiReply, Card, CardKind, Change, ErrorCode, Id, Input, Kind, List, OpChannel,
    OpSpec, Operation, OpsInput, Proposal, Ref, Rev, Seq, TypedInput, list_ops, operation,
};
use zeroize::{Zeroize, Zeroizing};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/v1/op/{name}", routing::post(op))
        .route("/api/v1/ops", routing::get(ops))
}

/// Longer than the 12 s wait ceiling, short enough to free a stuck client.
pub(crate) const DEADLINE: Duration = Duration::from_secs(15);

pub(crate) struct Reply {
    pub data: Output,
    pub seq: Seq,
    pub event: Option<Id>,
}
impl Reply {
    /// A review card instead of the operation's own result.
    pub fn staged(&self) -> bool {
        matches!(&self.data, Output::Public(v) if v.get("recipient").is_some()
            && serde_json::from_value::<Card>(v.clone()).is_ok())
    }
}

/// A write that waits for review answers with its card, as a staged mutation must.
fn review(mut value: Value) -> Result<Value, ErrorCode> {
    let lost = |_| ErrorCode::Unavailable;
    let p: Proposal = serde_json::from_value(value["value"].take()).map_err(lost)?;
    let (kind, id, summary, fields) = match &*p.input {
        TypedInput::IssueCreate(v) => (
            "issue",
            v.id,
            v.fields.title.clone(),
            serde_json::to_value(&v.fields),
        ),
        TypedInput::IssueUpdate(v) => (
            "issue",
            v.id,
            "Suggested change".into(),
            serde_json::to_value(&v.patch),
        ),
        TypedInput::IssueTransition(v) => (
            "issue",
            v.id,
            "Suggested to cancel".into(),
            serde_json::to_value(v),
        ),
        TypedInput::PageSave(v) => ("page", v.id, v.title.clone(), serde_json::to_value(v)),
        TypedInput::ProjectSave(v) => ("project", v.id, v.name.clone(), serde_json::to_value(v)),
        TypedInput::LabelSave(v) => ("label", v.id, v.name.clone(), serde_json::to_value(v)),
    };
    let subject = Ref::Object {
        kind: kind.into(),
        id,
    };
    let Value::Object(fields) = fields.map_err(lost)? else {
        return Err(ErrorCode::Unavailable);
    };
    let changes = fields
        .into_iter()
        .filter(|(name, _)| !["id", "expected", "evidence", "mode"].contains(&name.as_str()))
        .map(|(field, after)| Change {
            subject: subject.clone(),
            field,
            before: None,
            after: Some(after),
        })
        .collect();
    serde_json::to_value(Card {
        id: p.id,
        rev: p.rev,
        kind: CardKind::Proposal,
        subject,
        requester: p.author,
        recipient: p.reviewer,
        summary,
        changes,
        target: None,
        expires_at: Some(p.expires_at),
        waiting: None,
        url: format!("/requests/{}", p.id),
    })
    .map_err(lost)
}

async fn head(app: &App, caller: &Caller) -> Result<Seq, ErrorCode> {
    let _slot = zack_core::read_slot().await;
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let seq: i64 = sqlx::query_scalar("SELECT sync_seq FROM workspaces WHERE id=$1")
        .bind(p.workspace)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
    Seq::new(seq)
}
async fn receipt(app: &App, caller: &Caller, key: &str) -> Result<(Seq, Option<Id>), ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let row: Option<(i64, Option<String>)> = sqlx::query_as(
        "SELECT original_seq,safe_result_ref->>'event_id' FROM operation_receipts
         WHERE workspace_id=$1 AND caller_connection_id=$2 AND idempotency_key=$3",
    )
    .bind(p.workspace)
    .bind(p.connection)
    .bind(key)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    drop(tx);
    match row {
        Some((seq, event)) => Ok((Seq::new(seq)?, event.and_then(|e| e.parse().ok()))),
        // Coalesced writes such as a repeated heartbeat may leave no receipt.
        None => Ok((head(app, caller).await?, None)),
    }
}

pub(crate) enum Source {
    Rest(Option<Seq>),
    Mcp,
}

/// Dispatches typed input with this caller's scopes. `mcp` hides private
/// variants from discovery and never carries a private principal.
pub(crate) async fn run(
    app: &App,
    caller: &Caller,
    op: &Operation,
    input: Input,
    key: Option<String>,
    deadline: Deadline,
    source: Source,
) -> Result<Reply, ErrorCode> {
    let (mcp, restores) = match source {
        Source::Rest(restores) => (false, restores),
        Source::Mcp => (true, None),
    };
    if !caller.permits(op) || !caller.may_send(&input) {
        return Err(ErrorCode::Forbidden);
    }
    let read = op.kind == Kind::Read;
    // Taken before a read, so the data is at least as new as its sequence.
    let before = if read {
        Some(head(app, caller).await?)
    } else {
        None
    };
    if let Input::Ops(input) = &input {
        let page = ops_page(input, mcp)?;
        return Ok(Reply {
            data: Output::Public(serde_json::to_value(page).map_err(|_| ErrorCode::Unavailable)?),
            seq: before.unwrap_or_default(),
            event: None,
        });
    }
    let mut principal = caller.principal;
    principal.private &= !mcp;
    let envelope = Envelope {
        input,
        idempotency_key: key.clone(),
    };
    let data = app
        .core
        .dispatch_at_restore(principal, envelope, deadline, restores)
        .await?;
    match (before, &key) {
        (None, Some(key)) => written(app, caller, data, key).await,
        (seq, _) => Ok(Reply {
            data,
            seq: seq.unwrap_or_default(),
            event: None,
        }),
    }
}
/// The answer to a committed write, with the sequence and event its receipt keeps.
pub(crate) async fn written(
    app: &App,
    caller: &Caller,
    data: Output,
    key: &str,
) -> Result<Reply, ErrorCode> {
    let data = match data {
        Output::Public(value) if value["type"] == "proposal" => Output::Public(review(value)?),
        data => data,
    };
    let (seq, event) = receipt(app, caller, key).await?;
    Ok(Reply { data, seq, event })
}

/// Keyset pages over the static registry. The cursor carries its own filter.
fn ops_page(input: &OpsInput, mcp: bool) -> Result<List<OpSpec>, ErrorCode> {
    let filter = sha256(format!("{:?}/{:?}/{mcp}", input.name, input.kind).as_bytes());
    let start = match &input.cursor {
        None => 0,
        Some(cursor) => unb64(cursor)
            .filter(|b| b.len() == 10 && b[2..] == filter[..8])
            .map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
            .ok_or(ErrorCode::CursorExpired)?,
    };
    let limit = input.limit.unwrap_or(25);
    if !(1..=100).contains(&limit) {
        return Err(ErrorCode::InvalidInput);
    }
    let all = list_ops(input.name.as_deref(), input.kind, mcp);
    let total = all.len();
    let page = all.into_iter().skip(start).take(limit as usize);
    let items: Vec<_> = page.map(zack_core::sync::compact).collect();
    let end = start + items.len();
    let cursor = (end < total).then(|| {
        let at = u16::try_from(end).expect("registry size").to_be_bytes();
        b64(&[at.as_slice(), &filter[..8]].concat())
    });
    Ok(List {
        items,
        cursor,
        total_count: u32::try_from(total).expect("registry size"),
    })
}

async fn ops(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    let (parts, body) = read(request).await?;
    let caller = auth::authenticate(&app, &parts, &body).await?;
    let Query(input) = Query::<OpsInput>::try_from_uri(&parts.uri)
        .map_err(|_| Problem::new(ErrorCode::InvalidInput, "Use name, kind, limit and cursor."))?;
    let page = ops_page(&input, false)?;
    let reply = ApiReply::Success {
        data: page,
        seq: head(&app, &caller).await?,
        event_id: None,
    };
    let body = serde_json::to_vec(&reply).map_err(|_| ErrorCode::Unavailable)?;
    Ok(json(200, body))
}

/// Names the offending field without repeating any submitted value.
pub(crate) fn explain(op: &Operation, body: &[u8]) -> ApiError {
    let value: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let sent: BTreeSet<String> = value
        .as_object()
        .map(|v| v.keys().cloned().collect())
        .unwrap_or_default();
    let schema = op.spec().input_schema;
    let known = schema.get("properties").and_then(|p| p.as_object());
    let required = schema.get("required").and_then(|r| r.as_array());
    let missing = required
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .find(|name| !sent.contains(*name));
    let plain =
        |s: &&String| s.len() <= 40 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    let unknown = known.and_then(|known| {
        sent.iter()
            .filter(plain)
            .find(|name| !known.contains_key(*name))
    });
    let odd = misfit(&value).filter(|_| missing.is_none() && unknown.is_none());
    let detail = match (missing, unknown, odd) {
        (Some(name), ..) => format!("{} needs the field {name}.", op.name),
        (_, Some(name), _) => format!("{} has no field {name}.", op.name),
        (.., Some(name)) => format!("{} does not accept this value for {name}.", op.name),
        _ => format!(
            "A field of {} has the wrong type, value or a duplicate.",
            op.name
        ),
    };
    let mut error = problem(ErrorCode::InvalidInput, Some(detail));
    let named = missing.is_some() || unknown.is_some() || odd.is_some();
    let step = if named {
        "correct the named field"
    } else {
        "check every field"
    };
    error.next_step = format!("Read ops with name {} and {step}.", op.name);
    error
}
/// The text of a write that is empty or too long, by the limits that all operations share.
fn misfit(sent: &serde_json::Value) -> Option<&'static str> {
    let long = |v: &serde_json::Value, max| v.as_str().is_some_and(|t| t.chars().count() > max);
    let blank = |v: &serde_json::Value| v.as_str().is_some_and(|t| t.trim().is_empty());
    for part in [sent, &sent["fields"], &sent["patch"]] {
        let short = ["title", "name", "slug", "color"];
        if let Some(name) = short
            .into_iter()
            .find(|n| blank(&part[*n]) || long(&part[*n], 180))
        {
            return Some(name);
        }
        if long(&part["body"], 4000) {
            return Some("body");
        }
    }
    let note = &sent["evidence"]["note"];
    (blank(note) || long(note, 4000)).then_some("evidence")
}
/// Core only reports the code. The revision is readable for whoever got this
/// far, because a hidden object answers not_found instead.
pub(crate) async fn failure(
    app: &App,
    caller: &Caller,
    (op, needs): (&Operation, Needs),
    code: ErrorCode,
    id: Option<Id>,
    wanted: Option<&Outline>,
) -> ApiError {
    let mut error = problem(code, None);
    if code == ErrorCode::InvalidInput {
        (error.message, error.next_step) = match why() {
            Some(Why::Children(field)) => (
                format!("This issue has sub-issues, so its {field} cannot change alone."),
                format!(
                    "Change the {field} of the sub-issues first, or take them out of this issue."
                ),
            ),
            Some(Why::Taken(kind)) => (
                format!("Another {kind} already has this name."),
                format!("Rename the other {kind} first, then try again."),
            ),
            Some(Why::Field(field)) => (
                format!("{} does not accept this value for {field}.", op.name),
                format!("Correct {field} and send the write again."),
            ),
            _ => (
                error.message,
                format!("Read ops with name {} and check every field.", op.name),
            ),
        };
    }
    if code == ErrorCode::InvalidTransition {
        repeated(app, caller, wanted, &mut error).await;
    }
    if !caller.human {
        refused(app, op, code, &mut error);
    }
    if code == ErrorCode::Forbidden && !caller.meets(needs) {
        let origin = &app.core.public_origin;
        let (message, next) = match (needs, op.name, id) {
            // The card of a request or a batch has its id.
            (Needs::Browser, "key.grant" | "request.answer", Some(id)) => (
                "Keys are released in the browser, by a signed-in person.",
                format!("Release keys in the browser: {origin}/approve/{id}"),
            ),
            (Needs::Browser, "key.extend", _) => (
                "Keys are released in the browser, by a signed-in person.",
                "Ask for the key with key.request. The answer names the page where a person releases it.".into(),
            ),
            (Needs::Browser, ..) => (
                "Only a person who is signed in in the browser can decide this about keys.",
                format!("Ask a person to decide it with a browser session at {origin}."),
            ),
            (Needs::NotSaved, "key.set", _) => (
                "A person stores keys in the browser, not with a saved sign-in.",
                format!("Store the key in the browser: {origin}/keys"),
            ),
            (Needs::NotSaved, ..) => (
                "A saved sign-in cannot decide who releases a key.",
                format!("Decide it with a browser session at {origin}, or let an agent make a collection that names you as writer and approver."),
            ),
            _ => (
                "Only a signed-in person can decide this.",
                "Ask them to decide in the browser or in the Zack app.".into(),
            ),
        };
        (error.message, error.next_step) = (message.into(), next);
    }
    let p = caller.principal;
    // The blocker may be hidden from this caller, so it stays unnamed.
    if code == ErrorCode::InvalidTransition
        && op.name == "issue.transition"
        && let Some(id) = id
        && let Ok(mut tx) = app.scoped(p.workspace, p.actor).await
        && zack_core::ready::blocked(&mut tx, p.workspace, id).await == Ok(true)
    {
        error.message = "Another open issue blocks this one.".into();
        error.next_step = "Take other work. This can start once its blocker is done.".into();
    }
    if code == ErrorCode::InvalidTransition && op.name == "event.undo" {
        error.message = stuck(app, caller, id).await.into();
    }
    let told = match (op.name, code) {
        // The switch decides before any rule about the record does.
        _ if matches!(why(), Some(Why::Switch | Why::Link)) => None,
        ("contact.save", ErrorCode::Forbidden) if !caller.meets(Needs::Person) => Some((
            "An agent changes only contacts of its own person and ones without an owner, and only whoever added a contact decides who sees it.",
            "Leave a note on the contact with note.save.",
        )),
        ("contact.save", ErrorCode::Forbidden) => Some((
            "Only whoever added a contact decides who sees it.",
            "Ask them to change it.",
        )),
        ("contact.save", ErrorCode::InvalidTransition) => Some((
            "A private contact can only belong to the person who added it, because nobody else sees it.",
            "Make them the owner first, or keep the contact shared.",
        )),
        ("contact.save", ErrorCode::InvalidInput) => Some((
            "The name, the owner, the next step or the project does not fit this contact.",
            "Give a new contact a name and a project that is not archived. The owner is a member, and next is an issue of the same project that everybody who sees the contact can read.",
        )),
        ("note.save", ErrorCode::Forbidden) => Some((
            "Only the author changes a note. The person who owns the contact can remove it.",
            "Write a note of your own.",
        )),
        ("note.save", ErrorCode::InvalidTransition) => Some((
            "A removed note cannot be changed.",
            "Bring it back as it was with archived false, then change it.",
        )),
        _ => None,
    };
    if let Some((message, next)) = told {
        error.message = message.into();
        error.next_step = next.into();
    }
    if code != ErrorCode::StaleRevision {
        return error;
    }
    // The card is as it was. What moved on is the record it would change.
    if op.name == "proposal.resolve" && outdated(app, caller, id).await {
        error.message = "The record changed after this was suggested.".into();
        error.next_step = "Reject this proposal and ask for a fresh one.".into();
        return error;
    }
    let table = match op.name {
        "issue.update" | "issue.transition" | "issue.relate" => "issues",
        "proposal.resolve" => "proposals",
        "key.grant" => "key_batches",
        "key.extend" | "key.revoke" => "key_leases",
        "project.save" => "projects",
        "milestone.save" => "milestones",
        "cycle.save" => "cycles",
        "label.save" => "labels",
        "view.save" => "saved_views",
        "contact.save" => "contacts",
        "note.save" => "contact_notes",
        "page.save" => "pages",
        "key.collection" => "key_collections",
        "connector.save" => "connectors",
        name if name.starts_with("request.") => "requests",
        _ => return error,
    };
    let Some(id) = id else { return error };
    if let Ok(mut tx) = app.scoped(p.workspace, p.actor).await {
        let rev: Result<Option<i64>, _> = sqlx::query_scalar(&format!(
            "SELECT rev FROM {table} WHERE workspace_id=$1 AND id=$2"
        ))
        .bind(p.workspace)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await;
        error.current_rev = rev.ok().flatten().and_then(|rev| Rev::new(rev).ok());
    }
    error
}
async fn outdated(app: &App, caller: &Caller, proposal: Option<Id>) -> bool {
    let p = caller.principal;
    let Some(id) = proposal else { return false };
    let Ok(mut tx) = app.scoped(p.workspace, p.actor).await else {
        return false;
    };
    let viewer = Viewer::load(&mut tx, p).await;
    match viewer {
        Ok(viewer) => rights::outdated(&mut tx, &viewer, id)
            .await
            .unwrap_or(false),
        Err(_) => false,
    }
}
/// Why an undo is refused, and what still works. The app shows this sentence as it is.
async fn stuck(app: &App, caller: &Caller, event: Option<Id>) -> &'static str {
    let p = caller.principal;
    let told = async {
        let mut tx = app.scoped(p.workspace, p.actor).await?;
        match event {
            Some(event) => audit::told(&mut tx, p.workspace, event).await,
            None => Ok(None),
        }
    };
    let Ok(Some((about, op))) = told.await else {
        return "Could not undo. The current state does not allow it.";
    };
    match (about.as_deref(), op.as_str()) {
        (Some("issue.done"), _) => "The message is out. Reopen the issue instead.",
        (Some("issue.assigned"), "issue.create") => "The message is out. Cancel the issue instead.",
        (Some("issue.assigned"), _) => "The message is out. Change the assignee instead.",
        _ => "The message is out, so this cannot be undone.",
    }
}
/// Who suggests the same twice hears of the first one.
async fn repeated(app: &App, caller: &Caller, wanted: Option<&Outline>, error: &mut ApiError) {
    let p = caller.principal;
    let Some(wanted) = wanted else { return };
    let Ok(mut tx) = app.scoped(p.workspace, p.actor).await else {
        return;
    };
    if let Ok(Some(first)) = rights::twin(&mut tx, p, wanted).await {
        error.message = format!("You already suggested this. Proposal {first} is still open.");
        error.next_step = format!("Wait for the decision on proposal {first}.");
    }
}
/// What an agent has to do instead, where the bare code would leave it guessing.
fn refused(app: &App, op: &Operation, code: ErrorCode, error: &mut ApiError) {
    if code == ErrorCode::Forbidden && why() == Some(Why::Switch) {
        error.message =
            "Your person turned on “Require my approval” for you, and this cannot wait for one."
                .into();
        error.next_step = format!(
            "Ask them to do it, or to change the switch at {}/agents.",
            app.core.public_origin
        );
        return;
    }
    if why() == Some(Why::Link) {
        error.message = "While “Require my approval” is on, an agent links a pull request only on an issue that is assigned to it.".into();
        error.next_step =
            "Send the comment without link_pr, or ask your person to assign the issue to you."
                .into();
        return;
    }
    let (message, next) = match (code, op.name) {
        // A wrong field was named already. What is missing here is something a person can judge by.
        (ErrorCode::InvalidInput, _) if wrong_field() != Some("evidence") => return,
        (ErrorCode::InvalidInput, "issue.transition") => (
            "An agent needs evidence to hand in, finish or cancel an issue. The issue itself is no proof that it is done.",
            "Send evidence with a note and a source_ref. Cite a comment on the issue with the result, or the reason to cancel.",
        ),
        (ErrorCode::InvalidInput, _) => (
            "A person has to agree to this, and it has no valid evidence.",
            "Send evidence with a note for that person and a source_ref you can read.",
        ),
        (ErrorCode::Forbidden, "issue.transition") => (
            "An agent hands in and finishes only what is assigned to it. What was handed in for review is finished by a person.",
            "Take the issue first: issue.update with yourself as the assignee. Otherwise comment with the result.",
        ),
        _ => return,
    };
    error.message = message.into();
    error.next_step = next.into();
}
pub(crate) fn object_id(body: &[u8]) -> Option<Id> {
    #[derive(Deserialize)]
    struct Object {
        #[serde(alias = "event_id")]
        id: Id,
    }
    serde_json::from_slice::<Object>(body).ok().map(|o| o.id)
}

pub(crate) fn unknown_op(name: &str) -> ApiError {
    let known = name.len() <= 40
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    let shown = if known {
        format!("{name} is not an operation.")
    } else {
        "This is not an operation.".into()
    };
    let mut error = problem(ErrorCode::InvalidInput, Some(shown));
    error.next_step = "Read ops and use one of the listed names.".into();
    error
}

async fn op(
    State(app): AppRef,
    Path(name): Path<String>,
    request: Request,
) -> Result<Response, Problem> {
    let (parts, body) = read(request).await?;
    let caller = auth::authenticate(&app, &parts, &body).await?;
    let op = operation(&name).ok_or_else(|| Problem(unknown_op(&name)))?;
    let parsed = op.parse(&body, caller.principal.private);
    let id = object_id(&body);
    let input = match parsed {
        Ok(input) => input,
        Err(code) => {
            let error = match code {
                ErrorCode::InvalidInput => explain(op, &body),
                ErrorCode::Forbidden => {
                    let mut error = problem(
                        code,
                        Some(format!("{} needs an installation proof.", op.name)),
                    );
                    error.next_step = "Run it from the connected zack CLI on this device.".into();
                    error
                }
                _ => problem(code, None),
            };
            wipe(op, body);
            return Err(Problem(error));
        }
    };
    wipe(op, body);
    let key = match parts.headers.get("idempotency-key") {
        None => None,
        Some(_) => Some(
            text(&parts.headers, "idempotency-key")
                .unwrap_or_default()
                .to_owned(),
        ),
    };
    if op.kind != Kind::Read
        && !key.as_deref().is_some_and(|k| {
            (16..=128).contains(&k.len()) && k.bytes().all(|b| (32..=126).contains(&b))
        })
    {
        return Err(Problem::new(
            ErrorCode::InvalidInput,
            "Writes need an Idempotency-Key header of 16 to 128 ASCII characters.",
        ));
    }
    let restores = if op.kind == Kind::Read {
        None
    } else {
        let mut values = parts.headers.get_all("if-zack-restore").iter();
        match (values.next(), values.next()) {
            (None, _) => None,
            (Some(value), None) => Some(
                value
                    .to_str()
                    .map_err(|_| ErrorCode::InvalidInput)?
                    .parse::<Seq>()?,
            ),
            _ => return Err(ErrorCode::InvalidInput.into()),
        }
    };
    let deadline = Deadline::now() + DEADLINE;
    let wanted = rights::outline(&input);
    let archives = matches!(&input, Input::IssueUpdate(v) if v.patch.archived == Some(true));
    let needs = auth::needs(&input);
    match run(
        &app,
        &caller,
        op,
        input,
        key,
        deadline,
        Source::Rest(restores),
    )
    .await
    {
        Ok(reply) => success(reply),
        Err(code) => {
            let mut error = failure(&app, &caller, (op, needs), code, id, wanted.as_ref()).await;
            if archives
                && code == ErrorCode::InvalidTransition
                && let Some(number) = unanswered(&app, &caller, id).await
            {
                error.message = format!("Answer the question on Z-{number} first.");
                error.next_step = "Archive the issue once nobody waits for an answer.".into();
            }
            Err(Problem(error))
        }
    }
}
/// The number of the issue if somebody still waits for an answer on it.
async fn unanswered(app: &App, caller: &Caller, issue: Option<Id>) -> Option<i64> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await.ok()?;
    let asked = zack_core::issues::question(&mut tx, p.workspace, issue?).await;
    asked.ok().flatten()
}
/// Private request bytes are cleared as soon as the typed input exists.
fn wipe(op: &Operation, body: Bytes) {
    if op.channel != OpChannel::Public {
        clear(body);
    }
}
pub(crate) fn clear(body: Bytes) {
    if let Ok(mut bytes) = body.try_into_mut() {
        bytes.as_mut().zeroize();
    }
}
fn success(reply: Reply) -> Result<Response, Problem> {
    let status = if reply.staged() { 202 } else { 200 };
    let Reply { data, seq, event } = reply;
    let fail = |_| ErrorCode::Unavailable;
    fn wrap<T: serde::Serialize>(
        data: T,
        seq: Seq,
        event_id: Option<Id>,
    ) -> serde_json::Result<Vec<u8>> {
        serde_json::to_vec(&ApiReply::Success {
            data,
            seq,
            event_id,
        })
    }
    let body = match data {
        Output::Public(value) => wrap(value, seq, event).map_err(fail)?.into(),
        Output::Secret(value) => private(wrap(value, seq, event).map_err(fail)?),
        Output::SecretMap(value) => private(wrap(value, seq, event).map_err(fail)?),
    };
    Ok(json(status, body))
}
/// A body whose bytes are zeroed once the connection has sent them.
fn private(bytes: Vec<u8>) -> Bytes {
    Bytes::from_owner(Zeroizing::new(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ops_pages_cover_the_registry_once() {
        for (mcp, total) in [(false, 58), (true, 55)] {
            let mut input = OpsInput {
                name: None,
                kind: None,
                limit: Some(20),
                cursor: None,
            };
            let mut names = BTreeSet::new();
            loop {
                let page = ops_page(&input, mcp).unwrap();
                assert_eq!(page.total_count, total);
                names.extend(page.items.into_iter().map(|o| o.name));
                input.cursor = page.cursor;
                if input.cursor.is_none() {
                    break;
                }
            }
            assert_eq!(names.len(), total as usize);
        }
        let first = OpsInput {
            name: None,
            kind: None,
            limit: Some(5),
            cursor: None,
        };
        let cursor = ops_page(&first, false).unwrap().cursor;
        let other = OpsInput {
            kind: Some(Kind::Read),
            cursor,
            ..first
        };
        assert!(matches!(
            ops_page(&other, false),
            Err(ErrorCode::CursorExpired)
        ));
    }
    #[test]
    fn explanations_name_fields_only() {
        let op = operation("page.get").unwrap();
        let text = |body: &str| explain(op, body.as_bytes()).message;
        assert_eq!(text("{}"), "page.get needs the field ref.");
        assert_eq!(
            text(r#"{"ref":"x","color":"s3cret"}"#),
            "page.get has no field color."
        );
        assert!(!text(r#"{"ref":"s3cret"}"#).contains("s3cret"));
        assert!(!unknown_op("<script>").message.contains('<'));
    }
}
