//! Device grant, single-flight refresh rotation and revocation.
//! `zack_proto::fsm::oauth` decides every refresh, this module supplies facts.
use crate::{
    App, AppRef, Problem,
    auth::{self, Caller, SCOPES, Via},
    db, fields, html, json,
    keys::{b64, random, same, sha256, unb64},
    read,
    sync::advance,
};
use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderValue, header, request::Parts},
    response::Response,
    routing,
};
use chrono::{TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, postgres::PgRow};
use std::{sync::Arc, time::Duration};
use zack_core::Tx;
use zack_proto::{
    ErrorCode, Hint, Id, Time,
    fsm::oauth::{Ctx, Effect, Event, State as Fsm, step},
    loopback,
};

const ACCESS_SECONDS: i64 = 900;
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/oauth/device/code", routing::post(device_code))
        .route("/oauth/token", routing::post(token))
        .route("/oauth/revoke", routing::post(revoke))
}

/// RFC 6749 error body.
#[derive(Debug)]
pub(crate) struct Refusal(u16, &'static str, &'static str);
impl From<ErrorCode> for Refusal {
    fn from(code: ErrorCode) -> Self {
        match code {
            ErrorCode::Unauthenticated => PROOF,
            ErrorCode::Forbidden => Self(
                403,
                "access_denied",
                "A browser can only do this from a page of this server.",
            ),
            ErrorCode::RateLimited => Self(429, "slow_down", "Wait before you try again."),
            ErrorCode::InvalidInput => Self(
                400,
                "invalid_request",
                "A required field is missing or malformed.",
            ),
            _ => Self(503, "temporarily_unavailable", "Try again in a moment."),
        }
    }
}
impl From<Problem> for Refusal {
    fn from(problem: Problem) -> Self {
        problem.0.code.into()
    }
}
const PROOF: Refusal = Refusal(
    401,
    "invalid_client",
    "The installation proof is missing or invalid.",
);
const SPENT: Refusal = Refusal(
    400,
    "invalid_grant",
    "This grant is invalid, used or revoked. Run zack connect again.",
);
impl Refusal {
    fn reply(self) -> Response {
        let body = serde_json::json!({ "error": self.1, "error_description": self.2 });
        json(self.0, body.to_string())
    }
}
fn answer(result: Result<Response, Refusal>) -> Response {
    let mut reply = result.unwrap_or_else(Refusal::reply);
    reply
        .headers_mut()
        .insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    reply
}

// Device request

/// What the person approves. Stored in `auth_challenges.purpose`.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Purpose {
    pub label: String,
    /// The agent this installation acts as. `None` acts as the approving person.
    pub agent: Option<String>,
    pub scopes: Vec<String>,
    /// The client named a workspace, so only its people may approve.
    pub pinned: bool,
    /// The agents' request from the same computer, decided together with this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with: Option<Id>,
    /// What the computer calls itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// Where the program waits for the browser of the same computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back: Option<Back>,
    /// Somebody approved without typing the code. It counts once the program has the code that
    /// went to its own computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressed: Option<Pressed>,
}
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Back {
    pub address: String,
    pub state: String,
}
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Pressed {
    /// Digest of the code that went to the browser.
    code: String,
    until: Time,
    workspace: Id,
    actor: Id,
    private: bool,
}
impl Pressed {
    /// A new code for this person, and what is kept of it.
    pub(crate) fn new(by: &Caller, private: bool) -> (String, Self) {
        let code = b64(&random::<32>());
        let kept = Self {
            code: b64(&sha256(code.as_bytes())),
            until: Utc::now() + TimeDelta::minutes(1),
            workspace: by.principal.workspace,
            actor: by.principal.actor,
            private,
        };
        (code, kept)
    }
    fn is(&self, code: &str) -> bool {
        self.until > Utc::now()
            && same(
                b64(&sha256(code.as_bytes())).as_bytes(),
                self.code.as_bytes(),
            )
    }
}
#[derive(Deserialize)]
struct DeviceInput {
    client_id: String,
    #[serde(alias = "label")]
    device_label: String,
    /// Defaults to an agent named after the device, except for the Zack app.
    agent: Option<String>,
    scope: Option<String>,
    #[serde(alias = "pkce_challenge")]
    code_challenge: String,
    code_challenge_method: Option<String>,
    #[serde(alias = "public_key")]
    proof_public_key: String,
    workspace: Option<Id>,
    /// Device code of a waiting request for agents. One approval then answers both. Only
    /// who started that request knows the code, and the approval page names both.
    with: Option<String>,
    /// The name of the computer. The approval page and the list of computers show it.
    host: Option<String>,
    /// Where the program waits on its own computer, and what the browser has to bring along.
    redirect_uri: Option<String>,
    state: Option<String>,
}
fn label(text: &str) -> bool {
    (1..=120).contains(&text.trim().chars().count()) && !crate::deceives(text)
}

