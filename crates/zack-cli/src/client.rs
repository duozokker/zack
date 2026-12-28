//! Signed HTTP with one refresh per expiry, shared across tasks and processes.
use crate::{
    error::{Error, Result},
    profile::{Profile, ProfileLock, Store},
    proof::{ProofKey, random_hex},
};
use reqwest::{Method, Response, Url, header};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};
use zack_proto::{ApiError, ErrorCode, Id, Kind, OpChannel, Seq, Time};
use zeroize::{Zeroize, Zeroizing};

pub const CLIENT_ID: &str = "zack-cli";
const REFRESH_AHEAD: i64 = 60;
const ATTEMPTS: u32 = 4;
const TIMEOUT: Duration = Duration::from_secs(30);
/// The server replays a lost refresh reply for 30 s after the rotation. Presenting the old
/// generation later ends the whole sign-in, so every retry has to be over before that.
pub const REFRESH_BUDGET: Duration = Duration::from_secs(24);
const REFRESH_TRY: Duration = Duration::from_secs(11);
/// Shorter than one refresh attempt, so an unreachable host is told apart from a lost reply.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
/// Largest MCP result, the same limit as on the server.
pub const MAX_RESULT: usize = 16 * 1024 * 1024;
const RESULTS: &str = "zack://results/";

/// 250 ms doubling to 30 s, with full jitter.
pub fn backoff(attempt: u32) -> Duration {
    let cap = 250u64.saturating_mul(1 << attempt.min(7)).min(30_000);
    Duration::from_millis((rand::random::<f64>() * cap as f64) as u64)
}
pub fn new_idempotency_key() -> String {
    random_hex::<16>()
}
pub fn is_loopback(url: &Url) -> bool {
    match url.host_str() {
        Some("localhost") => true,
        Some(host) => host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback()),
        None => false,
    }
}
/// Scheme, host and port only. Plain HTTP is accepted for loopback development.
pub fn normalize_origin(url: &str) -> Result<String> {
    let url = url.trim();
    let parsed = if url.contains("://") {
        Url::parse(url)
    } else {
        Url::parse(url).or_else(|_| Url::parse(&format!("https://{url}")))
    }
    .ok();
    // Only scheme and host are repeated. Anything else in the input may be a password.
    let shown = parsed
        .as_ref()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .map_or_else(|| "this".into(), |u| u.origin().ascii_serialization());
    let bad = |why: &str| Error::invalid(format!("Cannot use {shown} as the Zack URL. {why}"));
    let parsed = parsed.ok_or_else(|| bad("Example: https://zack.example.com"))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(bad("Leave out user name and password."));
    }
    match parsed.scheme() {
        "https" if parsed.host_str().is_some() => {}
        "http" if is_loopback(&parsed) => {}
        "http" => return Err(bad("Use https outside this machine.")),
        _ => return Err(bad("Example: https://zack.example.com")),
    }
    Ok(parsed.origin().ascii_serialization())
}
pub fn http_client(origin: &str) -> Result<reqwest::Client> {
    let url = Url::parse(origin).map_err(|_| Error::invalid("invalid origin"))?;
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .user_agent(concat!("zack-cli/", env!("CARGO_PKG_VERSION")));
    if is_loopback(&url) {
        // A configured proxy must never see plaintext loopback traffic.
        builder = builder.no_proxy();
    } else {
        builder = builder.https_only(true);
    }
    builder
        .build()
        .map_err(|_| Error::Network("TLS is unavailable.".into()))
}
fn network(origin: &str, e: reqwest::Error) -> Error {
    let why = if e.is_timeout() {
        "did not answer in time"
    } else {
        "cannot be reached"
    };
    Error::Network(format!("{origin} {why}."))
}
/// `application/x-www-form-urlencoded`, written into one buffer that is cleared on drop.
pub fn form(pairs: &[(&str, &str)]) -> Zeroizing<Vec<u8>> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let most = pairs.iter().map(|(k, v)| 3 * (k.len() + v.len()) + 2).sum();
    let mut out = Zeroizing::new(Vec::with_capacity(most));
    for (key, value) in pairs {
        if !out.is_empty() {
            out.push(b'&');
        }
        for (i, text) in [key, value].into_iter().enumerate() {
            if i == 1 {
                out.push(b'=');
            }
            for &byte in text.as_bytes() {
                match byte {
                    b' ' => out.push(b'+'),
                    b'*' | b'-' | b'.' | b'_' => out.push(byte),
                    _ if byte.is_ascii_alphanumeric() => out.push(byte),
                    _ => out.extend([
                        b'%',
                        HEX[usize::from(byte >> 4)],
                        HEX[usize::from(byte & 15)],
                    ]),
                }
            }
        }
    }
    out
}

