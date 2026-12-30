//! What the Settings of the app show and change that is not on that computer: who is signed in, the
//! morning mail of this person, and the parts the whole company uses.
//!
//! Routes and no operations, so no agent is told about them. Reading gives an agent only the hidden
//! parts, so that its list of operations leaves them out. Writing takes the browser or the signed
//! installation of a person, and the parts take an admin as well.
use crate::{App, AppRef, Problem, auth, db, fields, json, oauth, read};
use axum::{
    Router,
    extract::{Request, State},
    response::Response,
    routing,
};
use serde::Deserialize;
use serde_json::{Value, json as value};
use sqlx::Row;
use std::sync::Arc;
use zack_core::{Principal, Tx, parts};
use zack_proto::{ErrorCode, Hint, parts::Part};

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/api/v1/settings", routing::get(show).post(save))
}

async fn show(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    let (parts, body) = read(request).await?;
    let caller = auth::authenticate(&app, &parts, &body).await?;
    if !caller.reads() {
        return Err(ErrorCode::Forbidden.into());
    }
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let known = known(&app, &mut tx, &caller).await?;
    Ok(json(200, known.to_string()))
}
async fn known(app: &App, tx: &mut Tx<'_>, caller: &auth::Caller) -> Result<Value, ErrorCode> {
    let p = caller.principal;
    let off = parts::off(tx, p.workspace).await?;
    let off: Vec<_> = off.into_iter().map(Part::name).collect();
    if !caller.human {
        return Ok(value!({ "off": off }));
    }
    let row = sqlx::query(
        "SELECT a.name,a.verified_email,a.role,a.digest,a.slack_muted,a.slack_user_id IS NOT NULL AS slack,
           EXISTS(SELECT FROM connectors c WHERE c.workspace_id=$1 AND c.slack_bot IS NOT NULL
             AND c.enabled AND c.archived_at IS NULL) AS bot
         FROM actors a WHERE a.workspace_id=$1 AND a.id=$2",
    )
    .bind(p.workspace)
    .bind(p.actor)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let slack = match (row.get("bot"), row.get("slack"), row.get("slack_muted")) {
        (false, _, _) => "none",
        (true, false, _) => "unknown",
        (true, true, true) => "muted",
        (true, true, false) => "on",
    };
    Ok(value!({
        // An app asks a server of 1.0 for nothing it does not have.
        "expiry": !off.contains(&Part::Expiry.name()),
        "off": off,
        "name": row.get::<String, _>("name"),
        "email": row.get::<Option<String>, _>("verified_email"),
        "role": row.get::<String, _>("role"),
        "digest": row.get::<bool, _>("digest"),
        "mail": crate::mail::ready(app),
        "slack": slack,
        "server": crate::VERSION,
    }))
}

/// Who may change what counts for the whole team. A change asks under the lock, because somebody may
/// have taken the role away just now.
pub(crate) async fn decides(tx: &mut Tx<'_>, p: Principal) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(
        "SELECT role IN ('owner','admin') AND enabled FROM actors WHERE workspace_id=$1 AND id=$2",
    )
    .bind(p.workspace)
    .bind(p.actor)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}
/// Switches a part and puts it on record. `None` if it was like that already. The caller holds the
/// workspace lock and has asked `decides`.
pub(crate) async fn switch(
    tx: &mut Tx<'_>,
    p: Principal,
    part: Part,
    on: bool,
) -> Result<Option<Hint>, ErrorCode> {
    let Some(rev) = parts::switch(tx, p.workspace, part, on).await? else {
        return Ok(None);
    };
    let op = match (part, on) {
        (Part::Expiry, true) => "expiry.on",
        (Part::Expiry, false) => "expiry.off",
        (_, true) => "part.on",
        (_, false) => "part.off",
    };
    let subject = [("workspace_parts", p.workspace, rev)];
    let by = Some(p.connection);
    let hint = oauth::record_touching(tx, p.workspace, p.actor, by, op, &[], &subject).await?;
    Ok(Some(hint))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    /// The morning mail, with the time zone the morning is in.
    digest: Option<bool>,
    zone: Option<String>,
    /// What the mail is written in.
    language: Option<String>,
    /// A part of Zack for everybody.
    part: Option<String>,
    on: Option<bool>,
}
async fn save(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    let (parts_, body) = read(request).await?;
    let caller = auth::authenticate(&app, &parts_, &body).await?;
    // A copied token is not enough, and neither is what an agent signs with.
    let proven = caller.assurance() == auth::Assurance::ProvenHumanInstallation;
    if !caller.human || !proven || !caller.writes() {
        return Err(ErrorCode::Forbidden.into());
    }
    let change: Change = fields(&parts_.headers, &body).await?;
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    oauth::lock_workspace(&mut tx, p.workspace).await?;
    let mut hint = None;
    match change {
        Change {
            digest: Some(on),
            zone,
            language,
            part: None,
            on: None,
        } => {
            if on && !crate::mail::ready(&app) {
                let why = "This server sends no mail yet.";
                return Err(Problem::new(ErrorCode::Unavailable, why));
            }
            // The first one comes tomorrow, not in the middle of today.
            let changed = sqlx::query(
                "UPDATE actors SET digest=$3,digest_zone=coalesce($4,digest_zone),
                   digest_language=coalesce($5,digest_language),
                   digest_day=CASE WHEN digest THEN digest_day
                     ELSE (now() AT TIME ZONE coalesce($4,digest_zone))::date END
                 WHERE workspace_id=$1 AND id=$2
                   AND ($4::text IS NULL OR EXISTS(SELECT FROM pg_timezone_names WHERE name=$4))",
            )
            .bind(p.workspace)
            .bind(p.actor)
            .bind(on)
            .bind(zone)
            .bind(language.filter(|l| l.len() <= 35))
            .execute(&mut *tx)
            .await
            .map_err(db)?
            .rows_affected();
            if changed != 1 {
                return Err(Problem::new(
                    ErrorCode::InvalidInput,
                    "This time zone is not known.",
                ));
            }
        }
        // Another device may have switched the mail off, so this says nothing about it.
        Change {
            digest: None,
            zone: None,
            language: Some(language),
            part: None,
            on: None,
        } => {
            sqlx::query("UPDATE actors SET digest_language=$3 WHERE workspace_id=$1 AND id=$2")
                .bind(p.workspace)
                .bind(p.actor)
                .bind(Some(language).filter(|l| l.len() <= 35))
                .execute(&mut *tx)
                .await
                .map_err(db)?;
        }
        Change {
            digest: None,
            zone: None,
            language: None,
            part: Some(part),
            on: Some(on),
        } => {
            if !decides(&mut tx, p).await? {
                return Err(Problem::new(
                    ErrorCode::Forbidden,
                    "Only an owner or an admin decides which parts the team uses.",
                ));
            }
            let part = Part::parse(&part).ok_or(ErrorCode::InvalidInput)?;
            hint = switch(&mut tx, p, part, on).await?;
        }
        _ => return Err(ErrorCode::InvalidInput.into()),
    }
    let known = known(&app, &mut tx, &caller).await?;
    tx.commit().await.map_err(db)?;
    if let Some(hint) = hint {
        app.core.publish_hint(hint);
    }
    Ok(json(200, known.to_string()))
}