async fn device_code(State(app): AppRef, request: Request) -> Response {
    answer(start_device(&app, request).await)
}
async fn start_device(app: &App, request: Request) -> Result<Response, Refusal> {
    let (parts, body) = read(request).await?;
    auth::throttle(app, &parts, "device", 60)?;
    let input: DeviceInput = fields(&parts.headers, &body).await?;
    let key = unb64(&input.proof_public_key).filter(|k| k.len() == 32);
    let challenge = unb64(&input.code_challenge).filter(|c| c.len() == 32);
    let client = (1..=80).contains(&input.client_id.len())
        && input
            .client_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    let (Some(key), Some(challenge)) = (key, challenge) else {
        return Err(ErrorCode::InvalidInput.into());
    };
    if !client
        || !label(&input.device_label)
        || input.agent.as_deref().is_some_and(|a| !label(a))
        || input.host.as_deref().is_some_and(|h| !label(h))
        || input.code_challenge_method.is_some_and(|m| m != "S256")
        || input.client_id == auth::WEB_CLIENT
    {
        return Err(ErrorCode::InvalidInput.into());
    }
    let scopes: Vec<String> = match input.scope.as_deref().map(str::trim) {
        None | Some("") => SCOPES.map(str::to_owned).to_vec(),
        Some(list) => list.split_whitespace().map(str::to_owned).collect(),
    };
    // Private access is the owner's choice on the approval page, never asked for.
    if scopes.iter().any(|s| !SCOPES.contains(&s.as_str())) {
        return Err(Refusal(400, "invalid_scope", "Use read, write or keys."));
    }
    let name = input.device_label.trim().to_owned();
    let agent = match input.agent {
        Some(agent) => Some(agent.trim().to_owned()),
        None => (input.client_id != "zack-app").then(|| name.clone()),
    };
    if input.with.is_some() && agent.is_some() {
        return Err(ErrorCode::InvalidInput.into());
    }
    let back = match (input.redirect_uri, input.state) {
        (None, None) => None,
        (Some(address), Some(state)) if loopback::allowed(&address) && loopback::opaque(&state) => {
            Some(Back { address, state })
        }
        _ => {
            return Err(Refusal(
                400,
                "invalid_request",
                "A redirect goes to http://127.0.0.1:<port>/zack or http://[::1]:<port>/zack, with a state of 32 to 128 characters.",
            ));
        }
    };
    let mut purpose = Purpose {
        label: name,
        agent,
        scopes,
        pinned: input.workspace.is_some(),
        with: None,
        host: input.host.map(|host| host.trim().to_owned()),
        back,
        pressed: None,
    };
    let workspace = match input.workspace {
        // The approval page and the poll look in the home workspace only, so a code
        // for another one could never be used.
        Some(id) if app.config.workspace.is_some_and(|home| home != id) => {
            return Err(Refusal(
                400,
                "invalid_request",
                "This server belongs to another workspace.",
            ));
        }
        Some(id) => id,
        None => app.home().await?.ok_or(ErrorCode::Unavailable)?,
    };
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    auth::purge(&mut tx, workspace).await?;
    let known: bool = sqlx::query_scalar("SELECT EXISTS(SELECT FROM workspaces WHERE id=$1)")
        .bind(workspace)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
    if !known {
        return Err(ErrorCode::InvalidInput.into());
    }
    if let Some(with) = &input.with {
        purpose.with = Some(waiting_agents(&mut tx, workspace, with).await?);
    }
    let device = b64(&random::<32>());
    let user = loop {
        let code = user_code();
        let taken: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM auth_challenges WHERE kind='device' AND verifier_digest=$1)",
        )
        .bind(sha256(code.as_bytes()).as_slice())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        if !taken {
            break code;
        }
    };
    let id = Id::new_v4();
    sqlx::query(
        "INSERT INTO auth_challenges(workspace_id,kind,purpose,lookup_digest,verifier_digest,
            pkce_challenge,client_id,proof_public_key,expires_at,id)
         VALUES($1,'device',$2,$3,$4,$5,$6,$7,now()+interval '10 minutes',$8)",
    )
    .bind(workspace)
    .bind(serde_json::to_string(&purpose).map_err(|_| ErrorCode::Unavailable)?)
    .bind(sha256(device.as_bytes()).as_slice())
    .bind(sha256(user.as_bytes()).as_slice())
    .bind(b64(&challenge))
    .bind(&input.client_id)
    .bind(key)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    tx.commit().await.map_err(db)?;
    // The link does not carry the code. Whoever gets it from somebody else has to ask them for it.
    let uri = format!("{}/connect/{}", app.core.public_origin, id.simple());
    let body = serde_json::json!({
        "device_code": device, "user_code": user, "verification_uri": uri,
        "verification_uri_complete": uri, "interval": 2, "expires_in": 600,
        // Tells a client that this server knows `with`.
        "linked": purpose.with.is_some(),
    });
    Ok(json(200, body.to_string()))
}
/// A request for agents that nobody has answered yet.
async fn waiting_agents(tx: &mut Tx<'_>, workspace: Id, code: &str) -> Result<Id, Refusal> {
    let found: Option<(Id, String)> = sqlx::query_as(
        "SELECT id,purpose FROM auth_challenges WHERE workspace_id=$1 AND kind='device'
         AND lookup_digest=$2 AND state='pending' AND expires_at>now()",
    )
    .bind(workspace)
    .bind(sha256(code.as_bytes()).as_slice())
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    found
        .filter(|(_, purpose)| {
            serde_json::from_str(purpose).is_ok_and(|p: Purpose| p.agent.is_some())
        })
        .map(|(id, _)| id)
        .ok_or(ErrorCode::InvalidInput.into())
}
/// Four consonants and four digits, so no code spells a word.
fn user_code() -> String {
    let pick = |alphabet: &[u8]| loop {
        let [byte] = random::<1>();
        let limit = 256 / alphabet.len() * alphabet.len();
        if usize::from(byte) < limit {
            break char::from(alphabet[usize::from(byte) % alphabet.len()]);
        }
    };
    let letters: String = (0..4).map(|_| pick(b"BCDFGHJKLMNPQRSTVWXZ")).collect();
    let digits: String = (0..4).map(|_| pick(b"0123456789")).collect();
    format!("{letters}-{digits}")
}
/// The form a person may have typed: any case, with or without the hyphen or a space.
pub(crate) fn normal_code(text: &str) -> Option<String> {
    let code: String = text
        .chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .collect();
    let code = code.to_ascii_uppercase();
    let (letters, digits) = code.split_at_checked(4)?;
    (code.len() == 8
        && letters.bytes().all(|b| b.is_ascii_uppercase())
        && digits.bytes().all(|b| b.is_ascii_digit()))
    .then(|| format!("{letters}-{digits}"))
}

