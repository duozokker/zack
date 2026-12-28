//! The phone companion: plain forms without script, each page far below 50 kB.
//! GET only displays. POST checks origin, CSRF, identity, revision and expiry.
mod agents;
mod home;
mod keys;

use crate::{
    App, AppRef, Problem,
    api::{self, DEADLINE},
    auth::{self, Caller, Secret, Via},
    db, fields,
    keys::{b64, random, sha256},
    oauth::{self, Purpose},
    read, text,
};
use axum::{
    Router,
    body::Bytes,
    extract::{Path, Request, State},
    http::{HeaderValue, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
    routing,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{TimeDelta, Utc};
use serde::Deserialize;
use serde_json::Value;
use sqlx::Row;
use std::{
    collections::BTreeSet,
    fmt::Write,
    sync::{Arc, LazyLock},
};
use zack_core::access::{Viewer, open_sql, redact, standing_sql};
use zack_core::{Deadline, Output, Tx, projects, rights};
use zack_proto::{
    ErrorCode, Id, Input, IssueGetInput, KeyGrantInput, Minutes, PageGetInput, Proof,
    ProposalResolveInput, Ref, Reply, RequestAnswerInput, Rev, Review, Target, Time,
    card::{self, Base, Card, Named, Offer},
    operation,
};

/// Every page stays strictly below this many uncompressed UTF-8 bytes.
pub const PAGE_LIMIT: usize = 50_000;
const CSS: &str = include_str!("style.css");
/// The file is final: only its two gradient stops follow the theme, by CSS.
const WORDMARK: &str = include_str!("../../../docs/brand/wordmark.svg");
const ICON: &str = include_str!("../../../docs/brand/app-icon.svg");
/// The way back from every page that has nothing left to do. The front page signs in first.
pub(crate) const BACK: &str = "<p class=\"back\"><a href=\"/\">← Back to inbox</a></p>";
/// What every page needs around its cards, and the room that leaves for them, in bytes.
const FRAME: usize = CSS.len() + WORDMARK.len() + 2_000;
const CARD: usize = PAGE_LIMIT - FRAME;
const PRE_COOKIE: &str = "zack_pre";

static POLICY: LazyLock<HeaderValue> = LazyLock::new(|| {
    let hash = STANDARD.encode(sha256(CSS.as_bytes()));
    format!("default-src 'none'; style-src 'sha256-{hash}'; img-src 'self'; form-action 'self'; manifest-src 'self'; frame-ancestors 'none'; base-uri 'none'")
        .parse()
        .expect("policy characters")
});

/// The policy of a page with one script of ours. It allows exactly these bytes and no other script.
fn policy_with(script: &str) -> HeaderValue {
    let hash = STANDARD.encode(sha256(script.as_bytes()));
    let policy = POLICY.to_str().expect("policy characters");
    format!("{policy}; script-src 'sha256-{hash}'")
        .parse()
        .expect("policy characters")
}

/// A program that calls a wrong address gets the plain error, a person gets a page.
pub(crate) async fn unknown(request: Request) -> Response {
    let person = text(request.headers(), "accept").is_some_and(|a| a.contains("text/html"));
    if !person || request.uri().path().starts_with("/api/") {
        return Problem::new(ErrorCode::NotFound, "No such route.").into_response();
    }
    notice(
        404,
        "There is no page here",
        "The address is wrong or the page has moved.",
    )
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/", routing::get(home::home).post(home::home_post))
        .route("/login", routing::get(home::home).post(home::home_post))
        .route("/logout", routing::post(home::logout))
        .route(
            "/issues/{id}",
            routing::get(home::issue).post(home::issue_post),
        )
        .route(
            "/wiki/{*slug}",
            routing::get(home::wiki).post(home::wiki_post),
        )
        .route("/agents", routing::get(agents::show).post(agents::save))
        // The address of v1.
        .route(
            "/desktop-app",
            routing::get(async || (StatusCode::FOUND, [(header::LOCATION, "/download")])),
        )
        .merge(files())
        .route("/connect", routing::get(connect_front).post(connect_typed))
        .route("/connect/{code}", routing::get(connect).post(connect_post))
        .route("/approve/{id}", routing::get(approve).post(approve_post))
        .route("/keys", routing::get(keys::get).post(keys::post))
        .route(
            "/keys/collections",
            routing::get(keys::collection).post(keys::collection_post),
        )
        // Cards from the vault carry this path.
        .route(
            "/requests/{id}",
            routing::get(async |Path(id): Path<Id>| redirect(&format!("/approve/{id}"))),
        )
        .route("/download", routing::get(download))
        .route("/setup.md", routing::get(setup))
        .route("/install.sh", routing::get(install))
        .route("/install.ps1", routing::get(install_windows))
        .layer(tower_http::compression::CompressionLayer::new())
}
/// Icons and the manifest. Browsers may keep them for a day. scripts/desktop/icons.py makes the
/// pictures. Pages name favicon.ico only: a tab would shrink the SVG into a blur.
/// Whoever names a picture adds `?v=2`. A new drawing gets the next number, so no browser keeps the old one.
fn files() -> Router<Arc<App>> {
    const FILES: [(&str, &str, &[u8]); 6] = [
        ("/icon.svg", "image/svg+xml", ICON.as_bytes()),
        (
            "/favicon.ico",
            "image/x-icon",
            include_bytes!("web/favicon.ico"),
        ),
        (
            "/apple-touch-icon.png",
            "image/png",
            include_bytes!("web/apple-touch-icon.png"),
        ),
        (
            "/icon-192.png",
            "image/png",
            include_bytes!("web/icon-192.png"),
        ),
        (
            "/icon-512.png",
            "image/png",
            include_bytes!("web/icon-512.png"),
        ),
        (
            "/manifest.webmanifest",
            "application/manifest+json",
            include_bytes!("web/manifest.webmanifest"),
        ),
    ];
    FILES
        .into_iter()
        .fold(Router::new(), |router, (path, kind, bytes)| {
            let headers = [
                (header::CONTENT_TYPE, kind),
                (header::CACHE_CONTROL, "public, max-age=86400"),
            ];
            router.route(path, routing::get(async move || (headers, bytes)))
        })
}

/// Text for a page. Whatever nobody would see is spelled out, so the page shows all that is there.
pub(crate) fn esc(text: &str) -> String {
    tagless(&crate::spelled(text))
}
/// Escaped, and otherwise as it is.
fn tagless(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\n' => out.push(c),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}
/// Escaped and cut, so no stored text can push a page over its limit.
fn cut(text: &str, max: usize) -> String {
    tagless(&short(&crate::spelled(text), max))
}
fn short(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.into();
    }
    text.chars().take(max).chain(['…']).collect()
}
/// Collects whole pieces of markup up to a size in bytes, so no stored text can push a
/// page over its limit or cut it inside a tag.
struct Bounded {
    html: String,
    left: usize,
    full: bool,
}
impl Bounded {
    fn new(left: usize) -> Self {
        Self {
            html: String::new(),
            left,
            full: false,
        }
    }
    /// Whether the piece fitted. Nothing is added after the first one that did not.
    fn push(&mut self, piece: &str) -> bool {
        self.full |= piece.len() > self.left;
        if !self.full {
            self.left -= piece.len();
            self.html.push_str(piece);
        }
        !self.full
    }
}
/// Escaped and cut to a number of bytes, and whether that is all of it.
fn fit(text: &str, room: usize) -> (String, bool) {
    let mut out = esc(text);
    if out.len() <= room {
        return (out, true);
    }
    let end = (0..=room).rev().find(|at| out.is_char_boundary(*at));
    out.truncate(end.unwrap_or_default());
    // Half of an escaped character says nothing.
    if let Some(at) = out.rfind('&').filter(|at| !out[*at..].contains(';')) {
        out.truncate(at);
    }
    out.push('…');
    (out, false)
}

pub(crate) fn page(status: u16, title: &str, body: &str) -> Response {
    let card = format!("<article class=\"card\">{body}</article>");
    layout(status, title, "", &card)
}
/// `attributes` go on the body element, `main` holds the cards.
fn layout(status: u16, title: &str, attributes: &str, main: &str) -> Response {
    document(status, title, attributes, "", main)
}
/// `head` adds tags to the head, already escaped. Everything else uses `layout`.
fn document(status: u16, title: &str, attributes: &str, head: &str, main: &str) -> Response {
    sized(PAGE_LIMIT, status, title, attributes, head, main)
}
fn sized(
    limit: usize,
    status: u16,
    title: &str,
    attributes: &str,
    head: &str,
    main: &str,
) -> Response {
    let mut html = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1,viewport-fit=cover,interactive-widget=resizes-content\"><meta name=\"robots\" content=\"noindex\"><meta name=\"theme-color\" media=\"(prefers-color-scheme:light)\" content=\"#FAFAFB\"><meta name=\"theme-color\" media=\"(prefers-color-scheme:dark)\" content=\"#0B0C0F\"><link rel=\"icon\" href=\"/favicon.ico?v=2\" sizes=\"16x16 32x32 48x48\"><link rel=\"apple-touch-icon\" href=\"/apple-touch-icon.png?v=2\"><link rel=\"manifest\" href=\"/manifest.webmanifest\">{head}<title>{} · Zack</title><style>{CSS}</style></head><body{attributes}><header><a href=\"/\" title=\"Home\">{WORDMARK}</a></header><main>{main}</main></body></html>",
        esc(title)
    );
    if html.len() >= limit {
        tracing::error!(bytes = html.len(), "page over its limit");
        html =
            "<!doctype html><title>Zack</title><p>This page is too large. Open it in the Zack app."
                .into();
    }
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::REFERRER_POLICY, "no-referrer")
        .header(header::CONTENT_SECURITY_POLICY, &*POLICY)
        .header(header::X_FRAME_OPTIONS, "DENY")
        .body(html.into())
        .expect("static headers")
}
pub(crate) fn notice(status: u16, title: &str, body: &str) -> Response {
    page(
        status,
        title,
        &format!("<h1>{}</h1><p>{}</p>{BACK}", esc(title), esc(body)),
    )
}
pub(crate) fn redirect(to: &str) -> Response {
    Response::builder()
        .status(303)
        .header(header::LOCATION, to)
        .header(header::CACHE_CONTROL, "no-store")
        .body(axum::body::Body::empty())
        .expect("own paths only")
}
fn failed(code: ErrorCode) -> Response {
    let (title, body) = match code {
        ErrorCode::RateLimited => ("Too many attempts", "Wait a few minutes, then try again."),
        ErrorCode::InvalidInput => (
            "This form is incomplete",
            "Go back, check the fields and send it again.",
        ),
        ErrorCode::Forbidden | ErrorCode::Unauthenticated => (
            "This page is out of date",
            "Reload the page and try again. Nothing was changed.",
        ),
        ErrorCode::NotFound => (
            "Nothing to decide here",
            "The link is wrong, or the request is not addressed to you.",
        ),
        _ => (
            "Zack is not reachable right now",
            "Try again in a moment. Nothing was changed.",
        ),
    };
    notice(code.http_status(), title, body)
}
fn note(message: Option<&str>) -> String {
    message.map_or(String::new(), |m| {
        format!("<div class=\"note\" role=\"alert\">{}</div>", esc(m))
    })
}

// Form protection

