//! Workspace DM installation. Never pass provider errors, credentials or responses
//! to logs, audit events or public connector metadata.
mod delivery;
mod settings;

use crate::{App, db, keys::sha256, sync::advance};
pub(crate) use delivery::{audience, enabled_for, health, run, verify_answer};
use reqwest::Client;
use serde_json::{Value, json};
pub(crate) use settings::{save, settings};
use sqlx::{Row, postgres::PgRow};
use std::time::Duration;
use zack_core::{Principal, Tx};
use zack_proto::{
    ErrorCode::{self, *},
    Id, Secret,
};
use zack_vault::{
    VaultRoot,
    crypto::{self, Binding, Envelope},
};

pub(crate) const SCOPES: &str = "chat:write,im:write,im:history,users:read,users:read.email";

pub(crate) struct Api {
    http: Client,
    base: String,
    heartbeat: std::sync::atomic::AtomicI64,
    #[cfg(test)]
    panic_after_claim: std::sync::atomic::AtomicBool,
}
#[derive(Debug, Clone, Copy)]
enum Failure {
    Retry(&'static str, i64),
    Permanent(&'static str),
    Revoked,
    Skip(&'static str),
    Quiet(i64),
    Storage,
}
impl From<ErrorCode> for Failure {
    fn from(_: ErrorCode) -> Self {
        Self::Storage
    }
}
impl From<sqlx::Error> for Failure {
    fn from(_: sqlx::Error) -> Self {
        Self::Storage
    }
}
impl Api {
    pub fn new() -> Self {
        Self {
            http: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(5))
                .build()
                .expect("HTTP client"),
            base: "https://slack.com/api".into(),
            heartbeat: Default::default(),
            #[cfg(test)]
            panic_after_claim: Default::default(),
        }
    }
    async fn call(&self, token: &Secret, method: &str, args: Value) -> Result<Value, Failure> {
        use Failure::*;
        let url = format!("{}/{method}", self.base);
        let request = match method {
            "users.info" | "users.list" | "conversations.history" => {
                self.http.get(url).query(&args)
            }
            "auth.test" | "auth.revoke" => self.http.post(url).form(&args),
            _ => self.http.post(url).json(&args),
        };
        let response = request
            .bearer_auth(token.expose())
            .send()
            .await
            .map_err(|_| Retry("network", 0))?;
        if response.status().as_u16() == 429 {
            let seconds = response
                .headers()
                .get("retry-after")
                .and_then(|s| s.to_str().ok()?.parse().ok())
                .unwrap_or(60);
            return Err(Retry("rate_limited", seconds.max(1)));
        }
        if response.status().is_server_error() {
            return Err(Retry("provider_error", 0));
        }
        let result: Value = response
            .json()
            .await
            .map_err(|_| Retry("malformed_response", 0))?;
        if result["ok"] == true {
            return Ok(result);
        }
        Err(match result["error"].as_str() {
            Some("invalid_auth" | "token_revoked" | "account_inactive" | "token_expired") => {
                Revoked
            }
            Some("user_not_found" | "users_not_found" | "user_disabled") => {
                Permanent("user_unavailable")
            }
            Some("missing_scope") => Permanent("missing_scope"),
            Some("ratelimited") => Retry("rate_limited", 60),
            Some("internal_error" | "service_unavailable" | "fatal_error") => {
                Retry("provider_error", 0)
            }
            _ => Permanent("slack_rejected"),
        })
    }
}

fn binding(workspace: Id, id: Id, team: &str) -> Binding<'_> {
    Binding {
        workspace,
        collection: id,
        object: id,
        name: team,
        version: 1,
    }
}
fn parts(env: Envelope) -> Vec<Vec<u8>> {
    vec![
        env.salt,
        env.wrapping_nonce,
        env.wrapped_dek,
        env.data_nonce,
        env.ciphertext,
    ]
}
fn token(root: &VaultRoot, row: &PgRow) -> Result<Secret, ErrorCode> {
    let [salt, wrapping_nonce, wrapped_dek, data_nonce, ciphertext]: [Vec<u8>; 5] = row
        .try_get::<Vec<Vec<u8>>, _>("slack_envelope")
        .map_err(|_| Unavailable)?
        .try_into()
        .map_err(|_| Unavailable)?;
    let env = Envelope {
        epoch: row.get("slack_epoch"),
        salt,
        wrapping_nonce,
        wrapped_dek,
        data_nonce,
        ciphertext,
    };
    crypto::unseal(
        root,
        &binding(
            row.get("workspace_id"),
            row.get("id"),
            row.get("external_account_id"),
        ),
        &env,
    )
}

pub(crate) async fn rewrap(
    tx: &mut Tx<'_>,
    workspace: Id,
    old: &VaultRoot,
    new: &VaultRoot,
) -> Result<u64, ErrorCode> {
    let rows =
        sqlx::query("SELECT * FROM connectors WHERE workspace_id=$1 AND slack_epoch=$2 FOR UPDATE")
            .bind(workspace)
            .bind(old.epoch() as i64)
            .fetch_all(&mut **tx)
            .await
            .map_err(db)?;
    for row in &rows {
        let id = row.get("id");
        let value = token(old, row)?;
        let env = crypto::seal(
            new,
            &binding(workspace, id, row.get("external_account_id")),
            &value,
        )?;
        sqlx::query("UPDATE connectors SET slack_epoch=$3,slack_envelope=$4 WHERE workspace_id=$1 AND id=$2")
          .bind(workspace).bind(id).bind(env.epoch).bind(parts(env)).execute(&mut **tx).await.map_err(db)?;
    }
    Ok(rows.len() as u64)
}

pub(crate) async fn exchange(app: &App, p: Principal, code: String) -> Result<(), ErrorCode> {
    let config = &app.config;
    let url = format!("{}/api/slack/callback", app.core.public_origin);
    let response = app
        .slack
        .http
        .post(format!("{}/oauth.v2.access", app.slack.base))
        .basic_auth(
            config.slack_client_id.as_ref().ok_or(Unavailable)?,
            config.slack_client_secret.as_ref(),
        )
        .form(&[("code", code), ("redirect_uri", url)])
        .send()
        .await
        .map_err(|_| Unavailable)?;
    #[derive(serde::Deserialize)]
    struct Grant {
        ok: bool,
        access_token: Secret,
        scope: String,
        team: Value,
    }
    let grant = response.json::<Grant>().await.map_err(|_| Unavailable)?;
    if !grant.ok
        || !SCOPES
            .split(',')
            .all(|s| grant.scope.split(',').any(|g| g == s))
    {
        return Err(Forbidden);
    }
    let team = grant.team["id"].as_str().ok_or(Forbidden)?;
    connect(app, p.workspace, Some((p, team)), grant.access_token).await
}

fn member<'a>(user: &'a Value, team: &str) -> Option<(&'a str, &'a str)> {
    if user["team_id"] != team
        || user["deleted"] != false
        || user["is_bot"] != false
        || user["is_stranger"] == true
    {
        return None;
    }
    Some((user["id"].as_str()?, user["profile"]["email"].as_str()?))
}
async fn directory(
    app: &App,
    bot: &Secret,
    team: &str,
) -> Result<(Vec<String>, Vec<String>), Failure> {
    let mut users = Vec::new();
    let mut emails = Vec::new();
    let mut cursor = String::new();
    loop {
        let page = app
            .slack
            .call(bot, "users.list", json!({"limit":200,"cursor":cursor}))
            .await?;
        for user in page["members"]
            .as_array()
            .ok_or(Failure::Retry("malformed_response", 0))?
        {
            if let Some((id, email)) = member(user, team) {
                users.push(id.to_owned());
                emails.push(email.to_lowercase());
            }
        }
        cursor = page["response_metadata"]["next_cursor"]
            .as_str()
            .unwrap_or_default()
            .into();
        if cursor.is_empty() {
            break;
        }
    }
    Ok((users, emails))
}