// Token endpoint

#[derive(Deserialize)]
struct TokenInput {
    grant_type: String,
    client_id: Option<String>,
    device_code: Option<String>,
    #[serde(alias = "pkce_verifier")]
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    /// What the browser brought to the program on its own computer.
    code: Option<String>,
}
#[derive(Serialize)]
struct Tokens {
    access_token: String,
    refresh_token: String,
    token_type: &'static str,
    expires_in: i64,
    connection_id: Id,
    actor_id: Id,
    workspace_id: Id,
}

async fn token(State(app): AppRef, request: Request) -> Response {
    let run = async {
        let (parts, body) = read(request).await?;
        let input: TokenInput = fields(&parts.headers, &body).await?;
        match input.grant_type.as_str() {
            DEVICE_GRANT => redeem_device(&app, &parts, &body, input).await,
            "refresh_token" => {
                let token = input.refresh_token.ok_or(ErrorCode::InvalidInput)?;
                refresh(&app, &parts, &body, &token).await
            }
            _ => Err(Refusal(
                400,
                "unsupported_grant_type",
                "Use the device or refresh grant.",
            )),
        }
    };
    answer(run.await)
}

struct Family {
    workspace: Id,
    id: Id,
    connection: Id,
    actor: Id,
}
impl Family {
    /// One token pair, serialized once so a replay is byte-identical.
    fn issue(
        &self,
        app: &App,
        generation: i64,
        deadline: Time,
    ) -> Result<(Vec<u8>, String), ErrorCode> {
        let seconds = ACCESS_SECONDS.min((deadline - Utc::now()).num_seconds().max(0));
        let until = Utc::now() + TimeDelta::seconds(seconds);
        let refresh = auth::refresh_token(app, self.workspace, self.id, generation);
        let body = serde_json::to_vec(&Tokens {
            access_token: auth::access_token(app, self.workspace, self.id, self.connection, until),
            refresh_token: refresh.clone(),
            token_type: "Bearer",
            expires_in: seconds,
            connection_id: self.connection,
            actor_id: self.actor,
            workspace_id: self.workspace,
        });
        Ok((body.map_err(|_| ErrorCode::Unavailable)?, refresh))
    }
    fn aad(&self) -> [&[u8]; 2] {
        [self.workspace.as_bytes(), self.id.as_bytes()]
    }
}