/// Bound to the browser: its session once signed in, a random cookie before.
pub(crate) fn csrf(app: &App, holder: &str, resource: &str) -> String {
    let until = (Utc::now() + TimeDelta::hours(1)).timestamp().to_be_bytes();
    let head = [until.as_slice(), &random::<16>()].concat();
    let tag = app
        .keys
        .mac("csrf", &[holder.as_bytes(), resource.as_bytes(), &head]);
    b64(&[head.as_slice(), &tag].concat())
}
pub(crate) fn csrf_valid(app: &App, holder: &str, resource: &str, token: &str) -> bool {
    // Only as this server wrote it. A form is remembered by its text, so another spelling of the
    // same bytes would be a second, unused form.
    let ours = |b: &Vec<u8>| b.len() == 56 && b64(b) == token;
    let Some(bytes) = crate::keys::unb64(token).filter(ours) else {
        return false;
    };
    let (head, tag) = bytes.split_at(24);
    let until = i64::from_be_bytes(head[..8].try_into().expect("checked length"));
    until > Utc::now().timestamp()
        && app
            .keys
            .verify("csrf", &[holder.as_bytes(), resource.as_bytes(), head], tag)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Form {
    csrf: String,
    action: String,
    email: String,
    challenge: Option<Id>,
    otp: String,
    magic: String,
    /// Consent: the agent may read its owner's private records.
    private: Option<String>,
    rev: Option<Rev>,
    minutes: Option<u16>,
    answer: String,
    agent: Option<Id>,
    /// Sent by the full view of a change only.
    all: Option<String>,
    /// What the other computer shows.
    code: String,
    collection: String,
    name: String,
    value: Option<zack_proto::Secret>,
}

/// The signed-in person. Agents and API tokens have no business on these pages.
async fn person(app: &App, parts: &Parts) -> Result<Option<Caller>, ErrorCode> {
    match auth::authenticate(app, parts, &[]).await {
        Ok(caller) if caller.human && caller.via == Via::Cookie => Ok(Some(caller)),
        Ok(_) | Err(ErrorCode::Unauthenticated) => Ok(None),
        Err(code) => Err(code),
    }
}
fn holder(caller: &Caller) -> String {
    caller.family.unwrap_or_default().to_string()
}

/// The app icon above a page that introduces Zack. The style sheet draws it.
const LOGO: &str = "<div class=\"logo\"></div>";

struct SignIn<'a> {
    path: &'a str,
    /// What the visitor is about to look at, already escaped.
    intro: &'a str,
    /// The front door also offers another code and the way to get the app.
    front: bool,
}
impl SignIn<'_> {
    fn show(&self, app: &App, parts: &Parts, status: u16, message: Option<&str>) -> Response {
        let pre = pre_cookie(app, parts).map_or_else(|| b64(&random::<16>()), str::to_owned);
        let token = csrf(app, &pre, self.path);
        // Opening a mailed link signs nobody in. The button does.
        let magic = parts
            .uri
            .query()
            .and_then(|q| q.split('&').find_map(|pair| pair.strip_prefix("m=")))
            .filter(|m| {
                m.len() == 43
                    && m.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            });
        let form = match magic {
            Some(magic) => format!(
                "<input type=\"hidden\" name=\"magic\" value=\"{magic}\"><button class=\"p\" name=\"action\" value=\"verify\">Sign in</button>"
            ),
            None => "<label class=\"f\">Your email<input class=\"t\" type=\"email\" name=\"email\" autocomplete=\"email\" inputmode=\"email\" enterkeyhint=\"send\" required maxlength=\"254\"></label><button class=\"p\" name=\"action\" value=\"email\">Send sign-in code</button>".into(),
        };
        self.wrap(app, status, message, &pre, &token, &form)
    }
    fn code(
        &self,
        app: &App,
        pre: &str,
        status: u16,
        message: Option<&str>,
        challenge: Id,
        email: &str,
    ) -> Response {
        let token = csrf(app, pre, self.path);
        let form = format!(
            "<p>If <b>{0}</b> has access, a code is on its way. It works for 10 minutes.</p><input type=\"hidden\" name=\"challenge\" value=\"{challenge}\"><label class=\"f\">Six-digit code<input class=\"t code\" name=\"otp\" inputmode=\"numeric\" autocomplete=\"one-time-code\" pattern=\"[0-9]{{6}}\" maxlength=\"6\" required autofocus></label><button class=\"p\" name=\"action\" value=\"verify\">Sign in</button><input type=\"hidden\" name=\"email\" value=\"{0}\"><button class=\"q\" name=\"action\" value=\"email\" formnovalidate>Send a new code</button><p class=\"more\"><a href=\"{1}\">Use a different email</a></p>",
            cut(email.trim(), 254),
            esc(self.path)
        );
        self.wrap(app, status, message, pre, &token, &form)
    }
    fn wrap(
        &self,
        app: &App,
        status: u16,
        message: Option<&str>,
        pre: &str,
        token: &str,
        form: &str,
    ) -> Response {
        let mut body = format!(
            "{LOGO}{}{}<form method=\"post\" action=\"{}\"><input type=\"hidden\" name=\"csrf\" value=\"{token}\">{form}</form>",
            note(message),
            self.intro,
            esc(self.path)
        );
        if self.front {
            body.push_str(home::GET_ZACK);
        }
        let head = social(app, "Sign in to Zack");
        let card = format!("<article class=\"card\">{body}</article>");
        let mut reply = document(status, "Sign in", "", &head, &card);
        reply.headers_mut().insert(
            header::SET_COOKIE,
            auth::set_cookie(app, &auth::cookie_name(app, PRE_COOKIE), pre, 3600),
        );
        reply
    }
    /// Handles the two sign-in steps. Success returns to the same page.
    async fn post(&self, app: &Arc<App>, parts: &Parts, form: &Form) -> Response {
        let Some(pre) =
            pre_cookie(app, parts).filter(|pre| csrf_valid(app, pre, self.path, &form.csrf))
        else {
            return self.show(
                app,
                parts,
                403,
                Some("This page was open too long. Start again."),
            );
        };
        match form.action.as_str() {
            "email" => {
                // Two taps on one form ask for one code.
                let tap = app.keys.mac(
                    "mail",
                    &[form.csrf.as_bytes(), form.email.trim().as_bytes()],
                );
                let once = Some(uuid::Builder::from_random_bytes(
                    tap[..16].try_into().expect("a 32 byte tag"),
                ));
                let once = once.map(uuid::Builder::into_uuid);
                match auth::start_login(app, parts, &form.email, None, Some(self.path), once).await
                {
                    Ok(challenge) => self.code(app, pre, 200, None, challenge, &form.email),
                    Err(ErrorCode::InvalidInput) => {
                        self.show(app, parts, 400, Some("Enter a complete email address."))
                    }
                    Err(code) => failed(code),
                }
            }
            "verify" => {
                let done = match form.challenge {
                    Some(challenge) => {
                        auth::finish_code(app, parts, pre, challenge, &form.otp).await
                    }
                    // A mailed link is not typed and not repeated. It works once.
                    None => {
                        let done = auth::finish_login(app, parts, Secret::Link(&form.magic));
                        done.await.map(|(_, cookie)| cookie)
                    }
                };
                match done {
                    Ok(cookie) => {
                        let mut reply = redirect(self.path);
                        reply.headers_mut().insert(header::SET_COOKIE, cookie);
                        reply
                    }
                    Err(ErrorCode::Unauthenticated) => match form.challenge {
                        Some(challenge) => {
                            let hint = "This code is wrong, used or expired. After five attempts you need a new one.";
                            self.code(app, pre, 401, Some(hint), challenge, &form.email)
                        }
                        None => self.show(
                            app,
                            parts,
                            401,
                            Some("This link was used or has expired. Ask for a new code."),
                        ),
                    },
                    Err(code) => failed(code),
                }
            }
            _ => self.show(app, parts, 401, Some("Sign in first. Nothing was changed.")),
        }
    }
}
fn pre_cookie<'a>(app: &App, parts: &'a Parts) -> Option<&'a str> {
    auth::cookie(&parts.headers, &auth::cookie_name(app, PRE_COOKIE)).filter(|v| {
        v.len() == 22
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    })
}
async fn sign_out(app: &App, caller: &Caller, path: &str) -> Response {
    if oauth::end_session(app, caller).await.is_err() {
        return failed(ErrorCode::Unavailable);
    }
    signed_out(app, path)
}
/// Drops the session cookie and moves on.
fn signed_out(app: &App, path: &str) -> Response {
    let mut reply = redirect(path);
    reply.headers_mut().insert(
        header::SET_COOKIE,
        auth::set_cookie(app, auth::session_cookie(app), "", 0),
    );
    reply
}
fn signed_in_as(caller: &Caller) -> String {
    format!(
        "<p class=\"fine\">Signed in as {}.</p><button class=\"q\" name=\"action\" value=\"signout\">Use another account</button>",
        cut(&caller.name, 80)
    )
}

// Device consent

