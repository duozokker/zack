//! The phone companion: plain forms without script, each page far below 50 kB.
//! GET only displays. POST checks origin, CSRF, identity, revision and expiry.
mod access;
mod agents;
mod crm;
pub mod digest;
mod folders;
pub(crate) mod github;
mod google;
mod help;
mod home;
mod keys;
pub(crate) mod mark;
mod now;
mod people;
mod phone;
pub(crate) mod push;
mod rooms;
mod runner;
mod saved;
mod ssh;
mod tools;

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
    http::{HeaderValue, Method, StatusCode, header, request::Parts},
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
use zack_i18n::{own, own_answer, worded};
use zack_proto::{
    Calls, ErrorCode, Id, Input, IssueGetInput, KeyGrantInput, KeyRef, Minutes, Opens,
    PageGetInput, Part, PassKind, Proof, ProposalResolveInput, Ref, Reply, RequestAnswerInput, Rev,
    Review, Target, Time, Told,
    card::{self, Base, Card, Named, Offer},
    offer::{self, Offers},
    operation,
    pick::Pick,
};

/// Every page stays strictly below this many uncompressed UTF-8 bytes.
pub const PAGE_LIMIT: usize = 50_000;
const CSS: &str = include_str!("style.css");
/// The file is final: only its two gradient stops follow the theme, by CSS.
const WORDMARK: &str = include_str!("../../../docs/brand/wordmark.svg");
const ICON: &str = include_str!("../../../docs/brand/app-icon.svg");
/// Text with markup that is the same on every page, in the language of whoever reads it.
#[derive(Clone, Copy)]
pub(crate) struct Words(fn() -> String);
impl std::fmt::Display for Words {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&(self.0)())
    }
}
/// What a page says before the sign-in.
fn intro(title: &str, text: &str) -> String {
    format!("<h1>{title}</h1><p>{text}</p>")
}
/// The way back from every page that has nothing left to do. The front page signs in first.
pub(crate) const BACK: Words = Words(|| {
    format!(
        "<p class=\"back\"><a href=\"/\">{w0}</a></p>",
        w0 = t!("html.back_to_inbox")
    )
});
/// What every page needs around its cards, and the room that leaves for them, in bytes.
const FRAME: usize = CSS.len() + WORDMARK.len() + 2_000;
const CARD: usize = PAGE_LIMIT - FRAME;
const PRE_COOKIE: &str = "zack_pre";