/// Writes the decision of a person about a request, and about the one of the agents with it.
pub(crate) async fn settle(
    app: &App,
    asked: Id,
    (workspace, actor): (Id, Id),
    state: &str,
    private: bool,
    requests: impl IntoIterator<Item = (Id, Purpose)>,
) -> Result<(), ErrorCode> {
    let mut tx = app.scoped(asked, actor).await?;
    let mut changed = 0;
    for (id, mut purpose) in requests {
        if private && purpose.agent.is_some() {
            purpose.scopes.push(auth::PRIVATE.into());
        }
        // Both were only for this decision.
        (purpose.back, purpose.pressed) = (None, None);
        // The request joins the workspace of the person who answers it.
        changed += sqlx::query(
            "UPDATE auth_challenges SET state=$3,workspace_id=$4,actor_id=$5,purpose=$6
             WHERE workspace_id=$1 AND id=$2 AND state='pending' AND expires_at>now()",
        )
        .bind(asked)
        .bind(id)
        .bind(state)
        .bind(workspace)
        .bind(actor)
        .bind(serde_json::to_string(&purpose).map_err(|_| ErrorCode::Unavailable)?)
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .rows_affected();
    }
    tx.commit().await.map_err(db)?;
    tracing::info!(target: "security", %workspace, %actor, state, changed, "device decision");
    Ok(())
}
async fn device_row(app: &App, digest: &[u8]) -> Result<PgRow, Refusal> {
    let mut tx = app.at_home().await?;
    let row = sqlx::query(
        "SELECT *,expires_at<=clock_timestamp() AS due FROM auth_challenges
         WHERE lookup_digest=$1 AND kind='device'",
    )
    .bind(digest)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    row.ok_or(SPENT)
}
async fn redeem_device(
    app: &App,
    parts: &Parts,
    body: &[u8],
    input: TokenInput,
) -> Result<Response, Refusal> {
    let device = input.device_code.ok_or(ErrorCode::InvalidInput)?;
    let digest = sha256(device.as_bytes());
    // No transaction stays open across the proof check, which needs its own.
    let mut row = device_row(app, &digest).await?;
    let mut arrived = None;
    if input.client_id.as_deref() != row.get("client_id") {
        return Err(Refusal(
            401,
            "invalid_client",
            "This code belongs to another client.",
        ));
    }
    match row.get("state") {
        "denied" => return Err(Refusal(400, "access_denied", "The request was denied.")),
        "consumed" => return Err(SPENT),
        _ if row.get("due") => {
            return Err(Refusal(
                400,
                "expired_token",
                "The code expired. Run zack connect again.",
            ));
        }
        "pending" if input.code.is_some() => {
            let id: Id = row.get("id");
            let asked = html::device(app, &id.simple().to_string()).await?;
            let asked = asked.ok_or(SPENT)?;
            let code = input.code.as_deref().unwrap_or_default();
            let pressed = asked.purpose.pressed.clone().filter(|p| p.is(code));
            let pressed = pressed.ok_or(SPENT)?;
            arrived = Some((asked, pressed));
        }
        "pending" => {
            // Twice the issued pace is tolerated before the client is slowed.
            app.limiter
                .hit(
                    format!("poll/{}", hex::encode(digest)),
                    10,
                    Duration::from_secs(10),
                )
                .map_err(|_| Refusal(400, "slow_down", "Poll at the issued interval."))?;
            return Err(Refusal(
                400,
                "authorization_pending",
                "Waiting for approval in the browser.",
            ));
        }
        "authorized" => {}
        _ => return Err(SPENT),
    }
    let workspace: Id = row.get("workspace_id");
    let verifier = input.code_verifier.unwrap_or_default();
    let pkce = (43..=128).contains(&verifier.len())
        && same(
            b64(&sha256(verifier.as_bytes())).as_bytes(),
            row.get::<&str, _>("pkce_challenge").as_bytes(),
        );
    if !pkce {
        return Err(Refusal(
            400,
            "invalid_grant",
            "The PKCE verifier does not match.",
        ));
    }
    let key: Vec<u8> = row.get("proof_public_key");
    if !auth::proof(app, workspace, &key, parts, body, "").await? {
        return Err(PROOF);
    }
    // The code, the verifier and the key are right, so the press was for this program.
    if let Some((asked, by)) = arrived {
        let person = (by.workspace, by.actor);
        settle(
            app,
            workspace,
            person,
            "authorized",
            by.private,
            asked.requests(),
        )
        .await?;
        row = device_row(app, &digest).await?;
        if row.get::<&str, _>("state") != "authorized" {
            return Err(SPENT);
        }
    }
    let workspace: Id = row.get("workspace_id");
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    let purpose: Purpose =
        serde_json::from_str(row.get("purpose")).map_err(|_| ErrorCode::Unavailable)?;
    let approver: Id = row.get::<Option<Id>, _>("actor_id").ok_or(SPENT)?;
    lock_workspace(&mut tx, workspace).await?;
    let enabled: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM actors WHERE workspace_id=$1 AND id=$2 AND enabled
         AND kind='human' AND archived_at IS NULL)",
    )
    .bind(workspace)
    .bind(approver)
    .fetch_one(&mut *tx)
    .await
    .map_err(db)?;
    let now: Time = clock(&mut tx).await?;
    let deadline = match step(
        Some(Fsm::Authorized {
            deadline: row.get("expires_at"),
        }),
        Event::Consume,
        Ctx {
            now,
            human_authorized: true,
            client_bound: true,
            pkce_valid: pkce,
            proof_valid: true,
            token_verified: true,
            disabled: !enabled,
        },
    ) {
        Ok((Fsm::Active { deadline, .. }, _)) => deadline,
        _ => return Err(SPENT),
    };
    let consumed = sqlx::query(
        "UPDATE auth_challenges SET state='consumed',consumed_at=now()
         WHERE workspace_id=$1 AND id=$2 AND state='authorized'",
    )
    .bind(workspace)
    .bind(row.get::<Id, _>("id"))
    .execute(&mut *tx)
    .await
    .map_err(db)?
    .rows_affected();
    if consumed != 1 {
        return Err(SPENT);
    }
    let actor = match &purpose.agent {
        Some(name) => agent(&mut tx, workspace, approver, name).await?,
        None => approver,
    };
    // The same installation reconnecting replaces its earlier connection.
    let replaced: Vec<(Id, Id)> = sqlx::query_as(
        "SELECT f.id,c.id FROM connections c JOIN token_families f
           ON f.workspace_id=c.workspace_id AND f.connection_id=c.id
         WHERE c.workspace_id=$1 AND c.actor_id=$2 AND c.proof_public_key=$3 AND c.revoked_at IS NULL",
    )
    .bind(workspace)
    .bind(actor)
    .bind(&key)
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;
    let mut subjects = vec![("actor", actor)];
    for (family, connection) in &replaced {
        subjects.extend(end_connection(&mut tx, workspace, *family, *connection).await?);
    }
    let family = Family {
        workspace,
        id: Id::new_v4(),
        connection: Id::new_v4(),
        actor,
    };
    sqlx::query(
        "INSERT INTO connections(workspace_id,id,actor_id,device_label,client_id,proof_public_key,scopes,host)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(workspace)
    .bind(family.connection)
    .bind(actor)
    .bind(&purpose.label)
    .bind(row.get::<&str, _>("client_id"))
    .bind(&key)
    .bind(&purpose.scopes)
    .bind(&purpose.host)
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    let (body, refresh) = family.issue(app, 0, deadline)?;
    sqlx::query(
        "INSERT INTO token_families(workspace_id,id,connection_id,generation,current_digest,expires_at)
         VALUES($1,$2,$3,0,$4,$5)",
    )
    .bind(workspace)
    .bind(family.id)
    .bind(family.connection)
    .bind(app.keys.mac("refresh", &[refresh.as_bytes()]).as_slice())
    .bind(deadline)
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    let hint = record(
        &mut tx,
        workspace,
        approver,
        None,
        "connection.create",
        &subjects,
    )
    .await?;
    tx.commit().await.map_err(db)?;
    for (_, connection) in replaced {
        app.forget(connection);
    }
    app.core.publish_hint(hint);
    tracing::info!(target: "security", %workspace, connection = %family.connection, "connected");
    Ok(json(200, body))
}

