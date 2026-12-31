//! One Axum process for HTTP, auth, MCP, live hints and the tiny HTML companion.
//! Domain writes go through `Core::dispatch` only.
#[macro_use]
extern crate zack_i18n;

mod access;
pub mod api;
mod attachments;
pub mod auth;
pub mod calls;
mod feedback;
mod folders;
mod gate;
pub mod github;
mod google;
pub mod health;
pub mod help;
pub mod html;
mod hub;
mod hubspot;
pub mod keys;
mod lang;
mod mail;
pub use mail::Mailer;
pub mod mail_in;
pub mod mcp;
pub mod meaning;
mod now;
mod nudge;
pub mod oauth;
mod originals;
pub mod outside;
pub mod people;
pub mod pool;
pub mod private;
pub mod road;
mod runner;
mod settings;
mod slack;
pub mod stream;
pub mod sweep;
pub mod sync;
pub mod vault;
mod web;
pub mod webhooks;
mod webpush;

use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::{ConnectInfo, MatchedPath, Request, State},
    http::{Extensions, HeaderMap, HeaderValue, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use serde::de::DeserializeOwned;
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, OnceLock},
    time::Duration,
};
use zack_core::{Core, Tx};
use zack_proto::{ApiError, ApiReply, ErrorCode, Id};

// The session, result and rate-limit maps are still usable after a failed
// request. Keep their contents, including ownership and rate limits.
fn lock<T>(map: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    map.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The release this server speaks for in health and MCP `serverInfo`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// What goes to the log. The MCP client would write down what a service says, which can be the token.
pub fn logs() -> tracing_subscriber::EnvFilter {
    tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "info,sqlx=warn".into())
        .add_directive("rmcp=off".parse().expect("a directive"))
}
/// Largest page save is 256 KiB of Markdown, up to six times that as JSON escapes.
pub(crate) const BODY_LIMIT: usize = 4 * 1024 * 1024;

/// Deployment settings outside the locked `Core`. Secrets never reach a log or DTO.
#[derive(Clone, Default)]
pub struct ServerConfig {
    /// Home for requests that arrive before anybody is signed in. A runtime
    /// role under RLS needs it, since it cannot list workspaces.
    pub workspace: Option<Id>,
    /// Every connection comes through a TLS ingress that sets
    /// `X-Forwarded-Proto` and appends to `X-Forwarded-For`.
    pub trust_proxy: bool,
    /// Whatever hands requests over, such as Docker, publishes the port on loopback only. Then
    /// a peer from the network of the container is this machine too.
    pub local_only: bool,
    pub mail: Option<Mailer>,
    pub resend_api_key: Option<String>,
    /// Mail for the team arrives at this domain, see docs/mail-in.md.
    pub mail_domain: Option<String>,
    /// The signing secret of the webhook of Resend for received mail.
    pub mail_webhook_secret: Option<String>,
    /// Tests only: a stand-in for the API of Resend.
    pub mail_api_url: Option<String>,
    pub github_webhook_secret: Option<String>,
    /// A stand-in for github.com and its API, for tests.
    pub github_url: Option<String>,
    pub github_api_url: Option<String>,
    pub slack_signing_secret: Option<String>,
    pub slack_client_secret: Option<String>,
    pub slack_bot_token: Option<String>,
    pub slack_delivery: Option<String>,
    pub slack_client_id: Option<String>,
    pub release_base_url: Option<String>,
    /// PEM of the pinned Ed25519 release key.
    pub release_public_key: Option<String>,
    /// Apple has notarized the disk image, so a browser download opens without a dead end.
    /// The download page then leads with it.
    pub release_notarized: bool,
    pub commit: Option<String>,
    /// The Sonde that searches and reads the web, and its token. Without them Zack does neither.
    /// `web_browser` says that this Sonde runs a browser and agents may use it.
    pub web_url: Option<String>,
    pub web_token: Option<String>,
    pub web_browser: bool,
    /// Turns true when the process shuts down. Open streams then end at once,
    /// so they do not use up the time that running requests need.
    pub stopping: Option<tokio::sync::watch::Receiver<bool>>,
    /// Every running visit holds this lock. The process takes it before it closes the database, so
    /// the end of each visit is written down.
    pub visits: Arc<tokio::sync::RwLock<()>>,
    /// How many browsers of agents are not closed yet. Whoever stops the process waits for zero.
    pub browsers_left: tokio::sync::watch::Sender<usize>,
    /// Tests only: how often a browser asks whether its agent may still act.
    pub browser_check: Option<std::time::Duration>,
    /// Tests only: the services that `key.call` reaches.
    pub outside: Option<outside::Outside>,
}
impl ServerConfig {
    pub fn from_env() -> Result<Self, String> {
        Self::settings(|name| std::env::var(name).ok().filter(|v| !v.trim().is_empty()))
    }