static POLICY: LazyLock<HeaderValue> = LazyLock::new(|| {
    let [css, now, crm, name] =
        [CSS, now::CSS, crm::CSS, crm::NAME_CSS].map(|css| STANDARD.encode(sha256(css.as_bytes())));
    format!("default-src 'none'; style-src 'sha256-{css}' 'sha256-{now}' 'sha256-{crm}' 'sha256-{name}' 'self'; img-src 'self'; form-action 'self'; manifest-src 'self'; frame-ancestors 'none'; base-uri 'none'")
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
        t!("html.there_is_no_page_here"),
        t!("html.the_address_is_wrong_or"),
    )
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/", routing::get(home::home).post(home::home_post))
        .route("/login", routing::get(home::home).post(home::home_post))
        .route("/logout", routing::post(home::logout))
        .route("/saved/{id}/{action}", routing::post(saved::change))
        .merge(people::routes())
        .merge(tools::routes())
        .merge(folders::routes())
        .merge(google::routes())
        .merge(rooms::routes())
        .route(
            "/wiki/{*slug}",
            routing::get(home::wiki).post(home::wiki_post),
        )
        .route("/ssh-key", routing::get(ssh::show).post(ssh::save))
        .route("/agents", routing::get(agents::show).post(agents::save))
        .merge(access::routes())
        // One form of line: the server knows what a code is for.
        .route("/{code}", routing::any(line))
        .route("/agents/browser/{id}", routing::get(agents::picture))
        .route("/runner", routing::get(runner::show).post(runner::save))
        // The address of v1.
        .route(
            "/desktop-app",
            routing::get(async || (StatusCode::FOUND, [(header::LOCATION, "/download")])),
        )
        .merge(files())
        .merge(help::routes())
        .merge(phone::routes())
        .merge(crm::routes())
        .merge(now::routes())
        .merge(push::routes())
        .route("/marks.css", routing::get(mark::sheet))
        .route("/marks/{file}", routing::get(mark::file))
        .route("/connect", routing::get(connect_front).post(connect_typed))
        .route("/connect/{code}", routing::get(connect).post(connect_post))
        .route("/approve/{id}", routing::get(approve).post(approve_post))
        .route("/keys", routing::get(keys::get).post(keys::post))
        .route(
            "/keys/collections",
            routing::get(keys::collection).post(keys::collection_post),
        )
        .route(
            "/keys/use",
            routing::get(keys::using).post(keys::using_post),
        )
        // Cards from the vault carry this path.
        .route(
            "/requests/{id}",
            routing::get(async |Path(id): Path<Id>| redirect(&format!("/approve/{id}"))),
        )
        .route("/download", routing::get(download))
        .route("/setup.md", routing::get(setup))
        .route("/install", routing::get(install))
        .route("/install.sh", routing::get(install))
        .route("/install.ps1", routing::get(install_windows))
        .layer(axum::middleware::from_fn(crate::lang::speak))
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
/// The same with its way back to the start above it.
pub(crate) fn below(back: &str, title: &str, body: &str) -> Response {
    let main = format!(
        "<div class=\"bar\"><p><a href=\"/\">{back}</a></p></div><article class=\"card\">{body}</article>"
    );
    layout(200, title, " class=\"wide\"", &main)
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
    let logos = mark::link(main);
    let mut html = format!(
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1,viewport-fit=cover,interactive-widget=resizes-content\"><meta name=\"robots\" content=\"noindex\"><meta name=\"theme-color\" media=\"(prefers-color-scheme:light)\" content=\"#FAFAFB\"><meta name=\"theme-color\" media=\"(prefers-color-scheme:dark)\" content=\"#0B0C0F\"><link rel=\"icon\" href=\"/favicon.ico?v=2\" sizes=\"16x16 32x32 48x48\"><link rel=\"apple-touch-icon\" href=\"/apple-touch-icon.png?v=2\"><link rel=\"manifest\" href=\"/manifest.webmanifest\">{head}<title>{} · Zack</title><style>{CSS}</style>{logos}</head><body{attributes}><header><a href=\"/\" title=\"{w0}\">{WORDMARK}</a></header><main>{main}</main></body></html>",
        zack_i18n::tag(),
        esc(title),
        w0 = t!("html.home")
    );
    if html.len() >= limit {
        tracing::error!(bytes = html.len(), "page over its limit");
        html = format!(
            "<!doctype html><title>{w0}</title><p>{w1}",
            w0 = t!("app.zack"),
            w1 = t!("html.this_page_is_too_large")
        );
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
    notice_of("", status, title, body)
}
/// A notice about a service, with its logo.
pub(crate) fn notice_of(service: &str, status: u16, title: &str, body: &str) -> Response {
    page(
        status,
        title,
        &format!(
            "<h1>{}{}</h1><p>{}</p>{BACK}",
            mark::known(service),
            esc(title),
            esc(body)
        ),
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
    if zack_core::access::why() == Some(zack_core::access::Why::Driven) {
        return notice(403, t!("screens.driven"), t!("screens.driven_next"));
    }
    let (title, body) = match code {
        ErrorCode::CursorExpired => (t!("saved.expired"), t!("saved.fresh")),
        ErrorCode::RateLimited => (
            t!("html.too_many_attempts"),
            t!("html.wait_a_few_minutes_then"),
        ),
        ErrorCode::InvalidInput => (
            t!("html.this_form_is_incomplete"),
            t!("html.go_back_check_the_fields"),
        ),
        ErrorCode::Forbidden | ErrorCode::Unauthenticated => (
            t!("html.this_page_is_out_of"),
            t!("html.reload_the_page_and_try"),
        ),
        ErrorCode::NotFound => (
            t!("html.nothing_to_decide_here"),
            t!("html.the_link_is_wrong_or"),
        ),
        _ => (
            t!("html.zack_is_not_reachable_right"),
            t!("html.try_again_in_a_moment"),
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
    title: String,
    text: String,
    project: String,
    assignee: String,
    priority: String,
    /// Who opened the form.
    by: String,
    /// Where a browser takes notifications, and the keys it reads them with.
    endpoint: String,
    key: String,
    secret: String,
    agent: Option<Id>,
    /// The browser of an agent.
    browser: Option<Id>,
    /// Sent by the full view of a change only.
    all: Option<String>,
    /// Sent by a page that says who reads the answer.
    told: Option<String>,
    /// What the other computer shows.
    code: String,
    collection: String,
    name: String,
    /// How the team calls itself outside, and how many days a link is open.
    company: String,
    days: Option<i32>,
    role: String,
    value: Option<zack_proto::Secret>,
    connection: Option<Id>,
    computer: Option<Id>,
    /// What an agent does at the screen of that computer.
    turn: Option<Id>,
    folder: String,
    /// Where Zack may use the key itself, how it is sent, and the user or header for that.
    host: String,
    place: String,
    with: String,
    /// The ticked options of a question, `on0` and so on.
    #[serde(flatten)]
    ticks: std::collections::HashMap<String, String>,
}

impl Form {
    fn ticked(&self) -> oauth::Ticked {
        let all = 0..=offer::MOST;
        oauth::Ticked {
            private: self.private.is_some(),
            offers: all
                .filter(|n| self.ticks.contains_key(&format!("on{n}")))
                .collect(),
        }
    }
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
    intro: Words,
    /// The front door also offers another code and the way to get the app.
    front: bool,
    /// Hidden fields: what somebody typed before they had to sign in.
    kept: String,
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
                "<input type=\"hidden\" name=\"magic\" value=\"{magic}\"><button class=\"p\" name=\"action\" value=\"verify\">{w0}</button>",
                w0 = t!("actions.sign_in")
            ),
            None => format!(
                "<label class=\"f\">{w0}<input class=\"t\" type=\"email\" name=\"email\" autocomplete=\"email\" inputmode=\"email\" enterkeyhint=\"send\" required maxlength=\"254\"></label><button class=\"p\" name=\"action\" value=\"email\">{w1}</button>",
                w0 = t!("html.your_email"),
                w1 = t!("html.send_sign_in_code")
            ),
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
            "<p>{w0} <b>{0}</b> {w1}</p><input type=\"hidden\" name=\"challenge\" value=\"{challenge}\"><label class=\"f\">{w2}<input class=\"t code\" name=\"otp\" inputmode=\"numeric\" autocomplete=\"one-time-code\" pattern=\"[0-9]{{6}}\" maxlength=\"6\" required autofocus></label><button class=\"p\" name=\"action\" value=\"verify\">{w3}</button><input type=\"hidden\" name=\"email\" value=\"{0}\"><button class=\"q\" name=\"action\" value=\"email\" formnovalidate>{w4}</button><p class=\"more\"><a href=\"{1}\">{w5}</a></p>",
            cut(email.trim(), 254),
            esc(self.path),
            w0 = t!("html.if"),
            w1 = t!("html.has_access_a_code_is"),
            w2 = t!("html.six_digit_code"),
            w3 = t!("actions.sign_in"),
            w4 = t!("html.send_a_new_code"),
            w5 = t!("html.use_a_different_email")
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
            "{LOGO}{}{}<form method=\"post\" action=\"{}\"><input type=\"hidden\" name=\"csrf\" value=\"{token}\">{}{form}</form>",
            note(message),
            self.intro,
            esc(self.path),
            self.kept
        );
        if self.front {
            let _ = write!(body, "{}", home::GET_ZACK);
        }
        let head = social(app, t!("html.sign_in_to_zack"));
        let card = format!("<article class=\"card\">{body}</article>");
        let limit = PAGE_LIMIT + self.kept.len();
        let mut reply = sized(limit, status, t!("actions.sign_in"), "", &head, &card);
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
            return self.show(app, parts, 403, Some(t!("html.this_page_was_open_too_3")));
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
                    Err(ErrorCode::InvalidInput) => self.show(
                        app,
                        parts,
                        400,
                        Some(t!("html.enter_a_complete_email_address")),
                    ),
                    Err(ErrorCode::Unavailable) if !crate::mail::ready(app) => people::no_mail(),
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
                            let hint = t!("html.this_code_is_wrong_used");
                            self.code(app, pre, 401, Some(hint), challenge, &form.email)
                        }
                        None => self.show(app, parts, 401, Some(t!("html.this_link_was_used_or"))),
                    },
                    Err(code) => failed(code),
                }
            }
            _ => self.show(app, parts, 401, Some(t!("html.sign_in_first_nothing_was"))),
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
        "<p class=\"fine\">{w0} <button class=\"q\" name=\"action\" value=\"signout\">{w1}</button></p>",
        w0 = t!("html.signed_in_as", name = cut(&caller.name, 80)),
        w1 = t!("html.use_another_account")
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
    /// What the computer asks beside its sign-in.
    fn offers(&self) -> Option<&Offers> {
        let mut all = [Some(&self.purpose), self.agents.as_ref().map(|(_, p)| p)].into_iter();
        all.find_map(|purpose| purpose?.offers.as_ref())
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
        Some(host) => format!("{}{}", mark::known(host), cut(host, 120)),
        None => t!("html.it_did_not_say_its").into(),
    };
    let mut out = format!(
        "<h1>{w0}</h1><p>{w1}</p><dl><dt>{w2}</dt><dd>{computer}</dd><dt>{w3}</dt><dd>{}</dd>",
        home::ago(device.asked),
        w0 = t!("html.connect", label = cut(&p.label, 120)),
        w1 = t!("html.only_continue_if_you_started"),
        w2 = t!("html.computer"),
        w3 = t!("html.asked"),
    );
    if let Some((_, agents)) = &device.agents {
        let _ = write!(
            out,
            "<dt>{w0}</dt><dd>{w1}</dd><dt>{w2}</dt><dd>{w3}</dd></dl>",
            w0 = t!("html.zack_app"),
            w1 = t!("html.acts_as_you_what_you"),
            w2 = t!("state.agents"),
            w3 = t!(
                "html.act_as_your_agent_they",
                agent = format!(
                    "{}{}",
                    mark::one(agents.agent.as_deref().unwrap_or_default()),
                    cut(agents.agent.as_deref().unwrap_or_default(), 120)
                )
            )
        );
        return out;
    }
    let acts = match &p.agent {
        Some(agent) => t!(
            "html.your_agent_2",
            agent = mark::one(agent),
            agent2 = cut(agent, 120)
        ),
        None => t!("html.you_it_can_approve_and").into(),
    };
    let scopes: Vec<&str> = p
        .scopes
        .iter()
        .map(|scope| match scope.as_str() {
            "read" => t!("html.read_issues_pages_and_requests"),
            "write" => t!("html.create_and_change_them"),
            "keys" => t!("html.ask_for_keys_and_use"),
            _ => t!("html.read_private_records"),
        })
        .collect();
    let _ = write!(
        out,
        "<dt>{w0}</dt><dd>{acts}</dd><dt>{w1}</dt><dd>{}</dd></dl>",
        scopes.join("<br>"),
        w0 = t!("html.acts_as"),
        w1 = t!("people.may")
    );
    if p.with.is_some() {
        out.push_str(&format!(
            "<p class=\"fine\">{w0}</p>",
            w0 = t!("html.the_request_of_the_agents")
        ));
    }
    out
}
/// Before the sign-in the page says nothing about who asks.
const CONNECT_INTRO: Words = Words(|| {
    intro(
        t!("html.sign_in_to_connect_a"),
        t!("html.a_computer_asks_to_connect"),
    )
});
fn device_closed(device: &Device) -> Option<Response> {
    Some(match (device.state.as_str(), device.due) {
        ("consumed", _) => notice(
            200,
            t!("html.zack_is_connected"),
            t!("html.you_can_close_this_window"),
        ),
        ("denied", _) => notice(
            200,
            t!("html.connection_denied"),
            t!("html.the_device_got_no_access"),
        ),
        (_, true) | ("expired", _) => notice(
            410,
            t!("html.this_code_has_expired"),
            t!("html.press_sign_in_again_in"),
        ),
        ("authorized", _) => {
            let mut reply = notice(200, t!("state.approved"), t!("html.go_back_to_zack_it"));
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
        "{LOGO}{}<h1>{w0}</h1><p>{w1}</p><form method=\"post\" action=\"/connect\"><label class=\"f\">{w2}<input class=\"t code\" name=\"code\" autocomplete=\"off\" autocapitalize=\"characters\" spellcheck=\"false\" maxlength=\"12\" placeholder=\"{w3}\" value=\"{}\" required autofocus></label><button class=\"p\">{w4}</button></form><p class=\"more\"><a href=\"/download\">{w5}</a></p>",
        note(wrong.map(|_| t!("html.there_is_no_request_with"))),
        cut(wrong.unwrap_or_default(), 12),
        w0 = t!("html.connect_a_device"),
        w1 = t!("html.zack_shows_a_code_while"),
        w2 = t!("wiki.code"),
        w3 = t!("html.bcdf_1234"),
        w4 = t!("overlays.continue"),
        w5 = t!("html.get_the_zack_app")
    );
    page(status, t!("html.connect_a_device"), &body)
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
        t!("html.this_code_does_not_exist"),
        t!("html.check_the_code_in_zack"),
    )
}
/// One question for all places of that computer. Without an answer yet the lines are ticked, but
/// not those that the person left out before.
fn offers(offers: &Offers, ticked: Option<&oauth::Ticked>) -> String {
    let mut out = format!("<fieldset><legend>{}</legend>", t!("t3.set_up_in"));
    let mut line = |n: usize, usual: bool, text: &str| {
        let on = ticked.map_or(usual, |t| t.offers.contains(&n));
        let _ = write!(
            out,
            "<label class=\"c\"><input type=\"checkbox\" name=\"on{n}\" value=\"1\"{}><span>{text}</span></label>",
            if on { " checked" } else { "" }
        );
    };
    if let Some(usual) = offers.t3 {
        let text = format!("T3 Code<small>{}</small>", t!("t3.every_thread"));
        line(0, usual, &text);
    }
    for (n, name) in offers.accounts.iter().enumerate() {
        let usual = !offers.left_out.contains(&n);
        line(n + 1, usual, &cut(name, 120));
    }
    let _ = write!(out, "<p class=\"fine\">{}", t!("t3.cleared_box"));
    if !offers.accounts.is_empty() {
        let _ = write!(out, " {}", t!("t3.accounts_outside"));
    }
    out.push_str("</p>");
    out.push_str("</fieldset>");
    out
}
async fn consent(
    app: &App,
    parts: &Parts,
    caller: &Caller,
    device: &Device,
    status: u16,
    message: Option<&str>,
    ticked: Option<&oauth::Ticked>,
) -> Response {
    let path = device.path();
    let token = csrf(app, &holder(caller), &path);
    let workspace = match workspace_name(app, caller).await {
        Ok(name) => name,
        Err(code) => return failed(code),
    };
    let foreign = device.purpose.pinned && device.workspace != caller.principal.workspace;
    let offers = device
        .offers()
        .map_or_else(String::new, |o| offers(o, ticked));
    let private = if device.agents.is_some() {
        &format!(
            "<label class=\"c\"><input type=\"checkbox\" name=\"private\" value=\"1\"><span>{w0}</span></label>",
            w0 = t!("html.also_let_agents_read_my")
        )
    } else if device.purpose.agent.is_some() {
        &format!(
            "<label class=\"c\"><input type=\"checkbox\" name=\"private\" value=\"1\"><span>{w0}</span></label>",
            w0 = t!("html.also_let_it_read_my")
        )
    } else {
        ""
    };
    let p = &device.purpose;
    // The way of the browser to the program shows that both are on one computer. Without it, or
    // when it led nowhere, the code does.
    let why = match (&p.back, &p.pressed) {
        _ if typed(app, parts, device.id) => None,
        (None, _) if p.late => Some(t!("html.type_the_code_after_a_moment")),
        (None, _) => Some(t!("html.type_the_code_that_zack")),
        (Some(_), Some(_)) => Some(t!("html.is_zack_still_waiting_then")),
        (Some(_), None) => None,
    };
    let elsewhere = if why.is_none() && p.back.is_some() && !typed(app, parts, device.id) {
        &format!(
            "<p class=\"fine\">{w0} <a href=\"/connect\">{w1}</a></p>",
            w0 = t!("html.not_at_that_computer"),
            w1 = t!("html.type_its_code_instead")
        )
    } else {
        ""
    };
    let ask = why.map_or(elsewhere.into(), |why| {
        format!(
            "<p>{w0}</p><label class=\"f\">{w1}<input class=\"t code\" name=\"code\" autocomplete=\"off\" autocapitalize=\"characters\" spellcheck=\"false\" maxlength=\"12\" placeholder=\"{w2}\"></label>", w0 = t!("html.if_you_cannot_see_its", why = why), w1 = t!("wiki.code"), w2 = t!("html.bcdf_1234")
        )
    });
    let buttons = if foreign {
        format!(
            "<p>{w0}</p>",
            w0 = t!("html.this_request_belongs_to_another")
        )
    } else {
        format!(
            "{ask}{offers}{private}<button class=\"p\" name=\"action\" value=\"approve\">{w0}</button><button name=\"action\" value=\"deny\">{w1}</button>",
            w0 = t!("html.approve_connection"),
            w1 = t!("html.deny")
        )
    };
    let body = format!(
        "{LOGO}{}{}<p class=\"fine\">{w0}</p><form method=\"post\" action=\"{path}\"><input type=\"hidden\" name=\"csrf\" value=\"{token}\">{buttons}{}</form>",
        note(message),
        device_intro(device),
        signed_in_as(caller),
        w0 = t!("html.workspace", workspace = cut(&workspace, 80))
    );
    page(status, t!("html.connect_a_device"), &body)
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
            Some(caller) => consent(&app, &parts, &caller, &device, 200, None, None).await,
            None => SignIn {
                path: &path,
                intro: CONNECT_INTRO,
                front: false,
                kept: String::new(),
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
                kept: String::new(),
            }
            .post(&app, &parts, &form)
            .await);
        };
        let ticked = form.ticked();
        if !csrf_valid(&app, &holder(&caller), &path, &form.csrf) {
            let message = t!("html.this_page_was_open_too_2");
            return Ok(consent(
                &app,
                &parts,
                &caller,
                &device,
                403,
                Some(message),
                Some(&ticked),
            )
            .await);
        }
        let state = match form.action.as_str() {
            "approve" => "authorized",
            "deny" => "denied",
            "signout" => return Ok(sign_out(&app, &caller, &path).await),
            _ => return Err(ErrorCode::InvalidInput),
        };
        let p = caller.principal;
        if device.purpose.pinned && device.workspace != p.workspace {
            return Ok(consent(&app, &parts, &caller, &device, 403, None, Some(&ticked)).await);
        }
        let typed = typed(&app, &parts, device.id) || device.is_code(&form.code);
        if state == "authorized" && !typed {
            let back = device.purpose.back.clone();
            if let Some(back) = back.filter(|_| form.code.trim().is_empty()) {
                return Ok(match press(&app, &caller, &device, ticked).await? {
                    Some(code) => way_back(&back, &code, &path),
                    None => redirect(&path),
                });
            }
            let message = t!("html.this_is_not_the_code");
            return Ok(consent(
                &app,
                &parts,
                &caller,
                &device,
                403,
                Some(message),
                Some(&ticked),
            )
            .await);
        }
        let person = (p.workspace, p.actor);
        oauth::settle(
            &app,
            device.workspace,
            person,
            state,
            &ticked,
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
    ticked: oauth::Ticked,
) -> Result<Option<String>, ErrorCode> {
    let (code, pressed) = oauth::Pressed::new(caller, ticked);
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
        "<article class=\"card\">{LOGO}<h1>{w0}</h1><p>{w1}</p><a class=\"p\" href=\"{to}\">{w2}</a><p class=\"fine\">{w3} <a href=\"{path}\">{w4}</a></p></article>",
        w0 = t!("html.going_back_to_zack"),
        w1 = t!("html.zack_goes_on_by_itself"),
        w2 = t!("overlays.continue"),
        w3 = t!("html.if_nothing_happens_zack_runs"),
        w4 = t!("html.type_the_code_that_it")
    );
    document(200, t!("html.connect_a_device"), "", &head, &body)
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
    Approval,
    Key,
    Proposal,
}
struct Issue {
    id: Id,
    number: i64,
    title: String,
    stand: Option<Value>,
    private: bool,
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
    /// The words the logos go by, none for a person.
    requester_tool: Option<String>,
    receiver_tool: Option<String>,
    /// Who gets the values of the keys.
    gets: Option<Recipient>,
    issue: Option<Issue>,
    /// Each key, and whether the agent receives it.
    keys: Vec<(String, String)>,
    minutes: Option<u16>,
    target: Option<Target>,
    options: Vec<String>,
    recommended: Option<String>,
    /// Something to know that cannot be answered here.
    notice: bool,
    /// A report about Zack takes an answer in words.
    told: Option<Told>,
    /// A comment names this person. It asks for nothing.
    mention: bool,
    /// More than one of the options can be the answer.
    several: bool,
    /// What a yes opens, one sentence each.
    opens: Vec<String>,
    /// The folders among it. Their owner picks what is read in them.
    shelves: Vec<Id>,
    picks: Vec<Shelf>,
    /// A yes allows the call that the card shows.
    calls: bool,
    /// How many of them.
    pick: Pick,
    /// That call may delete something.
    deletes: bool,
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
    /// Two different people have to say yes to these keys, and what is known about that.
    two: Option<Two>,
    /// Where else the released keys can be used, as a form of its own.
    along: String,
    expires: Option<Time>,
    /// How long the keys it gave stay open. None once they are closed.
    open_until: Option<Time>,
    /// An answer that was not taken.
    typed: String,
}
/// What the owner of a folder can tick, searched with the words of the question.
struct Shelf {
    shelf: Id,
    name: String,
    files: Vec<crate::folders::Item>,
    more: bool,
    /// Why there are none.
    trouble: Option<String>,
}
enum Decider {
    You,
    Other(String),
    /// The names of the two who had to.
    Two(String),
}
/// Where keys that need two yeses stand.
#[derive(Default)]
struct Two {
    /// The names of those who said yes, without this person.
    said: Vec<String>,
    /// This person said yes already, and once is all that counts.
    mine: bool,
    /// Somebody else is here who can say the other one.
    others: bool,
}
impl Two {
    /// Everybody who said yes, this person first.
    fn everybody(&self) -> Vec<String> {
        let you = self.mine.then(|| t!("trust.you").to_owned());
        you.into_iter().chain(self.said.iter().cloned()).collect()
    }
    /// Whether this person can add a yes.
    fn open(&self) -> bool {
        !self.mine && (self.others || !self.said.is_empty())
    }
    /// What the person who looks at the card has to know. Escaped.
    fn sentence(&self, handoff: bool) -> String {
        let said = cut(&self.said.join(t!("trust.and")), 160);
        match (self.mine, self.said.is_empty(), self.others) {
            (true, ..) => t!("trust.you_said_yes").into(),
            (_, false, _) => t!("trust.yours_is_the_second", said = said),
            (_, _, false) => t!("trust.nobody_else_can").into(),
            _ if handoff => t!("trust.the_work_starts").into(),
            _ => t!("trust.after_yours").into(),
        }
    }
}
/// Whoever a key request is for, as the person who approves has to know them.
struct Recipient {
    name: String,
    handle: String,
    /// The person an agent works for.
    of: Option<String>,
    /// It is this person's own agent.
    own: bool,
    /// How it was named when it was connected. Of your own agents, what it calls itself.
    computer: String,
    /// Somebody else in the workspace has the same name. True if one of them is a person.
    twin: Option<bool>,
}
impl Recipient {
    fn whose(&self) -> String {
        match &self.of {
            _ if self.own => t!("html.your_agent").into(),
            Some(of) => t!("html.s_agent", of = cut(of, 80)),
            None => String::new(),
        }
    }
    /// The one sentence that says who it is about. Escaped.
    fn sentence(&self) -> String {
        let whose = self.whose();
        let mut out = t!(
            "html.for_who",
            name = format!("<b>{}</b>", cut(&self.name, 120)),
            handle = cut(&self.handle, 120),
            whose = whose,
            computer = format!(
                "{}{}",
                mark::known(&self.computer),
                cut(&self.computer, 120)
            )
        );
        out = format!("<p>{out}</p>");
        if let Some(person) = self.twin {
            let handle = cut(&self.handle, 120);
            let _ = write!(
                out,
                "<p class=\"fine\">{w0}</p>",
                w0 = if person {
                    t!("html.another_person", handle = handle, whose = whose)
                } else {
                    t!("html.another_agent", handle = handle, whose = whose)
                }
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
        let _ = write!(
            out,
            "<dt>{}</dt><dd class=\"exact\">",
            esc(&worded(&line.field))
        );
        if !line.parts.is_empty() {
            for part in &line.parts {
                let (sign, words) = part.told();
                let (class, words) = match part {
                    card::Part::New(_) => ("new", words),
                    card::Part::Gone(_) => ("gone", words),
                    card::Part::Same(_) => ("same", words),
                    card::Part::Rest(n) => ("rest", tn!("first-morning.lines_stay", *n).into()),
                };
                let _ = write!(
                    out,
                    "<div class=\"{class}\"><i>{sign}</i><span>{}</span></div>",
                    esc(&words)
                );
            }
            out.push_str("</dd>");
            continue;
        }
        if let Some(before) = &line.before {
            let _ = write!(
                out,
                "<span class=\"fine\">{w0}</span> ",
                w0 = t!("html.becomes", before = esc(before))
            );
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
    /// Whether a yes gives access or allows a call. Everything else that is said to it is a no.
    fn gives(&self) -> bool {
        self.calls || !self.opens.is_empty()
    }
    /// Whether something that a person agrees to cannot be seen. The change itself has its own card.
    fn hides(&self) -> bool {
        let mut texts = [&self.question]
            .into_iter()
            .chain(&self.context)
            .chain(&self.options)
            .chain(&self.opens)
            .chain(self.keys.iter().map(|(key, _)| key))
            .map(String::as_str)
            .chain(self.stand().map(|(_, text)| text));
        self.kind != Kind::Proposal && texts.any(crate::deceiving)
    }
    /// The bytes of everything that a person agrees to.
    fn size(&self, full: bool) -> usize {
        // Around each text, at most: a button with its value.
        const TAGS: usize = 80;
        let texts = [&self.question].into_iter().chain(&self.context);
        let texts = texts.chain(&self.options).chain(&self.opens);
        let texts = texts.map(String::as_str);
        let texts = texts.chain(self.stand().map(|(_, text)| text));
        texts.map(|text| esc(text).len() + TAGS).sum::<usize>()
            + self.named(usize::MAX).len()
            + lines(&self.card.shown(full)).len()
    }
    fn stand(&self) -> impl Iterator<Item = (&'static str, &str)> {
        let stand = self.issue.as_ref().and_then(|i| i.stand.as_ref());
        [(t!("model.done"), "done"), (t!("inbox.next"), "next")]
            .into_iter()
            .filter_map(move |(label, name)| Some((label, stand?[name].as_str()?)))
            .filter(|(_, text)| !text.is_empty())
    }
    /// The names of the keys under their collections, as many as have room.
    fn named(&self, room: usize) -> String {
        let (mut out, mut over) = (Bounded::new(room), "");
        for (key, says) in &self.keys {
            let (collection, name) = key.split_once('/').unwrap_or(("", key));
            let mut row = String::new();
            if collection != over {
                let _ = write!(row, "<span class=\"fine\">{}</span>", esc(collection));
                over = collection;
            }
            let _ = write!(
                row,
                "<code>{}{}</code><small>{}</small>",
                mark::known(name),
                esc(name),
                esc(says)
            );
            if !out.push(&row) {
                break;
            }
        }
        out.html
    }
    /// What was written about the request, as far as it fits.
    fn words(&self, mut room: usize) -> String {
        // What goes along with a report has lines of its own.
        let open = match self.told {
            Some(_) => "<p class=\"exact\">",
            None => "<p>",
        };
        let tags = open.len() + "…</p>".len();
        let mut out = String::new();
        for text in &self.context {
            // A few letters of a sentence help nobody.
            if room < tags + 40 {
                break;
            }
            let (text, _) = fit(text, room - tags);
            room = room.saturating_sub(tags + text.len());
            let _ = write!(out, "{open}{text}</p>");
        }
        out
    }
    /// The files to tick, and for how long.
    fn pick(&self) -> String {
        let mut out = String::new();
        let mut n = 0;
        for Shelf {
            shelf,
            name,
            files,
            more,
            trouble,
        } in &self.picks
        {
            let _ = write!(
                out,
                "<fieldset><legend>{}</legend>",
                t!("files.card_what", name = cut(name, 80))
            );
            if let Some(trouble) = trouble {
                let _ = write!(out, "<p role=\"status\">{}</p>", esc(trouble));
            }
            let mut tick = |value: &str, title: &str, about: &str| {
                n += 1;
                format!(
                    "<label class=\"c\"><input type=\"checkbox\" name=\"pick{n}\" value=\"{}\"><span class=\"pick\"><b>{}</b><small>{}</small></span></label>",
                    esc(value),
                    cut(title, 120),
                    cut(about, 160)
                )
            };
            for file in files {
                let mut about = match file.id.rsplit_once('/') {
                    Some((above, _)) => t!("files.card_in", kind = kind(file), above = above),
                    None => kind(file).to_owned(),
                };
                if let Some(changed) = file.changed {
                    let day = changed.format("%b %-d, %Y").to_string();
                    about += &t!("files.card_changed", when = worded(&day));
                }
                if let Some(owner) = &file.owner {
                    about += &t!("files.card_belongs", owner = owner);
                }
                let value = format!("{shelf}/{}\t{}", file.id, short(&file.name, 200));
                out += &tick(&value, &file.name, &about);
            }
            out += &tick(
                &shelf.to_string(),
                t!("files.card_whole"),
                t!("files.card_whole_about"),
            );
            if *more {
                let _ = write!(out, "<p class=\"fine\">{}</p>", t!("files.card_more"));
            }
            out += "</fieldset>";
        }
        if !self.picks.is_empty() {
            let ends = t!("files.card_ends");
            out += &format!("<fieldset><legend>{ends}</legend><div class=\"seg three\">");
            for (minutes, label) in [
                (60, t!("files.hour")),
                (24 * 60, t!("files.day")),
                (7 * 24 * 60, t!("files.week")),
            ] {
                let on = if minutes == 24 * 60 { " checked" } else { "" };
                let _ = write!(
                    out,
                    "<label><input type=\"radio\" name=\"minutes\" value=\"{minutes}\"{on}><span>{label}</span></label>"
                );
            }
            out += "</div></fieldset>";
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
            "rejected" => t!("html.rejected"),
            _ => t!("html.approved"),
        };
        match &self.by {
            Some(Decider::You) => return t!("html.you_this", word = word),
            Some(Decider::Other(name)) => {
                return t!("html.this", name = cut(name, 80), word = word);
            }
            Some(Decider::Two(names)) => {
                return t!("trust.approved_this", names = cut(names, 200));
            }
            None => {}
        }
        match self.state.as_str() {
            _ if self.due && matches!(self.state.as_str(), "pending" | "pending_release") => {
                t!("html.the_deadline_has_passed")
            }
            "released" => t!("html.you_released_this_work"),
            "answered" if self.gone_on => {
                t!("html.this_answer_came_too_late")
            }
            "answered" => t!("html.this_is_answered"),
            "delivered" => t!("html.this_work_was_delivered"),
            "approved" | "accepted" => t!("html.this_was_approved"),
            "rejected" => t!("html.this_was_rejected"),
            "expired" => t!("html.the_deadline_has_passed"),
            "withdrawn" => t!("html.the_request_was_withdrawn"),
            "revoked" => t!("html.the_access_was_revoked"),
            "open" => t!("html.nobody_has_picked_this_up"),
            _ => t!("html.there_is_nothing_left_to"),
        }
        .into()
    }
}
// The inbox lists a decision under the question its card asks.
fn approval_question() -> String {
    t!("html.approve_this_change").into()
}
fn release_question(receiver: &str) -> String {
    t!("html.release_the_work_to", receiver = receiver)
}
fn key_question(receiver: &str, keys: usize) -> String {
    tn!("html.let_use", keys, receiver = receiver)
}
fn proposal_question(op: &str, title: &str, status: Option<&str>, exists: bool) -> String {
    match op {
        "issue.create" => t!("suggestion.create_the_issue", new = title),
        "issue.update" => t!("html.change_this_issue").into(),
        "issue.transition" => match status {
            Some("canceled") | None => t!("html.cancel_this_issue").into(),
            Some(status) => {
                t!(
                    "html.move_this_issue_to",
                    a = zack_i18n::lower(&home::words(status))
                )
            }
        },
        "project.save" => t!("suggestion.save_the_project", new = title),
        "label.save" => t!("suggestion.save_the_label", new = title),
        _ if exists => t!("suggestion.change_the_page", page = title),
        _ => t!("suggestion.publish_the_page", new = title),
    }
}
/// The name, and for an agent what its logo goes by: the program it was last at work in, else
/// the name.
async fn actor(
    tx: &mut Tx<'_>,
    workspace: Id,
    id: Id,
) -> Result<(String, Option<String>), ErrorCode> {
    sqlx::query_as("SELECT name,CASE WHEN kind='agent' THEN coalesce(policy->>'client',name) END FROM actors WHERE workspace_id=$1 AND id=$2")
        .bind(workspace)
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)
}
/// An agent's name starts with the logo of its tool, a person's with nothing.
fn logo(tool: Option<&str>) -> String {
    tool.map(mark::one).unwrap_or_default()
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
        "approval" => Kind::Approval,
        "key" => Kind::Key,
        _ => return Ok(None),
    };
    let (requester, requester_tool) = actor(&mut tx, workspace, row.get("requester_id")).await?;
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
        requester_tool,
        receiver: None,
        receiver_tool: None,
        gets: None,
        issue: None,
        keys: vec![],
        minutes: None,
        target: None,
        options: vec![],
        recommended: field("recommended"),
        notice: body["notice"] == true,
        told: serde_json::from_value(body["feedback"].clone()).ok(),
        mention: body["mention"].is_string(),
        several: body["several"] == true,
        opens: vec![],
        shelves: vec![],
        picks: vec![],
        calls: false,
        pick: Pick::of(&body),
        deletes: false,
        record: None,
        card: Card::new(Base::Same),
        said: row.get("said"),
        gone_on: false,
        by: None,
        two: None,
        along: String::new(),
        expires: row.get("deadline"),
        open_until: None,
        typed: String::new(),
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
        let (name, tool) = actor(&mut tx, workspace, worker).await?;
        (found.receiver, found.receiver_tool) = (Some(name), tool);
    }
    if let Some(batch) = row.get::<Option<Id>, _>("batch") {
        let batch = sqlx::query(&format!(
            "SELECT b.id,b.rev,b.refs,b.minutes,b.show,b.issue_id,CASE WHEN b.issue_id IS NOT NULL AND {standing}=2 THEN 'For a private issue' ELSE b.reason END AS reason,
                    b.target_actor_id,b.target_connection_id,
                    a.name,a.handle,o.name AS person,coalesce(a.owner_id=$2,false) AS own,
                    CASE WHEN $2 IN (a.id,a.owner_id) THEN coalesce(c.host,c.device_label) ELSE c.device_label END AS computer,
                    (SELECT l.expires_at FROM key_leases l WHERE l.workspace_id=b.workspace_id AND l.batch_id=b.id AND l.root_id=l.id
                      AND l.state='active' AND l.revoked_at IS NULL AND l.expires_at>now()) AS open_until,
                    CASE WHEN a.kind='agent' THEN coalesce(a.policy->>'client',a.name) END AS tool,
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
            let refs = serde_json::from_value::<Vec<KeyRef>>(batch.get("refs"))
                .map_err(|_| ErrorCode::Unavailable)?;
            let show = batch.get("show");
            let to = batch.get("target_actor_id");
            let says = zack_vault::leases::says(&mut tx, workspace, to, &refs, show).await?;
            let names = refs.iter().map(|r| r.r#ref.to_string());
            found.keys = names.zip(says).collect();
            found.minutes = u16::try_from(batch.get::<i32, _>("minutes")).ok();
            let id = batch.get("id");
            if zack_vault::leases::needs_two(&mut tx, workspace, id).await? {
                found.two = Some(two(&mut tx, workspace, me, id).await?);
            }
            found.open_until = batch.get("open_until");
            found.target = Some(Target {
                actor: to,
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
                found.receiver_tool = batch.get("tool");
                found.context.push(batch.get("reason"));
                if matches!(found.state.as_str(), "approved" | "rejected") {
                    found.by = match &found.two {
                        Some(two) if found.state == "approved" && !two.said.is_empty() => {
                            Some(Decider::Two(two.everybody().join(t!("trust.and"))))
                        }
                        _ => decider(&mut tx, workspace, me, id).await?,
                    };
                }
            }
        }
    }
    let receiver = found.receiver.clone().unwrap_or_default();
    match kind {
        Kind::Ask => {
            found.question = field("question").unwrap_or_default();
            let detail = field("detail");
            found
                .context
                .extend(detail.map(|text| own(&text).into_owned()));
            if !found.withheld {
                let on = zack_core::attachments::Subject::Request(id);
                let files = zack_core::attachments::of(&mut tx, workspace, on).await?;
                let names: Vec<&str> = files.iter().map(|f| &*f.name).collect();
                if !names.is_empty() {
                    let names = names.join(", ");
                    found
                        .context
                        .push(t!("asks.files_open_in_the_app", names = names));
                }
            }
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
                        ("fallback", true) => {
                            t!("html.the_agent_already_went_on_2", fallback = fallback)
                        }
                        (_, true) => t!("html.the_agent_already_went_on", fallback = fallback),
                        ("fallback", false) => {
                            t!("sync.the_deadline_has_passed_so", f = fallback)
                        }
                        _ => t!("html.without_an_answer", fallback = fallback),
                    });
            }
        }
        Kind::Handoff => {
            found.question = release_question(&receiver);
            found
                .context
                .extend(["need", "reason"].iter().filter_map(|n| field(n)));
            if let Some(success) = field("success") {
                found.context.push(t!("sync.finished_when", text = success));
            }
            if found.keys.is_empty() && body["_key_batch"].is_object() {
                let lost = t!("html.the_requested_keys_changed_since");
                found.context.insert(0, lost.into());
            }
        }
        Kind::Approval => {
            found.question = approval_question();
            for change in body["changes"].as_array().into_iter().flatten() {
                let field = change["field"].as_str().unwrap_or(t!("html.change"));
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
    if body["call"].is_object() {
        let call: Calls =
            serde_json::from_value(body["call"].clone()).map_err(|_| ErrorCode::Unavailable)?;
        let whole = serde_json::to_string_pretty(&call.arguments);
        let whole = whole.map_err(|_| ErrorCode::Unavailable)?;
        found.calls = true;
        // Nobody knows about a tool that is gone, so it counts as one that may.
        found.deletes = sqlx::query_scalar(
            "SELECT t.destructive FROM hub_tools t JOIN hub_servers s ON s.workspace_id=t.workspace_id
               AND s.id=t.server_id WHERE t.workspace_id=$1 AND s.slug||'/'||t.name=$2 AND NOT t.gone",
        )
        .bind(workspace)
        .bind(&call.name)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .unwrap_or(true);
        let says = t!("hub.card_says", name = call.service);
        found.card.note(t!("hub.card_calls"), &call.name);
        found.card.note(t!("hub.card_with"), &whole);
        found.card.note(&says, &call.about);
    }
    if body["open"].is_array() {
        let open: Vec<Opens> =
            serde_json::from_value(body["open"].clone()).map_err(|_| ErrorCode::Unavailable)?;
        let (from, issue) = (row.get("requester_id"), row.get("issue_id"));
        found.opens = zack_core::rights::sentences(&mut tx, workspace, from, issue, &open).await?;
        let shelves = open.iter().filter(|one| one.kind == PassKind::Shelf);
        found.shelves = shelves.map(|one| one.id).collect();
    }
    Ok(Some(found))
}
/// Who said yes to these keys, and whether anybody else could.
async fn two(tx: &mut Tx<'_>, workspace: Id, me: Id, batch: Id) -> Result<Two, ErrorCode> {
    let yeses = zack_vault::leases::yeses(tx, workspace, batch).await?;
    let mut found = Two {
        mine: yeses.contains(&me),
        ..Two::default()
    };
    for id in yeses.into_iter().filter(|id| *id != me) {
        found.said.push(actor(tx, workspace, id).await?.0);
    }
    found.others = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM actors a JOIN key_batches b ON b.workspace_id=$1 AND b.id=$3
         WHERE a.workspace_id=$1 AND a.id<>$2 AND a.kind='human' AND a.enabled AND a.archived_at IS NULL
           AND NOT EXISTS(SELECT FROM jsonb_array_elements(b.refs) k WHERE NOT EXISTS(
             SELECT FROM key_collections c WHERE c.workspace_id=$1 AND c.slug=split_part(k->>'ref','/',1)
               AND c.archived_at IS NULL AND a.id=ANY(c.approvers))))",
    )
    .bind(workspace)
    .bind(me)
    .bind(batch)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    Ok(found)
}
/// Who approved or rejected this key request. The last word is theirs.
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
         ORDER BY e.sync_seq DESC LIMIT 1",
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
        "SELECT i.number,i.title,i.stand,i.scope='private' AS private FROM issues i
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
        private: r.get("private"),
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
        card.note(t!("suggestion.reason"), &proof.note);
        card.note(t!("wiki.quote"), proof.quote.as_deref().unwrap_or_default());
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
        "SELECT p.*,p.expires_at<=now() AS due,a.name AS author,CASE WHEN a.kind='agent' THEN coalesce(a.policy->>'client',a.name) END AS tool FROM proposals p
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
        question: proposal_question(op, &title, input["status"].as_str(), exists),
        context: vec![],
        requester: row.get("author"),
        requester_tool: row.get("tool"),
        receiver: None,
        receiver_tool: None,
        gets: None,
        issue,
        keys: vec![],
        minutes: None,
        target: None,
        options: vec![],
        recommended: None,
        notice: false,
        told: None,
        mention: false,
        several: false,
        opens: vec![],
        shelves: vec![],
        picks: vec![],
        calls: false,
        pick: Pick::default(),
        deletes: false,
        record: match op {
            "issue.update" | "issue.transition" => Some((format!("/issues/{target_id}"), "issue")),
            "page.save" if exists => Some((format!("/wiki/{target_id}"), "page")),
            _ => None,
        },
        card: Card::new(Base::Same),
        said: None,
        gone_on: false,
        by: None,
        two: None,
        along: String::new(),
        expires: row.get("expires_at"),
        open_until: None,
        typed: String::new(),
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
        t!("html.this_belongs_to_a_private"),
        t!("html.you_cannot_read_that_issue"),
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
        Kind::Handoff => t!("inbox.hands_over"),
        Kind::Key => t!("inbox.asks_for_keys"),
        Kind::Proposal => t!("inbox.suggests"),
        _ if d.mention => t!("first-morning.mentioned_you"),
        _ => match d.told {
            Some(Told::Bug) => t!("feedback.reports_a_bug"),
            Some(Told::Idea) => t!("feedback.has_an_idea"),
            Some(Told::Other) => t!("feedback.says_something"),
            Some(Told::Answer) => t!("feedback.answered_you"),
            None => t!("inbox.asks"),
        },
    };
    let _ = write!(
        out,
        "<div class=\"top\"><b>{}{}</b><span>{why}</span>",
        logo(d.requester_tool.as_deref()),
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
    let _ = write!(
        out,
        "</div><h1>{}</h1>",
        fit(&own(&d.question), part(PART)).0
    );
    // Everything that a decision needs comes first. The text gets the room that is left.
    let words = out.len();
    let finish = |mut out: String| {
        out.insert_str(words, &d.words(part(CARD.saturating_sub(out.len()))));
        let card = format!("<article class=\"card\">{out}</article>");
        let limit = if full { WHOLE + PAGE_LIMIT } else { PAGE_LIMIT };
        sized(
            limit + 6 * d.typed.len(),
            status,
            t!("inbox.decision"),
            "",
            "",
            &card,
        )
    };
    if let Some(receiver) = d.receiver.as_ref().filter(|r| **r != d.requester) {
        let _ = write!(
            out,
            "<div class=\"route\"><b>{}{}</b><span>{w0}</span><b>{}{}</b>",
            logo(d.requester_tool.as_deref()),
            cut(&d.requester, 80),
            logo(d.receiver_tool.as_deref()),
            cut(receiver, 80),
            w0 = t!("html.to")
        );
        out.push_str("</div>");
    }
    if let Some(gets) = d.gets.as_ref().filter(|_| !d.keys.is_empty()) {
        out.push_str(&gets.sentence());
    }
    let mut rows = String::new();
    if !d.keys.is_empty() {
        let names = d.named(part(KEYS));
        let _ = write!(
            rows,
            "<dt>{w0}</dt><dd class=\"keys\">{names}</dd>",
            w0 = t!("html.keys")
        );
    }
    for (label, text) in d.stand() {
        let _ = write!(rows, "<dt>{label}</dt><dd>{}</dd>", fit(text, part(PART)).0);
    }
    for text in &d.opens {
        let _ = write!(
            rows,
            "<dt>{}</dt><dd>{}</dd>",
            t!("hub.access"),
            fit(&worded(text), part(PART)).0
        );
    }
    // Without its buttons a question still says what they would have been.
    if d.kind == Kind::Ask && d.open() && !d.options.is_empty() && d.hides() {
        let all: Vec<_> = d
            .options
            .iter()
            .map(|o| own_answer(&d.question, o))
            .collect();
        let all = fit(&all.join(" · "), part(PART)).0;
        let _ = write!(rows, "<dt>{w0}</dt><dd>{all}</dd>", w0 = t!("html.answers"));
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
        let _ = write!(
            rows,
            "<dt>{w0}</dt><dd>{w1}</dd>",
            w0 = t!("contacts.more"),
            w1 = t!("html.further_fields", more = more)
        );
    }
    if let Some(two) = d
        .two
        .as_ref()
        .filter(|two| two.mine || !two.said.is_empty())
    {
        let _ = write!(
            rows,
            "<dt>{}</dt><dd>{}</dd>",
            t!("trust.said_yes"),
            cut(&two.everybody().join(", "), 200)
        );
    }
    if d.agreed() && !d.keys.is_empty() {
        let open = d.open_until.map_or(t!("access.closed_key").into(), |at| {
            t!("access.open_until", time = home::dated(at))
        });
        let _ = write!(rows, "<dt>{}</dt><dd>{open}</dd>", t!("access.access"));
    }
    if !rows.is_empty() {
        let _ = write!(out, "<dl>{rows}</dl>");
    }
    if let (true, Some(expires)) = (d.open(), d.expires) {
        let _ = write!(
            out,
            "<p class=\"fine\">{w0} {}</p>",
            home::ahead(expires),
            w0 = t!("first-morning.ends")
        );
    }
    let all = format!(
        "<a class=\"p\" href=\"{path}?all=1\">{w0}</a>",
        w0 = t!("model.show_all")
    );
    if !d.open() {
        if !whole && !full && !matches!(offer, Offer::Never(_)) {
            out.push_str(&all);
        }
        if d.notice && d.state != "answered" {
            let _ = write!(
                out,
                "<p class=\"ok\" role=\"status\">{w0}</p>{BACK}",
                w0 = t!("first-morning.you_have_read_this")
            );
            return finish(out);
        }
        if let Some(said) = &d.said {
            let _ = write!(
                out,
                "<blockquote>{}</blockquote>",
                cut(&own_answer(&d.question, said), 1500)
            );
        }
        let class = if d.agreed() && !d.gone_on { "ok" } else { "no" };
        let _ = write!(
            out,
            "<p class=\"{class}\" role=\"status\">{}</p>{}{BACK}",
            d.outcome(),
            d.along
        );
        return finish(out);
    }
    let button = |class: &str, action: &str, label: &str| {
        format!("<button class=\"{class}\" name=\"action\" value=\"{action}\">{label}</button>")
    };
    // What only tells somebody something is put away once it was read.
    if d.notice {
        let report = d.told.is_some_and(|told| told != Told::Answer);
        let answer = match report {
            true => format!(
                "<label class=\"f\">{}<textarea class=\"t\" name=\"answer\" rows=\"3\">\n{}</textarea></label>{}",
                t!("overlays.your_answer"),
                tagless(&d.typed),
                button("p", "answer", t!("html.send_answer"))
            ),
            false => String::new(),
        };
        let _ = write!(
            out,
            "<form method=\"post\" action=\"{path}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><input type=\"hidden\" name=\"rev\" value=\"{}\"><input type=\"hidden\" name=\"by\" value=\"{}\">{answer}{}</form>",
            csrf(app, &holder(caller), &view(&path, full)),
            d.rev,
            caller.principal.actor,
            button(
                if report { "" } else { "p" },
                "seen",
                t!("first-morning.done")
            )
        );
        let _ = write!(out, "{BACK}");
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
    if let Some(two) = &d.two {
        let handoff = d.kind == Kind::Handoff;
        let _ = write!(out, "<p role=\"status\">{}</p>", two.sentence(handoff));
    }
    // Whoever cannot add a yes can still say no, and a handoff goes on without its keys.
    let keys = d.two.as_ref().is_none_or(Two::open);
    let agreed = offer == Offer::Approve && (keys || d.kind == Kind::Handoff);
    match &offer {
        Offer::Approve if d.card.differs() => {
            let (query, words) = match full {
                true => ("", t!("first-morning.show_only_what_changes")),
                false => ("?all=1", t!("first-morning.show_the_whole_text")),
            };
            let _ = write!(out, "<a class=\"b\" href=\"{path}{query}\">{words}</a>");
        }
        Offer::Approve => {}
        Offer::ShowAll => {
            let cut = t!("html.something_here_is_cut_look");
            let _ = write!(out, "<p role=\"status\">{cut}</p>{all}");
        }
        Offer::Never(why) if why == card::TOO_LARGE && !d.keys.is_empty() => {
            let more = t!("html.this_asks_for_more_than");
            let _ = write!(out, "<p role=\"status\">{more}</p>");
        }
        Offer::Never(why) => {
            let app = if why == card::TOO_LARGE {
                t!("html.the_zack_app_has_room")
            } else {
                ""
            };
            let _ = write!(out, "<p role=\"status\">{}{app}</p>", esc(&worded(why)));
        }
    }
    if agreed && keys && !d.keys.is_empty() {
        // The vault accepts only the requested time for a key card. A release
        // of work may choose another one.
        let fixed = d.kind == Kind::Key;
        out.push_str(&format!(
            "<fieldset><legend>{w0}</legend><div class=\"seg\">",
            w0 = t!("html.access_ends_by_itself_after")
        ));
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
            let time = match d.minutes.unwrap_or_default() {
                m if m > 60 && m % 60 == 0 => t!("html.hours", m = m / 60),
                m => t!("html.minutes", m = m),
            };
            let _ = write!(
                out,
                "<p class=\"fine\">{w0}</p>",
                w0 = t!("html.it_asked_for_for_more", time = time)
            );
        }
        out.push_str("</fieldset>");
    }
    match d.kind {
        Kind::Handoff => {
            match d.keys.len() {
                _ if !agreed => {}
                0 => out.push_str(&button("p", "without_key", t!("html.release"))),
                _ if !keys => {
                    out.push_str(&button("p", "without_key", t!("demo.release_without_key")))
                }
                n => {
                    out.push_str(&button("p", "with_key", &tn!("html.release_with", n)));
                    out.push_str(&button("", "without_key", t!("demo.release_without_key")));
                }
            }
            out.push_str(&button("", "reject", t!("model.reject")));
        }
        Kind::Ask if agreed => {
            // The answer becomes a comment on the issue, that of a button as well.
            let mut told = "";
            if let Some(issue) = d.issue.as_ref().filter(|i| !i.private) {
                told = "<input type=\"hidden\" name=\"told\" value=\"1\">";
                let _ = write!(
                    out,
                    "<p class=\"fine\">{}</p>{told}",
                    t!("model.readers", issue = format!("Z-{}", issue.number))
                );
            }
            if d.calls {
                let says = match d.deletes {
                    true => t!("hub.card_deletes"),
                    false => t!("hub.card_changes"),
                };
                let _ = write!(out, "<p>{says}</p>");
            }
            if d.gives() {
                let yes = if d.calls {
                    t!("hub.card_allow")
                } else {
                    t!("hub.card_give")
                };
                out.push_str(&d.pick());
                out.push_str(&button("p", "allow", yes));
                out.push_str(&button("", "no", t!("hub.card_no")));
            }
            if d.several {
                let _ = write!(out, "<p class=\"fine\">{}</p>", worded(&d.pick.says()));
            }
            for (n, option) in d.options.iter().enumerate() {
                let says = own_answer(&d.question, option);
                if d.several {
                    let _ = write!(
                        out,
                        "<label class=\"c\"><input type=\"checkbox\" name=\"on{n}\" value=\"1\"><span>{}</span></label>",
                        esc(&says)
                    );
                    continue;
                }
                let best = d.recommended.as_ref() == Some(option);
                let class = if best { "p" } else { "" };
                out.push_str(&button(class, &format!("option:{n}"), &esc(&says)));
            }
            if d.several {
                out.push_str(&button("p", "several", t!("html.send_answer")));
            }
            // Its own form: Enter in the field must not press the first option.
            let _ = write!(out, "</form>{form}{told}");
            let _ = write!(
                out,
                "<input type=\"hidden\" name=\"by\" value=\"{}\"><label class=\"f\">{w0}<textarea class=\"t\" name=\"answer\" rows=\"3\">\n{}</textarea></label>",
                caller.principal.actor,
                tagless(&d.typed),
                w0 = if d.gives() {
                    t!("hub.card_no_why")
                } else if d.options.is_empty() {
                    t!("overlays.your_answer")
                } else {
                    t!("inbox.or_answer_in_your_own")
                }
            );
            let send = match d.gives() {
                true => t!("hub.card_say_no"),
                false => t!("html.send_answer"),
            };
            out.push_str(&button("", "answer", send));
        }
        // A question has no button that says no.
        Kind::Ask => {}
        _ => {
            if agreed {
                let first = d.two.as_ref().is_some_and(|two| two.said.is_empty());
                let label = if first {
                    t!("trust.say_the_first_yes")
                } else {
                    t!("actions.approve")
                };
                out.push_str(&button("p", "approve", label));
            }
            out.push_str(&button("", "reject", t!("model.reject")));
            let there = d.record.as_ref().filter(|_| d.card.base != Base::Unseen);
            if let (Offer::Never(_), Some((path, what))) = (&offer, there) {
                let open = match *what {
                    "issue" => t!("html.open_the_issue"),
                    _ => t!("html.open_the_page"),
                };
                let _ = write!(out, "<a class=\"b\" href=\"{path}\">{open}</a>");
            }
        }
    }
    let _ = write!(out, "{}</form>{BACK}", signed_in_as(caller));
    finish(out)
}

const APPROVE_INTRO: Words = Words(|| {
    intro(
        t!("html.sign_in_to_decide"),
        t!("html.somebody_is_waiting_for_your"),
    )
});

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
                kept: String::new(),
            }
            .show(&app, &parts, 200, None));
        };
        if let Some(handoff) = deciding_handoff(&app, &caller, id).await? {
            return Ok(redirect(&format!("/approve/{handoff}")));
        }
        let mut found = decision(&app, &caller, id)
            .await?
            .ok_or(ErrorCode::NotFound)?;
        if found.kind == Kind::Key && found.state == "approved" {
            found.along = keys::in_use(&app, &caller, Some(id)).await?;
        }
        look(&app, &caller, &mut found).await?;
        Ok(card(&app, &caller, &found, full, 200, None))
    };
    run.await.unwrap_or_else(failed)
}