/// The person's agent of this name, created on first use.
async fn agent(tx: &mut Tx<'_>, workspace: Id, owner: Id, name: &str) -> Result<Id, ErrorCode> {
    let base = auth::handle(name);
    for n in 1..100 {
        let handle = if n == 1 {
            base.clone()
        } else {
            format!("{base}-{n}")
        };
        let taken: Option<(Id, bool)> = sqlx::query_as(
            "SELECT id,kind='agent' AND owner_id=$3 AND enabled AND archived_at IS NULL
             FROM actors WHERE workspace_id=$1 AND handle=$2",
        )
        .bind(workspace)
        .bind(&handle)
        .bind(owner)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?;
        match taken {
            Some((id, true)) => return Ok(id),
            Some(_) => {}
            None => {
                return sqlx::query_scalar(
                    "INSERT INTO actors(workspace_id,name,handle,kind,owner_id)
                     VALUES($1,$2,$3,'agent',$4) RETURNING id",
                )
                .bind(workspace)
                .bind(name)
                .bind(handle)
                .bind(owner)
                .fetch_one(&mut **tx)
                .await
                .map_err(db);
            }
        }
    }
    Err(ErrorCode::Unavailable)
}

async fn clock(tx: &mut Tx<'_>) -> Result<Time, ErrorCode> {
    // Not now(): that is the start of the transaction, before any lock wait.
    sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut **tx)
        .await
        .map_err(db)
}

/// Checked before the family is locked: the proof uses its own connection, and
/// a stolen token without the installation key changes nothing.
async fn proven(
    app: &App,
    workspace: Id,
    family: Id,
    parts: &Parts,
    body: &[u8],
    token: &str,
) -> Result<bool, ErrorCode> {
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    let key: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT c.proof_public_key FROM token_families f JOIN connections c
           ON c.workspace_id=f.workspace_id AND c.id=f.connection_id
         WHERE f.workspace_id=$1 AND f.id=$2",
    )
    .bind(workspace)
    .bind(family)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    drop(tx);
    match key {
        Some(key) => auth::proof(app, workspace, &key, parts, body, token).await,
        None => Ok(false),
    }
}

