//! Request identity and email sign-in.
//!
//! # Installation proof
//!
//! `X-Zack-Timestamp` is Unix seconds, `X-Zack-Nonce` 16 to 128 characters of
//! `[A-Za-z0-9._~=+/-]`, `X-Zack-Proof` the base64url Ed25519 signature over
//! [`proof_message`]. A proof that is present but wrong rejects the request.
use crate::{
    App, AppRef, Problem, db, fields, is_json, is_loopback, json,
    keys::{b64, random, same, sha256, unb64},
    nearest, not_json, peer_ip,
    private::Owner,
    read, text,
};
use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, Method, header, request::Parts},
    response::Response,
    routing,
};
use chrono::{TimeDelta, Utc};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use zack_core::{Principal, Tx};
use zack_proto::{ErrorCode, Id, Input, Kind, OpChannel, Operation, Reply, Review, Time};

pub(crate) const ACCESS: &str = "zack_at_";
pub(crate) const REFRESH: &str = "zack_rt_";
const SESSION: &str = "zack_ws_";
const SESSION_DAYS: i64 = 30;
pub(crate) const WEB_CLIENT: &str = "zack-web";
/// Granted when a client asks for nothing in particular.
pub const SCOPES: [&str; 3] = ["read", "write", "keys"];
/// Lets an agent read its owner's private records. Granted by that person only.
pub(crate) const PRIVATE: &str = "private";

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/auth/email", routing::post(email))
        .route("/api/auth/verify", routing::post(verify))
        .route("/api/v1/whoami", routing::get(whoami))
}

/// Whom exactly this credential authenticates, down to its own connection. An actor
/// may have several live ones, so a client cannot tell from a directory which it holds.
async fn whoami(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    let (parts, body) = read(request).await?;
    let caller = authenticate(&app, &parts, &body).await?;
    let Principal {
        workspace,
        actor,
        connection,
        ..
    } = caller.principal;
    let body = serde_json::json!({
        "workspace": workspace,
        "actor": actor,
        "connection": connection,
        "via": caller.via,
    });
    Ok(json(200, body.to_string()))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    Bearer,
    ApiToken,
    Cookie,
}
/// How sure the server is that a person stands behind a request.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Assurance {
    BrowserSession,
    /// A person's own installation that signed this request.
    ProvenHumanInstallation,
    /// An agent, or a bearer without a proof.
    AgentBearer,
    /// A v1 token. Agents hold copies of them, whoever they were issued to.
    LegacyApiToken,
}
/// Who has to stand behind an input.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Needs {
    /// Whoever has the rights.
    Rights,
    /// Not a person's token out of a file. An agent may add for its person, and the vault keeps
    /// it from changing anything that is there.
    NotSaved,
    /// A person, in the browser or in their own app.
    Person,
    /// A person who decides in the browser. The app keeps its sign-in in a file that every agent
    /// of the same user can read, so that sign-in proves nobody who decides about keys.
    Browser,
}
/// An answer needs a person, since it speaks for them. Progress is the claimant's own report.
/// Everything that hands out a key, or says who may, needs the browser. Ending access does not.
pub fn needs(input: &Input) -> Needs {
    match input {
        Input::KeyGrant(v) if v.decision == Review::Approve => Needs::Browser,
        Input::KeyExtend(_) => Needs::Browser,
        Input::KeySsh(v) if v.verified => Needs::Browser,
        Input::RequestAnswer(v) => match v.reply {
            Reply::Progress { .. } => Needs::Rights,
            Reply::ReleaseWithKey { .. } => Needs::Browser,
            _ => Needs::Person,
        },
        Input::KeyGrant(_) | Input::KeyRevoke(_) | Input::ProposalResolve(_) => Needs::Person,
        // One names who approves, the other is the key.
        Input::KeyCollection(_) | Input::KeySet(_) => Needs::NotSaved,
        _ => Needs::Rights,
    }
}
/// A verified identity. `principal.private` is set by a bound proof, and by the page that takes
/// a key value from a browser session.
#[derive(Clone)]
pub struct Caller {
    pub principal: Principal,
    pub via: Via,
    pub human: bool,
    pub admin: bool,
    pub name: String,
    /// The person an agent works for.
    pub(crate) of: Option<String>,
    pub epoch: i64,
    pub(crate) head: i64,
    pub family: Option<Id>,
    /// End of this credential. API tokens end by revocation only.
    pub expires_at: Option<Time>,
    scopes: Vec<String>,
}
impl Caller {
    pub fn owner(&self) -> Owner {
        Owner {
            workspace: self.principal.workspace,
            actor: self.principal.actor,
            connection: self.principal.connection,
            epoch: self.epoch,
        }
    }
    pub fn assurance(&self) -> Assurance {
        match self.via {
            Via::Cookie if self.human => Assurance::BrowserSession,
            Via::Bearer if self.human && self.principal.private => {
                Assurance::ProvenHumanInstallation
            }
            Via::ApiToken => Assurance::LegacyApiToken,
            _ => Assurance::AgentBearer,
        }
    }
    /// Core checks the person's rights. This checks that it is the person.
    pub fn may_send(&self, input: &Input) -> bool {
        self.meets(needs(input))
    }
    pub fn meets(&self, needs: Needs) -> bool {
        use Assurance::*;
        match needs {
            Needs::Rights => true,
            // Without its proof, or as a v1 token, it is still the person's name.
            Needs::NotSaved => !self.human || self.via == Via::Cookie,
            Needs::Person => matches!(self.assurance(), BrowserSession | ProvenHumanInstallation),
            Needs::Browser => self.assurance() == BrowserSession,
        }
    }
    pub fn reads(&self) -> bool {
        self.via != Via::Bearer || self.scopes.iter().any(|s| s == "read")
    }
    /// Scopes narrow a connection. They never add to the actor's own rights.
    pub fn permits(&self, op: &Operation) -> bool {
        let has = |scope: &str| self.scopes.iter().any(|s| s == scope);
        let touches_keys = op.kind != Kind::Read && op.name.starts_with("key.")
            || op.channel == OpChannel::Private;
        self.via != Via::Bearer
            || if touches_keys {
                has("keys")
            } else {
                has(if op.kind == Kind::Read {
                    "read"
                } else {
                    "write"
                })
            }
    }
}