    fn settings(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        Ok(Self {
            workspace: get("ZACK_WORKSPACE_ID").and_then(|v| v.parse().ok()),
            trust_proxy: get("ZACK_TRUST_PROXY").is_some_and(|v| v == "1" || v == "true"),
            local_only: get("ZACK_LOCAL_ONLY").is_some_and(|v| v == "1" || v == "true"),
            mail: Mailer::settings(&get)?,
            resend_api_key: get("RESEND_API_KEY"),
            mail_domain: get("ZACK_MAIL_DOMAIN"),
            mail_webhook_secret: get("ZACK_MAIL_WEBHOOK_SECRET"),
            mail_api_url: None,
            github_webhook_secret: get("ZACK_GITHUB_WEBHOOK_SECRET"),
            github_url: get("ZACK_GITHUB_URL"),
            github_api_url: get("ZACK_GITHUB_API_URL"),
            slack_signing_secret: get("ZACK_SLACK_SIGNING_SECRET"),
            slack_client_secret: get("ZACK_SLACK_CLIENT_SECRET"),
            slack_bot_token: get("ZACK_SLACK_BOT_TOKEN"),
            slack_delivery: get("ZACK_SLACK_DELIVERY"),
            slack_client_id: get("ZACK_SLACK_CLIENT_ID"),
            release_base_url: get("ZACK_RELEASE_BASE_URL"),
            release_public_key: get("ZACK_RELEASE_PUBLIC_KEY"),
            release_notarized: get("ZACK_RELEASE_NOTARIZED")
                .is_some_and(|v| v == "1" || v == "true"),
            commit: get("ZACK_COMMIT").or_else(|| option_env!("ZACK_COMMIT").map(str::to_owned)),
            web_url: get("ZACK_WEB_URL"),
            web_token: get("ZACK_WEB_TOKEN"),
            web_browser: get("ZACK_WEB_BROWSER").is_some_and(|on| on.trim() == "1"),
            stopping: None,
            visits: Arc::default(),
            browsers_left: Default::default(),
            browser_check: None,
            outside: None,
        })
    }
}

pub struct App {
    pub core: Arc<Core>,
    pub config: ServerConfig,
    pub(crate) keys: keys::KeyRing,
    pub(crate) limiter: private::Limiter,
    pub(crate) taps: auth::Taps,
    pub(crate) mcp: mcp::Hub,
    pub(crate) calls: calls::Desk,
    pub(crate) hub: hub::Hub,
    pub(crate) web: Option<Arc<web::Web>>,
    pub(crate) help: help::Desk,
    pub(crate) folders: folders::computer::Desk,
    slack: slack::Api,
    pub(crate) push: webpush::Post,
    pub(crate) relay: Arc<road::relay::Relay>,
    /// Counts the changes of the list of computers.
    pub(crate) computers: tokio::sync::watch::Sender<u64>,
    /// The connections that end, for the calls of theirs that still wait.
    over: tokio::sync::broadcast::Sender<Id>,
    home: OnceLock<Id>,
}
pub(crate) type AppRef = axum::extract::State<Arc<App>>;

