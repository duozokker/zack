//! The REST adapter, and the one path every adapter dispatches through.
use crate::{
    App, AppRef, Problem,
    auth::{self, Caller, Needs},
    db, is_json, json, not_json, problem, read, text, web,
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
    access::{Viewer, Why, refuse, said, why, wrong_field},
    audit,
    rights::{self, Outline},
    sync,
};
use zack_proto::feedback;
use zack_proto::{
    ApiError, ApiReply, By, Card, Display, ErrorCode, Filter, Id, Input, KNOWS, Kind, OpChannel,
    Operation, OpsInput, Proposal, Rev, Seq, ViewSaveInput, instead::instead, is_field, leave_out,
    me, operation, ops_for_agents, parts, unknown_fields, web_operation,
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
    let proposal: Proposal =
        serde_json::from_value(value["value"].take()).map_err(|_| ErrorCode::Unavailable)?;
    zack_core::access::json(&zack_core::requests::proposal_card(&proposal)?)
}

async fn head(app: &App, caller: &Caller) -> Result<Seq, ErrorCode> {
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
    Legacy(Option<Seq>),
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
    let crm = !matches!(source, Source::Legacy(_));
    let (mcp, restores) = match source {
        Source::Legacy(restores) | Source::Rest(restores) => (false, restores),
        Source::Mcp => (true, None),
    };
    if !caller.permits(op) || !caller.may_send(&input) {
        return Err(ErrorCode::Forbidden);
    }
    if let Some((said, next)) = zack_proto::instead::instead_of(&input).filter(|_| crm) {
        return Err(refuse(ErrorCode::InvalidInput, said.into(), next));
    }
    let mut input = input;
    let off = match &input {
        Input::Search(_) | Input::Ops(_) => hidden(app, caller).await?,
        _ => vec![],
    };
    let nothing_left = match &mut input {
        Input::Search(v) => !parts::narrow(v, &off),
        _ => false,
    };
    crate::gate::word(app, caller, &input).await?;
    let read = op.kind == Kind::Read;
    // Taken before a read, so the data is at least as new as its sequence.
    let before = if read {
        Some(head(app, caller).await?)
    } else {
        None
    };
    if let Input::Ops(input) = &input {
        named(app, caller, input).await?;
        let told = if mcp {
            ops_for_agents(input, web::Web::access(app.web.as_ref()), &off)
                .ok_or(ErrorCode::NotFound)?
        } else {
            let page = sync::ops(
                caller.principal,
                input,
                web::Web::access(app.web.as_ref()),
                &off,
            )?;
            serde_json::to_value(page).map_err(|_| ErrorCode::Unavailable)?
        };
        return Ok(Reply {
            data: Output::Public(told),
            seq: before.unwrap_or_default(),
            event: None,
        });
    }
    if nothing_left {
        return Ok(Reply {
            data: Output::Public(serde_json::json!({ "items": [], "total_count": 0 })),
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
    let mut data = app
        .core
        .dispatch_for(principal, envelope, deadline, restores, crm)
        .await?;
    if let Output::Public(answer) = &mut data
        && crm
        && (mcp || !caller.human)
    {
        zack_proto::instead::without_old(op.name, answer);
    }
    match (before, &key) {
        (None, Some(key)) => written(app, caller, data, key).await,
        (seq, _) => Ok(Reply {
            data,
            seq: seq.unwrap_or_default(),
            event: None,
        }),
    }
}
/// Refuses the fields of an operation that belongs to a part that is off.
async fn named(app: &App, caller: &Caller, input: &OpsInput) -> Result<(), ErrorCode> {
    let Some(name) = &input.name else {
        return Ok(());
    };
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    zack_core::parts::check(&mut tx, p.workspace, name).await
}
/// What to say if something was refused because its part is off.
fn off_text() -> Option<String> {
    match why()? {
        Why::Off(part) => Some(part.switched_off()),
        _ => None,
    }
}
/// The refusal of a part that is off.
pub(crate) fn off_error(code: ErrorCode) -> Option<ApiError> {
    let mut error = problem(code, Some(off_text()?));
    error.next_step =
        "Nothing in it is deleted. An owner or an admin switches it on in the Settings.".into();
    Some(error)
}
/// The parts that this company does not use.
pub(crate) async fn hidden(app: &App, caller: &Caller) -> Result<Vec<parts::Part>, ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    zack_core::parts::off(&mut tx, p.workspace).await
}
/// The answer to a committed write, with the sequence and event its receipt keeps.
async fn written(app: &App, caller: &Caller, data: Output, key: &str) -> Result<Reply, ErrorCode> {
    let data = match data {
        Output::Public(value) if value["type"] == "proposal" => Output::Public(review(value)?),
        data => data,
    };
    let (seq, event) = receipt(app, caller, key).await?;
    Ok(Reply { data, seq, event })
}

async fn ops(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    let (parts, body) = read(request).await?;
    let caller = auth::authenticate(&app, &parts, &body).await?;
    let Query(input) = Query::<OpsInput>::try_from_uri(&parts.uri).map_err(|_| {
        Problem::new(
            ErrorCode::InvalidInput,
            "Use name, kind, output, limit and cursor.",
        )
    })?;
    let refused = named(&app, &caller, &input).await;
    refused.map_err(|code| match off_text() {
        Some(why) => Problem::new(code, why),
        None => code.into(),
    })?;
    let off = hidden(&app, &caller).await?;
    let page = sync::ops(
        caller.principal,
        &input,
        web::Web::access(app.web.as_ref()),
        &off,
    )?;
    let reply = ApiReply::Success {
        data: page,
        seq: head(&app, &caller).await?,
        event_id: None,
    };
    let body = serde_json::to_vec(&reply).map_err(|_| ErrorCode::Unavailable)?;
    Ok(json(200, body))
}

pub(crate) const DRIVEN: &str = "An agent uses this computer now, so no yes counts from here.";
pub(crate) const DRIVEN_NEXT: &str = "Say yes on your phone or on another computer, or stop the agent: press Escape twice, or Stop under Computers.";
/// The input with the person of the caller where it says `me`. None if it does not say so.
pub(crate) async fn with_me(
    app: &App,
    caller: &Caller,
    op: &str,
    body: &[u8],
) -> Result<Option<Bytes>, ErrorCode> {
    let places = me::named(op, body);
    if places.is_empty() {
        return Ok(None);
    }
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let person = Viewer::load(&mut tx, p).await?.owner;
    Ok(Some(me::put(body, &places, person).into()))
}
/// Names the offending field without repeating any submitted value. `crm` is whether whoever sent it
/// is newer than 1.0.
pub(crate) fn explain(op: &Operation, body: &[u8], crm: bool) -> ApiError {
    let value: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let sent: BTreeSet<String> = value
        .as_object()
        .map(|v| v.keys().cloned().collect())
        .unwrap_or_default();
    let schema = op.input(false);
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
            .filter(|name| crm || instead(op.name, name).is_none())
            .find(|name| !known.contains_key(*name))
    });
    if let Some((said, next)) = unknown.and_then(|name| instead(op.name, name)) {
        let mut error = problem(ErrorCode::InvalidInput, Some(said.into()));
        error.next_step = next.into();
        return error;
    }
    let odd = misfit(&value).filter(|_| missing.is_none() && unknown.is_none());
    if op.name == "feedback.send" && value["text"].as_str().is_some_and(too_long) {
        let mut error = problem(ErrorCode::InvalidInput, Some(feedback::TOO_LONG.into()));
        error.next_step = feedback::SHORTER.into();
        return error;
    }
    let detail = match (missing, unknown, odd) {
        (Some(name), ..) => format!("{} needs the field {name}. {}", op.name, takes(&schema)),
        (_, Some(name), _) => format!("{} has no field {name}. {}", op.name, takes(&schema)),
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
fn too_long(text: &str) -> bool {
    text.chars().nth(feedback::LONGEST).is_some()
}
/// Every field at once, so that nobody finds them one refusal after the other. `?` may be left out.
fn takes(schema: &serde_json::Map<String, serde_json::Value>) -> String {
    let schema = serde_json::Value::from(schema.clone());
    let fields = schema["properties"].as_object();
    let required: Vec<&str> = schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|name| name.as_str())
        .collect();
    let needed = required.iter().map(|name| {
        let field = &schema["properties"][*name];
        let shared = field["$ref"].as_str().and_then(|r| r.rsplit('/').next());
        let field = shared.map_or(field, |r| &schema["$defs"][r]);
        let pattern = field["pattern"].as_str().unwrap_or_default();
        match field["format"].as_str() {
            Some("uuid") => format!("{name} (UUID)"),
            _ if pattern.starts_with("^((Z|") => format!("{name} (like Z-1 or page:ID)"),
            _ => (*name).to_owned(),
        }
    });
    let free = fields.into_iter().flat_map(|all| all.keys());
    let free = free.filter(|name| !required.contains(&name.as_str()));
    let all: Vec<String> = needed.chain(free.map(|name| format!("{name}?"))).collect();
    format!("It takes {}.", all.join(", "))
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
    if let Some(error) = off_error(code) {
        return error;
    }
    let mut error = problem(code, None);
    if let Some(said) = said() {
        (error.message, error.next_step) = (said.message, said.next);
        if let Some(wait) = said.wait {
            error.retry_after_ms = Some(u32::try_from(wait.as_millis()).unwrap_or(u32::MAX));
        }
        return error;
    }
    if code == ErrorCode::InvalidInput {
        (error.message, error.next_step) = match why() {
            Some(Why::Children(field)) => (
                format!("This issue has sub-issues, so its {field} cannot change alone."),
                format!(
                    "Change the {field} of the sub-issues first, or take them out of this issue."
                ),
            ),
            Some(Why::Field("archived")) => (
                "This issue belongs to an archived project.".into(),
                "Bring back the project first.".into(),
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
            (Needs::Browser, "request.answer", Some(id)) => (
                "Keys are released and access is given in the browser, by a signed-in person.",
                format!("Decide it in the browser: {origin}/approve/{id}"),
            ),
            (Needs::Browser, "key.grant", Some(id)) => (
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
                format!("Make or change the collection in the browser: {origin}/keys"),
            ),
            _ => (
                "Only a signed-in person can decide this.",
                "Ask them to decide in the browser or in the Zack app.".into(),
            ),
        };
        (error.message, error.next_step) = (message.into(), next);
    }
    if why() == Some(Why::Driven) {
        (error.message, error.next_step) = (DRIVEN.into(), DRIVEN_NEXT.into());
        return error;
    }
    if let (Some(Why::Words), Some(id)) = (why(), id) {
        error.message = "This asks for access, and access is given in the browser.".into();
        error.next_step = format!(
            "Decide it in the browser: {}/approve/{id}. Here only a no counts.",
            app.core.public_origin
        );
        return error;
    }
    if let (true, false, Some(message)) = (
        code == ErrorCode::Forbidden
            && !matches!(why(), Some(Why::Switch | Why::Link | Why::Giver)),
        caller.human,
        match op.name {
            "key.collection" => Some(
                "An agent makes a collection for its own person, who then approves, and names nobody else in it. It never changes who may see, add or approve.",
            ),
            "key.set" => Some(
                "An agent adds new keys where it may write. It never replaces a key that is there.",
            ),
            _ => None,
        },
    ) {
        error.message = message.into();
        let page = format!("{}/keys", app.core.public_origin);
        error.next_step = match &caller.of {
            Some(name) if op.name == "key.collection" => {
                format!("{name} can add people on the Keys page: {page}")
            }
            _ => format!("Ask a person to do it in the browser: {page}"),
        };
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
        _ if matches!(why(), Some(Why::Switch | Why::Link | Why::Giver)) => None,
        ("page.save", ErrorCode::InvalidInput) if !caller.human => Some((
            "The evidence is missing or does not fit, or another page has this slug.",
            zack_proto::PAGE_PROOF,
        )),
        ("page.save", ErrorCode::TooLarge) => Some((
            "This text is too long for this page.",
            "House rules hold 1,200 bytes for the team and 600 for one person. Cut some and send again.",
        )),
        ("page.save", ErrorCode::NotFound) if !caller.human => Some((
            "The page, its project or the source of its evidence is not visible to you.",
            zack_proto::PAGE_PROOF,
        )),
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
            "The name, the owner or the project does not fit this contact.",
            "Give a new contact a name or a mail address. If you choose a project, use an existing one. To list contacts of an archived project, pass its id as project to contact.list. The owner is a member.",
        )),
        ("note.save", ErrorCode::Forbidden) => Some((
            "Only the author changes a note. The person who looks after the contact, the company or the deal can remove it.",
            "Write a note of your own.",
        )),
        ("company.save", ErrorCode::Forbidden) if !caller.meets(Needs::Person) => Some((
            "An agent changes only companies of its own person and ones without an owner, and only whoever added a company decides who sees it.",
            "Leave a note about the company with note.save.",
        )),
        ("company.save", ErrorCode::Forbidden) => Some((
            "Only whoever added a company decides who sees it.",
            "Ask them to change it.",
        )),
        ("note.save", ErrorCode::InvalidTransition) => Some((
            "A removed note cannot be changed.",
            "Bring it back as it was with archived false, then change it.",
        )),
        ("time.save", ErrorCode::Forbidden) if !caller.meets(Needs::Person) => Some((
            "An agent changes only the time it wrote down itself, may stop the timer of its person, and never says that hours are billable.",
            "Add an entry of its own, without billable.",
        )),
        ("time.save", ErrorCode::Forbidden) => Some((
            "Everybody changes only their own time. Rates, budgets and locks are for admins.",
            "Ask whose time it is, or an admin.",
        )),
        ("time.save", ErrorCode::InvalidTransition) => Some((
            "This day is locked, or another timer runs or ran since.",
            "An admin can open the days again. For more time, add an entry with a start and an end.",
        )),
        ("time.save", ErrorCode::InvalidInput) => Some((
            "The end is before the start, the day is still to come, the time zone is unknown, or the issue and the project do not fit.",
            "Name a start and an end that are over, a zone like Europe/Berlin, and an issue you can read, without its project.",
        )),
        _ => None,
    };
    if let Some((message, next)) = told {
        error.message = message.into();
        error.next_step = next.into();
    }
    // Where it depends on the records, the refusal has words of its own.
    let p = caller.principal;
    if let ("request.answer" | "request.stop", ErrorCode::InvalidTransition, Some(id)) =
        (op.name, code, id)
    {
        // The caller may see it, or the answer would have been that there is none.
        if let Ok(mut tx) = app.scoped(p.workspace, p.actor).await
            && let Ok(true) = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM requests WHERE workspace_id=$1 AND id=$2 AND kind='ask' AND state='answered')",
            )
            .bind(p.workspace)
            .bind(id)
            .fetch_one(&mut *tx)
            .await
        {
            error.message =
                "An answer is final, because the agent may already work with it.".into();
            error.next_step = "Write what has changed as a comment on the issue.".into();
        }
        return error;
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
        "company.save" => "companies",
        "deal.save" => "deals",
        "note.save" => "contact_notes",
        "time.save" => "time_entries",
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
/// Closed to an agent whose person wants to approve what it does.
pub(crate) fn switched(app: &App) -> ApiError {
    let message =
        "Your person turned on “Require my approval” for you, and this cannot wait for one.";
    let mut error = problem(ErrorCode::Forbidden, Some(message.into()));
    error.next_step = format!(
        "Ask them to do it, or to change the switch at {}/agents.",
        app.core.public_origin
    );
    error
}
/// What an agent has to do instead, where the bare code would leave it guessing.
fn refused(app: &App, op: &Operation, code: ErrorCode, error: &mut ApiError) {
    if code == ErrorCode::Forbidden && why() == Some(Why::Switch) {
        *error = switched(app);
        return;
    }
    if why() == Some(Why::Giver) {
        error.message = "The person in to cannot decide this. An owner or admin decides about a service, and a folder belongs to one person.".into();
        error.next_step =
            "Ask one of them instead. file.find says whose a folder is, and directory has the ids."
                .into();
        return;
    }
    if why() == Some(Why::Gives) {
        error.message =
            "Only a session that Zack started for this issue can send gives_issue.".into();
        error.next_step = "Send the handoff again without gives_issue.".into();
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
    /// Time is saved as an entry, a project, a lock or an import.
    #[derive(Deserialize)]
    struct Entry {
        entry: Object,
    }
    let inside = || serde_json::from_slice::<Entry>(body).map(|e| e.entry);
    let object = serde_json::from_slice::<Object>(body).or_else(|_| inside());
    object.ok().map(|o| o.id)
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
    if !is_json(request.headers()) {
        return Ok(not_json());
    }
    let (parts, body) = read(request).await?;
    let caller = auth::authenticate(&app, &parts, &body).await?;
    let at = chrono::Utc::now();
    let answer = called(&app, &caller, &name, &parts, body).await;
    let outcome = answer.as_ref().map(|_| ()).map_err(|Problem(e)| e.code);
    let connection = caller.principal.connection;
    app.core.recent.note(connection, &name, outcome, at);
    answer
}
async fn called(
    app: &Arc<App>,
    caller: &Caller,
    name: &str,
    parts: &axum::http::request::Parts,
    body: Bytes,
) -> Result<Response, Problem> {
    if let Some(op) = web_operation(name) {
        let reply = ApiReply::Success {
            data: app
                .while_signed_in(
                    caller.principal.connection,
                    web::answer(
                        app,
                        caller,
                        op,
                        &body,
                        text(&parts.headers, "idempotency-key"),
                    ),
                )
                .await?
                .map_err(Problem)?,
            seq: head(app, caller).await?,
            event_id: None,
        };
        let body = serde_json::to_vec(&reply).map_err(|_| ErrorCode::Unavailable)?;
        return Ok(json(200, body));
    }
    let op = operation(name).ok_or_else(|| Problem(unknown_op(name)))?;
    let body = with_me(app, caller, op.name, &body).await?.unwrap_or(body);
    let known = text(&parts.headers, KNOWS).unwrap_or_default().to_owned();
    let crm = zack_proto::names(&known, zack_proto::CRM);
    let parsed = op.parse(&body, caller.principal.private);
    let id = object_id(&body);
    let input = match parsed {
        Ok(input) => input,
        Err(code) => {
            let error = match code {
                ErrorCode::InvalidInput => explain(op, &body, crm),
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
    let key = parts.headers.get("idempotency-key").map(|_| {
        text(&parts.headers, "idempotency-key")
            .unwrap_or_default()
            .to_owned()
    });
    if op.kind != Kind::Read {
        crate::mcp::check_key(key.as_deref()).map_err(Problem)?;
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
    let mut input = input;
    if let Input::ViewSave(view) = &mut input {
        keep_filter(app, caller, &known, view).await?;
    }
    // The old app draws suggestions from its replica, which leaves out the prefix.
    // It may reject one, but cannot approve a change it did not show.
    if let Input::ProposalResolve(answer) = &input
        && answer.decision == zack_proto::Review::Approve
        && caller.meets(Needs::Person)
        && !zack_proto::names(&known, zack_proto::ISSUE_KEYS)
    {
        let p = caller.principal;
        let mut tx = app.scoped(p.workspace, p.actor).await?;
        let hidden: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM proposals WHERE workspace_id=$1 AND id=$2
             AND reviewer_id=$3 AND state='pending' AND op='project.save' AND frozen_input ? 'prefix')",
        )
        .bind(p.workspace)
        .bind(answer.id)
        .bind(p.actor)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        if hidden {
            return Err(ErrorCode::Forbidden.into());
        }
    }
    if let Input::ToolCall(input) = input {
        let key = key.unwrap_or_default();
        let call = crate::hub::call(app, caller, *input, &key);
        let answer = app
            .while_signed_in(caller.principal.connection, call)
            .await?;
        let reply = ApiReply::Success {
            data: answer.map_err(Problem)?,
            seq: head(app, caller).await?,
            event_id: None,
        };
        let body = serde_json::to_vec(&reply).map_err(|_| ErrorCode::Unavailable)?;
        return Ok(json(200, body));
    }
    // Nothing of a file is written here, and nothing else changes by looking.
    let look = async {
        match &input {
            Input::FileFind(input) => Some(
                crate::folders::find(app, caller, *input.clone())
                    .await
                    .map(serde_json::to_value),
            ),
            Input::FileRead(input) => Some(
                crate::folders::read(app, caller, *input.clone())
                    .await
                    .map(serde_json::to_value),
            ),
            _ => None,
        }
    };
    let connection = caller.principal.connection;
    let looked = app.while_signed_in(connection, look).await?;
    if let Some(answer) = looked {
        let reply = ApiReply::Success {
            data: answer
                .map_err(Problem)?
                .map_err(|_| ErrorCode::Unavailable)?,
            seq: head(app, caller).await?,
            event_id: None,
        };
        let body = serde_json::to_vec(&reply).map_err(|_| ErrorCode::Unavailable)?;
        return Ok(json(200, body));
    }
    let deadline = Deadline::now() + DEADLINE;
    let wanted = rights::outline(&input);
    let needs = auth::needs(&input);
    match run(
        app,
        caller,
        op,
        input,
        key,
        deadline,
        if crm {
            Source::Rest(restores)
        } else {
            Source::Legacy(restores)
        },
    )
    .await
    {
        Ok(reply) => success(reply, op.name, &known),
        Err(code) => Err(Problem(
            failure(app, caller, (op, needs), code, id, wanted.as_ref()).await,
        )),
    }
}
/// A client that cannot show a part of a filter leaves it out when it saves the view, and nobody
/// there meant to take it away.
async fn keep_filter(
    app: &App,
    caller: &Caller,
    known: &str,
    view: &mut ViewSaveInput,
) -> Result<(), ErrorCode> {
    let gone = unknown_fields("view.save", known);
    if gone.is_empty() {
        return Ok(());
    }
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let old: Option<(serde_json::Value, Option<serde_json::Value>)> =
        sqlx::query_as("SELECT filter,display FROM saved_views WHERE workspace_id=$1 AND id=$2")
            .bind(p.workspace)
            .bind(view.id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
    let Some((old, look)) = old else {
        return Ok(());
    };
    let old: Filter = serde_json::from_value(old).map_err(|_| ErrorCode::Unavailable)?;
    let new = &mut view.filter;
    let lacks = |name: &str| gone.iter().any(|field| is_field(field, "filter", name));
    if lacks("projects") {
        // One that it chose itself counts instead.
        if new.project.is_none() {
            new.projects = new.projects.take().or(old.projects);
        }
        if new.assignee.is_none() {
            new.assignees = new.assignees.take().or(old.assignees);
        }
        new.due = new.due.or(old.due);
    }
    if lacks("ready") {
        new.ready = new.ready.or(old.ready);
    }
    if lacks("customers") {
        new.customer = new.customer.or(old.customer);
        new.customers = new.customers.take().or(old.customers);
        // It read a view by customer as one that says nothing about its groups.
        let look: Option<Display> = look.and_then(|v| serde_json::from_value(v).ok());
        if let (Some(old), Some(Some(new))) = (look, &mut view.display) {
            for (new, old) in [
                (&mut new.group, old.group),
                (&mut new.lanes, old.lanes),
                (&mut new.sort, old.sort),
            ] {
                *new = new.or(old.filter(|by| *by == By::Customer));
            }
        }
    }
    Ok(())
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
fn success(reply: Reply, op: &str, known: &str) -> Result<Response, Problem> {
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
        Output::Public(mut value) => {
            leave_out(op, known, &mut value);
            wrap(value, seq, event).map_err(fail)?.into()
        }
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
    fn explanations_name_fields_only() {
        let op = operation("page.get").unwrap();
        let text = |body: &str| explain(op, body.as_bytes(), true).message;
        assert_eq!(
            text("{}"),
            "page.get needs the field ref. It takes ref (like Z-1 or page:ID), version?."
        );
        assert_eq!(
            text(r#"{"ref":"x","color":"s3cret"}"#),
            "page.get has no field color. It takes ref (like Z-1 or page:ID), version?."
        );
        let comment = explain(operation("issue.comment").unwrap(), b"{}", true).message;
        let all = "It takes id (UUID), issue (UUID), body, evidence?, link_pr?.";
        assert_eq!(comment, format!("issue.comment needs the field id. {all}"));
        assert!(!text(r#"{"ref":"s3cret"}"#).contains("s3cret"));
        assert!(!unknown_op("<script>").message.contains('<'));
    }
}