struct Session {
    caller: Caller,
    proof_key: Vec<u8>,
    digest: Option<Vec<u8>>,
}
/// Not revoked, and for app sessions used within 30 days.
macro_rules! live_token {
    () => {
        "revoked_at IS NULL
           AND NOT (app_session AND coalesce(last_used_at,created_at)<now()-interval '30 days')"
    };
}
/// One rule for every credential: live connection, enabled actor and owner,
/// no removed login, live token family where one exists.
async fn session(
    app: &App,
    workspace: Id,
    connection: Id,
    family: Option<Id>,
    via: Via,
) -> Result<Session, ErrorCode> {
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    let row = sqlx::query(concat!(
        "SELECT a.id,a.kind,a.role,a.name,o.name AS of,c.scopes,c.proof_public_key,w.access_epoch,w.sync_seq,
                f.expires_at,f.current_digest,
                coalesce(c.last_used_at<now()-interval '10 minutes',true) AS stale
         FROM connections c
         JOIN actors a ON a.workspace_id=c.workspace_id AND a.id=c.actor_id
         JOIN workspaces w ON w.id=c.workspace_id
         LEFT JOIN actors o ON o.workspace_id=a.workspace_id AND o.id=a.owner_id
         LEFT JOIN token_families f ON f.workspace_id=c.workspace_id AND f.connection_id=c.id
         WHERE c.workspace_id=$1 AND c.id=$2 AND c.revoked_at IS NULL AND c.archived_at IS NULL
           AND a.enabled AND a.archived_at IS NULL
           AND (o.id IS NULL OR (o.enabled AND o.archived_at IS NULL))
           AND NOT EXISTS (SELECT FROM removed_logins r WHERE r.workspace_id=c.workspace_id
             AND lower(r.email) IN (lower(a.verified_email),lower(o.verified_email)))
           AND ($3::uuid IS NULL OR (f.id=$3 AND f.revoked_at IS NULL
             AND f.expires_at>clock_timestamp()))
           AND (NOT $4 OR EXISTS (SELECT FROM api_tokens WHERE workspace_id=$1 AND id=$2 AND ",
        live_token!(),
        "))"
    ))
    .bind(workspace)
    .bind(connection)
    .bind(family)
    .bind(via == Via::ApiToken)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?
    .ok_or(ErrorCode::Unauthenticated)?;
    if row.get("stale") {
        // For the list of computers. It neither waits for anybody nor keeps a request from working.
        let seen = sqlx::query(
            "UPDATE connections SET last_used_at=now() WHERE workspace_id=$1 AND id IN (SELECT id
               FROM connections WHERE workspace_id=$1 AND id=$2 FOR NO KEY UPDATE SKIP LOCKED)",
        )
        .bind(workspace)
        .bind(connection)
        .execute(&mut *tx)
        .await;
        match seen {
            Ok(_) => tx.commit().await.map_err(db)?,
            Err(e) => tracing::warn!("last use not saved: {e}"),
        }
    }
    Ok(Session {
        caller: Caller {
            principal: Principal {
                workspace,
                actor: row.get("id"),
                connection,
                private: false,
            },
            via,
            human: row.get::<&str, _>("kind") == "human",
            admin: matches!(row.get("role"), "owner" | "admin"),
            name: row.get("name"),
            of: row.get("of"),
            epoch: row.get("access_epoch"),
            head: row.get("sync_seq"),
            family,
            expires_at: family.and(row.get("expires_at")),
            scopes: row.get("scopes"),
        },
        proof_key: row.get("proof_public_key"),
        digest: row.get("current_digest"),
    })
}

/// Repeats the revocation checks for a long-lived stream.
pub(crate) async fn recheck(app: &App, caller: &Caller) -> Result<Caller, ErrorCode> {
    if caller.expires_at.is_some_and(|t| t <= Utc::now()) {
        return Err(ErrorCode::Unauthenticated);
    }
    let p = caller.principal;
    let mut fresh = session(app, p.workspace, p.connection, caller.family, caller.via)
        .await?
        .caller;
    fresh.expires_at = caller.expires_at;
    if fresh.principal.actor != p.actor {
        return Err(ErrorCode::Unauthenticated);
    }
    Ok(fresh)
}

fn id_at(bytes: &[u8], at: usize) -> Id {
    Id::from_bytes(bytes[at..at + 16].try_into().expect("token layout"))
}
fn int_at(bytes: &[u8], at: usize) -> i64 {
    i64::from_be_bytes(bytes[at..at + 8].try_into().expect("token layout"))
}
/// workspace, family, connection, expiry
pub(crate) fn access_token(
    app: &App,
    workspace: Id,
    family: Id,
    connection: Id,
    until: Time,
) -> String {
    app.keys.sign_token(
        ACCESS,
        &[
            workspace.as_bytes().as_slice(),
            family.as_bytes(),
            connection.as_bytes(),
            &until.timestamp().to_be_bytes(),
        ]
        .concat(),
    )
}
pub(crate) struct Access {
    pub workspace: Id,
    pub family: Id,
    pub connection: Id,
    pub until: i64,
}
pub(crate) fn open_access(app: &App, token: &str) -> Option<Access> {
    let bytes = app.keys.open_token::<56>(ACCESS, token)?;
    Some(Access {
        workspace: id_at(&bytes, 0),
        family: id_at(&bytes, 16),
        connection: id_at(&bytes, 32),
        until: int_at(&bytes, 48),
    })
}
pub(crate) fn refresh_token(app: &App, workspace: Id, family: Id, generation: i64) -> String {
    app.keys.sign_token(
        REFRESH,
        &[
            workspace.as_bytes().as_slice(),
            family.as_bytes(),
            &generation.to_be_bytes(),
            &random::<32>(),
        ]
        .concat(),
    )
}
pub(crate) struct Refresh {
    pub workspace: Id,
    pub family: Id,
    pub generation: i64,
}
pub(crate) fn open_refresh(app: &App, token: &str) -> Option<Refresh> {
    let bytes = app.keys.open_token::<72>(REFRESH, token)?;
    Some(Refresh {
        workspace: id_at(&bytes, 0),
        family: id_at(&bytes, 16),
        generation: int_at(&bytes, 32),
    })
}

/// Identity of a request. `body` is covered by the installation proof.
pub async fn authenticate(app: &App, parts: &Parts, body: &[u8]) -> Result<Caller, ErrorCode> {
    let Some(value) = parts.headers.get(header::AUTHORIZATION) else {
        return browser(app, parts).await;
    };
    let token = value
        .to_str()
        .ok()
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.trim())
        .ok_or(ErrorCode::Unauthenticated)?;
    if token.starts_with("zk_") {
        return api_token(app, token).await;
    }
    let access = open_access(app, token).ok_or(ErrorCode::Unauthenticated)?;
    let until = chrono::DateTime::from_timestamp(access.until, 0)
        .filter(|t| *t > Utc::now())
        .ok_or(ErrorCode::Unauthenticated)?;
    let found = session(
        app,
        access.workspace,
        access.connection,
        Some(access.family),
        Via::Bearer,
    )
    .await?;
    let mut caller = found.caller;
    caller.expires_at = Some(until);
    caller.principal.private =
        proof(app, access.workspace, &found.proof_key, parts, body, token).await?;
    Ok(caller)
}