/// Always before a token family. A reconnect holds the workspace while it ends the
/// connection it replaces, so the other order can deadlock with it.
pub(crate) async fn lock_workspace(tx: &mut Tx<'_>, workspace: Id) -> Result<(), ErrorCode> {
    sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE")
        .bind(workspace)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    Ok(())
}
/// Locks the workspace, then the family. Every use may end in `finish`.
async fn locked_family(tx: &mut Tx<'_>, workspace: Id, family: Id) -> Result<PgRow, Refusal> {
    lock_workspace(tx, workspace).await?;
    // Facts are read after the locks are held, or a waiter would see old rows.
    sqlx::query("SELECT id FROM token_families WHERE workspace_id=$1 AND id=$2 FOR UPDATE")
        .bind(workspace)
        .bind(family)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    let row = sqlx::query(
        "SELECT f.*,c.actor_id,
            NOT a.enabled OR a.archived_at IS NOT NULL OR c.revoked_at IS NOT NULL
              OR coalesce(NOT o.enabled OR o.archived_at IS NOT NULL,false)
              OR EXISTS (SELECT FROM removed_logins r WHERE r.workspace_id=f.workspace_id
                AND lower(r.email) IN (lower(a.verified_email),lower(o.verified_email))) AS disabled
         FROM token_families f
         JOIN connections c ON c.workspace_id=f.workspace_id AND c.id=f.connection_id
         JOIN actors a ON a.workspace_id=c.workspace_id AND a.id=c.actor_id
         LEFT JOIN actors o ON o.workspace_id=a.workspace_id AND o.id=a.owner_id
         WHERE f.workspace_id=$1 AND f.id=$2",
    )
    .bind(workspace)
    .bind(family)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(SPENT)?;
    if row.get::<Option<Time>, _>("revoked_at").is_some() {
        return Err(SPENT);
    }
    Ok(row)
}

async fn refresh(app: &App, parts: &Parts, body: &[u8], token: &str) -> Result<Response, Refusal> {
    let claim = auth::open_refresh(app, token).ok_or(SPENT)?;
    if !proven(app, claim.workspace, claim.family, parts, body, token).await? {
        return Err(PROOF);
    }
    let mut tx = app.scoped(claim.workspace, Id::nil()).await?;
    let row = locked_family(&mut tx, claim.workspace, claim.family).await?;
    let generation: i64 = row.get("generation");
    let digests = app.keys.mac("refresh", &[token.as_bytes()]);
    let stored: Option<Vec<u8>> = match generation - claim.generation {
        0 => row.get("current_digest"),
        1 => row.get("previous_digest"),
        _ => None,
    };
    // Our MAC already proves that we issued the token. The digest pins the row.
    let verified = stored.is_none_or(|stored| {
        same(&stored, &digests) || app.keys.verify("refresh", &[token.as_bytes()], &stored)
    });
    let family = Family {
        workspace: claim.workspace,
        id: claim.family,
        connection: row.get("connection_id"),
        actor: row.get("actor_id"),
    };
    let deadline: Time = row.get("expires_at");
    let state = Fsm::Active {
        generation: generation.cast_unsigned(),
        grace_until: row.get("grace_until"),
        deadline,
    };
    let now = clock(&mut tx).await?;
    let (next, effects) = step(
        Some(state),
        Event::Refresh(claim.generation.cast_unsigned()),
        Ctx {
            now,
            human_authorized: false,
            client_bound: true,
            pkce_valid: true,
            proof_valid: true,
            token_verified: verified,
            disabled: row.get("disabled"),
        },
    )
    .map_err(|_| SPENT)?;
    if effects.contains(&Effect::ReplaySuccessor) {
        let sealed: Option<Vec<u8>> = row.get("sealed_successor");
        let body = sealed
            .and_then(|sealed| app.keys.open("successor", &family.aad(), &sealed))
            .ok_or(SPENT)?;
        return Ok(json(200, body));
    }
    if effects.contains(&Effect::Rotate) {
        let Fsm::Active {
            generation: next,
            grace_until,
            ..
        } = next
        else {
            return Err(SPENT);
        };
        let next = next.cast_signed();
        let (body, successor) = family.issue(app, next, deadline)?;
        sqlx::query(
            "UPDATE token_families SET generation=$3,previous_digest=current_digest,current_digest=$4,
                grace_until=$5,sealed_successor=$6 WHERE workspace_id=$1 AND id=$2",
        )
        .bind(family.workspace)
        .bind(family.id)
        .bind(next)
        .bind(app.keys.mac("refresh", &[successor.as_bytes()]).as_slice())
        .bind(grace_until)
        .bind(app.keys.seal("successor", &family.aad(), &body))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;
        return Ok(json(200, body));
    }
    tracing::warn!(target: "security", workspace = %family.workspace, connection = %family.connection,
        generation, presented = claim.generation, "refresh ended the token family");
    finish(app, tx, &family, "connection.revoke").await?;
    Err(SPENT)
}