/// Looks into the folders that a question is about, for their owner and nobody else.
async fn look(app: &Arc<App>, caller: &Caller, d: &mut Decision) -> Result<(), ErrorCode> {
    if !d.open() || d.withheld {
        return Ok(());
    }
    let p = caller.principal;
    let words = format!("{} {}", d.question, d.context.join(" "));
    for id in d.shelves.clone() {
        let mut tx = app.scoped(p.workspace, p.actor).await?;
        let shelf = zack_core::shelves::one(&mut tx, p.workspace, id).await?;
        drop(tx);
        let Some(shelf) = shelf.filter(|shelf| shelf.owner == p.actor) else {
            continue;
        };
        let found = crate::folders::candidates(app, p.workspace, &shelf, &words).await;
        let trouble = found.as_ref().err().map(|trouble| trouble.told(&shelf));
        let (files, more) = found.unwrap_or_default();
        d.picks.push(Shelf {
            shelf: id,
            name: shelf.name,
            files,
            more,
            trouble,
        });
    }
    Ok(())
}
/// What was ticked. The whole folder has no file, a file has its name after a tab.
/// What a file is, in the language of the reader.
fn kind(file: &crate::folders::Item) -> &'static str {
    match file.kind() {
        "folder" => t!("files.kind_folder"),
        "document" => t!("files.kind_document"),
        "sheet" => t!("files.kind_sheet"),
        "slides" => t!("files.kind_slides"),
        "video" => t!("files.kind_video"),
        "audio" => t!("files.kind_audio"),
        "image" => t!("files.kind_image"),
        "pdf" => "PDF",
        _ => t!("files.kind_file"),
    }
}
fn picked(form: &Form) -> Result<Vec<Part>, ErrorCode> {
    let ticks = form.ticks.iter();
    let mut ticks: Vec<_> = ticks.filter(|(name, _)| name.starts_with("pick")).collect();
    ticks.sort();
    let part = |value: &str| {
        let (at, name) = value.split_once('\t').unwrap_or((value, ""));
        let (shelf, file) = at.split_once('/').unwrap_or((at, ""));
        Ok(Part {
            id: shelf.parse().map_err(|_| ErrorCode::InvalidInput)?,
            scope: (!file.is_empty()).then(|| file.to_owned()),
            name: (!name.is_empty()).then(|| name.chars().take(300).collect()),
        })
    };
    ticks.into_iter().map(|(_, value)| part(value)).collect()
}