/// The signed-in browser. State-changing requests must come from our origin.
async fn browser(app: &App, parts: &Parts) -> Result<Caller, ErrorCode> {
    let token = cookie(&parts.headers, session_cookie(app)).ok_or(ErrorCode::Unauthenticated)?;
    let upgrade = parts.headers.contains_key(header::UPGRADE);
    if (upgrade || !matches!(parts.method, Method::GET | Method::HEAD))
        && !same_origin(app, &parts.headers)
    {
        return Err(ErrorCode::Forbidden);
    }
    let bytes = app
        .keys
        .open_token::<64>(SESSION, token)
        .ok_or(ErrorCode::Unauthenticated)?;
    let found = session(
        app,
        id_at(&bytes, 0),
        id_at(&bytes, 32),
        Some(id_at(&bytes, 16)),
        Via::Cookie,
    )
    .await?;
    if !found
        .digest
        .is_some_and(|d| same(&d, &sha256(token.as_bytes())))
    {
        return Err(ErrorCode::Unauthenticated);
    }
    Ok(found.caller)
}

/// A v1 `zk_` token. It gets one durable connection so receipts and audit work.
async fn api_token(app: &App, token: &str) -> Result<Caller, ErrorCode> {
    let prefix = token.get(..15).ok_or(ErrorCode::Unauthenticated)?;
    let mut tx = app.at_home().await?;
    let row = sqlx::query(concat!(
        "SELECT workspace_id,id,actor_id,name,token_hash,
                last_used_at IS NULL OR last_used_at<now()-interval '1 minute' OR NOT EXISTS (
                  SELECT FROM connections c WHERE c.workspace_id=t.workspace_id AND c.id=t.id) AS stale
         FROM api_tokens t WHERE prefix=$1 AND ",
        live_token!()
    ))
    .bind(prefix)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let digest = hex::encode(sha256(token.as_bytes()));
    // Compare in the missing case too, so both answers take the same path.
    let expected = row.as_ref().map_or("", |r| r.get("token_hash"));
    if !same(expected.to_ascii_lowercase().as_bytes(), digest.as_bytes()) {
        return Err(ErrorCode::Unauthenticated);
    }
    let row = row.ok_or(ErrorCode::Unauthenticated)?;
    let (workspace, id): (Id, Id) = (row.get("workspace_id"), row.get("id"));
    if row.get("stale") {
        crate::set_scope(&mut tx, workspace, Id::nil()).await?;
        sqlx::query(
            "INSERT INTO connections(workspace_id,id,actor_id,device_label,client_id,proof_public_key,scopes)
             VALUES($1,$2,$3,$4,'zack-v1-token','',$5) ON CONFLICT (workspace_id,id) DO NOTHING",
        )
        .bind(workspace)
        .bind(id)
        .bind(row.get::<Id, _>("actor_id"))
        .bind(row.get::<&str, _>("name"))
        .bind(SCOPES.map(str::to_owned).to_vec())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query("UPDATE api_tokens SET last_used_at=now() WHERE workspace_id=$1 AND id=$2")
            .bind(workspace)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
    }
    // Release even a fresh token lookup before session opens its transaction.
    tx.commit().await.map_err(db)?;
    Ok(session(app, workspace, id, None, Via::ApiToken)
        .await?
        .caller)
}