/// A computer that asks to connect.
pub(crate) struct Device {
    workspace: Id,
    id: Id,
    state: String,
    due: bool,
    asked: Time,
    pub(crate) purpose: Purpose,
    /// Digest of the code that the computer shows.
    code: Vec<u8>,
    /// The request of the agents on the same computer. One decision answers both.
    agents: Option<(Id, Purpose)>,
}
impl Device {
    fn path(&self) -> String {
        format!("/connect/{}", self.id.simple())
    }
    /// This request and the one of the agents, which one decision answers.
    pub(crate) fn requests(&self) -> impl Iterator<Item = (Id, Purpose)> {
        let own = (self.id, self.purpose.clone());
        [Some(own), self.agents.clone()].into_iter().flatten()
    }
    fn is_code(&self, typed: &str) -> bool {
        oauth::normal_code(typed)
            .is_some_and(|code| crate::keys::same(&sha256(code.as_bytes()), &self.code))
    }
}
const TYPED: &str = "zack_typed";
/// Remembers for this browser that somebody typed the code of this request on our own page.
fn remember_typed(app: &App, id: Id) -> HeaderValue {
    let tag = app.keys.mac("typed code", &[id.as_bytes()]);
    let name = auth::cookie_name(app, TYPED);
    auth::set_cookie(app, &name, &b64(&tag), 600)
}
fn typed(app: &App, parts: &Parts, id: Id) -> bool {
    auth::cookie(&parts.headers, &auth::cookie_name(app, TYPED))
        .and_then(crate::keys::unb64)
        .is_some_and(|tag| app.keys.verify("typed code", &[id.as_bytes()], &tag))
}
/// `key` is the id in the link, or the code that the computer shows.
pub(crate) async fn device(app: &App, key: &str) -> Result<Option<Device>, ErrorCode> {
    let id = Id::parse_str(key).ok().filter(|_| key.len() == 32);
    let code = oauth::normal_code(key);
    if id.is_none() && code.is_none() {
        return Ok(None);
    }
    let mut tx = app.at_home().await?;
    let row = sqlx::query(
        "SELECT workspace_id,id,state,purpose,created_at,verifier_digest,expires_at<=now() AS due
         FROM auth_challenges WHERE kind='device' AND ($1::uuid IS NULL OR id=$1)
           AND ($2::bytea IS NULL OR verifier_digest=$2) ORDER BY created_at DESC LIMIT 1",
    )
    .bind(id)
    .bind(code.map(|code| sha256(code.as_bytes()).to_vec()))
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let purpose =
        |text: &str| serde_json::from_str::<Purpose>(text).map_err(|_| ErrorCode::Unavailable);
    let mut found = Device {
        workspace: row.get("workspace_id"),
        id: row.get("id"),
        state: row.get("state"),
        due: row.get("due"),
        asked: row.get("created_at"),
        purpose: purpose(row.get("purpose"))?,
        code: row
            .get::<Option<Vec<u8>>, _>("verifier_digest")
            .unwrap_or_default(),
        agents: None,
    };
    if let Some(with) = found.purpose.with {
        let row: Option<String> = sqlx::query_scalar(
            "SELECT purpose FROM auth_challenges WHERE workspace_id=$1 AND id=$2
             AND kind='device' AND state='pending' AND expires_at>now()",
        )
        .bind(found.workspace)
        .bind(with)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        found.agents = row.map(|text| Ok((with, purpose(&text)?))).transpose()?;
    }
    Ok(Some(found))
}
/// What the page says about the request once somebody signed in.
fn device_intro(device: &Device) -> String {
    let p = &device.purpose;
    let computer = match &p.host {
        Some(host) => cut(host, 120),
        None => "It did not say its name".into(),
    };
    let mut out = format!(
        "<h1>Connect {}?</h1><p>Only continue if you started this yourself.</p><dl><dt>Computer</dt><dd>{computer}</dd><dt>Asked</dt><dd>{}, at {}</dd>",
        cut(&p.label, 120),
        home::ago(device.asked),
        device.asked.format("%H:%M UTC")
    );
    if let Some((_, agents)) = &device.agents {
        let _ = write!(
            out,
            "<dt>Zack app</dt><dd>Acts as you. What you decide there counts as your decision</dd><dt>Agents</dt><dd>Act as {}, your agent. They read and change shared issues and pages, and use only the keys you release</dd></dl>",
            cut(agents.agent.as_deref().unwrap_or_default(), 120)
        );
        return out;
    }
    let acts = match &p.agent {
        Some(agent) => format!("{}, your agent", cut(agent, 120)),
        None => "You. It can approve and decide in your name".into(),
    };
    let scopes: Vec<&str> = p
        .scopes
        .iter()
        .map(|scope| match scope.as_str() {
            "read" => "Read issues, pages and requests",
            "write" => "Create and change them",
            "keys" => "Ask for keys and use the ones you release",
            _ => "Read private records",
        })
        .collect();
    let _ = write!(
        out,
        "<dt>Acts as</dt><dd>{acts}</dd><dt>May</dt><dd>{}</dd></dl>",
        scopes.join("<br>")
    );
    if p.with.is_some() {
        out.push_str("<p class=\"fine\">The request of the agents on that computer is over. Connect them again there.</p>");
    }
    out
}
/// Before the sign-in the page says nothing about who asks.
const CONNECT_INTRO: &str = "<h1>Sign in to connect a computer</h1><p>A computer asks to connect to Zack. Which one it is appears after you sign in.</p>";
fn device_closed(device: &Device) -> Option<Response> {
    Some(match (device.state.as_str(), device.due) {
        ("consumed", _) => notice(200, "Zack is connected", "You can close this window."),
        ("denied", _) => notice(
            200,
            "Connection denied",
            "The device got no access. You can close this page.",
        ),
        (_, true) | ("expired", _) => notice(
            410,
            "This code has expired",
            "Press Sign in again in the Zack app, or run zack connect again. You get a new code.",
        ),
        ("authorized", _) => {
            let mut reply = notice(
                200,
                "Approved",
                "Go back to Zack. It continues on its own within a few seconds.",
            );
            // Until the device has picked it up. The code expires, so this ends.
            reply
                .headers_mut()
                .insert(header::REFRESH, HeaderValue::from_static("2"));
            reply
        }
        _ => return None,
    })
}
/// `wrong` is what the person typed, if anything. The form posts, so that a link cannot type.
fn code_form(status: u16, wrong: Option<&str>) -> Response {
    let body = format!(
        "{LOGO}{}<h1>Connect a device</h1><p>Zack shows a code while it waits, for example on a server without a browser. Type it here.</p><form method=\"post\" action=\"/connect\"><label class=\"f\">Code<input class=\"t code\" name=\"code\" autocomplete=\"off\" autocapitalize=\"characters\" spellcheck=\"false\" maxlength=\"12\" placeholder=\"BCDF-1234\" value=\"{}\" required autofocus></label><button class=\"p\">Continue</button></form><p class=\"more\"><a href=\"/download\">Get the Zack app</a></p>",
        note(wrong.map(|_| "There is no request with this code. Check it on the other device.")),
        cut(wrong.unwrap_or_default(), 12)
    );
    page(status, "Connect a device", &body)
}
async fn connect_front() -> Response {
    code_form(200, None)
}
async fn connect_typed(State(app): AppRef, request: Request) -> Response {
    let run = async {
        let (parts, form) = submitted(&app, request).await?;
        guess(&app, &parts)?;
        // Only the code. The id of a link would open the same request without it.
        let code = oauth::normal_code(&form.code);
        let found = match code {
            Some(code) => device(&app, &code).await?,
            None => None,
        };
        let Some(device) = found else {
            return Ok(code_form(404, Some(&form.code)));
        };
        let mut reply = redirect(&device.path());
        let cookie = remember_typed(&app, device.id);
        reply.headers_mut().insert(header::SET_COOKIE, cookie);
        Ok(reply)
    };
    run.await.unwrap_or_else(failed)
}
fn unknown_code() -> Response {
    notice(
        404,
        "This code does not exist",
        "Check the code in Zack, or start the sign-in there again.",
    )
}
async fn consent(
    app: &App,
    parts: &Parts,
    caller: &Caller,
    device: &Device,
    status: u16,
    message: Option<&str>,
) -> Response {
    let path = device.path();
    let token = csrf(app, &holder(caller), &path);
    let workspace = match workspace_name(app, caller).await {
        Ok(name) => name,
        Err(code) => return failed(code),
    };
    let foreign = device.purpose.pinned && device.workspace != caller.principal.workspace;
    let private = if device.agents.is_some() {
        "<label class=\"c\"><input type=\"checkbox\" name=\"private\" value=\"1\"><span>Also let agents read my private issues and pages</span></label>"
    } else if device.purpose.agent.is_some() {
        "<label class=\"c\"><input type=\"checkbox\" name=\"private\" value=\"1\"><span>Also let it read my private issues and pages</span></label>"
    } else {
        ""
    };
    let p = &device.purpose;
    // The way of the browser to the program shows that both are on one computer. Without it, or
    // when it led nowhere, the code does.
    let why = match (&p.back, &p.pressed) {
        _ if typed(app, parts, device.id) => None,
        (None, _) => Some("Type the code that Zack shows on that computer."),
        (Some(_), Some(_)) => Some(
            "Is Zack still waiting? Then it runs on another computer than this browser. Type the code that it shows there.",
        ),
        (Some(_), None) => None,
    };
    let elsewhere = if why.is_none() && p.back.is_some() && !typed(app, parts, device.id) {
        "<p class=\"fine\">Not at that computer? <a href=\"/connect\">Type its code instead.</a></p>"
    } else {
        ""
    };
    let ask = why.map_or(elsewhere.into(), |why| {
        format!(
            "<p>{why} If you cannot see its screen, press Deny.</p><label class=\"f\">Code<input class=\"t code\" name=\"code\" autocomplete=\"off\" autocapitalize=\"characters\" spellcheck=\"false\" maxlength=\"12\" placeholder=\"BCDF-1234\"></label>"
        )
    });
    let buttons = if foreign {
        "<p>This request belongs to another workspace. Sign in with an account there.</p>".into()
    } else {
        format!(
            "{ask}{private}<button class=\"p\" name=\"action\" value=\"approve\">Approve connection</button><button name=\"action\" value=\"deny\">Deny</button>"
        )
    };
    let body = format!(
        "{LOGO}{}{}<p class=\"fine\">Workspace: {}</p><form method=\"post\" action=\"{path}\"><input type=\"hidden\" name=\"csrf\" value=\"{token}\">{buttons}{}</form>",
        note(message),
        device_intro(device),
        cut(&workspace, 80),
        signed_in_as(caller)
    );
    page(status, "Connect a device", &body)
}
async fn workspace_name(app: &App, caller: &Caller) -> Result<String, ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    sqlx::query_scalar("SELECT slug FROM workspaces WHERE id=$1")
        .bind(p.workspace)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)
}

/// Codes have about 30 bits. Guessing is slowed per address.
fn guess(app: &App, parts: &Parts) -> Result<(), ErrorCode> {
    auth::throttle(app, parts, "code", 120)
}
async fn connect(State(app): AppRef, Path(code): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        guess(&app, &parts)?;
        let Some(device) = device(&app, &code).await? else {
            return Ok(unknown_code());
        };
        // An address with the code in it leads on, and does not count as typing it.
        let path = device.path();
        if parts.uri.path() != path {
            return Ok(redirect(&path));
        }
        if let Some(closed) = device_closed(&device) {
            return Ok(closed);
        }
        Ok(match person(&app, &parts).await? {
            Some(caller) => consent(&app, &parts, &caller, &device, 200, None).await,
            None => SignIn {
                path: &path,
                intro: CONNECT_INTRO,
                front: false,
            }
            .show(&app, &parts, 200, None),
        })
    };
    run.await.unwrap_or_else(failed)
}
async fn connect_post(State(app): AppRef, Path(code): Path<String>, request: Request) -> Response {
    let run = async {
        let (parts, form) = submitted(&app, request).await?;
        guess(&app, &parts)?;
        let Some(device) = device(&app, &code).await? else {
            return Ok(unknown_code());
        };
        if let Some(closed) = device_closed(&device) {
            return Ok(closed);
        }
        let path = device.path();
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(SignIn {
                path: &path,
                intro: CONNECT_INTRO,
                front: false,
            }
            .post(&app, &parts, &form)
            .await);
        };
        if !csrf_valid(&app, &holder(&caller), &path, &form.csrf) {
            let message = "This page was open too long. Decide again.";
            return Ok(consent(&app, &parts, &caller, &device, 403, Some(message)).await);
        }
        let state = match form.action.as_str() {
            "approve" => "authorized",
            "deny" => "denied",
            "signout" => return Ok(sign_out(&app, &caller, &path).await),
            _ => return Err(ErrorCode::InvalidInput),
        };
        let p = caller.principal;
        if device.purpose.pinned && device.workspace != p.workspace {
            return Ok(consent(&app, &parts, &caller, &device, 403, None).await);
        }
        let typed = typed(&app, &parts, device.id) || device.is_code(&form.code);
        let private = form.private.is_some();
        if state == "authorized" && !typed {
            let back = device.purpose.back.clone();
            if let Some(back) = back.filter(|_| form.code.trim().is_empty()) {
                return Ok(match press(&app, &caller, &device, private).await? {
                    Some(code) => way_back(&back, &code, &path),
                    None => redirect(&path),
                });
            }
            let message = "This is not the code of that computer. Nothing was connected.";
            return Ok(consent(&app, &parts, &caller, &device, 403, Some(message)).await);
        }
        let person = (p.workspace, p.actor);
        oauth::settle(
            &app,
            device.workspace,
            person,
            state,
            private,
            device.requests(),
        )
        .await?;
        // The page then shows whichever decision won.
        Ok(redirect(&path))
    };
    run.await.unwrap_or_else(failed)
}
/// Keeps that this person approved, and returns the code that proves it to the program. Nothing is
/// connected yet, and typing the code of the computer stays possible.
async fn press(
    app: &App,
    caller: &Caller,
    device: &Device,
    private: bool,
) -> Result<Option<String>, ErrorCode> {
    let (code, pressed) = oauth::Pressed::new(caller, private);
    let purpose = Purpose {
        pressed: Some(pressed),
        ..device.purpose.clone()
    };
    let mut tx = app.scoped(device.workspace, caller.principal.actor).await?;
    let kept = sqlx::query(
        "UPDATE auth_challenges SET purpose=$3
         WHERE workspace_id=$1 AND id=$2 AND state='pending' AND expires_at>now()",
    )
    .bind(device.workspace)
    .bind(device.id)
    .bind(serde_json::to_string(&purpose).map_err(|_| ErrorCode::Unavailable)?)
    .execute(&mut *tx)
    .await
    .map_err(db)?
    .rows_affected();
    tx.commit().await.map_err(db)?;
    Ok((kept == 1).then_some(code))
}
/// Sends the browser to the program that waits on this computer. A page and no redirect, because
/// a form may only lead to our own pages, and because somebody whose program runs elsewhere needs
/// to read how to go on.
fn way_back(back: &oauth::Back, code: &str, path: &str) -> Response {
    let to = esc(&format!(
        "{}?code={code}&state={}",
        back.address, back.state
    ));
    let head = format!("<meta http-equiv=\"refresh\" content=\"0;url={to}\">");
    let body = format!(
        "<article class=\"card\">{LOGO}<h1>Going back to Zack</h1><p>Zack goes on by itself.</p><a class=\"p\" href=\"{to}\">Continue</a><p class=\"fine\">If nothing happens, Zack runs on another computer than this browser. <a href=\"{path}\">Type the code that it shows there.</a></p></article>"
    );
    document(200, "Connect a device", "", &head, &body)
}
async fn submitted(app: &App, request: Request) -> Result<(Parts, Form), ErrorCode> {
    submitted_as(app, request).await
}
async fn submitted_as<T: serde::de::DeserializeOwned>(
    app: &App,
    request: Request,
) -> Result<(Parts, T), ErrorCode> {
    let (parts, body): (Parts, Bytes) = read(request).await.map_err(|p: Problem| p.0.code)?;
    if !auth::same_origin(app, &parts.headers) {
        return Err(ErrorCode::Forbidden);
    }
    let form = text(&parts.headers, "content-type")
        .is_some_and(|t| t.starts_with("application/x-www-form-urlencoded"));
    if !form {
        return Err(ErrorCode::InvalidInput);
    }
    let form = fields(&parts.headers, &body).await;
    // It may hold a key value or a sign-in code.
    api::clear(body);
    Ok((parts, form?))
}