impl App {
    /// A transaction with the tenant settings that forced RLS requires.
    pub(crate) async fn scoped(&self, workspace: Id, actor: Id) -> Result<Tx<'static>, ErrorCode> {
        let mut tx = self.core.pool.begin().await.map_err(db)?;
        set_scope(&mut tx, workspace, actor).await?;
        Ok(tx)
    }
    /// The workspace for requests without an identity.
    pub(crate) async fn home(&self) -> Result<Option<Id>, ErrorCode> {
        self.home_in(&self.core.pool).await
    }
    async fn home_in(&self, pool: &sqlx::PgPool) -> Result<Option<Id>, ErrorCode> {
        if let Some(id) = self.config.workspace.or_else(|| self.home.get().copied()) {
            return Ok(Some(id));
        }
        let id: Option<Id> =
            sqlx::query_scalar("SELECT id FROM workspaces ORDER BY created_at,id LIMIT 1")
                .fetch_optional(pool)
                .await
                .map_err(db)?;
        if let Some(id) = id {
            let _ = self.home.set(id);
        }
        Ok(id)
    }
    /// Lookups by a unique digest before the tenant is known.
    pub(crate) async fn at_home(&self) -> Result<Tx<'static>, ErrorCode> {
        let home = self.home().await?.unwrap_or_default();
        self.scoped(home, Id::nil()).await
    }
    pub(crate) fn secure(&self) -> bool {
        self.core.public_origin.starts_with("https://")
    }
}
pub(crate) async fn set_scope(tx: &mut Tx<'_>, workspace: Id, actor: Id) -> Result<(), ErrorCode> {
    sqlx::query(
        "SELECT set_config('zack.workspace_id',$1,true),set_config('zack.actor_id',$2,true)",
    )
    .bind(workspace.to_string())
    .bind(actor.to_string())
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

/// Database detail stays in the server log.
pub(crate) fn db(error: sqlx::Error) -> ErrorCode {
    tracing::error!(%error, "database");
    ErrorCode::Unavailable
}

pub fn is_loopback(origin: &str) -> bool {
    let Some(rest) = origin.strip_prefix("http://") else {
        return false;
    };
    ["127.0.0.1", "localhost", "[::1]"].iter().any(|host| {
        rest.strip_prefix(host).is_some_and(|port| {
            port.is_empty()
                || port
                    .strip_prefix(':')
                    .is_some_and(|p| p.parse::<u16>().is_ok())
        })
    })
}

/// Where to listen. A loopback origin means plain HTTP for this machine only, so
/// other interfaces then need an explicit `ZACK_BIND_ADDR`, as inside a container.
pub fn bind_addr(setting: Option<&str>, port: u16, local: bool) -> Result<SocketAddr, String> {
    let Some(text) = setting else {
        let ip = if local {
            Ipv4Addr::LOCALHOST
        } else {
            Ipv4Addr::UNSPECIFIED
        };
        return Ok((ip, port).into());
    };
    let text = text.trim();
    text.parse()
        .or_else(|_| {
            let ip = text.trim_start_matches('[').trim_end_matches(']');
            ip.parse::<IpAddr>().map(|ip| (ip, port).into())
        })
        .map_err(|_| "ZACK_BIND_ADDR must be an IP address, with or without a port".into())
}

/// The value the nearest proxy added. Earlier ones come from the client.
pub(crate) fn nearest<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let line = headers.get_all(name).iter().next_back()?.to_str().ok()?;
    line.rsplit(',').next().map(str::trim)
}
pub(crate) use zack_proto::card::{deceives, deceiving, hides, spelled};

/// Every line marked as somebody else's, so none of them can pass for a line of this page.
pub(crate) fn quoted(text: &str) -> String {
    let text = crate::spelled(text);
    let line = |line: &str| {
        let shown: String = line.chars().filter(|c| !c.is_control()).collect();
        format!("> {shown}\n")
    };
    // What some programs show as the end of a line is one here.
    let ends = [
        '\n', '\u{b}', '\u{c}', '\r', '\u{85}', '\u{2028}', '\u{2029}',
    ];
    text.replace("\r\n", "\n").split(ends).map(line).collect()
}