/// Method, path with query, body digest, token digest, timestamp and nonce,
/// joined by LF. Digests are lowercase hex SHA-256. The token is the bearer
/// token, the posted refresh token on `/oauth/token`, or the empty string.
/// `zack-cli/src/proof.rs` signs the same bytes.
pub fn proof_message(
    method: &str,
    target: &str,
    body: &[u8],
    token: &str,
    timestamp: &str,
    nonce: &str,
) -> String {
    let token = hex::encode(sha256(token.as_bytes()));
    let body = hex::encode(sha256(body));
    format!("{method}\n{target}\n{body}\n{token}\n{timestamp}\n{nonce}")
}

/// `Ok(false)` without proof headers. A used nonce is stored before success.
pub(crate) async fn proof(
    app: &App,
    workspace: Id,
    public_key: &[u8],
    parts: &Parts,
    body: &[u8],
    token: &str,
) -> Result<bool, ErrorCode> {
    let get = |name: &str| text(&parts.headers, name);
    let (timestamp, nonce, signature) = match (
        get("x-zack-timestamp"),
        get("x-zack-nonce"),
        get("x-zack-proof"),
    ) {
        (None, None, None) => return Ok(false),
        (Some(t), Some(n), Some(s)) => (t, n, s),
        _ => return Err(ErrorCode::Unauthenticated),
    };
    let fresh = timestamp
        .parse::<i64>()
        .is_ok_and(|t| Utc::now().timestamp().abs_diff(t) <= 60);
    let nonce_valid = (16..=128).contains(&nonce.len())
        && nonce
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._~=+/-".contains(&b));
    if !fresh || !nonce_valid || public_key.len() != 32 {
        return Err(ErrorCode::Unauthenticated);
    }
    let target = parts
        .uri
        .path_and_query()
        .map_or(parts.uri.path(), |p| p.as_str());
    let message = proof_message(parts.method.as_str(), target, body, token, timestamp, nonce);
    let signature = unb64(signature).ok_or(ErrorCode::Unauthenticated)?;
    UnparsedPublicKey::new(&ED25519, public_key)
        .verify(message.as_bytes(), &signature)
        .map_err(|_| ErrorCode::Unauthenticated)?;
    let digests = app.keys.macs(
        "nonce",
        &[workspace.as_bytes(), public_key, nonce.as_bytes()],
    );
    if !burn(app, workspace, "nonce", &digests, TimeDelta::seconds(150)).await? {
        tracing::warn!(target: "security", %workspace, "replayed installation proof");
        return Err(ErrorCode::Unauthenticated);
    }
    Ok(true)
}

/// Stores a one-time digest. `false` means it was used before, under the current
/// key or, right after a rotation, under the previous one.
pub(crate) async fn burn(
    app: &App,
    workspace: Id,
    kind: &str,
    digests: &[[u8; 32]],
    keep: TimeDelta,
) -> Result<bool, ErrorCode> {
    let (digest, earlier) = digests.split_first().ok_or(ErrorCode::Unavailable)?;
    let earlier: Vec<&[u8]> = earlier.iter().map(<[u8; 32]>::as_slice).collect();
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    let stored = sqlx::query(
        "INSERT INTO auth_challenges(workspace_id,kind,purpose,lookup_digest,state,expires_at,consumed_at)
         SELECT $1,$2,'replay',$3,'consumed',now()+$4,now()
         WHERE NOT EXISTS(SELECT FROM auth_challenges WHERE lookup_digest=ANY($5))
         ON CONFLICT (lookup_digest) DO NOTHING",
    )
    .bind(workspace)
    .bind(kind)
    .bind(digest.as_slice())
    .bind(keep)
    .bind(earlier)
    .execute(&mut *tx)
    .await
    .map_err(db)?
    .rows_affected();
    tx.commit().await.map_err(db)?;
    Ok(stored == 1)
}

/// Whether `burn` has stored one of these digests.
pub(crate) async fn burned(
    app: &App,
    workspace: Id,
    digests: &[[u8; 32]],
) -> Result<bool, ErrorCode> {
    let digests: Vec<&[u8]> = digests.iter().map(<[u8; 32]>::as_slice).collect();
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM auth_challenges WHERE workspace_id=$1 AND purpose='replay'
         AND lookup_digest=ANY($2))",
    )
    .bind(workspace)
    .bind(digests)
    .fetch_one(&mut *tx)
    .await
    .map_err(db)
}

/// Drops spent replay digests and challenges nobody can answer any more.
pub(crate) async fn purge(tx: &mut Tx<'_>, workspace: Id) -> Result<(), ErrorCode> {
    // Workspace before families, as everywhere. The inserts that follow take this
    // lock for their foreign key anyway, but only after the family rows.
    sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR KEY SHARE")
        .bind(workspace)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    sqlx::query(
        "DELETE FROM auth_challenges WHERE workspace_id=$1 AND expires_at<now()
         AND (purpose='replay' OR expires_at<now()-CASE kind WHEN 'device' THEN interval '1 day'
           ELSE interval '1 hour' END)",
    )
    .bind(workspace)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    sqlx::query(
        "UPDATE token_families SET sealed_successor=NULL,grace_until=NULL
         WHERE workspace_id=$1 AND grace_until<now()",
    )
    .bind(workspace)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

pub(crate) fn allowed_origin(app: &App, origin: &str) -> bool {
    origin == app.core.public_origin || app.core.dev_mode && is_loopback(origin)
}
/// Our pages send `no-referrer`, which makes browsers post `Origin: null`.
/// `Sec-Fetch-Site` then carries the answer, and page scripts cannot set it. Without either of
/// them nobody knows where a request comes from, so it changes nothing.
pub(crate) fn same_origin(app: &App, headers: &HeaderMap) -> bool {
    let ours = text(headers, "sec-fetch-site") == Some("same-origin");
    match headers.get(header::ORIGIN).map(HeaderValue::to_str) {
        None | Some(Ok("null")) => ours,
        Some(Ok(origin)) => allowed_origin(app, origin),
        Some(Err(_)) => false,
    }
}
pub(crate) fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(name)?.strip_prefix('='))
}
/// The prefix makes a browser refuse the cookie from anybody but this very host.
pub(crate) fn cookie_name(app: &App, name: &str) -> String {
    format!("{}{name}", if app.secure() { "__Host-" } else { "" })
}
pub(crate) fn session_cookie(app: &App) -> &'static str {
    if app.secure() {
        "__Host-zack_session"
    } else {
        "zack_session"
    }
}
pub(crate) fn set_cookie(app: &App, name: &str, value: &str, seconds: i64) -> HeaderValue {
    let secure = if app.secure() { "; Secure" } else { "" };
    format!("{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={seconds}{secure}")
        .parse()
        .expect("cookie characters")
}