// Decisions

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Ask,
    Handoff,
    Takeover,
    Approval,
    Key,
    Proposal,
}
struct Issue {
    id: Id,
    number: i64,
    title: String,
    stand: Option<Value>,
}
struct Decision {
    id: Id,
    kind: Kind,
    /// It belongs to an issue this person may not read. Nothing else is filled in then.
    withheld: bool,
    rev: i64,
    state: String,
    due: bool,
    question: String,
    context: Vec<String>,
    requester: String,
    receiver: Option<String>,
    /// Who gets the values of the keys.
    gets: Option<Recipient>,
    issue: Option<Issue>,
    keys: Vec<String>,
    minutes: Option<u16>,
    target: Option<Target>,
    options: Vec<String>,
    recommended: Option<String>,
    /// Something to know that cannot be answered here.
    notice: bool,
    /// Where the record itself is shown on the web, and what it is called there.
    record: Option<(String, &'static str)>,
    /// What changes, and whether this card may approve it.
    card: Card,
    /// What a question was answered with.
    said: Option<String>,
    /// The agent read the fallback. An answer after that does not reach it by itself.
    gone_on: bool,
    /// Who decided about the keys: this person, or the name of another approver.
    by: Option<Decider>,
    expires: Option<Time>,
}
enum Decider {
    You,
    Other(String),
}
/// Whoever a key request is for, as the person who approves has to know them.
struct Recipient {
    name: String,
    handle: String,
    /// The person an agent works for.
    of: Option<String>,
    /// It is this person's own agent.
    own: bool,
    /// What the computer called itself, or how it was named when it was connected.
    computer: String,
    /// Somebody else in the workspace has the same name. True if one of them is a person.
    twin: Option<bool>,
}
impl Recipient {
    fn whose(&self) -> String {
        match &self.of {
            _ if self.own => ", your agent".into(),
            Some(of) => format!(", {}'s agent", cut(of, 80)),
            None => String::new(),
        }
    }
    /// The one sentence that says where the values go. Escaped.
    fn sentence(&self, keys: usize) -> String {
        let whose = self.whose();
        let mut out = format!(
            "<p><b>{}</b> (@{}){whose} on {}{} {}.</p>",
            cut(&self.name, 120),
            cut(&self.handle, 120),
            cut(&self.computer, 120),
            if whose.is_empty() { "" } else { "," },
            zack_proto::receives(keys)
        );
        if let Some(person) = self.twin {
            let _ = write!(
                out,
                "<p class=\"fine\">Another {} has the same name. This one is @{}{whose}.</p>",
                if person { "person" } else { "agent" },
                cut(&self.handle, 120)
            );
        }
        out
    }
}
/// How much text of a change one page can draw.
const ROOM: usize = 20_000;
/// The view behind "Show all" may be this long. Only somebody who asked for all of it loads it.
const WHOLE: usize = 200_000;
/// What a card holds besides the texts to agree to: names, buttons and forms, at their longest.
const REST: usize = 10_000;
/// Where not everything fits: the names of the keys, and each other text.
const KEYS: usize = 14_000;
const PART: usize = 1_500;

/// The rows of a change.
fn lines(shown: &[card::Line]) -> String {
    let mut out = String::new();
    for line in shown {
        let _ = write!(out, "<dt>{}</dt><dd class=\"exact\">", esc(&line.field));
        if let Some(before) = &line.before {
            let _ = write!(out, "<span class=\"fine\">{} becomes</span> ", esc(before));
        }
        let _ = write!(out, "{}</dd>", esc(&line.after));
    }
    out
}

impl Decision {
    /// The one rule for every card: nobody agrees to what it cuts. `full` is the view behind
    /// "Show all".
    fn offer(&self, full: bool) -> Offer {
        let offer = self.card.offer(full, ROOM);
        if matches!(offer, Offer::Never(_)) {
            return offer;
        }
        if self.hides() {
            return Offer::Never(card::HIDDEN.into());
        }
        // The words of a change are escaped before they are counted, as they are when drawn.
        if lines(&self.card.shown(true)).len() > ROOM || self.size(true) > WHOLE {
            return Offer::Never(card::TOO_LARGE.into());
        }
        if self.size(full) > if full { WHOLE } else { CARD - REST } {
            return Offer::ShowAll;
        }
        offer
    }
    /// Whether something that a person agrees to cannot be seen. The change itself has its own card.
    fn hides(&self) -> bool {
        let mut texts = [&self.question]
            .into_iter()
            .chain(&self.context)
            .chain(&self.options)
            .chain(&self.keys)
            .map(String::as_str)
            .chain(self.stand().map(|(_, text)| text));
        self.kind != Kind::Proposal && texts.any(crate::deceiving)
    }
    /// The bytes of everything that a person agrees to.
    fn size(&self, full: bool) -> usize {
        // Around each text, at most: a button with its value.
        const TAGS: usize = 80;
        let texts = [&self.question].into_iter().chain(&self.context);
        let texts = texts.chain(&self.options).map(String::as_str);
        let texts = texts.chain(self.stand().map(|(_, text)| text));
        texts.map(|text| esc(text).len() + TAGS).sum::<usize>()
            + self.named(usize::MAX).len()
            + lines(&self.card.shown(full)).len()
    }
    fn stand(&self) -> impl Iterator<Item = (&'static str, &str)> {
        let stand = self.issue.as_ref().and_then(|i| i.stand.as_ref());
        [("Done", "done"), ("Next", "next")]
            .into_iter()
            .filter_map(move |(label, name)| Some((label, stand?[name].as_str()?)))
            .filter(|(_, text)| !text.is_empty())
    }
    /// The names of the keys under their collections, as many as have room.
    fn named(&self, room: usize) -> String {
        let (mut out, mut over) = (Bounded::new(room), "");
        for key in &self.keys {
            let (collection, name) = key.split_once('/').unwrap_or(("", key));
            let mut row = String::new();
            if collection != over {
                let _ = write!(row, "<span class=\"fine\">{}</span>", esc(collection));
                over = collection;
            }
            let _ = write!(row, "<code>{}</code>", esc(name));
            if !out.push(&row) {
                break;
            }
        }
        out.html
    }
    /// What was written about the request, as far as it fits.
    fn words(&self, mut room: usize) -> String {
        const TAGS: usize = "<p>…</p>".len();
        let mut out = String::new();
        for text in &self.context {
            // A few letters of a sentence help nobody.
            if room < TAGS + 40 {
                break;
            }
            let (text, _) = fit(text, room - TAGS);
            room = room.saturating_sub(TAGS + text.len());
            let _ = write!(out, "<p>{text}</p>");
        }
        out
    }
    fn open(&self) -> bool {
        let live = match self.kind {
            Kind::Handoff => self.state == "pending_release",
            Kind::Ask => matches!(self.state.as_str(), "pending" | "fallback"),
            _ => self.state == "pending",
        };
        // An answer after the fallback is still welcome.
        live && (!self.due || self.state == "fallback")
    }
    /// Whether it ended the way that was asked for.
    fn agreed(&self) -> bool {
        matches!(
            self.state.as_str(),
            "released" | "answered" | "delivered" | "approved" | "accepted"
        )
    }
    fn outcome(&self) -> String {
        let word = match self.state.as_str() {
            "rejected" => "rejected",
            _ => "approved",
        };
        match &self.by {
            Some(Decider::You) => return format!("You {word} this."),
            Some(Decider::Other(name)) => return format!("{} {word} this.", cut(name, 80)),
            None => {}
        }
        match self.state.as_str() {
            _ if self.due && matches!(self.state.as_str(), "pending" | "pending_release") => {
                "The deadline has passed."
            }
            "released" => "You released this work.",
            "answered" if self.gone_on => {
                "This answer came too late, the agent does not hear of it by itself. Open the app: the card under Handled has a line that tells the agent."
            }
            "answered" => "This is answered.",
            "delivered" => "This work was delivered.",
            "approved" | "accepted" => "This was approved.",
            "rejected" => "This was rejected.",
            "expired" => "The deadline has passed.",
            "withdrawn" => "The request was withdrawn.",
            "revoked" => "The access was revoked.",
            "open" => "Nobody has picked this up yet.",
            _ => "There is nothing left to decide.",
        }
        .into()
    }
}
// The inbox lists a decision under the question its card asks.
const APPROVAL_QUESTION: &str = "Approve this change?";
fn release_question(receiver: &str) -> String {
    format!("Release the work to {receiver}?")
}
fn key_question(receiver: &str, keys: usize) -> String {
    let noun = if keys == 1 { "key" } else { "keys" };
    format!("Give {receiver} {keys} {noun}?")
}
fn proposal_question(op: &str, title: &str, status: Option<&str>) -> String {
    match op {
        "issue.create" => format!("Create the issue “{title}”?"),
        "issue.update" => "Change this issue?".into(),
        "issue.transition" => match status {
            Some("canceled") | None => "Cancel this issue?".into(),
            Some(status) => format!("Move this issue to {}?", status.replace('_', " ")),
        },
        "project.save" => format!("Save the project “{title}”?"),
        "label.save" => format!("Save the label “{title}”?"),
        _ => format!("Publish the page “{title}”?"),
    }
}
async fn actor_name(tx: &mut Tx<'_>, workspace: Id, id: Id) -> Result<String, ErrorCode> {
    sqlx::query_scalar("SELECT name FROM actors WHERE workspace_id=$1 AND id=$2")
        .bind(workspace)
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)
}

/// Which cards person $2 may decide, by the rules of Core. The card and the list on the home page
/// both ask here, for a request `r` and its key batch `b`.
///
/// Whoever a handoff works for decides about it. Whoever approves in every collection of a key
/// request decides for all, unless a handoff that is waiting decides about these keys.
const DECIDES: &str = "CASE r.kind
    WHEN 'handoff' THEN EXISTS(SELECT FROM actors w WHERE w.workspace_id=$1
      AND w.id=coalesce(r.claimed_by,r.target_id) AND $2 IN (w.id,w.owner_id))
    WHEN 'key' THEN (coalesce(r.target_id=$2,false)
        OR EXISTS(SELECT FROM actors me WHERE me.workspace_id=$1 AND me.id=$2 AND me.kind='human')
        AND b.id IS NOT NULL AND NOT EXISTS(SELECT FROM jsonb_array_elements(b.refs) k WHERE NOT EXISTS(
          SELECT FROM key_collections c WHERE c.workspace_id=$1 AND c.slug=split_part(k->>'ref','/',1)
            AND c.archived_at IS NULL AND $2=ANY(c.approvers))))
      AND NOT EXISTS(SELECT FROM requests h WHERE h.workspace_id=$1 AND h.key_batch_id=r.id
        AND h.kind='handoff' AND h.state IN ('open','pending_release'))
    ELSE coalesce(r.target_id=$2,false) END";

/// The handoff that decides about a key request, while one is waiting. Only whoever decides it
/// learns that there is one.
async fn deciding_handoff(app: &App, caller: &Caller, key: Id) -> Result<Option<Id>, ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    sqlx::query_scalar(&format!(
        "SELECT r.id FROM requests r
         LEFT JOIN key_batches b ON b.workspace_id=r.workspace_id AND b.id=r.id
         WHERE r.workspace_id=$1 AND r.key_batch_id=$3 AND r.kind='handoff'
           AND r.state IN ('open','pending_release') AND {DECIDES} LIMIT 1"
    ))
    .bind(p.workspace)
    .bind(p.actor)
    .bind(key)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)
}