pub(crate) fn peer_ip(extensions: &Extensions) -> Option<IpAddr> {
    let info = extensions.get::<ConnectInfo<SocketAddr>>()?;
    Some(info.0.ip().to_canonical())
}
/// Whether this request stayed private on its way here: over the TLS ingress, or
/// without leaving this machine. An unknown peer counts as remote.
fn protected(app: &App, request: &Request) -> bool {
    if app.core.dev_mode && is_loopback(&app.core.public_origin) {
        return true;
    }
    let https = nearest(request.headers(), "x-forwarded-proto")
        .map(|proto| proto.eq_ignore_ascii_case("https"));
    if app.config.trust_proxy {
        return https == Some(true);
    }
    // Without a trusted ingress the header proves nothing, but it can still admit
    // that a local proxy received the request in the clear.
    let here = peer_ip(request.extensions()).is_some_and(|ip| ip.is_loopback());
    https != Some(false) && (here || handed_over(app, request))
}
/// A request through a port that `ZACK_LOCAL_ONLY` vouches for. It never counts for a server with
/// a public address, and the name it asks for has to be this machine as well, so a web page
/// that points its own name at loopback stays outside.
fn handed_over(app: &App, request: &Request) -> bool {
    let host = text(request.headers(), "host")
        .or_else(|| request.uri().authority().map(|name| name.as_str()));
    app.config.local_only
        && is_loopback(&app.core.public_origin)
        && host.is_some_and(|host| is_loopback(&format!("http://{host}")))
}
/// Refuses cleartext before a credential is looked at or a body is read. Only the
/// health probe, which hosts send without TLS, is exempt.
async fn transport(State(app): AppRef, request: Request, next: Next) -> Response {
    if request.uri().path() == "/api/health" || protected(&app, &request) {
        return next.run(request).await;
    }
    let mut error = problem(
        ErrorCode::Forbidden,
        Some("This server accepts requests over HTTPS only.".into()),
    );
    error.next_step = format!(
        "Use {}. Replace any key or token that was sent without HTTPS.",
        app.core.public_origin
    );
    let mut reply = Problem(error).into_response();
    // The unread body must not be parsed as the next request.
    reply
        .headers_mut()
        .insert(header::CONNECTION, HeaderValue::from_static("close"));
    reply
}