#[derive(Deserialize)]
pub struct TokenReply {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
    #[serde(default, alias = "workspace")]
    pub workspace_id: Option<Id>,
    #[serde(default, alias = "actor")]
    pub actor_id: Option<Id>,
    #[serde(default, alias = "connection")]
    pub connection_id: Option<Id>,
}
impl Drop for TokenReply {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
    }
}
/// RFC 6749 error string, or the code from Zack's own error object.
pub struct OauthError {
    pub status: u16,
    pub code: String,
    pub retry_after: Option<Duration>,
}
impl OauthError {
    /// Our own words for the refusal. The remote text may repeat a submitted token.
    pub fn reason(&self) -> String {
        match (&*self.code, self.status) {
            ("invalid_grant", _) => "the sign-in is no longer valid".into(),
            ("invalid_client", _) => "the server does not accept this installation".into(),
            ("invalid_request", _) => "the server did not accept the request".into(),
            ("invalid_scope", _) => "the requested access is not available".into(),
            ("access_denied", _) => "the request was declined".into(),
            ("expired_token", _) => "the code expired".into(),
            ("slow_down", _) | (_, 429) => "the server is limiting sign-in requests".into(),
            (_, 404) => "there is no Zack server at this address".into(),
            (_, status) => format!("the server answered HTTP {status}"),
        }
    }
}
pub enum Posted<T> {
    Ok(T),
    Refused(OauthError),
}
/// No usable answer. `sent` is true when the server may still have acted on the request.
struct Lost {
    error: Error,
    sent: bool,
}
/// One signed OAuth form post. Transport failures are `Error::Network`.
pub async fn post_oauth<T: DeserializeOwned>(
    http: &reqwest::Client,
    origin: &str,
    path: &str,
    pairs: &[(&str, &str)],
    key: &ProofKey,
    bound_token: &str,
) -> Result<Posted<T>> {
    let timeout = Duration::from_secs(15);
    post_form(
        http,
        &format!("{origin}{path}"),
        pairs,
        key,
        bound_token,
        timeout,
    )
    .await
    .map_err(|lost| lost.error)
}
async fn post_form<T: DeserializeOwned>(
    http: &reqwest::Client,
    url: &str,
    pairs: &[(&str, &str)],
    key: &ProofKey,
    bound_token: &str,
    timeout: Duration,
) -> Result<Posted<T>, Lost> {
    let unsent = |error| Lost { error, sent: false };
    let lost = |error| Lost { error, sent: true };
    let url = Url::parse(url).map_err(|_| unsent(Error::invalid("invalid origin")))?;
    let origin = url.origin().ascii_serialization();
    let body = form(pairs);
    let proof = key.sign("POST", url.path(), &body, bound_token);
    let response = http
        .post(url)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ACCEPT, "application/json")
        .header("X-Zack-Timestamp", proof.timestamp)
        .header("X-Zack-Nonce", proof.nonce)
        .header("X-Zack-Proof", proof.proof)
        .timeout(timeout)
        // The transport takes a plain vector. This copy is the only one we cannot clear.
        .body(body.to_vec())
        .send()
        .await
        .map_err(|e| Lost {
            sent: !e.is_connect(),
            error: network(&origin, e),
        })?;
    let status = response.status().as_u16();
    if status == 401 {
        check_clock(&response).map_err(unsent)?;
    }
    let retry_after = retry_after(&response);
    let bytes = read_body(response, &origin).await.map_err(lost)?;
    if status == 200 {
        return serde_json::from_slice(&bytes).map(Posted::Ok).map_err(|_| {
            lost(Error::Network(format!(
                "{origin} sent an unreadable sign-in reply."
            )))
        });
    }
    if status >= 500 || status == 408 {
        // A gateway in front of the server answers like this too, whatever happened behind it.
        return Err(lost(Error::Network(format!(
            "{origin} answered HTTP {status}."
        ))));
    }
    let value: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let error = &value["error"];
    Ok(Posted::Refused(OauthError {
        status,
        code: error
            .as_str()
            .or_else(|| error["code"].as_str())
            .unwrap_or_default()
            .into(),
        retry_after,
    }))
}
/// Proofs expire after 60 s, so a wrong clock looks like a rejected installation.
fn check_clock(response: &Response) -> Result<()> {
    let date = response
        .headers()
        .get(header::DATE)
        .and_then(|d| d.to_str().ok());
    let server = date.and_then(|d| chrono::DateTime::parse_from_rfc2822(d).ok());
    let skew = server.map_or(0, |t| (crate::now() - t.to_utc()).num_seconds());
    if skew.abs() > 55 {
        return Err(Error::invalid(format!(
            "This machine's clock is off by {} seconds. Correct it and try again.",
            skew.abs()
        )));
    }
    Ok(())
}
fn retry_after(response: &Response) -> Option<Duration> {
    let value = response.headers().get(header::RETRY_AFTER)?.to_str().ok()?;
    value.parse().ok().map(Duration::from_secs)
}
async fn read_body(mut response: Response, origin: &str) -> Result<Zeroizing<Vec<u8>>> {
    const MAX: usize = 64 * 1024 * 1024;
    let hint = response
        .content_length()
        .unwrap_or(16 * 1024)
        .min(MAX as u64);
    let mut bytes = Zeroizing::new(Vec::with_capacity(hint as usize));
    while let Some(chunk) = response.chunk().await.map_err(|e| network(origin, e))? {
        if bytes.len() + chunk.len() > MAX {
            return Err(Error::Network(format!("{origin} sent an oversized reply.")));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
fn api_error(status: u16, bytes: &[u8]) -> Error {
    #[derive(Deserialize)]
    struct Body {
        error: ApiError,
    }
    if let Ok(body) = serde_json::from_slice::<Body>(bytes) {
        return Error::Api(Box::new(body.error));
    }
    let by_status = match status {
        400 | 422 => ErrorCode::InvalidInput,
        403 => ErrorCode::Forbidden,
        404 => ErrorCode::NotFound,
        413 => ErrorCode::TooLarge,
        429 => ErrorCode::RateLimited,
        _ => ErrorCode::Unavailable,
    };
    // A newer server may add fields or codes. Its explanation still has to reach the caller.
    let body: Value = serde_json::from_slice(bytes).unwrap_or_default();
    let sent = &body["error"];
    let known = ErrorCode::deserialize(&sent["code"]).ok();
    let mut error = ApiError::from(known.unwrap_or(by_status));
    error.message = match (sent["message"].as_str(), sent["code"].as_str()) {
        (Some(message), Some(code)) if known.is_none() => format!("{message} ({code})"),
        (Some(message), _) => message.into(),
        (None, _) => format!("The server answered HTTP {status}."),
    };
    if let Some(next_step) = sent["next_step"].as_str() {
        error.next_step = next_step.into();
    }
    error.retry_after_ms = Option::deserialize(&sent["retry_after_ms"]).unwrap_or_default();
    error.current_rev = Option::deserialize(&sent["current_rev"]).unwrap_or_default();
    Error::Api(Box::new(error))
}

/// The complete `{data,seq,event_id?}` envelope.
#[derive(Debug)]
pub struct Reply {
    pub body: Value,
    /// HTTP 202: a card is waiting for review.
    pub staged: bool,
}
impl From<Value> for Reply {
    /// What this program put together itself.
    fn from(body: Value) -> Self {
        Self {
            body,
            staged: false,
        }
    }
}
impl Reply {
    pub fn data(&self) -> &Value {
        &self.body["data"]
    }
    pub fn parse<T: DeserializeOwned>(&self) -> Result<T> {
        T::deserialize(self.data())
            .map_err(|_| Error::Network("The server sent an unexpected result.".into()))
    }
}

/// Time left for one refresh, counted from its first attempt.
struct Window {
    anchor: Instant,
    /// Spent by an earlier process that left the outcome open.
    used: Duration,
    since: Time,
    budget: Duration,
}
impl Window {
    fn open(unknown_since: Option<Time>, budget: Duration) -> Self {
        let now = crate::now();
        let since = unknown_since.unwrap_or(now);
        Self {
            anchor: Instant::now(),
            // A start in the future means the clock was changed, so its age is unknown.
            used: (now - since).to_std().unwrap_or(budget),
            since,
            budget,
        }
    }
    fn left(&self) -> Duration {
        let monotonic = self.used + self.anchor.elapsed();
        // The monotonic clock can stand still while the machine sleeps.
        let wall = (crate::now() - self.since).to_std().unwrap_or_default();
        self.budget.saturating_sub(monotonic.max(wall))
    }
}
/// The profile on disk, as long as it still belongs to the connection this process opened.
fn pinned(disk: Profile, connection: Id) -> Result<Profile> {
    if disk.connection_id == connection {
        Ok(disk)
    } else {
        Err(Error::Replaced)
    }
}

struct Rotation {
    http: reqwest::Client,
    store: Store,
    origin: String,
    id: String,
    connection: Id,
    stale: Zeroizing<String>,
    budget: Duration,
}
impl Rotation {
    async fn run(self) -> Result<Profile> {
        let lock = self.store.lock(&self.id).await?;
        let mut disk = pinned(lock.load()?, self.connection)?;
        if !disk.signed_in() {
            return Err(Error::Reconnect(self.origin));
        }
        if disk.access_token != *self.stale && !expires_within(&disk, REFRESH_AHEAD) {
            return Ok(disk);
        }
        let mut reply = self.request(&lock, &mut disk).await?;
        disk.replace_credentials(
            std::mem::take(&mut reply.access_token),
            std::mem::take(&mut reply.refresh_token),
            crate::now() + chrono::Duration::seconds(reply.expires_in),
        );
        lock.save(&disk)?;
        Ok(disk)
    }
    /// Each retry repeats the same generation with a fresh proof. The server replays the
    /// sealed successor when only the reply was lost.
    async fn request(&self, lock: &ProfileLock, disk: &mut Profile) -> Result<TokenReply> {
        let origin = &self.origin;
        let url = format!("{origin}/oauth/token");
        let key = ProofKey::from_b64(&disk.proof_private_key_b64)?;
        let window = Window::open(disk.refresh_unknown_since, self.budget);
        // Set once any attempt may have rotated the token without telling us.
        let mut unknown = disk.refresh_unknown_since.is_some();
        let mut error = Error::Network(format!("{origin} did not answer in time."));
        let mut wait = Duration::ZERO;
        let mut attempt = 0;
        loop {
            if attempt > 0 {
                let need = wait
                    + if unknown {
                        Duration::ZERO
                    } else {
                        CONNECT_TIMEOUT
                    };
                if need >= window.left() || (!unknown && attempt >= ATTEMPTS) {
                    break;
                }
                tokio::time::sleep(wait).await;
            }
            let left = window.left();
            if left.is_zero() {
                break;
            }
            attempt += 1;
            wait = backoff(attempt);
            let pairs = [
                ("grant_type", "refresh_token"),
                ("client_id", CLIENT_ID),
                ("refresh_token", &*disk.refresh_token),
            ];
            let timeout = left.min(REFRESH_TRY);
            let posted = post_form(&self.http, &url, &pairs, &key, &disk.refresh_token, timeout);
            match posted.await {
                Ok(Posted::Ok(reply)) => return Ok(reply),
                Ok(Posted::Refused(e)) if e.code == "invalid_grant" => {
                    return Err(self.end(lock, disk)?);
                }
                // A rejected proof says nothing about the grant, so the credentials stay.
                Ok(Posted::Refused(e)) if e.status == 401 => {
                    return Err(Error::Reconnect(origin.clone()));
                }
                Ok(Posted::Refused(e)) => {
                    error = Error::Network(format!("{origin}: {}.", e.reason()));
                    if e.status != 429 {
                        return Err(error);
                    }
                    wait = wait.max(e.retry_after.unwrap_or_default());
                }
                Err(lost) => {
                    if !matches!(lost.error, Error::Network(_)) {
                        return Err(lost.error);
                    }
                    error = lost.error;
                    if lost.sent && !unknown {
                        unknown = true;
                        // For the next process, in case this one ends before it knows more.
                        // If the disk refuses, the retries below can still succeed.
                        disk.refresh_unknown_since = Some(window.since);
                        let _ = lock.save(disk);
                    }
                }
            }
        }
        // Past the deadline the old token could be a spent one, which must not be shown again.
        if unknown {
            return Err(self.end(lock, disk)?);
        }
        Err(error)
    }
    /// Forgets a sign-in that cannot continue. Returns the error to report.
    fn end(&self, lock: &ProfileLock, disk: &mut Profile) -> Result<Error> {
        disk.clear_credentials();
        lock.save(disk)?;
        crate::mcp_stdio::purge_offloads(lock.dir(), Duration::ZERO);
        Ok(Error::Reconnect(self.origin.clone()))
    }
}

struct Request<'a> {
    method: Method,
    target: &'a str,
    body: &'a [u8],
    headers: Vec<(&'static str, String)>,
    /// Limits the whole exchange. Streams leave it out.
    timeout: Option<Duration>,
}

pub struct Client {
    http: reqwest::Client,
    store: Store,
    id: String,
    origin: String,
    /// Fixed for the life of this client. A new sign-in needs a new client.
    connection: Id,
    refresh_budget: Duration,
    profile: Mutex<Profile>,
    refreshing: tokio::sync::Mutex<()>,
}
impl Client {
    pub fn open(store: Store, id: &str) -> Result<Self> {
        let profile = store.load(id)?;
        Ok(Self {
            http: http_client(&profile.origin)?,
            id: id.into(),
            origin: profile.origin.clone(),
            connection: profile.connection_id,
            refresh_budget: REFRESH_BUDGET,
            profile: Mutex::new(profile),
            refreshing: Default::default(),
            store,
        })
    }
    pub fn store(&self) -> &Store {
        &self.store
    }
    /// Shortens the time for one refresh. Tests use it.
    pub fn with_refresh_budget(mut self, budget: Duration) -> Self {
        self.refresh_budget = budget.min(REFRESH_BUDGET);
        self
    }
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn connection(&self) -> Id {
        self.connection
    }
    /// `Error::Replaced` once a new sign-in took over this profile.
    pub fn check_pinned(&self) -> Result<()> {
        pinned(self.store.load(&self.id)?, self.connection).map(|_| ())
    }
    fn current(&self) -> MutexGuard<'_, Profile> {
        self.profile.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub fn profile(&self) -> Profile {
        self.current().clone()
    }
    pub async fn update(&self, change: impl FnOnce(&mut Profile)) -> Result<()> {
        let lock = self.store.lock(&self.id).await?;
        let mut disk = pinned(lock.load()?, self.connection)?;
        change(&mut disk);
        lock.save(&disk)?;
        *self.current() = disk;
        Ok(())
    }

    /// Replaces `stale` with a newer access token. Every concurrent caller, in this process
    /// or another, ends up with the same successor.
    async fn refresh(&self, stale: &str) -> Result<()> {
        let _shared = self.refreshing.lock().await;
        if self.current().access_token != stale {
            return Ok(());
        }
        // A cancelled caller must not abandon a rotation the server already committed.
        let rotation = Rotation {
            http: self.http.clone(),
            store: self.store.clone(),
            origin: self.origin.clone(),
            id: self.id.clone(),
            connection: self.connection,
            stale: Zeroizing::new(stale.to_owned()),
            budget: self.refresh_budget,
        };
        let fresh = tokio::spawn(rotation.run())
            .await
            .map_err(|_| Error::Network("Token refresh was interrupted.".into()))??;
        *self.current() = fresh;
        Ok(())
    }

    async fn send(&self, request: &Request<'_>) -> Result<Response> {
        let (mut token, due, expired) = {
            let p = self.current();
            (
                Zeroizing::new(p.access_token.clone()),
                expires_within(&p, REFRESH_AHEAD),
                expires_within(&p, 0),
            )
        };
        if due {
            match self.refresh(&token).await {
                // The current token still works for a moment, so an outage can wait.
                Err(Error::Network(_)) if !expired => {}
                r => r?,
            }
            token = Zeroizing::new(self.current().access_token.clone());
        }
        let response = self.send_once(request, &token).await?;
        if response.status() != 401 {
            return Ok(response);
        }
        check_clock(&response)?;
        self.refresh(&token).await?;
        token = Zeroizing::new(self.current().access_token.clone());
        let response = self.send_once(request, &token).await?;
        if response.status() == 401 {
            return Err(Error::Reconnect(self.origin.clone()));
        }
        Ok(response)
    }
    async fn send_once(&self, request: &Request<'_>, token: &str) -> Result<Response> {
        let key = ProofKey::from_b64(&self.current().proof_private_key_b64)?;
        let proof = key.sign(request.method.as_str(), request.target, request.body, token);
        let mut builder = self
            .http
            .request(
                request.method.clone(),
                format!("{}{}", self.origin, request.target),
            )
            .bearer_auth(token)
            .header("X-Zack-Timestamp", proof.timestamp)
            .header("X-Zack-Nonce", proof.nonce)
            .header("X-Zack-Proof", proof.proof);
        for (name, value) in &request.headers {
            builder = builder.header(*name, value);
        }
        if let Some(timeout) = request.timeout {
            builder = builder.timeout(timeout);
        }
        if request.method != Method::GET {
            builder = builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(request.body.to_vec());
        }
        builder.send().await.map_err(|e| network(&self.origin, e))
    }

    pub async fn call_op(&self, name: &str, input: &Value, key: Option<&str>) -> Result<Reply> {
        let body = Zeroizing::new(input.to_string());
        self.call_op_body(name, body.as_bytes(), key).await
    }
    /// Sends the caller's exact JSON, retrying transient failures with the same key.
    pub async fn call_op_body(&self, name: &str, body: &[u8], key: Option<&str>) -> Result<Reply> {
        let (status, bytes) = self.exchange(name, body, key).await?;
        let body = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .filter(|v| v.get("data").is_some())
            .ok_or_else(|| Error::Network("The server sent an unreadable reply.".into()))?;
        Ok(Reply {
            body,
            staged: status == 202,
        })
    }
    /// For private results. The value goes straight into `T`, never through a JSON tree.
    pub async fn call_private<T: DeserializeOwned>(
        &self,
        name: &str,
        body: &[u8],
        key: Option<&str>,
    ) -> Result<T> {
        #[derive(Deserialize)]
        struct Private<T> {
            data: T,
        }
        let (_, bytes) = self.exchange(name, body, key).await?;
        serde_json::from_slice::<Private<T>>(&bytes)
            .map(|p| p.data)
            .map_err(|_| Error::Network("The server sent an unreadable reply.".into()))
    }
    async fn exchange(
        &self,
        name: &str,
        body: &[u8],
        key: Option<&str>,
    ) -> Result<(u16, Zeroizing<Vec<u8>>)> {
        let op = zack_proto::operation(name).ok_or_else(|| {
            Error::invalid(format!(
                "Unknown operation {name:?}. Run zack ops --names for the list."
            ))
        })?;
        let key = match (op.kind, key) {
            (Kind::Read, _) => None,
            (_, Some(k))
                if (16..=128).contains(&k.len()) && k.bytes().all(|c| (32..=126).contains(&c)) =>
            {
                Some(k.to_owned())
            }
            (_, Some(_)) => {
                return Err(Error::invalid(
                    "An idempotency key has 16 to 128 ASCII characters.",
                ));
            }
            (_, None) => Some(new_idempotency_key()),
        };
        // A lost redeem or receive reply is gone. Repeating it can only report consumed.
        let one_shot = op.channel == OpChannel::Private && name != "key.set";
        let target = format!("/api/v1/op/{name}");
        let request = Request {
            method: Method::POST,
            target: &target,
            body,
            headers: key.iter().map(|k| ("Idempotency-Key", k.clone())).collect(),
            timeout: Some(TIMEOUT),
        };
        let mut attempt = 0;
        loop {
            attempt += 1;
            let (error, wait) = match self.fetch(&request).await {
                Ok(ok) => return Ok(ok),
                Err(e @ Error::Network(_)) => (e, backoff(attempt)),
                Err(Error::Api(e))
                    if matches!(e.code, ErrorCode::RateLimited | ErrorCode::Unavailable) =>
                {
                    let wait = e
                        .retry_after_ms
                        .map_or_else(|| backoff(attempt), |ms| Duration::from_millis(ms.into()));
                    (Error::Api(e), wait)
                }
                Err(e) => return Err(e),
            };
            if one_shot || attempt == ATTEMPTS || wait > Duration::from_secs(10) {
                return Err(match (error, key) {
                    (Error::Network(m), Some(k)) if !one_shot => Error::Network(format!(
                        "{m} The change may have been saved. To retry safely, repeat the command with --idempotency-key {k}"
                    )),
                    (e, _) => e,
                });
            }
            tokio::time::sleep(wait).await;
        }
    }
    async fn fetch(&self, request: &Request<'_>) -> Result<(u16, Zeroizing<Vec<u8>>)> {
        let response = self.send(request).await?;
        let status = response.status().as_u16();
        let bytes = read_body(response, &self.origin).await?;
        if matches!(status, 200..=299) {
            Ok((status, bytes))
        } else {
            Err(api_error(status, &bytes))
        }
    }
    pub async fn get_ops(
        &self,
        name: Option<&str>,
        kind: Option<Kind>,
        limit: Option<u32>,
        cursor: Option<&str>,
    ) -> Result<Reply> {
        let kind = kind.map(|k| json!(k).as_str().unwrap_or_default().to_owned());
        let limit = limit.map(|n| n.to_string());
        let pairs: Vec<_> = [
            ("name", name),
            ("kind", kind.as_deref()),
            ("limit", limit.as_deref()),
            ("cursor", cursor),
        ]
        .into_iter()
        .filter_map(|(k, v)| Some((k, v?)))
        .collect();
        let query = form(&pairs);
        let mut target = "/api/v1/ops".to_owned();
        if !query.is_empty() {
            target = format!("{target}?{}", String::from_utf8_lossy(&query));
        }
        let (_, bytes) = self
            .fetch(&Request {
                method: Method::GET,
                target: &target,
                body: b"",
                headers: vec![],
                timeout: Some(TIMEOUT),
            })
            .await?;
        let body = serde_json::from_slice(&bytes)
            .map_err(|_| Error::Network("The server sent an unreadable reply.".into()))?;
        Ok(Reply {
            body,
            staged: false,
        })
    }
    pub async fn stream(&self, last: Seq) -> Result<Response> {
        let response = self
            .send(&Request {
                method: Method::GET,
                target: "/api/v1/stream",
                body: b"",
                headers: vec![
                    ("Accept", "text/event-stream".into()),
                    ("Last-Event-ID", last.to_string()),
                ],
                timeout: None,
            })
            .await?;
        let status = response.status().as_u16();
        if status == 200 {
            return Ok(response);
        }
        Err(api_error(status, &read_body(response, &self.origin).await?))
    }

    /// One `tools/call` over Streamable HTTP. Multi-item `apply` needs it because only the
    /// server can commit the whole batch in one transaction. A result the server kept back
    /// as a resource is read here, because it ends with the session.
    pub async fn mcp_tool(&self, path: &str, tool: &str, arguments: &Value) -> Result<Value> {
        let version = "2025-06-18";
        let init = json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{
            "protocolVersion":version,"capabilities":{},
            "clientInfo":{"name":CLIENT_ID,"version":env!("CARGO_PKG_VERSION")}}});
        let mut headers = vec![("Accept", "application/json, text/event-stream".to_owned())];
        let (reply, session) = self.rpc(path, &init, &headers).await?;
        let version = reply["protocolVersion"]
            .as_str()
            .unwrap_or(version)
            .to_owned();
        headers.push(("MCP-Protocol-Version", version));
        if let Some(session) = session {
            headers.push(("Mcp-Session-Id", session));
        }
        let ready = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
        self.rpc(path, &ready, &headers).await?;
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":tool,"arguments":arguments}});
        let result = self
            .rpc(path, &call, &headers)
            .await
            .map(|(value, _)| value);
        let result = match result {
            Ok(mut value) => match kept_back(&value) {
                Some(uri) => self.resource(path, uri, &headers).await.map(|text| {
                    value["content"] = json!([{"type":"text","text":text}]);
                    value
                }),
                None => Ok(value),
            },
            failed => failed,
        };
        let _ = self
            .fetch(&Request {
                method: Method::DELETE,
                target: path,
                body: b"",
                headers,
                timeout: Some(Duration::from_secs(5)),
            })
            .await;
        result
    }
    async fn resource(
        &self,
        path: &str,
        first: String,
        headers: &[(&'static str, String)],
    ) -> Result<String> {
        let unread = || {
            Error::Network("The call went through, but its large result could not be read. Repeat it with the same idempotency_key to get the result.".into())
        };
        let mut text = String::new();
        let mut uri = format!("{first}?limit={RESOURCE_PAGE}");
        loop {
            let read =
                json!({"jsonrpc":"2.0","id":2,"method":"resources/read","params":{"uri":uri}});
            let mut attempt = 0;
            let page = loop {
                attempt += 1;
                match self.rpc(path, &read, headers).await {
                    Ok((page, _)) => break page,
                    Err(Error::Network(_)) if attempt < ATTEMPTS => {
                        tokio::time::sleep(backoff(attempt)).await;
                    }
                    Err(e) if e.is_final() => return Err(e),
                    Err(_) => return Err(unread()),
                }
            };
            let content = &page["contents"][0];
            let part = content["text"].as_str().unwrap_or_default();
            if part.is_empty() || text.len() + part.len() > MAX_RESULT {
                return Err(unread());
            }
            text.push_str(part);
            match content["_meta"]["next"].as_str() {
                // The same result only, and every page made progress.
                Some(next) if next.starts_with(&format!("{first}?")) => uri = next.into(),
                Some(_) => return Err(unread()),
                None => {
                    let total = content["_meta"]["total_bytes"].as_u64();
                    return if total.is_none_or(|n| n == text.len() as u64) {
                        Ok(text)
                    } else {
                        Err(unread())
                    };
                }
            }
        }
    }
    async fn rpc(
        &self,
        path: &str,
        message: &Value,
        headers: &[(&'static str, String)],
    ) -> Result<(Value, Option<String>)> {
        let body = message.to_string();
        let mut response = self
            .send(&Request {
                method: Method::POST,
                target: path,
                body: body.as_bytes(),
                headers: headers.to_vec(),
                timeout: Some(TIMEOUT),
            })
            .await?;
        let status = response.status().as_u16();
        let header = |name| Some(response.headers().get(name)?.to_str().ok()?.to_owned());
        let session = header("mcp-session-id");
        let sse = header("content-type").is_some_and(|t| t.starts_with("text/event-stream"));
        let Some(id) = message.get("id") else {
            return if status < 300 {
                Ok((Value::Null, session))
            } else {
                Err(api_error(status, &read_body(response, &self.origin).await?))
            };
        };
        let mut reply = Value::Null;
        if sse && status == 200 {
            let mut parser = SseParser::default();
            'read: while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|e| network(&self.origin, e))?
            {
                for event in parser.push(&chunk) {
                    let value: Value = serde_json::from_str(&event.data).unwrap_or_default();
                    if value.get("id") == Some(id) {
                        reply = value;
                        break 'read;
                    }
                }
            }
        } else {
            let bytes = read_body(response, &self.origin).await?;
            if status != 200 {
                return Err(api_error(status, &bytes));
            }
            reply = serde_json::from_slice(&bytes).unwrap_or_default();
        }
        if let Some(message) = reply["error"]["message"].as_str() {
            return Err(Error::invalid(message));
        }
        match reply.get_mut("result") {
            Some(result) => Ok((result.take(), session)),
            None => Err(Error::Network(
                "The server sent an unreadable MCP reply.".into(),
            )),
        }
    }
}
/// Bytes per resource page, the most the server sends at once.
const RESOURCE_PAGE: usize = 256 * 1024;
/// The resource that holds the full result, when the reply is only a preview of it.
fn kept_back(result: &Value) -> Option<String> {
    if result["isError"] == true {
        return None;
    }
    let text = result["content"][0]["text"].as_str()?;
    let preview: Value = serde_json::from_str(text).ok()?;
    let uri = preview["file"].as_str()?;
    uri.strip_prefix(RESULTS)?.parse::<Id>().ok()?;
    Some(uri.into())
}
fn expires_within(profile: &Profile, seconds: i64) -> bool {
    profile.token_expires_at - crate::now() <= chrono::Duration::seconds(seconds)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SseEvent {
    pub event: String,
    pub id: Option<String>,
    pub data: String,
}
/// Incremental text/event-stream decoder. Accepts LF and CRLF at any chunk boundary.
#[derive(Default)]
pub struct SseParser {
    line: Vec<u8>,
    event: SseEvent,
    has_data: bool,
}
impl SseParser {
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        let mut events = vec![];
        for &byte in chunk {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            let line = std::mem::take(&mut self.line);
            let line =
                String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(&line)).into_owned();
            if line.is_empty() {
                let event = std::mem::take(&mut self.event);
                if std::mem::take(&mut self.has_data) {
                    events.push(event);
                }
                continue;
            }
            let (field, value) = line.split_once(':').unwrap_or((&line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "event" => self.event.event = value.into(),
                "id" => self.event.id = Some(value.into()),
                "data" => {
                    if std::mem::replace(&mut self.has_data, true) {
                        self.event.data.push('\n');
                    }
                    self.event.data.push_str(value);
                }
                _ => {}
            }
        }
        events
    }
}