/// Revokes the family, its connection and everything leased to it. The caller holds
/// the locks of `locked_family`.
async fn finish(app: &App, mut tx: Tx<'_>, family: &Family, op: &str) -> Result<(), ErrorCode> {
    let mut subjects = vec![("actor", family.actor)];
    subjects.extend(end_connection(&mut tx, family.workspace, family.id, family.connection).await?);
    let hint = record(
        &mut tx,
        family.workspace,
        family.actor,
        Some(family.connection),
        op,
        &subjects,
    )
    .await?;
    tx.commit().await.map_err(db)?;
    app.forget(family.connection);
    app.core.publish_hint(hint);
    Ok(())
}
pub(crate) async fn end_connection(
    tx: &mut Tx<'_>,
    workspace: Id,
    family: Id,
    connection: Id,
) -> Result<Vec<(&'static str, Id)>, ErrorCode> {
    for sql in [
        "UPDATE token_families SET revoked_at=clock_timestamp(),sealed_successor=NULL,
            previous_digest=NULL,grace_until=NULL WHERE workspace_id=$1 AND id=$2 AND connection_id=$3",
        "UPDATE connections SET revoked_at=clock_timestamp(),rev=rev+1,updated_at=clock_timestamp(),
            access_epoch=access_epoch+1 WHERE workspace_id=$1 AND $2::uuid IS NOT NULL AND id=$3 AND revoked_at IS NULL",
        "UPDATE one_use_secrets SET revoked_at=clock_timestamp(),wrapped_dek=NULL,ciphertext=NULL,rev=rev+1,
            updated_at=clock_timestamp() WHERE workspace_id=$1 AND $2::uuid IS NOT NULL
            AND recipient_connection_id=$3 AND consumed_at IS NULL AND revoked_at IS NULL",
        "UPDATE agent_sessions SET state='idle',listener=false,rev=rev+1,updated_at=clock_timestamp()
            WHERE workspace_id=$1 AND $2::uuid IS NOT NULL AND connection_id=$3 AND (listener OR state<>'idle')",
    ] {
        sqlx::query(sql)
            .bind(workspace)
            .bind(family)
            .bind(connection)
            .execute(&mut **tx)
            .await
            .map_err(db)?;
    }
    // Children of a lease held by this connection end with their root.
    let leases: Vec<Id> = sqlx::query_scalar(
        "UPDATE key_leases SET state='revoked',revoked_at=clock_timestamp(),rev=rev+1,
            updated_at=clock_timestamp()
         WHERE workspace_id=$1 AND state='active' AND revoked_at IS NULL AND (target_connection_id=$2
           OR root_id IN (SELECT id FROM key_leases WHERE workspace_id=$1 AND target_connection_id=$2))
         RETURNING id",
    )
    .bind(workspace)
    .bind(connection)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    Ok(leases.into_iter().map(|id| ("key_lease", id)).collect())
}