/// Loads what this person may decide. Everything else is `None`, whether it is
/// missing, foreign or addressed to somebody else. Core checks again on POST.
///
/// The text of a request is as private as its issue, by the rule Core projects requests
/// with. The same statement decides that and reads the text, so hidden text never leaves
/// the database. Whoever approves keys sees those in any case, only without the issue.
async fn decision(app: &App, caller: &Caller, id: Id) -> Result<Option<Decision>, ErrorCode> {
    let (workspace, me) = (caller.principal.workspace, caller.principal.actor);
    let mut tx = app.scoped(workspace, me).await?;
    let viewer = Viewer::load(&mut tx, caller.principal).await?;
    let row = sqlx::query(&format!(
        "SELECT r.id,r.kind,r.rev,r.state,r.deadline,r.requester_id,r.issue_id,r.claimed_by,
                r.target_id,coalesce(r.key_batch_id,b.id) AS batch,coalesce(r.deadline<=now(),false) AS due,
                r.kind='ask' AND EXISTS(SELECT FROM agent_sessions s WHERE s.workspace_id=r.workspace_id
                  AND s.connection_id=r.requester_connection_id
                  AND s.receipts @> jsonb_build_array(jsonb_build_object('request',r.id,'fallback',true))) AS gone_on,
                hidden.issue AND r.kind<>'key' AS withheld,
                CASE WHEN hidden.issue THEN '{{}}'::jsonb ELSE r.body END AS body,
                CASE WHEN NOT hidden.issue AND r.kind='ask' THEN r.outcome->>'text' END AS said
         FROM requests r
         CROSS JOIN LATERAL (SELECT r.issue_id IS NOT NULL AND {standing}=2 AS issue) hidden
         LEFT JOIN key_batches b ON b.workspace_id=r.workspace_id AND b.id=r.id
         WHERE r.workspace_id=$1 AND r.id=$5 AND r.archived_at IS NULL AND {DECIDES}",
        standing = standing_sql("'issue'", "r.issue_id")
    ))
    .bind(workspace)
    .bind(me)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let Some(row) = row else {
        let Some((mut found, draft)) = proposal(&mut tx, &viewer, id).await? else {
            return Ok(None);
        };
        drop(tx);
        compare(app, caller, &mut found, draft).await?;
        return Ok(Some(found));
    };
    let body: Value = row.get("body");
    let field = |name: &str| body[name].as_str().map(str::to_owned);
    let kind = match row.get("kind") {
        "ask" => Kind::Ask,
        "handoff" => Kind::Handoff,
        "takeover" => Kind::Takeover,
        "approval" => Kind::Approval,
        "key" => Kind::Key,
        _ => return Ok(None),
    };
    let requester = actor_name(&mut tx, workspace, row.get("requester_id")).await?;
    let worker: Option<Id> = row
        .get::<Option<Id>, _>("claimed_by")
        .or(row.get("target_id"));
    let mut found = Decision {
        id,
        kind,
        withheld: row.get("withheld"),
        rev: row.get("rev"),
        state: row.get("state"),
        due: row.get("due"),
        question: String::new(),
        context: vec![],
        requester,
        receiver: None,
        gets: None,
        issue: None,
        keys: vec![],
        minutes: None,
        target: None,
        options: vec![],
        recommended: field("recommended"),
        notice: body["notice"] == true,
        record: None,
        card: Card::new(Base::Same),
        said: row.get("said"),
        gone_on: false,
        by: None,
        expires: row.get("deadline"),
    };
    if found.withheld {
        return Ok(Some(found));
    }
    found.gone_on = row.get("gone_on");
    // Past its deadline an ask with a fallback stays answerable, even before the sweep.
    if kind == Kind::Ask && found.due && found.state == "pending" && field("fallback").is_some() {
        found.state = "fallback".into();
    }
    if let (Kind::Handoff, Some(worker)) = (kind, worker) {
        found.receiver = Some(actor_name(&mut tx, workspace, worker).await?);
    }
    if let Some(batch) = row.get::<Option<Id>, _>("batch") {
        let batch = sqlx::query(&format!(
            "SELECT b.rev,b.refs,b.minutes,b.issue_id,CASE WHEN b.issue_id IS NOT NULL AND {standing}=2 THEN 'For a private issue' ELSE b.reason END AS reason,
                    b.target_actor_id,b.target_connection_id,
                    a.name,a.handle,o.name AS person,coalesce(a.owner_id=$2,false) AS own,
                    coalesce(c.host,c.device_label) AS computer,
                    (SELECT bool_or(t.kind='human') FROM actors t WHERE t.workspace_id=a.workspace_id AND t.id<>a.id
                      AND t.enabled AND t.archived_at IS NULL AND lower(t.name)=lower(a.name)) AS twin
             FROM key_batches b JOIN actors a ON a.workspace_id=b.workspace_id AND a.id=b.target_actor_id
             LEFT JOIN actors o ON o.workspace_id=a.workspace_id AND o.id=a.owner_id
             JOIN connections c ON c.workspace_id=b.workspace_id AND c.id=b.target_connection_id
             WHERE b.workspace_id=$1 AND b.id=$5",
        standing = standing_sql("'issue'", "b.issue_id")
        ))
        .bind(workspace)
        .bind(me)
        .bind(viewer.owner)
        .bind(viewer.delegated)
        .bind(batch)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        if let Some(batch) = batch {
            // References only. No value is ever loaded for this page.
            found.keys = batch
                .get::<Value, _>("refs")
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r["ref"].as_str().map(str::to_owned))
                .collect();
            found.minutes = u16::try_from(batch.get::<i32, _>("minutes")).ok();
            found.target = Some(Target {
                actor: batch.get("target_actor_id"),
                connection: batch.get("target_connection_id"),
            });
            found.gets = Some(Recipient {
                name: batch.get("name"),
                handle: batch.get("handle"),
                of: batch.get("person"),
                own: batch.get("own"),
                computer: batch.get("computer"),
                twin: batch.get("twin"),
            });
            if kind == Kind::Key {
                // key.grant compares against the batch, not its request row.
                found.rev = batch.get("rev");
                found.receiver = Some(batch.get("name"));
                found.context.push(batch.get("reason"));
                if matches!(found.state.as_str(), "approved" | "rejected") {
                    found.by = decider(&mut tx, workspace, me, id).await?;
                }
            }
        }
    }
    let receiver = found.receiver.clone().unwrap_or_default();
    match kind {
        Kind::Ask => {
            found.question = field("question").unwrap_or_default();
            found.options = body["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| o.as_str().map(str::to_owned))
                .collect();
            if let Some(fallback) = field("fallback") {
                found
                    .context
                    .push(match (found.state.as_str(), found.gone_on) {
                        ("fallback", true) => format!(
                            "The agent already went on with “{fallback}”. An answer now does not reach it by itself. The app then shows how to tell it."
                        ),
                        (_, true) => format!("The agent already went on with “{fallback}”."),
                        ("fallback", false) => {
                            format!("The deadline has passed, so the agent goes on with: {fallback}")
                        }
                        _ => format!("Without an answer: {fallback}"),
                    });
            }
        }
        Kind::Handoff => {
            found.question = release_question(&receiver);
            found
                .context
                .extend(["need", "reason"].iter().filter_map(|n| field(n)));
            if let Some(success) = field("success") {
                found.context.push(format!("Finished when: {success}"));
            }
            if found.keys.is_empty() && body["_key_batch"].is_object() {
                let lost =
                    "The requested keys changed since. You can release the work without them.";
                found.context.insert(0, lost.into());
            }
        }
        Kind::Takeover => {
            found.question = field("instruction").unwrap_or_default();
            found
                .context
                .extend(field("where").map(|w| format!("Where: {w}")));
        }
        Kind::Approval => {
            found.question = APPROVAL_QUESTION.into();
            for change in body["changes"].as_array().into_iter().flatten() {
                let field = change["field"].as_str().unwrap_or("Change");
                found
                    .card
                    .change(field, &change["before"], &change["after"]);
            }
        }
        Kind::Key => {
            found.question = key_question(&receiver, found.keys.len());
        }
        Kind::Proposal => {}
    }
    if let Some(issue) = row.get("issue_id") {
        found.issue = visible_issue(&mut tx, &viewer, issue).await?;
    }
    Ok(Some(found))
}
/// Who approved or rejected this key request.
async fn decider(
    tx: &mut Tx<'_>,
    workspace: Id,
    me: Id,
    request: Id,
) -> Result<Option<Decider>, ErrorCode> {
    let row: Option<(Id, String)> = sqlx::query_as(
        "SELECT a.id,a.name FROM audit_events e
         JOIN actors a ON a.workspace_id=e.workspace_id AND a.id=e.actor_id
         WHERE e.workspace_id=$1 AND e.op='key.grant' AND e.subjects @> ARRAY[$2]
         ORDER BY e.sync_seq LIMIT 1",
    )
    .bind(workspace)
    .bind(format!("request:{request}"))
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    Ok(row.map(|(id, name)| {
        if id == me {
            Decider::You
        } else {
            Decider::Other(name)
        }
    }))
}
/// A private issue stays off the card unless this person may read it.
async fn visible_issue(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    id: Id,
) -> Result<Option<Issue>, ErrorCode> {
    let row = sqlx::query(&format!(
        "SELECT i.number,i.title,i.stand FROM issues i
         WHERE i.workspace_id=$1 AND i.id=$5 AND i.archived_at IS NULL AND {open}",
        open = open_sql("'issue'", "i.id")
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    Ok(row.map(|r| Issue {
        id,
        number: r.get("number"),
        title: r.get("title"),
        stand: r.get("stand"),
    }))
}
/// A read through Core, which decides what this person may see.
async fn fetch(app: &App, caller: &Caller, input: Input) -> Result<Value, ErrorCode> {
    let op = operation(input.name()).ok_or(ErrorCode::Unavailable)?;
    let deadline = Deadline::now() + DEADLINE;
    match api::run(
        app,
        caller,
        op,
        input,
        None,
        deadline,
        api::Source::Rest(None),
    )
    .await?
    {
        api::Reply {
            data: Output::Public(value),
            ..
        } => Ok(value),
        _ => Err(ErrorCode::Unavailable),
    }
}
/// What a proposal would write, and the record it would change.
struct Draft {
    op: String,
    input: Value,
    evidence: Option<Proof>,
    target: Current,
    outdated: bool,
}
enum Current {
    /// The proposal creates the record.
    None,
    Read(Input),
    /// Already loaded. None if the record is gone.
    Found(Option<Value>),
}
/// Puts the current values next to the proposed ones. The reads check access. Core
/// rejects an approval once the record moved past the revision of the proposal.
async fn compare(
    app: &App,
    caller: &Caller,
    found: &mut Decision,
    draft: Draft,
) -> Result<(), ErrorCode> {
    let replaces = !matches!(draft.target, Current::None) && found.open();
    let current = match draft.target {
        Current::Read(input) if replaces => match fetch(app, caller, input).await {
            Ok(value) => Some(value),
            Err(ErrorCode::NotFound) => None,
            Err(code) => return Err(code),
        },
        Current::Found(value) => value,
        _ => None,
    };
    let base = match &current {
        None if replaces => Base::Unseen,
        _ if draft.outdated => Base::Moved,
        _ => Base::Same,
    };
    let current = current.as_ref().filter(|_| replaces);
    let ids = card::ids(&draft.op, &draft.input, current);
    let names = names(app, caller, ids).await?;
    let mut card = card::suggestion(&draft.op, &draft.input, current, base, &names);
    if let Some(proof) = draft.evidence {
        card.note("Reason", &proof.note);
        card.note("Quote", proof.quote.as_deref().unwrap_or_default());
    }
    found.card = card;
    Ok(())
}
/// What these ids are called, as far as this person may know, and everything that shares a name
/// with one of them.
async fn names(app: &App, caller: &Caller, ids: BTreeSet<String>) -> Result<Vec<Named>, ErrorCode> {
    let ids: Vec<Id> = ids.iter().filter_map(|id| id.parse().ok()).collect();
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let (workspace, me) = (caller.principal.workspace, caller.principal.actor);
    let mut tx = app.scoped(workspace, me).await?;
    let viewer = Viewer::load(&mut tx, caller.principal).await?;
    let rows = sqlx::query(&format!(
        "WITH named AS (
           SELECT 'actor' AS kind,id,name,handle FROM actors WHERE workspace_id=$1
           UNION ALL SELECT 'project',id,name,slug FROM projects WHERE workspace_id=$1
           UNION ALL SELECT 'label',id,name,'' FROM labels WHERE workspace_id=$1
           UNION ALL SELECT 'milestone',m.id,m.name,p.slug FROM milestones m
             JOIN projects p ON p.workspace_id=$1 AND p.id=m.project_id WHERE m.workspace_id=$1
           UNION ALL SELECT 'cycle',c.id,c.name,p.slug FROM cycles c
             JOIN projects p ON p.workspace_id=$1 AND p.id=c.project_id WHERE c.workspace_id=$1
           UNION ALL SELECT 'issue',i.id,'Z-'||i.number||' '||i.title,'' FROM issues i
             WHERE i.workspace_id=$1 AND i.id=ANY($5) AND {open})
         SELECT n.kind,n.id,n.name,n.handle FROM named n WHERE EXISTS
           (SELECT 1 FROM named x WHERE x.kind=n.kind AND x.id=ANY($5) AND lower(x.name)=lower(n.name))",
        open = open_sql("'issue'", "i.id")
    ))
    .bind(workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;
    let named = |r: &sqlx::postgres::PgRow| Named {
        kind: r.get("kind"),
        id: r.get::<Id, _>("id").to_string(),
        name: r.get("name"),
        handle: r.get("handle"),
    };
    Ok(rows.iter().map(named).collect())
}
async fn proposal(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    id: Id,
) -> Result<Option<(Decision, Draft)>, ErrorCode> {
    let row = sqlx::query(
        "SELECT p.*,p.expires_at<=now() AS due,a.name AS author FROM proposals p
         JOIN actors a ON a.workspace_id=p.workspace_id AND a.id=p.author_id
         WHERE p.workspace_id=$1 AND p.id=$2 AND p.reviewer_id=$3 AND p.archived_at IS NULL",
    )
    .bind(viewer.workspace)
    .bind(id)
    .bind(viewer.actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let Some(row) = row else { return Ok(None) };
    let input: Value = row.get("frozen_input");
    let op: &str = row.get("op");
    let fields = match op {
        "issue.create" => &input["fields"],
        "issue.update" => &input["patch"],
        _ => &input,
    };
    let title = fields["title"].as_str().or(fields["name"].as_str());
    let title = title.unwrap_or_default().to_owned();
    // Core decides about the reason as it does for every other reader of the proposal.
    let evidence: Option<Value> = row.get("evidence");
    let mut evidence: Option<Proof> = evidence
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| ErrorCode::Unavailable)?;
    redact(tx, viewer, &mut evidence).await?;
    let issue = if matches!(op, "issue.update" | "issue.transition") {
        visible_issue(tx, viewer, row.get("target_id")).await?
    } else {
        None
    };
    let object = |kind: &str| Ref::Object {
        kind: kind.into(),
        id: row.get("target_id"),
    };
    let target_id: Id = row.get("target_id");
    let exists = row.get::<i64, _>("base_rev") != 0;
    let target = match op {
        "issue.create" => Current::None,
        "issue.update" | "issue.transition" => {
            Current::Read(Input::IssueGet(Box::new(IssueGetInput {
                r#ref: object("issue"),
                limit: Some(1),
                cursor: None,
            })))
        }
        _ if !exists => Current::None,
        "project.save" | "label.save" => {
            let op = serde_json::from_value(op.into()).map_err(|_| ErrorCode::Unavailable)?;
            Current::Found(projects::current(tx, viewer, op, row.get("target_id")).await?)
        }
        _ => Current::Read(Input::PageGet(Box::new(PageGetInput {
            r#ref: object("page"),
            version: None,
        }))),
    };
    let draft = Draft {
        op: op.into(),
        input: input.clone(),
        evidence,
        target,
        outdated: rights::outdated(tx, viewer, id).await?,
    };
    let found = Decision {
        id,
        kind: Kind::Proposal,
        withheld: false,
        rev: row.get("rev"),
        state: row.get("state"),
        due: row.get("due"),
        question: proposal_question(op, &title, input["status"].as_str()),
        context: vec![],
        requester: row.get("author"),
        receiver: None,
        gets: None,
        issue,
        keys: vec![],
        minutes: None,
        target: None,
        options: vec![],
        recommended: None,
        notice: false,
        record: match op {
            "issue.update" | "issue.transition" => Some((format!("/issues/{target_id}"), "issue")),
            "page.save" if exists => Some((format!("/wiki/{target_id}"), "page")),
            _ => None,
        },
        card: Card::new(Base::Same),
        said: None,
        gone_on: false,
        by: None,
        expires: row.get("expires_at"),
    };
    Ok(Some((found, draft)))
}

const LEASES: [(u16, &str); 5] = [
    (15, "15m"),
    (30, "30m"),
    (60, "1h"),
    (480, "8h"),
    (1440, "24h"),
];

/// Everything this person may know about a request on an issue that is hidden from them.
fn withheld(status: u16) -> Response {
    notice(
        status,
        "This belongs to a private issue",
        "You cannot read that issue, so this request is not shown and cannot be decided here. Nothing was changed.",
    )
}
/// What the form of a card is good for. One from the short view does not pass for a look at all of it.
fn view(path: &str, full: bool) -> String {
    format!("{path}{}", if full { "?all=1" } else { "" })
}
/// `full` is the view behind "Show all".
fn card(
    app: &App,
    caller: &Caller,
    d: &Decision,
    full: bool,
    status: u16,
    message: Option<&str>,
) -> Response {
    if d.withheld {
        return withheld(status);
    }
    let mut out = note(message);
    let why = match d.kind {
        Kind::Handoff => "hands over",
        Kind::Key => "asks for keys",
        Kind::Proposal => "suggests",
        _ => "asks",
    };
    let _ = write!(
        out,
        "<div class=\"top\"><b>{}</b><span>{why}</span>",
        cut(&d.requester, 80)
    );
    if let Some(issue) = &d.issue {
        let _ = write!(
            out,
            "<a class=\"chip\" href=\"/issues/{}\">Z-{} {}</a>",
            issue.id,
            issue.number,
            cut(&issue.title, 60)
        );
    }
    let path = format!("/approve/{}", d.id);
    let offer = d.offer(full);
    let whole = d.size(full) <= if full { WHOLE } else { CARD - REST };
    let part = |max: usize| if whole { usize::MAX } else { max };
    let _ = write!(out, "</div><h1>{}</h1>", fit(&d.question, part(PART)).0);
    // Everything that a decision needs comes first. The text gets the room that is left.
    let words = out.len();
    let finish = |mut out: String| {
        out.insert_str(words, &d.words(part(CARD.saturating_sub(out.len()))));
        let card = format!("<article class=\"card\">{out}</article>");
        let limit = if full { WHOLE + PAGE_LIMIT } else { PAGE_LIMIT };
        sized(limit, status, "Decision", "", "", &card)
    };
    if let Some(receiver) = d.receiver.as_ref().filter(|r| **r != d.requester) {
        let _ = write!(
            out,
            "<div class=\"route\"><b>{}</b><span>to</span><b>{}</b>",
            cut(&d.requester, 80),
            cut(receiver, 80)
        );
        out.push_str("</div>");
    }
    if let Some(gets) = d.gets.as_ref().filter(|_| !d.keys.is_empty()) {
        out.push_str(&gets.sentence(d.keys.len()));
    }
    let mut rows = String::new();
    if !d.keys.is_empty() {
        let names = d.named(part(KEYS));
        let _ = write!(rows, "<dt>Keys</dt><dd class=\"keys\">{names}</dd>");
    }
    for (label, text) in d.stand() {
        let _ = write!(rows, "<dt>{label}</dt><dd>{}</dd>", fit(text, part(PART)).0);
    }
    // Without its buttons a question still says what they would have been.
    if d.kind == Kind::Ask && d.open() && !d.options.is_empty() && d.hides() {
        let all = fit(&d.options.join(" · "), part(PART)).0;
        let _ = write!(rows, "<dt>Answers</dt><dd>{all}</dd>");
    }
    let shown = d.card.shown(full && offer == Offer::Approve);
    // Only a change that nobody can approve here has more than this.
    let mut room = Bounded::new(ROOM);
    let drawn = shown
        .iter()
        .take_while(|line| room.push(&lines(std::slice::from_ref(*line))));
    let drawn = drawn.count();
    rows.push_str(&room.html);
    if d.card.lines.len() > drawn {
        let more = d.card.lines.len() - drawn;
        let _ = write!(rows, "<dt>More</dt><dd>{more} further fields</dd>");
    }
    if let (true, Some(expires)) = (d.open(), d.expires) {
        let _ = write!(
            rows,
            "<dt>Until</dt><dd>{}</dd>",
            expires.format("%b %-d, %H:%M UTC")
        );
    }
    if !rows.is_empty() {
        let _ = write!(out, "<dl>{rows}</dl>");
    }
    let all = format!("<a class=\"p\" href=\"{path}?all=1\">Show all</a>");
    if !d.open() {
        if !whole && !full && !matches!(offer, Offer::Never(_)) {
            out.push_str(&all);
        }
        if let Some(said) = &d.said {
            let _ = write!(out, "<blockquote>{}</blockquote>", cut(said, 1500));
        }
        let class = if d.agreed() && !d.gone_on { "ok" } else { "no" };
        let _ = write!(
            out,
            "<p class=\"{class}\" role=\"status\">{}</p>{BACK}",
            d.outcome()
        );
        return finish(out);
    }
    if d.notice {
        out.push_str(BACK);
        return finish(out);
    }
    let form = format!(
        "<form method=\"post\" action=\"{path}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><input type=\"hidden\" name=\"rev\" value=\"{}\">{}",
        csrf(app, &holder(caller), &view(&path, full)),
        d.rev,
        if full {
            "<input type=\"hidden\" name=\"all\" value=\"1\">"
        } else {
            ""
        }
    );
    out.push_str(&form);
    let agreed = offer == Offer::Approve;
    match &offer {
        Offer::Approve => {}
        Offer::ShowAll => {
            let _ = write!(out, "<p role=\"status\">{SHOW_ALL}</p>{all}");
        }
        Offer::Never(why) if why == card::TOO_LARGE && !d.keys.is_empty() => {
            let _ = write!(out, "<p role=\"status\">{TOO_MANY_KEYS}</p>");
        }
        Offer::Never(why) => {
            let app = if why == card::TOO_LARGE {
                " The Zack app has room for more."
            } else {
                ""
            };
            let _ = write!(out, "<p role=\"status\">{}{app}</p>", esc(why));
        }
    }
    if agreed && !d.keys.is_empty() {
        // The vault accepts only the requested time for a key card. A release
        // of work may choose another one.
        let fixed = d.kind == Kind::Key;
        out.push_str("<fieldset><legend>Access ends by itself after</legend><div class=\"seg\">");
        for (minutes, label) in LEASES {
            let on = d.minutes == Some(minutes);
            let _ = write!(
                out,
                "<label><input type=\"radio\" name=\"minutes\" value=\"{minutes}\"{}{}><span>{label}</span></label>",
                if on { " checked" } else { "" },
                if fixed && !on { " disabled" } else { "" }
            );
        }
        out.push_str("</div>");
        if fixed {
            out.push_str("<p class=\"fine\">This is the time that was asked for. Another one needs a new request.</p>");
        }
        out.push_str("</fieldset>");
    }
    let button = |class: &str, action: &str, label: &str| {
        format!("<button class=\"{class}\" name=\"action\" value=\"{action}\">{label}</button>")
    };
    match d.kind {
        Kind::Handoff => {
            match d.keys.len() {
                _ if !agreed => {}
                0 => out.push_str(&button("p", "without_key", "Release")),
                n => {
                    let keys = if n == 1 { "key" } else { "keys" };
                    out.push_str(&button("p", "with_key", &format!("Release with {keys}")));
                    out.push_str(&button("", "without_key", "Release without key"));
                }
            }
            out.push_str(&button("", "reject", "Reject"));
        }
        Kind::Ask if agreed => {
            for (n, option) in d.options.iter().enumerate() {
                let best = d.recommended.as_ref() == Some(option);
                let class = if best { "p" } else { "" };
                out.push_str(&button(class, &format!("option:{n}"), &esc(option)));
            }
            // Its own form: Enter in the field must not press the first option.
            let _ = write!(out, "</form>{form}");
            out.push_str("<label class=\"f\">Or answer in your own words<textarea class=\"t\" name=\"answer\" rows=\"3\" maxlength=\"4000\"></textarea></label>");
            out.push_str(&button("", "answer", "Send answer"));
        }
        // A question has no button that says no.
        Kind::Ask => {}
        _ => {
            if agreed {
                out.push_str(&button("p", "approve", "Approve"));
            }
            out.push_str(&button("", "reject", "Reject"));
            let there = d.record.as_ref().filter(|_| d.card.base != Base::Unseen);
            if let (Offer::Never(_), Some((path, what))) = (&offer, there) {
                let _ = write!(out, "<a class=\"b\" href=\"{path}\">Open the {what}</a>");
            }
        }
    }
    let _ = write!(out, "{}</form>{BACK}", signed_in_as(caller));
    finish(out)
}

const SHOW_ALL: &str = "Something here is cut. Look at all of it before you approve.";
const TOO_MANY_KEYS: &str = "This asks for more than this page can show, so it cannot be approved here. Reject it and ask for fewer keys.";
const APPROVE_INTRO: &str = "<h1>Sign in to decide</h1><p>Somebody is waiting for your decision. Details appear after you sign in.</p>";

async fn approve(State(app): AppRef, Path(id): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        let id: Id = id.parse().map_err(|_| ErrorCode::NotFound)?;
        let path = format!("/approve/{id}");
        let full = parts.uri.query() == Some("all=1");
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(SignIn {
                path: &path,
                intro: APPROVE_INTRO,
                front: false,
            }
            .show(&app, &parts, 200, None));
        };
        if let Some(handoff) = deciding_handoff(&app, &caller, id).await? {
            return Ok(redirect(&format!("/approve/{handoff}")));
        }
        let found = decision(&app, &caller, id)
            .await?
            .ok_or(ErrorCode::NotFound)?;
        Ok(card(&app, &caller, &found, full, 200, None))
    };
    run.await.unwrap_or_else(failed)
}