/// One spelling per address, so a client cannot vary it to get a fresh limit.
/// Some proxies add the port.
fn parse_ip(text: &str) -> Option<IpAddr> {
    let ip = text
        .parse()
        .or_else(|_| text.parse::<SocketAddr>().map(|a| a.ip()))
        .ok()?;
    Some(ip.to_canonical())
}
pub(crate) fn client_ip(app: &App, parts: &Parts) -> Option<IpAddr> {
    app.config
        .trust_proxy
        .then(|| nearest(&parts.headers, "x-forwarded-for").and_then(parse_ip))
        .flatten()
        .or_else(|| peer_ip(&parts.extensions))
}
/// Where a request comes from, to compare two of them: the public address, for IPv6 the network
/// that one connection gets. Nothing when it is not certain, and nothing equals nothing here.
pub(crate) fn network(app: &App, parts: &Parts) -> Option<String> {
    let ip = if app.config.trust_proxy {
        nearest(&parts.headers, "x-forwarded-for").and_then(parse_ip)?
    } else if ["forwarded", "x-forwarded-for", "x-real-ip"]
        .iter()
        .any(|name| parts.headers.contains_key(*name))
    {
        // A proxy that nobody told us about. Everybody would come from its address.
        return None;
    } else {
        peer_ip(&parts.extensions)?
    };
    Some(match ip {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) if ip.is_loopback() => ip.to_string(),
        IpAddr::V6(ip) => {
            let [a, b, c, d, ..] = ip.segments();
            format!("{a:x}:{b:x}:{c:x}:{d:x}::/64")
        }
    })
}
/// Requests without any known address share one limit instead of having none.
pub(crate) fn throttle(app: &App, parts: &Parts, what: &str, max: u32) -> Result<(), ErrorCode> {
    let ip = client_ip(app, parts).map_or_else(|| "unknown".into(), |ip| ip.to_string());
    app.limiter
        .hit(format!("{what}/{ip}"), max, Duration::from_secs(600))
}

// Email sign-in

fn address(email: &str) -> Result<String, ErrorCode> {
    let email = email.trim().to_lowercase();
    let valid = email.len() <= 254
        && !email.chars().any(|c| c.is_whitespace() || c.is_control())
        && email.split_once('@').is_some_and(|(local, host)| {
            !local.is_empty() && host.contains('.') && !host.contains('@') && !host.starts_with('.')
        });
    valid.then_some(email).ok_or(ErrorCode::InvalidInput)
}

/// Seconds in which a second press of the same button counts as the first one.
const SAME_TAP: u64 = 10;