/// The typed operation behind a button, or `None` for a button this card lacks.
fn command(d: &Decision, form: &Form) -> Result<Option<Input>, ErrorCode> {
    let expected = Rev::new(d.rev)?;
    if d.kind == Kind::Ask && form.action == "allow" && (d.calls || !d.opens.is_empty()) {
        let parts = picked(form)?;
        let all = |id: &Id| parts.iter().any(|part| part.id == *id);
        if !d.shelves.iter().all(all) {
            return Err(ErrorCode::InvalidInput);
        }
        return Ok(Some(Input::RequestAnswer(Box::new(RequestAnswerInput {
            id: d.id,
            expected,
            reply: Reply::Allow {
                minutes: form
                    .minutes
                    .filter(|_| !d.shelves.is_empty())
                    .map(Into::into),
                parts,
            },
            told: form.told.is_some(),
        }))));
    }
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
            told: form.told.is_some(),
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
        (Kind::Handoff | Kind::Approval, "reject") => Some(answer(Reply::Reject {})),
        (Kind::Approval, "approve") => Some(answer(Reply::Approve {})),
        (Kind::Ask, "answer") => {
            let text = form.answer.trim();
            if text.is_empty() {
                return Err(ErrorCode::InvalidInput);
            }
            // The field of such a card is there for a no with its reason.
            let text = match d.gives() {
                true => zack_core::requests::as_no(text),
                false => text.into(),
            };
            if text.chars().count() > 4000 {
                return Err(ErrorCode::InvalidInput);
            }
            Some(answer(Reply::Answer { text }))
        }
        (Kind::Ask, "no") if d.gives() => Some(answer(Reply::Answer { text: "No".into() })),
        (Kind::Ask, "seen") if d.notice => {
            Some(Input::RequestStop(Box::new(zack_proto::RequestStopInput {
                id: d.id,
                expected,
                reason: "Seen".into(),
            })))
        }
        (Kind::Ask, "several") if d.several => {
            let on = |(n, _): &(usize, &String)| form.ticks.contains_key(&format!("on{n}"));
            let picked = d.options.iter().enumerate().filter(on);
            let picked: Vec<_> = picked.map(|(_, text)| text.as_str()).collect();
            if !d.pick.takes(picked.len()) {
                return Err(ErrorCode::InvalidInput);
            }
            let text = picked.join(", ");
            Some(answer(Reply::Answer { text }))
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
        let (mut parts, form) = submitted(&app, request).await?;
        let typed = form.answer.replace("\r\n", "\n");
        let Some(caller) = person(&app, &parts).await? else {
            let door = SignIn {
                path: &path,
                intro: APPROVE_INTRO,
                front: false,
                kept: form.kept(),
            };
            let draw = async |caller: &Caller, message: &str| {
                let found = decision(&app, caller, id).await?;
                let mut found = found.ok_or(ErrorCode::NotFound)?;
                found.typed.clone_from(&typed);
                look(&app, caller, &mut found).await?;
                Ok(card(&app, caller, &found, false, 200, Some(message)))
            };
            return phone::back_in(&app, &mut parts, &form, door, draw).await;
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
        let mut current = current.ok_or(ErrorCode::NotFound)?;
        current.typed.clone_from(&typed);
        // Nobody decides about something that is hidden from them.
        if current.withheld {
            return Ok(withheld(403));
        }
        // Only a form that is shown again needs the files.
        let moved = form.rev.map(Rev::get) != Some(current.rev);
        if !valid || moved || command(&current, &form).is_err() {
            look(&app, &caller, &mut current).await?;
        }
        let again =
            |status, message| Ok(card(&app, &caller, &current, full, status, Some(message)));
        if !valid {
            return again(403, t!("html.this_page_was_open_too"));
        }
        if form.rev.map(Rev::get) != Some(current.rev) {
            return again(409, t!("html.this_changed_while_the_page"));
        }
        if !current.open() {
            return again(410, t!("html.this_is_already_closed_your"));
        }
        // A hand-made form does not get around the missing button.
        if !matches!(form.action.as_str(), "reject" | "seen") {
            let moved = current.card.base == Base::Moved;
            match current.offer(full) {
                Offer::Approve => {}
                Offer::ShowAll => return again(413, t!("html.something_here_is_cut_look")),
                Offer::Never(why) => {
                    return again(if moved { 409 } else { 413 }, &worded(&why));
                }
            }
        }
        let input = match command(&current, &form) {
            Ok(Some(input)) => input,
            Ok(None) => return Err(ErrorCode::InvalidInput),
            Err(_) => {
                let wrong = phone::too_long(form.answer.trim(), 4_000);
                let first = match form.action.as_str() {
                    "allow" => t!("files.tick_first"),
                    _ => t!("html.pick_an_option_or_write"),
                };
                let says = current.pick.says();
                let picks = (form.action == "several").then(|| worded(&says));
                let why = wrong.as_deref().or(picks.as_deref()).unwrap_or(first);
                return again(400, why);
            }
        };
        if !auth::burn(&app, workspace, "csrf", &spent, TimeDelta::minutes(61)).await? {
            first_tap(&app, &caller, id, form.rev).await?;
            return Ok(redirect(&path));
        }
        match phone::write(&app, &caller, &form, input).await {
            Ok(_) if form.action == "seen" => Ok(redirect("/")),
            Ok(_) => Ok(redirect(&path)),
            Err(code) => {
                let latest = decision(&app, &caller, id).await?;
                let mut latest = latest.ok_or(ErrorCode::NotFound)?;
                latest.typed = typed;
                look(&app, &caller, &mut latest).await?;
                let message = match code {
                    ErrorCode::StaleRevision => {
                        t!("html.this_changed_while_you_decided")
                    }
                    ErrorCode::KeyChanged => {
                        t!("html.a_key_was_replaced_since")
                    }
                    ErrorCode::TargetMismatch => {
                        t!("html.the_device_that_asked_is")
                    }
                    ErrorCode::Forbidden | ErrorCode::NotFound
                        if latest.calls || !latest.opens.is_empty() =>
                    {
                        t!("files.card_gone")
                    }
                    ErrorCode::Forbidden | ErrorCode::NotFound => {
                        t!("html.you_may_not_decide_this")
                    }
                    ErrorCode::Expired | ErrorCode::InvalidTransition | ErrorCode::Consumed => {
                        t!("html.this_is_already_closed_your")
                    }
                    ErrorCode::InvalidInput => {
                        t!("html.zack_did_not_accept_this")
                    }
                    _ => t!("html.zack_could_not_save_the"),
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
        Self::says(parts)
    }
    /// What the browser says about itself.
    fn says(parts: &Parts) -> Self {
        let agent = text(&parts.headers, "user-agent").unwrap_or_default();
        let has = |word: &str| agent.contains(word);
        if has("iPhone") || has("iPad") || has("Android") || has("Mobile") {
            Self::Phone
        } else if has("Macintosh") {
            Self::Mac
        } else if has(t!("signin.windows")) {
            Self::Windows
        } else if has(t!("signin.linux")) {
            Self::Linux
        } else {
            Self::Unknown
        }
    }
    /// The system as a computer names it itself, see `machines.system`. A phone is none of them.
    fn system(self) -> Option<&'static str> {
        match self {
            Self::Mac => Some("macOS"),
            Self::Linux => Some("Linux"),
            Self::Windows => Some("Windows"),
            Self::Phone => Some("phone"),
            Self::Unknown => None,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Mac => "Browser on a Mac",
            Self::Linux => "Browser on Linux",
            Self::Windows => "Browser on Windows",
            Self::Phone => "Browser on a phone",
            Self::Unknown => "Browser",
        }
    }
}
/// The system of this browser, by both what it says now and what it said when its person signed in.
pub(crate) fn system(parts: &Parts, label: &str) -> Option<&'static str> {
    let now = Machine::says(parts);
    now.system().filter(|_| label == now.label())
}
/// How a browser session is called in the list of computers.
pub(crate) fn browser_label(parts: &Parts) -> &'static str {
    Machine::of(parts).label()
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
const COPY: &str = r#"const w=document.currentScript.dataset;if(navigator.clipboard)for(const l of document.querySelectorAll("h1~.line:not(h2~.line)")){const b=document.createElement("button");b.type="button";b.className="p";b.textContent=w.copy;b.onclick=()=>navigator.clipboard.writeText(l.textContent).then(()=>{b.textContent=w.copied},()=>getSelection().selectAllChildren(l));l.after(b)}"#;
static WITH_COPY: LazyLock<HeaderValue> = LazyLock::new(|| policy_with(COPY));
async fn download(State(app): AppRef, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let machine = Machine::of(&parts);
    let origin = esc(&app.core.public_origin);
    let line = format!("<pre class=\"line\">curl -fsSL {origin}/install.sh | sh</pre>");
    let shell = format!("<pre class=\"line\">irm {origin}/install.ps1 | iex</pre>");
    let does = &format!(
        "<p>{w0} <code>zack</code> {w1}</p>",
        w0 = t!("html.it_checks_the_signature_of"),
        w1 = t!("html.command_and_the_agents_on")
    );
    let release = release(&app);
    let base = release.as_ref().map(|(base, _)| esc(base));
    let button = |file: &str, label: &str| {
        let base = base.as_deref().unwrap_or_default();
        let logo = mark::known(label);
        format!("<a class=\"p\" href=\"{base}/{file}\">{logo}{label}</a>")
    };
    // A file knows no server. The lines write down the one they came from.
    let address = format!(
        "<p>{w0}</p><a class=\"b\" href=\"{}\">{w1}</a><p class=\"fine\">{w2}</p><pre class=\"line\">{origin}</pre>",
        hand_over(&app.core.public_origin),
        w0 = t!("html.when_zack_is_open_tell"),
        w1 = t!("html.connect_zack_to_this_server"),
        w2 = t!("html.if_nothing_opens_enter_this")
    );
    // Apple and Microsoft do not know who made these files.
    let mac = match app.config.release_notarized {
        true => "",
        false => &format!(
            "<details><summary>{w0}</summary><p>{w1} <b>{w2}</b>{w3} <b>{w4}</b>{w5} <b>{w6}</b>{w7}</p></details>",
            w0 = t!("html.if_macos_does_not_open"),
            w1 = t!("html.macos_asks_once_about_an"),
            w2 = t!("model.done"),
            w3 = t!("html.open_2"),
            w4 = t!("html.system_settings_privacy_amp_security"),
            w5 = t!("html.scroll_down_and_press"),
            w6 = t!("html.open_anyway"),
            w7 = t!("html.confirm_it_with_your_password")
        ),
    };
    // Smart App Control has no exception for one program, whichever way it came.
    let windows = &format!(
        "<details><summary>{w0}</summary><p>{w1} <b>{w2}</b>{w3} <b>{w4}</b>.</p><p>{w5} <a href=\"/\">{w6}</a>.</p></details>",
        w0 = t!("html.if_windows_does_not_open"),
        w1 = t!("html.windows_asks_once_about_a"),
        w2 = t!("html.more_info"),
        w3 = t!("html.then"),
        w4 = t!("html.run_anyway"),
        w5 = t!("html.with_smart_app_control_on"),
        w6 = t!("html.read_and_decide_in_the")
    );
    let linux = &format!(
        "<details><summary>{w0}</summary><p>{w1}</p><pre class=\"line\">chmod +x Zack-linux-x64.AppImage</pre></details>",
        w0 = t!("html.if_linux_does_not_open"),
        w1 = t!("html.allow_the_file_to_run")
    );
    let main = match (machine, &base) {
        (Machine::Phone, _) => format!(
            "<h1>{w0}</h1><p>{w1} <b>{origin}/download</b> {w2}</p><a class=\"p\" href=\"/\">{w3}</a>",
            w0 = t!("html.zack_runs_on_your_computer"),
            w1 = t!("html.open"),
            w2 = t!("html.there_on_this_phone_you"),
            w3 = t!("html.open_your_inbox")
        ),
        (_, None) => format!(
            "<h1>{w0}</h1><p>{w1}</p><pre class=\"line\">cargo install --locked --path crates/zack-cli</pre><pre class=\"line\">zack connect --url {origin}</pre>",
            w0 = t!("html.get_zack"),
            w1 = t!("html.this_server_has_no_signed")
        ),
        (Machine::Mac, _) => format!(
            "<h1>{w0}</h1><p>{w1}</p>{line}{does}<h2>{w2}</h2>{}<p>{w3}</p>{mac}{address}",
            button("Zack.dmg", t!("html.download_for_mac")),
            w0 = t!("html.get_zack_for_mac"),
            w1 = t!("html.open_terminal_paste_this_line"),
            w2 = t!("html.or_download_the_app"),
            w3 = t!("html.open_the_file_drag_zack")
        ),
        (Machine::Windows, _) => format!(
            "<h1>{w0}</h1><p>{w1}</p>{shell}{does}<details><summary>{w2}</summary><p>{w3}</p>{line}</details><h2>{w4}</h2>{}<p>{w5}</p>{windows}{address}",
            button(
                "Zack-windows-x64-setup.exe",
                t!("html.download_for_windows")
            ),
            w0 = t!("html.get_zack_for_windows"),
            w1 = t!("html.open_powershell_from_the_start"),
            w2 = t!("html.if_your_agent_runs_inside"),
            w3 = t!("html.run_the_line_for_linux"),
            w4 = t!("html.or_download_the_app"),
            w5 = t!("html.open_the_file_zack_installs")
        ),
        (Machine::Linux, _) => format!(
            "<h1>{w0}</h1><p>{w1}</p>{line}{does}<p class=\"fine\">{w2}</p><h2>{w3}</h2>{}<p>{w4}</p>{linux}{address}",
            button("Zack-linux-x64.AppImage", t!("html.download_for_linux")),
            w0 = t!("html.get_zack_for_linux"),
            w1 = t!("html.open_a_terminal_paste_this"),
            w2 = t!("html.on_a_server_and_on"),
            w3 = t!("html.or_download_the_app"),
            w4 = t!("html.open_the_file_it_runs")
        ),
        (Machine::Unknown, _) => format!(
            "<h1>{w0}</h1><p>{w1}</p>{line}<p>{w2}</p>{shell}{does}<h2>{w3}</h2>{}{}{}{address}",
            button("Zack.dmg", t!("html.download_for_mac")),
            button(
                "Zack-windows-x64-setup.exe",
                t!("html.download_for_windows")
            ),
            button("Zack-linux-x64.AppImage", t!("html.download_for_linux")),
            w0 = t!("html.get_zack"),
            w1 = t!("html.on_a_mac_and_on"),
            w2 = t!("html.on_windows_paste_this_one"),
            w3 = t!("html.or_download_the_app")
        ),
    };
    let mut body = format!("{LOGO}{main}");
    if let Some(base) = &base {
        let others = [
            (Machine::Mac, "mac", t!("signin.mac")),
            (Machine::Linux, "linux", t!("signin.linux")),
            (Machine::Windows, "windows", t!("signin.windows")),
        ];
        body.push_str(&format!(
            "<p class=\"more\"><span>{w0}</span>",
            w0 = t!("html.other_computers")
        ));
        for (other, name, label) in others {
            if other != machine {
                let _ = write!(
                    body,
                    "<a href=\"/download?for={name}\">{}{label}</a>",
                    mark::known(label)
                );
            }
        }
        body.push_str(&format!(
            "</p><details><summary>{w0}</summary><ul class=\"files\">",
            w0 = t!("html.all_files")
        ));
        let list = |body: &mut String, files: &[(&str, &str)]| {
            for (label, file) in files {
                let logo = mark::known(label);
                let label = worded(label);
                let _ = write!(body, "<li><a href=\"{base}/{file}\">{logo}{label}</a></li>");
            }
        };
        list(&mut body, &APPS);
        let checks = [
            (t!("html.checksums"), "SHA256SUMS"),
            (t!("html.signature_of_the_checksums"), "SHA256SUMS.sig"),
        ];
        list(&mut body, &checks);
        body.push_str(&format!(
            "</ul><p class=\"fine\">{w0} <code>zack</code> {w1}</p><ul class=\"files\">",
            w0 = t!("html.these_are_the_command"),
            w1 = t!("html.for_the_terminal_without_the")
        ));
        list(&mut body, &COMMANDS);
        let remove = match machine {
            Machine::Windows => {
                format!("{w0}</p>", w0 = t!("html.to_remove_zack_again_open")).to_owned()
            }
            _ => format!(
                "{w0}</p><pre class=\"line\">curl -fsSL {origin}/install.sh | sh -s -- --uninstall</pre>",
                w0 = t!("html.to_remove_zack_again")
            ),
        };
        let _ = write!(body, "</ul><p class=\"fine\">{remove}</details>");
    }
    let _ = write!(body, "{BACK}");
    let copies = machine != Machine::Phone;
    if copies {
        let _ = write!(
            body,
            "<script data-copy=\"{w0}\" data-copied=\"{w1}\">{COPY}</script>",
            w0 = t!("inbox.copy"),
            w1 = t!("html.copied")
        );
    }
    let card = format!("<article class=\"card\">{body}</article>");
    let mut page = document(
        200,
        t!("html.download"),
        "",
        &social(&app, t!("html.get_zack")),
        &card,
    );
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
            "# Set up Zack\n\nRun this once per computer. It installs Zack, prints a link and waits.\n\n```sh\n{install}\n```\n\nA person opens the link on any device, types the code that Zack shows and approves. Then the\ncommand connects the coding agents it finds and ends. There is nothing to paste\nback.\n\nThe `zack` command is already there, or an agent lost its connection:\n\n```sh\nzack connect --url {origin}\n```\n\nIt is safe to run again. It repairs what is missing, replaces entries of Zack v1\nand leaves everything else as it is. `zack doctor` checks and repairs without a\nnew sign-in.\n\nAn agent that cannot open a browser shows the link and the code to its person\nand keeps waiting. Never paste a token or key value into a chat, an issue or a\nconfig file. A person adds a key at {origin}/keys. An agent that may\nwrite to a collection runs `zack keys set collection/NAME`, which reads it\nwithout echo.\n\n## Direct API writes\n\nFor writes and deletions via `POST /api/v1/op/{{name}}`, send an `Idempotency-Key`\nheader (16–128 printable ASCII characters). Generate one UUID per change.\nReuse it only when retrying the same input, including the record ID.\nThe CLI supplies the header automatically. MCP uses `idempotency_key`.\n"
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
    let script = script(&app, include_str!("install.sh"), "");
    plain("text/x-shellscript; charset=utf-8", script)
}
async fn install_windows(State(app): AppRef) -> Response {
    let script = script(&app, include_str!("install.ps1"), "");
    plain("text/plain; charset=utf-8", script)
}
/// What a pasted line loads: the installer, which knows the code. Nothing is used up by this. A shorter
/// code is one that a customer types.
async fn line(State(app): AppRef, Path(code): Path<String>, request: Request) -> Response {
    if !zack_proto::road::is_code(&code) {
        return help::open(app, &code, request).await;
    }
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return unknown(request).await;
    }
    let (windows, browser) = {
        let says = |name, what| text(request.headers(), name).is_some_and(|it| it.contains(what));
        (
            says("user-agent", "PowerShell"),
            says("accept", "text/html"),
        )
    };
    drop(request);
    if browser {
        return notice(200, t!("hub.terminal"), t!("hub.terminal_about"));
    }
    let open = match crate::road::is_open(&app, &code).await {
        Ok(open) => open,
        Err(code) => return Problem::from(code).into_response(),
    };
    // `curl` would only say 404.
    const OLD: &str = "zack: This line was used already or is too old. Run zack computer add again. Nothing was changed here.";
    match (windows, open) {
        (false, true) => plain(
            "text/x-shellscript; charset=utf-8",
            script(&app, include_str!("install.sh"), &code),
        ),
        (true, true) => plain(
            "text/plain; charset=utf-8",
            script(&app, include_str!("install.ps1"), &code),
        ),
        (false, false) => plain(
            "text/x-shellscript; charset=utf-8",
            format!("echo '{OLD}' >&2\nexit 1\n"),
        ),
        (true, false) => plain(
            "text/plain; charset=utf-8",
            format!("param([string]$Key)\n$Host.UI.WriteErrorLine('{OLD}')\n"),
        ),
    }
}
fn script(app: &App, text: &str, code: &str) -> String {
    let (base, key) = release(app).unwrap_or_default();
    text.replace("@BASE@", &base)
        .replace("@KEY@", &key)
        .replace("@CODE@", code)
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
            requester_tool: None,
            receiver: None,
            receiver_tool: None,
            gets: None,
            issue: None,
            keys: vec![("pay/KEY".into(), "Codex receives the key.".into())],
            minutes: Some(60),
            target: None,
            options: vec!["Yes".into()],
            recommended: None,
            notice: false,
            told: None,
            mention: false,
            several: false,
            opens: vec![],
            shelves: vec![],
            picks: vec![],
            calls: false,
            pick: Pick::default(),
            deletes: false,
            record: None,
            card: Card::new(Base::Same),
            said: None,
            gone_on: false,
            by: None,
            two: None,
            along: String::new(),
            expires: None,
            open_until: None,
            typed: String::new(),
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
        assert!(matches!(press(&d, "several", None), Ok(None)));
        d.several = true;
        d.options = ["A", "B", "C"].map(String::from).into();
        d.pick = Pick::new(Some(2), None, 3);
        assert!(press(&d, "several", None).is_err());
        let form = Form {
            action: "several".into(),
            ticks: ["on0", "on2", "on9"].map(|k| (k.into(), "1".into())).into(),
            ..Form::default()
        };
        assert!(
            matches!(command(&d, &form), Ok(Some(Input::RequestAnswer(v)))
            if v.reply == Reply::Answer { text: "A, C".into() })
        );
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