/// A wire error with its recovery step.
#[derive(Debug)]
pub struct Problem(pub ApiError);
impl From<ErrorCode> for Problem {
    fn from(code: ErrorCode) -> Self {
        Self(problem(code, None))
    }
}
impl Problem {
    pub(crate) fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self(problem(code, Some(message.into())))
    }
}
pub(crate) fn problem(code: ErrorCode, message: Option<String>) -> ApiError {
    let default = match code {
        ErrorCode::InvalidInput => "The input does not match this operation.",
        ErrorCode::Unauthenticated => "This credential is missing, expired or revoked.",
        ErrorCode::Forbidden => "This identity may not do that.",
        ErrorCode::NotFound => "No visible object matches this reference.",
        ErrorCode::StaleRevision => "The object changed since the revision you sent.",
        ErrorCode::InvalidTransition => "The current state does not allow this step.",
        ErrorCode::IdempotencyConflict => "This key was already used with different input.",
        ErrorCode::TargetMismatch => "The selected connection does not match.",
        ErrorCode::KeyChanged => "A requested key has a newer version.",
        ErrorCode::Expired => "The deadline has passed.",
        ErrorCode::Consumed => "This one-use value was already consumed.",
        ErrorCode::CursorExpired => "This cursor is no longer valid.",
        ErrorCode::TooLarge => "The request or its result is too large.",
        ErrorCode::RateLimited => "Too many attempts in a short time.",
        ErrorCode::Unavailable => "The operation could not finish.",
    };
    let mut error = ApiError::from(code);
    if (code, &message) == (ErrorCode::Forbidden, &None)
        && zack_core::access::why() == Some(zack_core::access::Why::Driven)
    {
        (error.message, error.next_step) = (api::DRIVEN.into(), api::DRIVEN_NEXT.into());
        return error;
    }
    error.message = message.unwrap_or_else(|| default.into());
    error.retry_after_ms = match code {
        ErrorCode::RateLimited => Some(5_000),
        ErrorCode::Unavailable => Some(1_000),
        _ => None,
    };
    error
}
pub(crate) fn json(status: u16, body: impl Into<Body>) -> Response {
    static KNOWS: OnceLock<HeaderValue> = OnceLock::new();
    let knows = KNOWS.get_or_init(|| zack_proto::knows().parse().expect("static names"));
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        // So a newer window finds out what it can send here.
        .header(zack_proto::KNOWS, knows.clone())
        .body(body.into())
        .expect("static headers")
}
impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let status = self.0.code.http_status();
        let retry = self.0.retry_after_ms;
        let unauthenticated = self.0.code == ErrorCode::Unauthenticated;
        let body = serde_json::to_vec(&ApiReply::<()>::Error { error: self.0 });
        let mut reply = json(status, body.expect("error serialization"));
        if let Some(ms) = retry {
            reply
                .headers_mut()
                .insert(header::RETRY_AFTER, u64::from(ms).div_ceil(1000).into());
        }
        if unauthenticated {
            reply.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                HeaderValue::from_static("Bearer realm=\"zack\""),
            );
        }
        reply
    }
}

pub(crate) async fn read(request: Request) -> Result<(Parts, Bytes), Problem> {
    open_body(request, BODY_LIMIT, Duration::from_secs(20))
        .await?
        .ok_or_else(|| Problem::new(ErrorCode::TooLarge, "The request body exceeds 4 MiB."))
}
/// The whole body, or nothing when it is larger than `most` bytes.
pub(crate) async fn open_body(
    request: Request,
    most: usize,
    patience: Duration,
) -> Result<Option<(Parts, Bytes)>, ErrorCode> {
    let (parts, body) = request.into_parts();
    let bytes = tokio::time::timeout(patience, to_bytes(body, most))
        .await
        .map_err(|_| ErrorCode::Unavailable)?;
    Ok(bytes.ok().map(|b| (parts, b)))
}
/// A page of another site can send text without asking first, and text reads as JSON.
pub(crate) fn is_json(headers: &HeaderMap) -> bool {
    let kind = text(headers, "content-type").unwrap_or_default();
    let kind = kind.split(';').next().unwrap_or_default().trim();
    kind.eq_ignore_ascii_case("application/json")
}
/// The answer of a door for JSON to everything else.
pub(crate) fn not_json() -> Response {
    let mut problem = Problem::new(ErrorCode::InvalidInput, "This address takes JSON only.");
    problem.0.next_step = "Send it with Content-Type: application/json.".into();
    let mut reply = problem.into_response();
    *reply.status_mut() = axum::http::StatusCode::UNSUPPORTED_MEDIA_TYPE;
    reply
}
/// JSON or a form post, by content type. Errors never repeat a submitted value.
pub(crate) async fn fields<T: DeserializeOwned>(
    headers: &HeaderMap,
    body: &Bytes,
) -> Result<T, ErrorCode> {
    use axum::extract::FromRequest;
    let kind = text(headers, "content-type").unwrap_or_default();
    if kind.starts_with("application/x-www-form-urlencoded") {
        let request = Request::post("/")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(body.clone()))
            .map_err(|_| ErrorCode::InvalidInput)?;
        return axum::Form::<T>::from_request(request, &())
            .await
            .map(|form| form.0)
            .map_err(|_| ErrorCode::InvalidInput);
    }
    if !is_json(headers) {
        return Err(ErrorCode::InvalidInput);
    }
    serde_json::from_slice(body).map_err(|_| ErrorCode::InvalidInput)
}
pub(crate) fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