/// The typed operation behind a button, or `None` for a button this card lacks.
fn command(d: &Decision, form: &Form) -> Result<Option<Input>, ErrorCode> {
    let expected = Rev::new(d.rev)?;
    let minutes = match form.minutes {
        Some(n) => Some(Minutes::try_from(n)?),
        None => d.minutes.map(Minutes::try_from).transpose()?,
    };
    let action = form.action.as_str();
    let answer = |reply: Reply| {
        Input::RequestAnswer(Box::new(RequestAnswerInput {
            id: d.id,
            expected,
            reply,
        }))
    };
    let review = match action {
        "approve" => Some(Review::Approve),
        "reject" => Some(Review::Reject),
        _ => None,
    };
    Ok(match (d.kind, action) {
        (Kind::Handoff, "with_key") if !d.keys.is_empty() => {
            Some(answer(Reply::ReleaseWithKey { minutes }))
        }
        (Kind::Handoff, "without_key") => Some(answer(Reply::ReleaseWithoutKey)),
        (Kind::Handoff | Kind::Takeover | Kind::Approval, "reject") => {
            Some(answer(Reply::Reject {}))
        }
        (Kind::Takeover | Kind::Approval, "approve") => Some(answer(Reply::Approve {})),
        (Kind::Ask, "answer") => {
            let text = form.answer.trim();
            if text.is_empty() || text.chars().count() > 4000 {
                return Err(ErrorCode::InvalidInput);
            }
            Some(answer(Reply::Answer { text: text.into() }))
        }
        (Kind::Ask, _) => action
            .strip_prefix("option:")
            .and_then(|n| d.options.get(n.parse::<usize>().ok()?))
            .map(|text| answer(Reply::Answer { text: text.clone() })),
        (Kind::Key, _) => match (review, d.target, minutes) {
            (Some(decision), Some(target), Some(minutes)) => {
                Some(Input::KeyGrant(Box::new(KeyGrantInput {
                    id: d.id,
                    expected,
                    decision,
                    target,
                    minutes,
                })))
            }
            _ => None,
        },
        (Kind::Proposal, _) => review.map(|decision| {
            Input::ProposalResolve(Box::new(ProposalResolveInput {
                id: d.id,
                expected,
                decision,
            }))
        }),
        _ => None,
    })
}