/// Issues a code when the address may sign in. Every caller gets an ID and the
/// same answer, so the reply does not tell members from strangers. `once` names one
/// submitted form.
pub(crate) async fn start_login(
    app: &Arc<App>,
    parts: &Parts,
    email: &str,
    workspace: Option<Id>,
    next: Option<&str>,
    once: Option<Id>,
) -> Result<Id, ErrorCode> {
    let email = address(email)?;
    throttle(app, parts, "email", 30)?;
    let tap = once.map(|id| format!("tap/{id}"));
    if !tap.as_ref().is_some_and(|tap| app.limiter.knows(tap)) {
        app.limiter
            .hit(format!("email/{email}"), 5, Duration::from_secs(600))?;
        // Only now. A press that the limit refused must not open the way for the next one.
        if let Some(tap) = tap {
            // Both of two simultaneous taps get here. The insert below tells them apart.
            let _ = app.limiter.hit(tap, 1, Duration::from_secs(SAME_TAP));
        }
    }
    let console = app.core.dev_mode && is_loopback(&app.core.public_origin);
    let mailer = app
        .config
        .resend_api_key
        .clone()
        .zip(app.config.mail_from.clone());
    if !console && mailer.is_none() {
        tracing::error!("sign-in mail needs RESEND_API_KEY and RESEND_FROM");
        return Err(ErrorCode::Unavailable);
    }
    let mut id = once.unwrap_or_else(Id::new_v4);
    let Some((workspace, actor)) = login_target(app, &email, workspace).await? else {
        tracing::info!(target: "security", "sign-in requested for an unknown or removed login");
        return Ok(id);
    };
    let code = loop {
        // Rejection sampling keeps every code equally likely.
        let n = u32::from_be_bytes(random());
        if n < 4_294_000_000 {
            break format!("{:06}", n % 1_000_000);
        }
    };
    let magic = b64(&random::<32>());
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    purge(&mut tx, workspace).await?;
    loop {
        let stored = sqlx::query(
            "INSERT INTO auth_challenges(workspace_id,id,actor_id,kind,purpose,lookup_digest,verifier_digest,expires_at)
             VALUES($1,$2,$3,'otp',$4,$5,$6,now()+interval '10 minutes')
             ON CONFLICT (workspace_id,id) DO NOTHING",
        )
        .bind(workspace)
        .bind(id)
        .bind(actor)
        .bind(format!("login:{email}"))
        .bind(sha256(magic.as_bytes()).as_slice())
        .bind(
            app.keys
                .mac("otp", &[id.as_bytes(), code.as_bytes()])
                .as_slice(),
        )
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .rows_affected();
        if stored == 1 {
            break;
        }
        // Another tap on the same form was first. Its code is on the way.
        let fresh: bool = sqlx::query_scalar(
            "SELECT created_at>now()-make_interval(secs=>$3) FROM auth_challenges
             WHERE workspace_id=$1 AND id=$2",
        )
        .bind(workspace)
        .bind(id)
        .bind(SAME_TAP as f64)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        if fresh {
            return Ok(id);
        }
        // The same page again after a while: the person wants another code.
        id = Id::new_v4();
    }
    tx.commit().await.map_err(db)?;
    let link = next.map(|path| format!("{}{path}?m={magic}", app.core.public_origin));
    if console {
        eprintln!("\n[zack dev] Sign-in code for {email}: {code}");
        if let Some(link) = &link {
            eprintln!("[zack dev] Or open {link}");
        }
        return Ok(id);
    }
    // Sent in the background. Waiting here would reveal who is a member.
    if let Some((key, from)) = mailer {
        tokio::spawn(send_code(key, from, email, code, link, id));
    }
    Ok(id)
}
async fn send_code(
    key: String,
    from: String,
    to: String,
    code: String,
    link: Option<String>,
    id: Id,
) {
    let link = link.map_or(String::new(), |l| {
        format!("\n\nOr open this link once:\n{l}")
    });
    let body = serde_json::json!({
        "from": from, "to": [to], "subject": format!("{code} is your Zack code"),
        "text": format!("Your Zack sign-in code is {code}. It works once, for 10 minutes.{link}\n\nIf you did not ask for it, ignore this mail."),
    });
    let sent = async {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()?
            .post("https://api.resend.com/emails")
            .bearer_auth(key)
            .header("Idempotency-Key", id.to_string())
            .json(&body)
            .send()
            .await?
            .error_for_status()
    };
    if let Err(error) = sent.await {
        let error = error.without_url();
        tracing::error!(%error, challenge = %id, "sign-in mail failed");
    }
}

/// The person behind an address, or the first person of an empty development
/// workspace. `None` covers strangers and removed logins alike.
async fn login_target(
    app: &App,
    email: &str,
    pinned: Option<Id>,
) -> Result<Option<(Id, Option<Id>)>, ErrorCode> {
    // A server set up for one workspace never signs anybody into another.
    if app.config.workspace.is_some() && pinned.is_some_and(|id| Some(id) != app.config.workspace) {
        return Ok(None);
    }
    let pinned = pinned.or(app.config.workspace);
    let home = match pinned {
        Some(id) => Some(id),
        None => app.home().await?,
    };
    let mut tx = app.scoped(home.unwrap_or_default(), Id::nil()).await?;
    let found: Option<(Id, Id)> = sqlx::query_as(
        "SELECT a.workspace_id,a.id FROM actors a
         WHERE lower(a.verified_email)=$1 AND a.kind='human' AND a.enabled AND a.archived_at IS NULL
           AND ($2::uuid IS NULL OR a.workspace_id=$2)
           AND NOT EXISTS (SELECT FROM removed_logins r
             WHERE r.workspace_id=a.workspace_id AND lower(r.email)=$1)
         ORDER BY a.workspace_id=$3 DESC NULLS LAST,a.created_at LIMIT 1",
    )
    .bind(email)
    .bind(pinned)
    .bind(home)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    if let Some((workspace, actor)) = found {
        return Ok(Some((workspace, Some(actor))));
    }
    if !app.core.dev_mode {
        return Ok(None);
    }
    let Some(home) = home else {
        let id: Id = sqlx::query_scalar(
            "INSERT INTO workspaces(slug) VALUES('dev-'||gen_random_uuid()) RETURNING id",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;
        return Ok(Some((id, None)));
    };
    let empty: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM workspaces WHERE id=$1)
            AND NOT EXISTS(SELECT FROM actors WHERE workspace_id=$1)
            AND NOT EXISTS(SELECT FROM removed_logins WHERE workspace_id=$1 AND lower(email)=$2)",
    )
    .bind(home)
    .bind(email)
    .fetch_one(&mut *tx)
    .await
    .map_err(db)?;
    Ok(empty.then_some((home, None)))
}