pub fn build_router_with(core: Arc<Core>, config: ServerConfig) -> Router {
    let address = format!("{}/{}", core.public_origin, zack_proto::road::RELAY);
    let relay = road::relay::Relay::new(core.pool.clone(), config.workspace, &address)
        .expect("a public origin is an address");
    let app = Arc::new(App {
        relay,
        computers: tokio::sync::watch::Sender::new(0),
        over: tokio::sync::broadcast::Sender::new(1024),
        keys: keys::KeyRing::new(core.root.as_ref()),
        limiter: private::Limiter::default(),
        taps: auth::Taps::default(),
        mcp: mcp::Hub::default(),
        calls: calls::Desk::new(config.outside.as_ref()),
        hub: hub::Hub::new(config.outside.as_ref()),
        web: web::Web::new(&config).map(Arc::new),
        help: help::Desk::default(),
        folders: folders::computer::Desk::default(),
        slack: slack::Api::new(),
        push: webpush::Post::new(),
        home: OnceLock::new(),
        core,
        config,
    });
    if let Some(stop) = app.config.stopping.clone() {
        tokio::spawn(slack::run(app.clone(), stop.clone()));
        tokio::spawn(folders::meetings::run(app.clone(), stop.clone()));
        tokio::spawn(hubspot::run(app.clone(), stop.clone()));
        tokio::spawn(html::push::run(app.clone(), stop.clone()));
        tokio::spawn(html::digest::run(app.clone(), stop));
    }
    if let Some(web) = app.web.clone().filter(|web| web.browsers.is_some()) {
        let app = app.clone();
        tokio::spawn(async move {
            match app.home().await {
                Ok(Some(home)) => web.clear(home).await,
                // Nobody was here yet, so nothing is left.
                Ok(None) => {}
                Err(error) => tracing::warn!(?error, "nobody looks for browsers left open"),
            }
        });
    }
    serve(app)
}
/// Every way in.
fn serve(app: Arc<App>) -> Router {
    let relay = app.relay.clone();
    Router::new()
        .merge(api::routes())
        .merge(mail_in::routes())
        .merge(attachments::routes())
        .merge(auth::routes())
        .merge(calls::routes())
        .merge(folders::computer::routes())
        .merge(oauth::routes())
        .merge(originals::routes())
        .merge(health::routes())
        .merge(help::routes())
        .merge(html::routes())
        .merge(mcp::routes())
        .merge(access::routes())
        .merge(road::routes())
        .nest_service("/road", road::relay::router(relay))
        .merge(runner::routes())
        .merge(now::routes())
        .merge(settings::routes())
        .merge(feedback::routes())
        .merge(nudge::routes())
        .merge(stream::routes())
        .merge(sync::routes())
        .merge(
            webhooks::routes()
                .route_layer(middleware::from_fn(lang::speak))
                .route_layer(middleware::from_fn_with_state(app.clone(), retry_github)),
        )
        .fallback_service(axum::routing::any(html::unknown).layer(middleware::from_fn(lang::speak)))
        .layer(middleware::from_fn_with_state(app.clone(), transport))
        .layer(middleware::from_fn(access_log))
        .with_state(app)
}

/// GitHub records a failure after ten seconds and does not redeliver it.
/// Finish even if the sender disconnects. Retry transient intake failures
/// with the same signed bytes and delivery ID, which the handler deduplicates.
async fn retry_github(
    State(app): AppRef,
    request: Request,
    next: Next,
) -> Result<Response, Problem> {
    let path = request.uri().path();
    let by_hand = path == "/api/github/webhook" && app.config.github_webhook_secret.is_some();
    if !by_hand && !path.starts_with("/api/github/hook/") {
        return Ok(next.run(request).await);
    }
    let (parts, bytes) = read(request).await?;
    tokio::spawn(async move {
        let deliver = || {
            next.clone().run(Request::from_parts(
                parts.clone(),
                Body::from(bytes.clone()),
            ))
        };
        let mut response = deliver().await;
        for delay in [1, 4] {
            if response.status() != axum::http::StatusCode::SERVICE_UNAVAILABLE {
                break;
            }
            tracing::warn!(delay, "GitHub intake unavailable, retrying");
            tokio::time::sleep(Duration::from_secs(delay)).await;
            response = deliver().await;
        }
        response
    })
    .await
    .map_err(|_| ErrorCode::Unavailable.into())
}