/// The first tap of this form is deciding, or has decided. Waits for what came of it, so the
/// page that follows tells the truth.
async fn first_tap(app: &App, caller: &Caller, id: Id, rev: Option<Rev>) -> Result<(), ErrorCode> {
    for _ in 0..20 {
        let now = decision(app, caller, id).await?;
        if now.is_none_or(|d| !d.open() || rev.map(Rev::get) != Some(d.rev)) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Ok(())
}
async fn approve_post(State(app): AppRef, Path(id): Path<String>, request: Request) -> Response {
    let run = async {
        let id: Id = id.parse().map_err(|_| ErrorCode::NotFound)?;
        let path = format!("/approve/{id}");
        let (parts, form) = submitted(&app, request).await?;
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(SignIn {
                path: &path,
                intro: APPROVE_INTRO,
                front: false,
            }
            .post(&app, &parts, &form)
            .await);
        };
        let full = form.all.is_some();
        let from = |full| csrf_valid(&app, &holder(&caller), &view(&path, full), &form.csrf);
        let valid = from(full);
        if form.action == "signout" && (valid || from(!full)) {
            return Ok(sign_out(&app, &caller, &path).await);
        }
        let handoff = deciding_handoff(&app, &caller, id).await?;
        let current = decision(&app, &caller, id).await?;
        // One form decides once. A second tap shows what the first one did. Asked after the card
        // was read: whatever the first tap changed on it, its form was spent before that.
        let workspace = caller.principal.workspace;
        let spent = app
            .keys
            .macs("nonce", &[workspace.as_bytes(), form.csrf.as_bytes()]);
        if valid && auth::burned(&app, workspace, &spent).await? {
            first_tap(&app, &caller, id, form.rev).await?;
            return Ok(redirect(&path));
        }
        if let Some(handoff) = handoff {
            return Ok(redirect(&format!("/approve/{handoff}")));
        }
        let current = current.ok_or(ErrorCode::NotFound)?;
        // Nobody decides about something that is hidden from them.
        if current.withheld {
            return Ok(withheld(403));
        }
        let again =
            |status, message| Ok(card(&app, &caller, &current, full, status, Some(message)));
        if !valid {
            return again(
                403,
                "This page was open too long. Check the card and decide again.",
            );
        }
        if form.rev.map(Rev::get) != Some(current.rev) {
            return again(
                409,
                "This changed while the page was open. Here is the current version, nothing was decided.",
            );
        }
        if !current.open() {
            return again(410, "This is already closed. Your tap changed nothing.");
        }
        // A hand-made form does not get around the missing button.
        if form.action != "reject" {
            let moved = current.card.base == Base::Moved;
            match current.offer(full) {
                Offer::Approve => {}
                Offer::ShowAll => return again(413, SHOW_ALL),
                Offer::Never(why) => return again(if moved { 409 } else { 413 }, &why),
            }
        }
        let input = match command(&current, &form) {
            Ok(Some(input)) => input,
            Ok(None) => return Err(ErrorCode::InvalidInput),
            Err(_) => return again(400, "Pick an option or write an answer first."),
        };
        if !auth::burn(&app, workspace, "csrf", &spent, TimeDelta::minutes(61)).await? {
            first_tap(&app, &caller, id, form.rev).await?;
            return Ok(redirect(&path));
        }
        let op = operation(input.name()).ok_or(ErrorCode::Unavailable)?;
        let key = format!("page:{}", hex::encode(sha256(form.csrf.as_bytes())));
        let deadline = Deadline::now() + DEADLINE;
        match api::run(
            &app,
            &caller,
            op,
            input,
            Some(key),
            deadline,
            api::Source::Rest(None),
        )
        .await
        {
            Ok(_) => Ok(redirect(&path)),
            Err(code) => {
                let latest = decision(&app, &caller, id)
                    .await?
                    .ok_or(ErrorCode::NotFound)?;
                let message = match code {
                    ErrorCode::StaleRevision => {
                        "This changed while you decided. Here is the current version, nothing was decided."
                    }
                    ErrorCode::KeyChanged => {
                        "A key was replaced since this request. Reject it and ask for a new one."
                    }
                    ErrorCode::TargetMismatch => {
                        "The device that asked is no longer connected. Nothing was released."
                    }
                    ErrorCode::Forbidden | ErrorCode::NotFound => {
                        "You may not decide this. Nothing was changed."
                    }
                    ErrorCode::Expired | ErrorCode::InvalidTransition | ErrorCode::Consumed => {
                        "This is already closed. Your tap changed nothing."
                    }
                    ErrorCode::InvalidInput => {
                        "Zack did not accept this choice. Nothing was changed."
                    }
                    _ => "Zack could not save the decision. Try again.",
                };
                Ok(card(
                    &app,
                    &caller,
                    &latest,
                    full,
                    code.http_status(),
                    Some(message),
                ))
            }
        }
    };
    run.await.unwrap_or_else(failed)
}

// Download and setup