type Tap = Arc<tokio::sync::Mutex<Option<HeaderValue>>>;
/// Sign-ins of the last seconds, by browser, challenge and code. A browser drops the answer to the first of
/// two presses, so the second one gets the same answer again. Nothing here opens a session.
#[derive(Default)]
pub(crate) struct Taps(std::sync::Mutex<HashMap<[u8; 32], Tap>>);
impl Taps {
    /// The place of one press. It is gone again after `SAME_TAP`, with the cookie in it.
    fn of(app: &Arc<App>, key: [u8; 32]) -> Tap {
        let mut open = app.taps.0.lock().expect("taps");
        if let Some(tap) = open.get(&key) {
            return tap.clone();
        }
        let tap = Tap::default();
        // More than people can press. Whoever floods this only loses the second press.
        if open.len() < 10_000 {
            open.insert(key, tap.clone());
            let app = Arc::downgrade(app);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(SAME_TAP)).await;
                if let Some(app) = app.upgrade() {
                    app.taps.0.lock().expect("taps").remove(&key);
                }
            });
        }
        tap
    }
}
/// `finish_login` for a code that a page sent. `browser` is its cookie from before the sign-in. The
/// same code from the same browser within `SAME_TAP` is one press and leads to its one session.
pub(crate) async fn finish_code(
    app: &Arc<App>,
    parts: &Parts,
    browser: &str,
    challenge: Id,
    code: &str,
) -> Result<HeaderValue, ErrorCode> {
    let code = code.trim().to_owned();
    let key = [browser.as_bytes(), challenge.as_bytes(), code.as_bytes()];
    let tap = Taps::of(app, app.keys.mac("tap", &key));
    // Two presses at once: the second waits for the first.
    let mut done = tap.lock_owned().await;
    if let Some(cookie) = &*done {
        return Ok(cookie.clone());
    }
    let (app, parts) = (app.clone(), parts.clone());
    // A task of its own. The browser hangs up on the first of two presses, and that must not stop
    // the sign-in between using the code and keeping the answer.
    let sign_in = tokio::spawn(async move {
        let secret = Secret::Code {
            challenge,
            code: &code,
        };
        let (_, cookie) = finish_login(&app, &parts, secret).await?;
        *done = Some(cookie.clone());
        Ok(cookie)
    });
    sign_in.await.map_err(|_| ErrorCode::Unavailable)?
}

pub(crate) enum Secret<'a> {
    Code { challenge: Id, code: &'a str },
    Link(&'a str),
}
/// Consumes a challenge once and opens a browser session. Returns the cookie.
pub(crate) async fn finish_login(
    app: &App,
    parts: &Parts,
    secret: Secret<'_>,
) -> Result<(Id, HeaderValue), ErrorCode> {
    throttle(app, parts, "verify", 60)?;
    let mut tx = app.at_home().await?;
    // The attempt is counted and committed before the code is compared.
    let row = match &secret {
        Secret::Code { challenge, .. } => {
            sqlx::query(
                "UPDATE auth_challenges SET attempts=attempts+1 WHERE id=$1 AND kind='otp'
                 AND state='pending' AND attempts<5 AND expires_at>clock_timestamp() RETURNING *",
            )
            .bind(challenge)
            .fetch_optional(&mut *tx)
            .await
        }
        Secret::Link(token) => sqlx::query(
            "UPDATE auth_challenges SET attempts=attempts+1 WHERE lookup_digest=$1 AND kind='otp'
                 AND state='pending' AND attempts<5 AND expires_at>clock_timestamp() RETURNING *",
        )
        .bind(sha256(token.as_bytes()).as_slice())
        .fetch_optional(&mut *tx)
        .await,
    }
    .map_err(db)?
    .ok_or(ErrorCode::Unauthenticated)?;
    tx.commit().await.map_err(db)?;
    let (workspace, challenge): (Id, Id) = (row.get("workspace_id"), row.get("id"));
    if let Secret::Code { code, .. } = secret {
        let parts = [challenge.as_bytes().as_slice(), code.trim().as_bytes()];
        if !app.keys.verify("otp", &parts, row.get("verifier_digest")) {
            tracing::warn!(target: "security", %challenge, "wrong sign-in code");
            return Err(ErrorCode::Unauthenticated);
        }
    }
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    // The deadline holds here too, however long this waited for a connection.
    let consumed = sqlx::query(
        "UPDATE auth_challenges SET state='consumed',consumed_at=now()
         WHERE workspace_id=$1 AND id=$2 AND state='pending' AND expires_at>clock_timestamp()",
    )
    .bind(workspace)
    .bind(challenge)
    .execute(&mut *tx)
    .await
    .map_err(db)?
    .rows_affected();
    if consumed != 1 {
        return Err(ErrorCode::Unauthenticated);
    }
    let email = row
        .get::<&str, _>("purpose")
        .strip_prefix("login:")
        .ok_or(ErrorCode::Unauthenticated)?
        .to_owned();
    let actor = match row.get::<Option<Id>, _>("actor_id") {
        Some(actor) => actor,
        None => first_owner(app, &mut tx, workspace, &email).await?,
    };
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM actors a WHERE a.workspace_id=$1 AND a.id=$2 AND a.enabled
           AND a.archived_at IS NULL AND lower(a.verified_email)=$3
           AND NOT EXISTS (SELECT FROM removed_logins r WHERE r.workspace_id=$1 AND lower(r.email)=$3))",
    )
    .bind(workspace)
    .bind(actor)
    .bind(&email)
    .fetch_one(&mut *tx)
    .await
    .map_err(db)?;
    if !allowed {
        return Err(ErrorCode::Unauthenticated);
    }
    let cookie = open_browser_session(app, parts, &mut tx, workspace, actor).await?;
    tx.commit().await.map_err(db)?;
    tracing::info!(target: "security", %workspace, %actor, "signed in");
    Ok((actor, cookie))
}

/// Development only. The workspace lock admits exactly one first person.
async fn first_owner(
    app: &App,
    tx: &mut Tx<'_>,
    workspace: Id,
    email: &str,
) -> Result<Id, ErrorCode> {
    if !app.core.dev_mode {
        return Err(ErrorCode::Unauthenticated);
    }
    sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE")
        .bind(workspace)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    let name = email.split('@').next().unwrap_or(email);
    sqlx::query_scalar(
        "INSERT INTO actors(workspace_id,name,handle,kind,role,verified_email)
         SELECT $1,$2,$3,'human','owner',$4
         WHERE NOT EXISTS (SELECT FROM actors WHERE workspace_id=$1) RETURNING id",
    )
    .bind(workspace)
    .bind(name)
    .bind(handle(name))
    .bind(email)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(ErrorCode::Unauthenticated)
}
/// Lowercase ASCII letters, digits and single hyphens.
pub(crate) fn handle(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().take(60) {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "zack".into()
    } else {
        out.into()
    }
}