/// One audited, sequenced change that did not come through an operation.
pub(crate) async fn record(
    tx: &mut Tx<'_>,
    workspace: Id,
    actor: Id,
    connection: Option<Id>,
    op: &str,
    subjects: &[(&str, Id)],
) -> Result<Hint, ErrorCode> {
    let event = Id::new_v4();
    let actors: Vec<Id> = subjects
        .iter()
        .filter(|s| s.0 == "actor")
        .map(|s| s.1)
        .collect();
    let touched: Vec<(Id, i64)> =
        sqlx::query_as("SELECT id,rev FROM actors WHERE workspace_id=$1 AND id=ANY($2)")
            .bind(workspace)
            .bind(actors)
            .fetch_all(&mut **tx)
            .await
            .map_err(db)?;
    let touched: Vec<_> = touched
        .into_iter()
        .map(|(id, rev)| ("actor", id, rev))
        .collect();
    let hint = advance(tx, workspace, &touched, Some(event)).await?;
    let subjects: Vec<String> = subjects
        .iter()
        .map(|(kind, id)| format!("{kind}:{id}"))
        .collect();
    sqlx::query(
        "INSERT INTO audit_events(workspace_id,id,actor_id,connection_id,sync_seq,op,subjects)
         VALUES($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(workspace)
    .bind(event)
    .bind(actor)
    .bind(connection)
    .bind(hint.through.get())
    .bind(op)
    .bind(&subjects)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(hint)
}
impl App {
    /// Drops private memory of a connection that lost access.
    pub(crate) fn forget(&self, connection: Id) {
        self.mcp.forget_connection(connection);
    }
}

// Revocation

#[derive(Deserialize, Default)]
struct RevokeInput {
    token: Option<String>,
}
async fn revoke(State(app): AppRef, request: Request) -> Response {
    let run = async {
        let (parts, body) = read(request).await?;
        let input = if body.is_empty() {
            RevokeInput::default()
        } else {
            fields::<RevokeInput>(&parts.headers, &body).await?
        };
        let Some(token) = input.token else {
            return sign_out(&app, &parts, &body).await;
        };
        let (workspace, id) = match (
            auth::open_refresh(&app, &token),
            auth::open_access(&app, &token),
        ) {
            (Some(t), _) => (t.workspace, t.family),
            (_, Some(t)) => (t.workspace, t.family),
            // RFC 7009: an unknown token is already as revoked as it gets.
            _ => return Ok(json(200, "{}")),
        };
        if !proven(&app, workspace, id, &parts, &body, &token).await? {
            return Err(PROOF);
        }
        let mut tx = app.scoped(workspace, Id::nil()).await?;
        let Ok(row) = locked_family(&mut tx, workspace, id).await else {
            return Ok(json(200, "{}"));
        };
        let family = Family {
            workspace,
            id,
            connection: row.get("connection_id"),
            actor: row.get("actor_id"),
        };
        finish(&app, tx, &family, "connection.revoke").await?;
        Ok(json(200, "{}"))
    };
    answer(run.await)
}
/// Without a token: ends the browser session, or the bearer's own connection.
async fn sign_out(app: &App, parts: &Parts, body: &[u8]) -> Result<Response, Refusal> {
    let caller = auth::authenticate(app, parts, body).await?;
    end_session(app, &caller).await?;
    let mut reply = json(200, "{}");
    if caller.via == Via::Cookie {
        reply.headers_mut().insert(
            header::SET_COOKIE,
            auth::set_cookie(app, auth::session_cookie(app), "", 0),
        );
    }
    Ok(reply)
}
/// Signs out a computer, a browser or an agent of this person from elsewhere: the refresh token,
/// the access token and open streams end at once. Everything else is `NotFound`.
pub(crate) async fn end_own(
    app: &App,
    caller: &auth::Caller,
    connection: Id,
) -> Result<(), ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    lock_workspace(&mut tx, p.workspace).await?;
    // A token of version 1 has the id of its connection, which exists once it was used.
    let token: Option<Id> = sqlx::query_scalar(
        "UPDATE api_tokens t SET revoked_at=now() FROM actors a
         WHERE t.workspace_id=$1 AND t.id=$2 AND t.revoked_at IS NULL
           AND a.workspace_id=t.workspace_id AND a.id=t.actor_id AND $3 IN (a.id,a.owner_id)
         RETURNING a.id",
    )
    .bind(p.workspace)
    .bind(connection)
    .bind(p.actor)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let live: Option<(Option<Id>, Id)> = sqlx::query_as(
        "SELECT f.id,a.id FROM connections c
         JOIN actors a ON a.workspace_id=c.workspace_id AND a.id=c.actor_id
         LEFT JOIN token_families f ON f.workspace_id=c.workspace_id AND f.connection_id=c.id
         WHERE c.workspace_id=$1 AND c.id=$2 AND c.revoked_at IS NULL AND $3 IN (a.id,a.owner_id)",
    )
    .bind(p.workspace)
    .bind(connection)
    .bind(p.actor)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let actor = live.map(|(_, actor)| actor).or(token);
    let mut subjects = vec![("actor", actor.ok_or(ErrorCode::NotFound)?)];
    if let Some((family, _)) = live {
        let family = family.unwrap_or_default();
        subjects.extend(end_connection(&mut tx, p.workspace, family, connection).await?);
    }
    let hint = record(
        &mut tx,
        p.workspace,
        p.actor,
        Some(p.connection),
        "connection.revoke",
        &subjects,
    )
    .await?;
    tx.commit().await.map_err(db)?;
    app.forget(connection);
    app.core.publish_hint(hint);
    tracing::info!(target: "security", workspace = %p.workspace, actor = %p.actor, %connection, "signed out from elsewhere");
    Ok(())
}
pub(crate) async fn end_session(app: &App, caller: &auth::Caller) -> Result<(), Refusal> {
    if caller.via == Via::Bearer && !caller.principal.private {
        return Err(PROOF);
    }
    let id = caller.family.ok_or(ErrorCode::InvalidInput)?;
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let row = locked_family(&mut tx, p.workspace, id).await?;
    let family = Family {
        workspace: p.workspace,
        id,
        connection: row.get("connection_id"),
        actor: row.get("actor_id"),
    };
    Ok(finish(app, tx, &family, "connection.revoke").await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_codes_round_trip() {
        for _ in 0..200 {
            let code = user_code();
            assert_eq!(normal_code(&code).as_deref(), Some(code.as_str()));
            assert_eq!(
                normal_code(&code.to_lowercase().replace('-', "")),
                Some(code)
            );
        }
        for bad in [
            "",
            "ABCD",
            "ABCD-12345",
            "1234-ABCD",
            "ÄBCD-1234",
            "ABCD-12é4",
        ] {
            assert_eq!(normal_code(bad), None, "{bad}");
        }
    }
}