/// The computer a page is read on. A guess, so every page links the others.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Machine {
    Mac,
    Linux,
    Windows,
    Phone,
    Unknown,
}
impl Machine {
    /// `?for=` wins over what the browser says about itself.
    fn of(parts: &Parts) -> Self {
        let asked = parts
            .uri
            .query()
            .and_then(|q| q.split('&').find_map(|pair| pair.strip_prefix("for=")));
        match asked {
            Some("mac") => return Self::Mac,
            Some("linux") => return Self::Linux,
            Some("windows") => return Self::Windows,
            _ => {}
        }
        let agent = text(&parts.headers, "user-agent").unwrap_or_default();
        let has = |word: &str| agent.contains(word);
        if has("iPhone") || has("iPad") || has("Android") || has("Mobile") {
            Self::Phone
        } else if has("Macintosh") {
            Self::Mac
        } else if has("Windows") {
            Self::Windows
        } else if has("Linux") {
            Self::Linux
        } else {
            Self::Unknown
        }
    }
}
/// How a browser session is called in the list of computers.
pub(crate) fn browser_label(parts: &Parts) -> &'static str {
    match Machine::of(parts) {
        Machine::Mac => "Browser on a Mac",
        Machine::Linux => "Browser on Linux",
        Machine::Windows => "Browser on Windows",
        Machine::Phone => "Browser on a phone",
        Machine::Unknown => "Browser",
    }
}
/// The files of a release that a person may want to fetch by hand. The names are fixed and
/// carry no version. `install.sh` and `install.ps1` pick their own.
const APPS: [(&str, &str); 6] = [
    ("Mac app, disk image", "Zack.dmg"),
    ("Mac app, archive", "Zack-macos.zip"),
    ("Windows app, installer", "Zack-windows-x64-setup.exe"),
    ("Windows app, archive", "Zack-windows-x64.zip"),
    ("Linux app, AppImage", "Zack-linux-x64.AppImage"),
    ("Linux app, archive", "Zack-linux-x64.tar.gz"),
];
const COMMANDS: [(&str, &str); 5] = [
    ("Command, Mac with Apple chip", "zack-aarch64-apple-darwin"),
    ("Command, Mac with Intel chip", "zack-x86_64-apple-darwin"),
    ("Command, Windows", "zack-x86_64-pc-windows-msvc.exe"),
    ("Command, Linux", "zack-x86_64-unknown-linux-gnu"),
    ("Command, Linux on ARM", "zack-aarch64-unknown-linux-gnu"),
];
/// Both settings together. A download without a pinned key is not offered.
fn release(app: &App) -> Option<(String, String)> {
    let base = app
        .config
        .release_base_url
        .as_deref()?
        .trim_end_matches('/');
    let key = app
        .config
        .release_public_key
        .as_deref()?
        .trim()
        .replace("\\n", "\n");
    let plain = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_graphic() && !b"'\"\\$`<>".contains(&b))
    };
    let pem = key.starts_with("-----BEGIN PUBLIC KEY-----")
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+/=- \n".contains(&b));
    (base.starts_with("https://") && plain(base) && pem).then(|| (base.to_owned(), key))
}
/// What a link preview shows. Only for pages that anybody may open.
fn social(app: &App, title: &str) -> String {
    format!(
        "<meta property=\"og:title\" content=\"{}\"><meta property=\"og:description\" content=\"Where your team and your agents wait for each other less.\"><meta property=\"og:image\" content=\"{}/icon-512.png?v=2\">",
        esc(title),
        esc(&app.core.public_origin)
    )
}
/// A link that hands this server to the installed app. The app fills it in and signs in when the
/// person says so.
fn hand_over(origin: &str) -> String {
    let mut link = String::from("zack://connect?url=");
    for b in origin.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                link.push(b.into());
            }
            _ => _ = write!(link, "%{b:02X}"),
        }
    }
    link
}
/// Puts a button under each line that installs. Without the script, one press still selects the line.
const COPY: &str = r#"if(navigator.clipboard)for(const l of document.querySelectorAll("h1~.line:not(h2~.line)")){const b=document.createElement("button");b.type="button";b.className="p";b.textContent="Copy";b.onclick=()=>navigator.clipboard.writeText(l.textContent).then(()=>{b.textContent="Copied"},()=>getSelection().selectAllChildren(l));l.after(b)}"#;
static WITH_COPY: LazyLock<HeaderValue> = LazyLock::new(|| policy_with(COPY));
async fn download(State(app): AppRef, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let machine = Machine::of(&parts);
    let origin = esc(&app.core.public_origin);
    let line = format!("<pre class=\"line\">curl -fsSL {origin}/install.sh | sh</pre>");
    let shell = format!("<pre class=\"line\">irm {origin}/install.ps1 | iex</pre>");
    let does = "<p>It checks the signature of the app, installs it for your user and opens it. Then your browser opens. Approve once, and the app, the <code>zack</code> command and the agents on this computer are connected.</p>";
    let release = release(&app);
    let base = release.as_ref().map(|(base, _)| esc(base));
    let button = |file: &str, label: &str| {
        let base = base.as_deref().unwrap_or_default();
        format!("<a class=\"p\" href=\"{base}/{file}\">{label}</a>")
    };
    // A file knows no server. The lines write down the one they came from.
    let address = format!(
        "<p>When Zack is open, tell it your server and press Sign in there.</p><a class=\"b\" href=\"{}\">Connect Zack to this server</a><p class=\"fine\">If nothing opens, enter this address in Zack.</p><pre class=\"line\">{origin}</pre>",
        hand_over(&app.core.public_origin)
    );
    // Apple and Microsoft do not know who made these files.
    let mac = match app.config.release_notarized {
        true => "",
        false => {
            "<details><summary>If macOS does not open it</summary><p>macOS asks once about an app from the internet. Press <b>Done</b>, open <b>System Settings › Privacy &amp; Security</b>, scroll down and press <b>Open Anyway</b>. Confirm it with your password.</p></details>"
        }
    };
    // Smart App Control has no exception for one program, whichever way it came.
    let windows = "<details><summary>If Windows does not open it</summary><p>Windows asks once about a file from the internet. Press <b>More info</b>, then <b>Run anyway</b>.</p><p>With Smart App Control on, Windows 11 opens no app without a certificate, and Zack has none yet. There you can <a href=\"/\">read and decide in the browser</a>.</p></details>";
    let linux = "<details><summary>If Linux does not open it</summary><p>Allow the file to run once, in its properties or with this line.</p><pre class=\"line\">chmod +x Zack-linux-x64.AppImage</pre></details>";
    let main = match (machine, &base) {
        (Machine::Phone, _) => format!(
            "<h1>Zack runs on your computer</h1><p>Open <b>{origin}/download</b> there. On this phone you can already decide what waits for you.</p><a class=\"p\" href=\"/\">Open your inbox</a>"
        ),
        (_, None) => format!(
            "<h1>Get Zack</h1><p>This server has no signed release yet. Build the command from the source checkout, then connect it.</p><pre>cargo install --locked --path crates/zack-cli</pre><pre class=\"line\">zack connect --url {origin}</pre>"
        ),
        (Machine::Mac, _) => format!(
            "<h1>Get Zack for Mac</h1><p>Open Terminal, paste this line and press Return.</p>{line}{does}<h2>Or download the app</h2>{}<p>Open the file, drag Zack to Applications and open it there.</p>{mac}{address}",
            button("Zack.dmg", "Download for Mac")
        ),
        (Machine::Windows, _) => format!(
            "<h1>Get Zack for Windows</h1><p>Open PowerShell from the Start menu, paste this line and press Enter.</p>{shell}{does}<details><summary>If your agent runs inside WSL</summary><p>Run the line for Linux inside WSL. Do not share one settings folder between Windows and WSL.</p>{line}</details><h2>Or download the app</h2>{}<p>Open the file. Zack installs itself for your user and opens.</p>{windows}{address}",
            button("Zack-windows-x64-setup.exe", "Download for Windows")
        ),
        (Machine::Linux, _) => format!(
            "<h1>Get Zack for Linux</h1><p>Open a terminal, paste this line and press Enter.</p>{line}{does}<p class=\"fine\">On a server and on ARM it installs the command only.</p><h2>Or download the app</h2>{}<p>Open the file. It runs without being installed.</p>{linux}{address}",
            button("Zack-linux-x64.AppImage", "Download for Linux")
        ),
        (Machine::Unknown, _) => format!(
            "<h1>Get Zack</h1><p>On a Mac and on Linux, paste this line into a terminal.</p>{line}<p>On Windows, paste this one into PowerShell.</p>{shell}{does}<h2>Or download the app</h2>{}{}{}{address}",
            button("Zack.dmg", "Download for Mac"),
            button("Zack-windows-x64-setup.exe", "Download for Windows"),
            button("Zack-linux-x64.AppImage", "Download for Linux")
        ),
    };
    let mut body = format!("{LOGO}{main}");
    if let Some(base) = &base {
        let others = [
            (Machine::Mac, "mac", "Mac"),
            (Machine::Linux, "linux", "Linux"),
            (Machine::Windows, "windows", "Windows"),
        ];
        body.push_str("<p class=\"more\"><span>Other computers</span>");
        for (other, name, label) in others {
            if other != machine {
                let _ = write!(body, "<a href=\"/download?for={name}\">{label}</a>");
            }
        }
        body.push_str("</p><details><summary>All files</summary><ul class=\"files\">");
        let list = |body: &mut String, files: &[(&str, &str)]| {
            for (label, file) in files {
                let _ = write!(body, "<li><a href=\"{base}/{file}\">{label}</a></li>");
            }
        };
        list(&mut body, &APPS);
        let checks = [
            ("Checksums", "SHA256SUMS"),
            ("Signature of the checksums", "SHA256SUMS.sig"),
        ];
        list(&mut body, &checks);
        body.push_str("</ul><p class=\"fine\">These are the command <code>zack</code> for the terminal, without the app.</p><ul class=\"files\">");
        list(&mut body, &COMMANDS);
        let remove = match machine {
            Machine::Windows => "To remove Zack again, open Settings, Apps, Installed apps, and uninstall it there.</p>".to_owned(),
            _ => format!("To remove Zack again:</p><pre class=\"line\">curl -fsSL {origin}/install.sh | sh -s -- --uninstall</pre>"),
        };
        let _ = write!(body, "</ul><p class=\"fine\">{remove}</details>");
    }
    body.push_str(BACK);
    let copies = machine != Machine::Phone;
    if copies {
        let _ = write!(body, "<script>{COPY}</script>");
    }
    let card = format!("<article class=\"card\">{body}</article>");
    let mut page = document(200, "Download", "", &social(&app, "Get Zack"), &card);
    if copies {
        let policy = WITH_COPY.clone();
        page.headers_mut()
            .insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    page
}
fn plain(kind: &'static str, body: String) -> Response {
    (
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}
async fn setup(State(app): AppRef) -> Response {
    let origin = &app.core.public_origin;
    let install = if release(&app).is_some() {
        format!(
            "curl -fsSL {origin}/install.sh | sh   # Mac, Linux\nirm {origin}/install.ps1 | iex         # Windows, in PowerShell"
        )
    } else {
        format!(
            "cargo install --locked --path crates/zack-cli   # in the source checkout\nzack connect --url {origin}"
        )
    };
    plain(
        "text/markdown; charset=utf-8",
        format!(
            "# Set up Zack\n\nRun this once per computer. It installs Zack, prints a link and waits.\n\n```sh\n{install}\n```\n\nA person opens the link on any device, compares the code and approves. Then the\ncommand connects the coding agents it finds and ends. There is nothing to paste\nback.\n\nThe `zack` command is already there, or an agent lost its connection:\n\n```sh\nzack connect --url {origin}\n```\n\nIt is safe to run again. It repairs what is missing, replaces entries of Zack v1\nand leaves everything else as it is. `zack doctor` checks and repairs without a\nnew sign-in.\n\nAn agent that cannot open a browser shows the link and the code to its person\nand keeps waiting. Never paste a token or key value into a chat, an issue or a\nconfig file. A person adds a key at {origin}/keys. An agent that may\nwrite to a collection runs `zack keys set collection/NAME`, which reads it\nwithout echo.\n"
        ),
    )
}
/// The release key in the form `ssh-keygen` reads. A Mac has that, but no OpenSSL that knows Ed25519.
fn ssh_key(pem: &str) -> Option<String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    let der = STANDARD.decode(body.trim()).ok()?;
    // SubjectPublicKeyInfo of Ed25519: a fixed head, then the key.
    let key = der.strip_prefix(b"\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00")?;
    let mut blob = b"\0\0\0\x0bssh-ed25519\0\0\0\x20".to_vec();
    blob.extend(key);
    (key.len() == 32).then(|| format!("ssh-ed25519 {}", STANDARD.encode(blob)))
}
async fn install(State(app): AppRef) -> Response {
    let script = script(&app, include_str!("install.sh"));
    plain("text/x-shellscript; charset=utf-8", script)
}
async fn install_windows(State(app): AppRef) -> Response {
    let script = script(&app, include_str!("install.ps1"));
    plain("text/plain; charset=utf-8", script)
}
fn script(app: &App, text: &str) -> String {
    let (base, key) = release(app).unwrap_or_default();
    text.replace("@BASE@", &base)
        .replace("@KEY@", &key)
        .replace("@SSH_KEY@", &ssh_key(&key).unwrap_or_default())
        .replace("@FROM@", &app.core.public_origin)
        .replace("@ORIGIN@", &app.core.public_origin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_escaped_and_cut() {
        assert_eq!(
            esc("<b a='1'>&\u{202E}\u{7}"),
            "&lt;b a=&#39;1&#39;&gt;&amp;\\u{202e}\\u{7}"
        );
        assert_eq!(esc("one\r\ntwo"), "one \ntwo");
        // What is spelled out is cut like the rest.
        assert_eq!(cut("a\u{200b}", 5), "a\\u{2…");
        assert_eq!(cut("ééé", 2), "éé…");
        assert_eq!(cut("<<", 2), "&lt;&lt;");
    }
    #[test]
    fn buttons_map_to_typed_input() {
        let mut d = Decision {
            id: Id::new_v4(),
            kind: Kind::Handoff,
            withheld: false,
            rev: 3,
            state: "pending_release".into(),
            due: false,
            question: String::new(),
            context: vec![],
            requester: String::new(),
            receiver: None,
            gets: None,
            issue: None,
            keys: vec!["pay/KEY".into()],
            minutes: Some(60),
            target: None,
            options: vec!["Yes".into()],
            recommended: None,
            notice: false,
            record: None,
            card: Card::new(Base::Same),
            said: None,
            gone_on: false,
            by: None,
            expires: None,
        };
        let press = |d: &Decision, action: &str, minutes| {
            command(
                d,
                &Form {
                    action: action.into(),
                    minutes,
                    ..Form::default()
                },
            )
        };
        assert!(
            matches!(press(&d, "with_key", Some(480)), Ok(Some(Input::RequestAnswer(v)))
            if v.reply == Reply::ReleaseWithKey { minutes: Some(Minutes::EightHours) } && v.expected.get() == 3)
        );
        assert!(press(&d, "with_key", Some(7)).is_err());
        assert!(matches!(press(&d, "approve", None), Ok(None)));
        d.keys.clear();
        assert!(matches!(press(&d, "with_key", None), Ok(None)));
        d.kind = Kind::Ask;
        assert!(matches!(press(&d, "option:0", None), Ok(Some(_))));
        assert!(matches!(press(&d, "option:1", None), Ok(None)));
        assert!(press(&d, "answer", None).is_err());
        d.kind = Kind::Key;
        // Without a target there is nothing to grant.
        assert!(matches!(press(&d, "approve", None), Ok(None)));

        // The page counts what it has to draw, so an escaped text needs more room.
        d.card
            .change("Text", &Value::Null, &"<".repeat(ROOM / 3).into());
        assert_eq!(d.offer(true), Offer::Never(card::TOO_LARGE.into()));
        d.card = Card::new(Base::Same);
        d.card
            .change("Text", &Value::Null, &"x".repeat(ROOM / 3).into());
        assert_eq!(d.offer(false), Offer::ShowAll);
        assert_eq!(d.offer(true), Offer::Approve);
    }
    #[test]
    fn the_browser_tells_the_computer() {
        let of = |target: &str, agent: &str| {
            let request = Request::get(target).header("user-agent", agent);
            let request: Request = request.body(axum::body::Body::empty()).unwrap();
            Machine::of(&request.into_parts().0)
        };
        for (agent, machine) in [
            (
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Safari",
                Machine::Mac,
            ),
            ("Mozilla/5.0 (X11; Linux x86_64) Firefox", Machine::Linux),
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Edg",
                Machine::Windows,
            ),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) Mobile",
                Machine::Phone,
            ),
            (
                "Mozilla/5.0 (Linux; Android 16) Chrome Mobile",
                Machine::Phone,
            ),
            ("curl/8.5.0", Machine::Unknown),
        ] {
            assert_eq!(of("/download", agent), machine, "{agent}");
            assert_eq!(of("/download?for=windows", agent), Machine::Windows);
        }
    }
}