/// Logs the route template, never the path, query, headers or body.
async fn access_log(request: Request, next: Next) -> Response {
    let started = std::time::Instant::now();
    let method = request.method().clone();
    let route = request.extensions().get::<MatchedPath>().cloned();
    let mut reply = zack_core::access::explained(next.run(request)).await;
    let headers = reply.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    headers
        .entry(header::REFERRER_POLICY)
        .or_insert(HeaderValue::from_static("no-referrer"));
    tracing::info!(
        %method,
        route = route.as_ref().map_or("unmatched", MatchedPath::as_str),
        status = reply.status().as_u16(),
        ms = started.elapsed().as_millis() as u64,
        "request"
    );
    reply
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smtp_can_send_while_resend_receives_customer_mail() {
        let config = ServerConfig::settings(|key| {
            Some(
                match key {
                    "SMTP_HOST" => "example.test",
                    "ZACK_COMMIT" => "123abcd",
                    "SMTP_FROM" => "team@example.test",
                    "RESEND_API_KEY" => "test",
                    "ZACK_MAIL_DOMAIN" => "one.test",
                    "ZACK_MAIL_WEBHOOK_SECRET" => "test",
                    _ => return None,
                }
                .to_owned(),
            )
        })
        .unwrap();
        assert!(config.mail.is_some());
        assert_eq!(config.commit.as_deref(), Some("123abcd"));
        assert_eq!(mail_in::domain(&config).as_deref(), Some("one.test"));
    }

    #[test]
    fn plain_http_listens_on_loopback() {
        let bind = |setting, local| bind_addr(setting, 3000, local).map(|a| a.to_string());
        assert_eq!(bind(None, true).unwrap(), "127.0.0.1:3000");
        assert_eq!(bind(None, false).unwrap(), "0.0.0.0:3000");
        assert_eq!(bind(Some("0.0.0.0"), true).unwrap(), "0.0.0.0:3000");
        assert_eq!(bind(Some("::"), false).unwrap(), "[::]:3000");
        assert_eq!(bind(Some("[::1]"), false).unwrap(), "[::1]:3000");
        assert_eq!(bind(Some("[::1]:80"), false).unwrap(), "[::1]:80");
        assert_eq!(bind(Some("10.0.0.1:80"), true).unwrap(), "10.0.0.1:80");
        for bad in ["localhost", "0.0.0.0:x", "3000"] {
            assert!(bind(Some(bad), true).is_err(), "{bad}");
        }
    }
    #[test]
    fn the_nearest_proxy_wins() {
        let mut headers = HeaderMap::new();
        assert_eq!(nearest(&headers, "x-forwarded-for"), None);
        headers.append("x-forwarded-for", HeaderValue::from_static("6.6.6.6"));
        headers.append(
            "x-forwarded-for",
            HeaderValue::from_static("7.7.7.7, 1.2.3.4"),
        );
        assert_eq!(nearest(&headers, "x-forwarded-for"), Some("1.2.3.4"));
    }
    #[test]
    fn loopback_origins() {
        for good in [
            "http://127.0.0.1:3000",
            "http://localhost",
            "http://[::1]:80",
        ] {
            assert!(is_loopback(good), "{good}");
        }
        for bad in [
            "https://zack.example",
            "http://localhost.evil.example",
            "http://127.0.0.1:x",
            "http://127.0.0.1:1/x",
        ] {
            assert!(!is_loopback(bad), "{bad}");
        }
    }
}