async fn connect(
    app: &App,
    ws: Id,
    admin: Option<(Principal, &str)>,
    bot: Secret,
) -> Result<(), ErrorCode> {
    let root = app.core.root.as_ref().ok_or(Unavailable)?;
    let auth = app
        .slack
        .call(&bot, "auth.test", json!({}))
        .await
        .map_err(|_| Unavailable)?;
    let team = auth["team_id"].as_str().ok_or(Forbidden)?;
    let bot_id = auth["bot_id"].as_str().ok_or(Forbidden)?;
    if admin.is_some_and(|(_, expected)| expected != team) {
        return Err(Forbidden);
    }
    let (users, emails) = directory(app, &bot, team).await.map_err(|_| Unavailable)?;
    let mut tx = app
        .scoped(ws, admin.map(|a| a.0.actor).unwrap_or_default())
        .await?;
    lock(&mut tx, ws).await?;
    if let Some((p, _)) = admin
        && !zack_core::access::Viewer::load(&mut tx, p).await?.admin
    {
        return Err(Forbidden);
    }
    let digest = admin
        .is_none()
        .then(|| sha256(bot.expose().as_bytes()).to_vec());
    let current=sqlx::query("SELECT * FROM connectors WHERE workspace_id=$1 AND slack_bot IS NOT NULL AND archived_at IS NULL")
        .bind(ws).fetch_optional(&mut *tx).await.map_err(db)?;
    if let Some(row) = &current {
        if digest.is_some() && digest == row.get::<Option<Vec<u8>>, _>("slack_env_digest") {
            return Ok(());
        }
        if row.get::<bool, _>("enabled")
            && (row.get::<&str, _>("external_account_id") != team
                || row.get::<&str, _>("slack_bot") != bot_id
                || (admin.is_none() && row.get::<Option<Vec<u8>>, _>("slack_env_digest").is_none()))
        {
            return Err(Forbidden);
        }
    }
    let id = current
        .as_ref()
        .filter(|r| r.get::<bool, _>("enabled"))
        .map(|r| r.get("id"))
        .unwrap_or_else(Id::new_v4);
    let sealed = crypto::seal(root, &binding(ws, id, team), &bot)?;
    sqlx::query("UPDATE connectors SET archived_at=now() WHERE workspace_id=$1 AND slack_bot IS NOT NULL AND NOT enabled AND archived_at IS NULL")
        .bind(ws).execute(&mut *tx).await.map_err(db)?;
    let rev=sqlx::query_scalar(
      "INSERT INTO connectors(workspace_id,id,provider,external_account_id,config,credential_handle,enabled,slack_bot,slack_epoch,slack_envelope,slack_env_digest)
       VALUES($1,$2,'slack',$3,$4,'slack-dm',true,$5,$6,$7,$8)
       ON CONFLICT(workspace_id,id) DO UPDATE SET slack_epoch=excluded.slack_epoch,slack_envelope=excluded.slack_envelope,
        slack_env_digest=excluded.slack_env_digest,rev=connectors.rev+1,updated_at=now() RETURNING rev")
      .bind(ws).bind(id).bind(team).bind(json!({"type":"slack","team_id":team,"channel_id":"direct","project":Id::nil(),
        "events":["issue.assigned","issue.done","request.opened","request.answered"]}))
      .bind(bot_id).bind(sealed.epoch).bind(parts(sealed)).bind(digest).fetch_one(&mut *tx).await.map_err(db)?;
    clear_members(&mut tx, ws).await?;
    sqlx::query("WITH members AS (SELECT email,min(uid) uid FROM unnest($2::text[],$3::text[]) m(email,uid)
         GROUP BY email HAVING count(*)=1), people AS (SELECT lower(verified_email) email FROM actors
         WHERE workspace_id=$1 AND enabled AND kind='human' AND archived_at IS NULL GROUP BY 1 HAVING count(*)=1)
         UPDATE actors SET slack_user_id=m.uid FROM members m JOIN people USING(email)
         WHERE workspace_id=$1 AND enabled AND kind='human' AND archived_at IS NULL AND lower(verified_email)=m.email")
      .bind(ws).bind(emails).bind(users).execute(&mut *tx).await.map_err(db)?;
    zack_core::catch_up_redactions(&mut tx, ws).await?;
    let hint = advance(&mut tx, ws, &[("connector", id, rev)], None).await?;
    tx.commit().await.map_err(db)?;
    app.core.publish_hint(hint);
    Ok(())
}
pub(crate) async fn lock(tx: &mut Tx<'_>, ws: Id) -> Result<(), ErrorCode> {
    sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE")
        .bind(ws)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
    Ok(())
}
async fn clear_members(tx: &mut Tx<'_>, ws: Id) -> Result<(), ErrorCode> {
    sqlx::query(
        "UPDATE actors SET slack_user_id=NULL WHERE workspace_id=$1 AND slack_user_id IS NOT NULL",
    )
    .bind(ws)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}
async fn disconnect(
    app: &App,
    ws: Id,
    id: Id,
    revision: i64,
    reason: &str,
) -> Result<(), ErrorCode> {
    let mut tx = app.scoped(ws, Id::nil()).await?;
    lock(&mut tx, ws).await?;
    let hint = disable(&mut tx, ws, id, revision, reason).await?;
    tx.commit().await.map_err(db)?;
    app.core.publish_hint(hint);
    Ok(())
}

pub(crate) async fn disable(
    tx: &mut Tx<'_>,
    ws: Id,
    id: Id,
    revision: i64,
    reason: &str,
) -> Result<zack_proto::Hint, ErrorCode> {
    let rev=sqlx::query_scalar("UPDATE connectors SET enabled=false,slack_epoch=NULL,slack_envelope=NULL,rev=rev+1,updated_at=now()
      WHERE workspace_id=$1 AND id=$2 AND rev=$3 AND enabled AND slack_bot IS NOT NULL RETURNING rev")
        .bind(ws).bind(id).bind(revision).fetch_optional(&mut **tx).await.map_err(db)?.ok_or(StaleRevision)?;
    clear_members(tx, ws).await?;
    sqlx::query(
        "UPDATE notification_outbox SET status='parked',reason=$3,claim_until=NULL,lease=NULL
        WHERE workspace_id=$1 AND connector_id=$2 AND status IN ('pending','claimed')",
    )
    .bind(ws)
    .bind(id)
    .bind(reason)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    advance(tx, ws, &[("connector", id, rev)], None).await
}

// A distinct signed action, outside the range of option indexes.
pub(crate) const WRITE: usize = u32::MAX as usize;

pub(crate) async fn open_answer(
    app: &App,
    connector: &PgRow,
    trigger: &str,
    metadata: String,
) -> Result<(), ErrorCode> {
    let bot = token(app.core.root.as_ref().ok_or(Unavailable)?, connector)?;
    let view = json!({
        "type":"modal", "callback_id":"zack.write", "private_metadata":metadata,
        "title":{"type":"plain_text","text":"Write an answer"},
        "submit":{"type":"plain_text","text":"Send"},
        "blocks":[{"type":"input","block_id":"answer","label":{"type":"plain_text","text":"Answer"},
            "element":{"type":"plain_text_input","action_id":"text","multiline":true,"max_length":3000}}]
    });
    app.slack
        .call(
            &bot,
            "views.open",
            json!({"trigger_id":trigger,"view":view}),
        )
        .await
        .map_err(|_| Unavailable)?;
    Ok(())
}

/// Check current Slack membership before taking the workspace write lock.
pub(crate) async fn confirm(
    app: &App,
    ws: Id,
    outbox: Id,
    team: &str,
    uid: &str,
) -> Result<String, ErrorCode> {
    let mut tx = app.scoped(ws, Id::nil()).await?;
    let row=sqlx::query("SELECT c.*,o.recipient FROM connectors c JOIN notification_outbox o ON c.workspace_id=o.workspace_id AND c.id=o.connector_id
        JOIN workspaces w ON w.id=o.workspace_id AND w.slack_active
           AND o.recipient=ANY(w.slack_people)
        WHERE c.workspace_id=$1 AND o.id=$2 AND c.enabled AND c.slack_bot IS NOT NULL AND c.external_account_id=$3")
        .bind(ws).bind(outbox).bind(team).fetch_optional(&mut *tx).await.map_err(db)?.ok_or(Forbidden)?;
    drop(tx);
    if !enabled_for(app, row.get("recipient")) {
        return Err(Forbidden);
    }
    if row
        .get::<Option<chrono::DateTime<chrono::Utc>>, _>("slack_retry_at")
        .is_some_and(|at| at > chrono::Utc::now())
    {
        return Err(Unavailable);
    }
    let bot = token(app.core.root.as_ref().ok_or(Unavailable)?, &row)?;
    let user = match app
        .slack
        .call(&bot, "users.info", json!({"user":uid}))
        .await
    {
        Ok(v) => v,
        Err(Failure::Revoked) => {
            disconnect(app, ws, row.get("id"), row.get("rev"), "reconnect").await?;
            return Err(Forbidden);
        }
        Err(Failure::Retry("rate_limited", delay)) => {
            let mut tx = app.scoped(ws, Id::nil()).await?;
            delivery::pause(&mut tx, ws, row.get("id"), delay).await?;
            tx.commit().await.map_err(db)?;
            return Err(Unavailable);
        }
        Err(Failure::Retry(..)) => return Err(Unavailable),
        _ => return Err(Forbidden),
    };
    let (_, email) = member(&user["user"], team)
        .filter(|(id, _)| *id == uid)
        .ok_or(Forbidden)?;
    Ok(email.to_owned())
}