async fn open_browser_session(
    app: &App,
    parts: &Parts,
    tx: &mut Tx<'_>,
    workspace: Id,
    actor: Id,
) -> Result<HeaderValue, ErrorCode> {
    let (connection, family) = (Id::new_v4(), Id::new_v4());
    sqlx::query(
        "INSERT INTO connections(workspace_id,id,actor_id,device_label,client_id,proof_public_key,scopes)
         VALUES($1,$2,$3,$6,$4,'',$5)",
    )
    .bind(workspace)
    .bind(connection)
    .bind(actor)
    .bind(WEB_CLIENT)
    .bind(SCOPES.map(str::to_owned).to_vec())
    .bind(crate::html::browser_label(parts))
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    let token = app.keys.sign_token(
        SESSION,
        &[
            workspace.as_bytes().as_slice(),
            family.as_bytes(),
            connection.as_bytes(),
            &random::<16>(),
        ]
        .concat(),
    );
    sqlx::query(
        "INSERT INTO token_families(workspace_id,id,connection_id,current_digest,expires_at)
         VALUES($1,$2,$3,$4,now()+$5)",
    )
    .bind(workspace)
    .bind(family)
    .bind(connection)
    .bind(sha256(token.as_bytes()).as_slice())
    .bind(TimeDelta::days(SESSION_DAYS))
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(set_cookie(
        app,
        session_cookie(app),
        &token,
        SESSION_DAYS * 86_400,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmailInput {
    email: String,
    workspace: Option<Id>,
    /// `/connect/<code>` or `/approve/<id>` to return to from the mailed link.
    next: Option<String>,
}
async fn email(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    if !is_json(request.headers()) {
        return Ok(not_json());
    }
    let (parts, body) = read(request).await?;
    let input: EmailInput = fields(&parts.headers, &body).await?;
    let next = input.next.as_deref().filter(|path| {
        ["/connect/", "/approve/"].iter().any(|start| {
            path.strip_prefix(start).is_some_and(|rest| {
                !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        })
    });
    if next.is_none() && input.next.is_some() {
        return Err(ErrorCode::InvalidInput.into());
    }
    let id = start_login(&app, &parts, &input.email, input.workspace, next, None).await?;
    let body = serde_json::json!({
        "challenge_id": id, "expires_in": 600,
        "message": "If this address has access, a code is on its way.",
    });
    Ok(json(200, body.to_string()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifyInput {
    challenge_id: Option<Id>,
    #[serde(alias = "otp")]
    code: Option<String>,
    #[serde(alias = "magic")]
    token: Option<String>,
}
async fn verify(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    if !is_json(request.headers()) {
        return Ok(not_json());
    }
    let (parts, body) = read(request).await?;
    // Keeps another site from signing this browser in as somebody else.
    if !same_origin(&app, &parts.headers) {
        return Err(ErrorCode::Forbidden.into());
    }
    let input: VerifyInput = fields(&parts.headers, &body).await?;
    let secret = match (&input.challenge_id, &input.code, &input.token) {
        (Some(challenge), Some(code), None) => Secret::Code {
            challenge: *challenge,
            code,
        },
        (None, None, Some(token)) => Secret::Link(token),
        _ => return Err(ErrorCode::InvalidInput.into()),
    };
    let (actor, cookie) = finish_login(&app, &parts, secret).await.map_err(|code| {
        if code == ErrorCode::Unauthenticated {
            Problem::new(code, "This code is wrong, used or expired.")
        } else {
            code.into()
        }
    })?;
    let mut reply = json(200, serde_json::json!({ "actor_id": actor }).to_string());
    reply.headers_mut().insert(header::SET_COOKIE, cookie);
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frozen across CLI, server and app. `zack-cli` pins the same vector.
    #[test]
    fn proof_bytes_are_frozen() {
        assert_eq!(
            proof_message("POST", "/a?b=1", b"{}", "", "1700000000", "n"),
            "POST\n/a?b=1\n44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a\ne3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\n1700000000\nn"
        );
    }

    #[test]
    fn addresses_have_one_spelling() {
        let show = |text| parse_ip(text).map(|ip| ip.to_string());
        for same in ["1.2.3.4", "::ffff:1.2.3.4", "1.2.3.4:5678"] {
            assert_eq!(show(same).as_deref(), Some("1.2.3.4"), "{same}");
        }
        for same in ["2001:db8::1", "2001:0DB8:0::1", "[2001:db8::1]:443"] {
            assert_eq!(show(same).as_deref(), Some("2001:db8::1"), "{same}");
        }
        for bad in ["", "unknown", "1.2.3", "evil"] {
            assert_eq!(show(bad), None, "{bad}");
        }
    }
    #[test]
    fn addresses_and_handles() {
        assert_eq!(address(" Leo@Example.test ").unwrap(), "leo@example.test");
        for bad in [
            "",
            "leo",
            "@example.test",
            "a@b@c.de",
            "a b@c.de",
            "a@localhost",
        ] {
            assert!(address(bad).is_err(), "{bad}");
        }
        assert_eq!(
            handle("Claude on Leo's MacBook!"),
            "claude-on-leo-s-macbook"
        );
        assert_eq!(handle("—"), "zack");
    }
}
