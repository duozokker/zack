//! The GitHub App of a workspace: what it is sealed with, which repositories it reaches, and what
//! `Z-12` in a branch name or a title means.
//!
//! Branch names and PR titles are only read for issue numbers. Explicit issue imports and
//! shared comments name their GitHub authors and quote their words. A log line names the step
//! that failed, never the request: its URL can hold a one-time code.
mod activity;
pub(crate) mod exchange_data;
mod issue_keys;
use crate::{
    App, AppRef, Problem,
    auth::Caller,
    db, html,
    keys::b64,
    read,
    sync::{advance, advance_with},
    text,
    webhooks::{self, GithubEvent, PullRequest},
};
use axum::{
    Router,
    extract::{Path, Request, State},
    response::Response,
    routing,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::Utc;
use reqwest::Method;
use ring::{rand::SystemRandom, signature};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;
use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock},
    time::Duration,
};
use zack_core::Tx;
use zack_proto::{
    Config, ConnectorSaveInput,
    ErrorCode::{self, *},
    Hint, Id, Input, Provider, Rev, Secret, Status, operation,
};
use zack_vault::{
    VaultRoot,
    crypto::{self, Binding, Envelope},
};
use zeroize::Zeroizing;

pub(crate) const CALLBACK: &str = "/api/github/callback";
pub(crate) const SETUP: &str = "/api/github/setup";
const HOOK: &str = "/api/github/hook";
/// The connection a status change runs on. It has no credential.
pub(crate) const CLIENT: &str = "zack-github";

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route(
            "/github",
            routing::get(html::github::show).post(html::github::save),
        )
        .route("/github/share", routing::post(html::github::share))
        .route(CALLBACK, routing::get(html::github::callback))
        .route(SETUP, routing::get(html::github::setup))
        .route(&format!("{HOOK}/{{workspace}}"), routing::post(hook))
}

// What a name says

/// The issues that a branch name and a title name, and whether a merge finishes each of them.
///
/// `Z-12` counts in any case and as a whole word. The number alone finishes, `part of`, `ref` and
/// their like only link. In a list the word before the first number holds for all of it. A title
/// that says `part of` wins over the branch, and so does it over a second mention that finishes.
/// A revert finishes nothing. In a title neither links count nor numbers of other trackers, like
/// `PROJ-Z-12`. A branch has no spaces, so there `fix-z-12` is the usual way to say it.
pub fn mentions(branch: &str, title: &str) -> BTreeMap<u32, bool> {
    // GitHub stops at 256 characters.
    let (branch, title) = (short(branch), without_links(&short(title)));
    parse(&branch, &title)
}
fn parse(branch: &str, title: &str) -> BTreeMap<u32, bool> {
    let mut revert = title.split(':').chain(branch.split('/')).any(is_revert);
    let mut found = BTreeMap::new();
    let (mut end, mut finishes) = (0, true);
    for (start, stop, number) in numbers(title, false) {
        let lead = &title[end..start];
        revert |= after_revert(lead);
        if end == 0 || !continues(lead) {
            finishes = !only_links(lead);
        }
        found
            .entry(number)
            .and_modify(|f| *f &= finishes)
            .or_insert(finishes);
        end = stop;
    }
    for (start, _, number) in numbers(branch, true) {
        revert |= after_revert(&branch[..start]);
        found.entry(number).or_insert(true);
    }
    if revert {
        found.values_mut().for_each(|f| *f = false);
    }
    found
}
fn short(text: &str) -> String {
    text.chars().take(300).collect::<String>().to_lowercase()
}
/// The text without addresses. `https://example.com/z-12` is somebody else's number.
fn without_links(title: &str) -> String {
    title
        .split_inclusive(char::is_whitespace)
        .map(without_link)
        .collect()
}
fn without_link(word: &str) -> String {
    let scheme = word.find("://");
    let Some(at) = scheme.or_else(|| word.find('/')) else {
        return word.to_owned();
    };
    let part =
        |c: char| c.is_alphanumeric() || "+-.".contains(c) || scheme.is_none() && ":@".contains(c);
    let start = word[..at].trim_end_matches(part).len();
    let host = word[start..at].split(':').next().unwrap_or_default();
    let domain = host.rsplit_once('.').is_some_and(|(name, end)| {
        !name.is_empty() && end.len() > 1 && end.chars().all(char::is_alphabetic)
    });
    if scheme.is_none() && !domain {
        return word.to_owned();
    }
    let rest = word[at..].find([')', ']', '>', '"', '\'']);
    let rest = rest.map_or(" ".to_owned(), |n| without_link(&word[at + n..]));
    format!("{} {rest}", &word[..start])
}
/// Where each number starts and ends in lower-case text. `joined` allows a word and a dash before.
fn numbers(text: &str, joined: bool) -> Vec<(usize, usize, u32)> {
    // An accent can be a character of its own, after the letter it belongs to.
    let letter = |c: char| {
        c.is_alphanumeric()
            || matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
    };
    text.match_indices("z-")
        .filter_map(|(start, _)| {
            let before = &text[..start];
            let bare = if joined {
                before
            } else {
                before.trim_end_matches(['-', '_', '.', '@'])
            };
            let rest = &text[start + 2..];
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let mut after = rest[digits..].chars();
            let next = after.next();
            // `z-12.5` is a version and `z-12.md` a file.
            let longer = next == Some('.') && after.next().is_some_and(letter);
            let whole = !bare.ends_with(letter)
                && !next.is_some_and(letter)
                && !longer
                && !rest.starts_with('0');
            let number = rest[..digits].parse().ok().filter(|_| whole)?;
            Some((start, start + 2 + digits, number))
        })
        .collect()
}
/// Only what separates two entries of a list.
fn continues(between: &str) -> bool {
    between
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '&' | '+' | '/'))
        .all(|word| matches!(word, "" | "and" | "und"))
}
fn only_links(lead: &str) -> bool {
    let lead = lead.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '#' | '('));
    [
        "part of",
        "ref",
        "refs",
        "references",
        "related to",
        "relates to",
        "see",
    ]
    .iter()
    .any(|word| {
        lead.strip_suffix(word)
            .is_some_and(|before| !before.ends_with(char::is_alphanumeric))
    })
}
const REVERTS: [&str; 4] = ["revert", "reverts", "reverted", "reverting"];
fn words(text: &str) -> impl DoubleEndedIterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
}
/// Whether this part of a name starts by saying so, before or after its number.
fn is_revert(part: &str) -> bool {
    words(part)
        .find(|word| *word != "z" && !word.bytes().all(|b| b.is_ascii_digit()))
        .is_some_and(|word| REVERTS.contains(&word))
}
fn after_revert(lead: &str) -> bool {
    words(lead)
        .next_back()
        .is_some_and(|word| REVERTS.contains(&word))
}

// The app and its secrets

#[derive(Deserialize)]
struct Keys {
    pem: Secret,
    webhook_secret: Secret,
}
/// The app that is connected now.
struct Connected {
    id: Id,
    app_id: i64,
    keys: Keys,
}

fn binding(workspace: Id, id: Id, app_id: &str) -> Binding<'_> {
    Binding {
        workspace,
        collection: id,
        object: id,
        name: app_id,
        version: 1,
        r#use: None,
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
fn opened(
    root: &VaultRoot,
    workspace: Id,
    id: Id,
    app_id: i64,
    epoch: i64,
    sealed: Vec<Vec<u8>>,
) -> Result<Secret, ErrorCode> {
    let [salt, wrapping_nonce, wrapped_dek, data_nonce, ciphertext]: [Vec<u8>; 5] =
        sealed.try_into().map_err(|_| Unavailable)?;
    let envelope = Envelope {
        epoch,
        salt,
        wrapping_nonce,
        wrapped_dek,
        data_nonce,
        ciphertext,
    };
    crypto::unseal(
        root,
        &binding(workspace, id, &app_id.to_string()),
        &envelope,
    )
}
type Sealed = (Id, i64, i64, Vec<Vec<u8>>);

async fn connected(app: &App, workspace: Id) -> Result<Option<Connected>, ErrorCode> {
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    let row: Option<Sealed> = sqlx::query_as(
        "SELECT id,app_id,key_epoch,envelope FROM github_apps WHERE workspace_id=$1 AND ended_at IS NULL",
    )
    .bind(workspace)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let Some((id, app_id, epoch, sealed)) = row else {
        return Ok(None);
    };
    let root = app.core.root.as_ref().ok_or(Unavailable)?;
    let keys = opened(root, workspace, id, app_id, epoch, sealed)?;
    let keys = serde_json::from_str(keys.expose()).map_err(|_| Unavailable)?;
    Ok(Some(Connected { id, app_id, keys }))
}
/// Seals the app under the current root, for `--rewrap-root`.
pub(crate) async fn rewrap(
    tx: &mut Tx<'_>,
    workspace: Id,
    old: &VaultRoot,
    new: &VaultRoot,
) -> Result<u64, ErrorCode> {
    let rows: Vec<Sealed> = sqlx::query_as(
        "SELECT id,app_id,key_epoch,envelope FROM github_apps WHERE workspace_id=$1 AND key_epoch=$2 FOR UPDATE",
    )
    .bind(workspace)
    .bind(old.epoch() as i64)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let count = rows.len() as u64;
    for (id, app_id, epoch, sealed) in rows {
        let value = opened(old, workspace, id, app_id, epoch, sealed)?;
        let fresh = crypto::seal(new, &binding(workspace, id, &app_id.to_string()), &value)?;
        sqlx::query(
            "UPDATE github_apps SET key_epoch=$3,envelope=$4 WHERE workspace_id=$1 AND id=$2",
        )
        .bind(workspace)
        .bind(id)
        .bind(fresh.epoch)
        .bind(parts(fresh))
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    }
    Ok(count)
}

/// How the one-time code ended.
pub(crate) enum Exchange {
    /// Its page for choosing repositories is next.
    Connected(String),
    /// Unknown to GitHub: used, made up or older than an hour.
    Expired,
    /// Somebody else was faster. This is the slug of the app that nobody needs now.
    Second(String),
}
/// Trades the code for the app and seals what comes back. The client secret is dropped: nothing
/// here signs people in through GitHub.
pub(crate) async fn exchange(
    app: &App,
    caller: &Caller,
    code: &str,
) -> Result<Exchange, ErrorCode> {
    #[derive(Deserialize)]
    struct Registered {
        id: i64,
        slug: String,
        pem: Secret,
        webhook_secret: Secret,
        owner: Owner,
        #[serde(default)]
        permissions: Value,
    }
    #[derive(Deserialize)]
    struct Owner {
        login: String,
    }
    let root = app.core.root.as_ref().ok_or(Unavailable)?;
    let plain = |s: &str| {
        !s.is_empty()
            && s.len() <= 128
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    };
    if !plain(code) {
        return Ok(Exchange::Expired);
    }
    let path = format!("/app-manifests/{code}/conversions");
    let (status, body) = call(app, "exchange", Method::POST, &path, None, None).await?;
    match status {
        201 => {}
        404 | 422 => return Ok(Exchange::Expired),
        _ => return Err(Unavailable),
    }
    let new: Registered = serde_json::from_slice(&body).map_err(|_| Unavailable)?;
    // Both go into addresses later.
    if new.id <= 0 || !plain(&new.slug) || !plain(&new.owner.login) {
        return Err(Unavailable);
    }
    signing_key(&new.pem)?;
    let keys =
        Zeroizing::new(json!({ "pem": new.pem, "webhook_secret": new.webhook_secret }).to_string());
    let (p, id) = (caller.principal, Id::new_v4());
    let sealed = crypto::seal(
        root,
        &binding(p.workspace, id, &new.id.to_string()),
        &Secret::new(keys.as_str().to_owned())?,
    )?;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    lock(&mut tx, p.workspace).await?;
    let stored = sqlx::query(
        "INSERT INTO github_apps(workspace_id,id,app_id,slug,account,connected_by,key_epoch,envelope,can_comment)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT (workspace_id) WHERE ended_at IS NULL DO NOTHING",
    )
    .bind(p.workspace)
    .bind(id)
    .bind(new.id)
    .bind(&new.slug)
    .bind(&new.owner.login)
    .bind(p.actor)
    .bind(sealed.epoch)
    .bind(parts(sealed))
    .bind(new.permissions["issues"] == "write" && new.permissions["pull_requests"] == "write")
    .execute(&mut *tx)
    .await
    .map_err(db)?
    .rows_affected();
    if stored != 1 {
        return Ok(Exchange::Second(new.slug));
    }
    noted(app, tx, p, "github.connect").await?;
    tracing::info!(target: "security", workspace = %p.workspace, actor = %p.actor, "GitHub app connected");
    Ok(Exchange::Connected(new.slug))
}

/// Everybody reads in the history who connected GitHub and who ended it.
async fn noted(
    app: &App,
    mut tx: Tx<'_>,
    p: zack_core::Principal,
    op: &str,
) -> Result<(), ErrorCode> {
    let (by, on) = (Some(p.connection), [("actor", p.actor)]);
    let hint = crate::oauth::record(&mut tx, p.workspace, p.actor, by, op, &on).await?;
    tx.commit().await.map_err(db)?;
    app.core.publish_hint(hint);
    Ok(())
}
/// Forgets the secrets and ends every binding. The app stays on GitHub until its owner deletes it.
pub(crate) async fn disconnect(app: &App, caller: &Caller) -> Result<(), ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    lock(&mut tx, p.workspace).await?;
    for sql in [
        "UPDATE github_apps SET ended_at=now(),key_epoch=NULL,envelope=NULL WHERE workspace_id=$1 AND ended_at IS NULL",
        "UPDATE github_installations SET state='removed' WHERE workspace_id=$1",
        "UPDATE github_repositories SET gone=true WHERE workspace_id=$1",
    ] {
        sqlx::query(sql)
            .bind(p.workspace)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
    }
    let hint = unbind_gone(&mut tx, p.workspace).await?;
    noted(app, tx, p, "github.disconnect").await?;
    tracing::info!(target: "security", workspace = %p.workspace, actor = %p.actor, "GitHub app disconnected");
    hint.into_iter().for_each(|h| app.core.publish_hint(h));
    Ok(())
}
pub(crate) async fn lock(tx: &mut Tx<'_>, workspace: Id) -> Result<(), ErrorCode> {
    sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE")
        .bind(workspace)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    Ok(())
}
/// Switches off every connector of the repositories the app does not reach any more, or not through
/// the installation it was bound with. One of another app, set up by hand, is none of ours.
async fn unbind_gone(tx: &mut Tx<'_>, workspace: Id) -> Result<Option<Hint>, ErrorCode> {
    let ended: Vec<(Id, i64)> = sqlx::query_as(
        "UPDATE connectors c SET enabled=false,rev=c.rev+1,updated_at=now() FROM github_repositories r
         WHERE c.workspace_id=$1 AND r.workspace_id=$1 AND c.provider='github' AND c.enabled
           AND c.config->>'repo_id'=r.repo_id::text AND (r.gone OR c.config->>'installation_id'<>r.installation_id::text)
           AND EXISTS(SELECT FROM github_installations i WHERE i.workspace_id=$1 AND i.installation_id::text=c.config->>'installation_id')
         RETURNING c.id,c.rev",
    )
    .bind(workspace)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    if ended.is_empty() {
        return Ok(None);
    }
    let rows: Vec<_> = ended
        .iter()
        .map(|(id, rev)| ("connector", *id, *rev))
        .collect();
    advance(tx, workspace, &rows, None).await.map(Some)
}

/// How many repositories stop moving issues when the app is disconnected.
pub(crate) async fn bound(tx: &mut Tx<'_>, workspace: Id) -> Result<i64, ErrorCode> {
    sqlx::query_scalar(
        "SELECT count(*) FROM connectors c JOIN github_repositories r ON r.workspace_id=c.workspace_id
           AND r.repo_id::text=c.config->>'repo_id' AND r.installation_id::text=c.config->>'installation_id'
         WHERE c.workspace_id=$1 AND c.provider='github' AND c.enabled AND c.archived_at IS NULL",
    )
    .bind(workspace)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

// Talking to GitHub

static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    zack_proto::http::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .user_agent("zack-server")
        .build()
        .expect("HTTP client")
});
/// Where people go on GitHub.
pub(crate) fn web(app: &App) -> &str {
    app.config
        .github_url
        .as_deref()
        .unwrap_or("https://github.com")
}
async fn call(
    app: &App,
    what: &'static str,
    method: Method,
    path: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> Result<(u16, Zeroizing<Vec<u8>>), ErrorCode> {
    let base = app
        .config
        .github_api_url
        .as_deref()
        .unwrap_or("https://api.github.com");
    let mut request = HTTP
        .request(method, format!("{base}{path}"))
        .header("accept", "application/vnd.github+json")
        .header("x-github-api-version", "2022-11-28");
    if let Some(token) = bearer {
        request = request.bearer_auth(token);
    }
    if let Some(body) = body {
        request = request.json(&body);
    }
    let answer = async {
        let response = request.send().await?;
        let status = response.status().as_u16();
        Ok::<_, reqwest::Error>((status, response.bytes().await?.to_vec()))
    };
    let (status, body) = answer.await.map_err(|_| {
        tracing::warn!(what, "GitHub did not answer");
        Unavailable
    })?;
    if status >= 400 {
        tracing::warn!(what, status, "GitHub refused");
    }
    Ok((status, Zeroizing::new(body)))
}
/// GitHub hands out PKCS#1. A key somebody converted is PKCS#8.
fn signing_key(pem: &Secret) -> Result<signature::RsaKeyPair, ErrorCode> {
    let text = Zeroizing::new(
        pem.expose()
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with("-----"))
            .collect::<String>(),
    );
    let der = Zeroizing::new(STANDARD.decode(text.as_bytes()).map_err(|_| Unavailable)?);
    signature::RsaKeyPair::from_der(&der)
        .or_else(|_| signature::RsaKeyPair::from_pkcs8(&der))
        .map_err(|_| Unavailable)
}
/// Speaks as the app itself for nine minutes. GitHub allows ten.
fn app_token(connected: &Connected) -> Result<Secret, ErrorCode> {
    let now = Utc::now().timestamp();
    let claims = json!({ "iat": now - 60, "exp": now + 480, "iss": connected.app_id.to_string() });
    let head = b64(br#"{"alg":"RS256","typ":"JWT"}"#);
    let signed = format!("{head}.{}", b64(claims.to_string().as_bytes()));
    let key = signing_key(&connected.keys.pem)?;
    let mut tag = vec![0; key.public().modulus_len()];
    key.sign(
        &signature::RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        signed.as_bytes(),
        &mut tag,
    )
    .map_err(|_| Unavailable)?;
    Secret::new(format!("{signed}.{}", b64(&tag)))
}
/// Speaks for one installation, with less than the app may do: names only.
async fn installation_token(
    app: &App,
    jwt: &Secret,
    installation: i64,
) -> Result<Secret, ErrorCode> {
    grant(
        app,
        jwt,
        installation,
        json!({ "permissions": { "metadata": "read" } }),
    )
    .await
}
async fn grant(
    app: &App,
    jwt: &Secret,
    installation: i64,
    wish: Value,
) -> Result<Secret, ErrorCode> {
    #[derive(Deserialize)]
    struct Granted {
        token: Secret,
    }
    let path = format!("/app/installations/{installation}/access_tokens");
    let (status, body) = call(
        app,
        "installation token",
        Method::POST,
        &path,
        Some(jwt.expose()),
        Some(wish),
    )
    .await?;
    if status != 201 {
        return Err(Unavailable);
    }
    serde_json::from_slice::<Granted>(&body)
        .map(|granted| granted.token)
        .map_err(|_| Unavailable)
}

// Which repositories

/// `owner/name` as it goes into a request path.
fn repository_name(full: &str) -> bool {
    let part = |s: &str| {
        (1..=100).contains(&s.len())
            && !matches!(s, "." | "..")
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    full.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}
struct Installation {
    id: i64,
    account: String,
    /// None while its owner has suspended it. GitHub then answers nothing about it.
    repositories: Option<Vec<(i64, String)>>,
}
enum Seen {
    All(Vec<Installation>),
    /// GitHub does not know the app any more.
    Gone,
    /// GitHub knows it, but not this key.
    Refused,
}
/// More than this and the person has to choose repositories on GitHub.
const PAGES: usize = 20;

async fn look(app: &App, connected: &Connected) -> Result<Seen, ErrorCode> {
    #[derive(Deserialize)]
    struct Installed {
        id: i64,
        account: Option<Account>,
        suspended_at: Option<Value>,
    }
    #[derive(Deserialize)]
    struct Account {
        #[serde(alias = "slug")]
        login: String,
    }
    #[derive(Deserialize)]
    struct Repositories {
        repositories: Vec<Repository>,
    }
    #[derive(Deserialize)]
    struct Repository {
        id: i64,
        full_name: String,
    }
    let jwt = app_token(connected)?;
    let mut found = vec![];
    for page in 1..=PAGES {
        let path = format!("/app/installations?per_page=100&page={page}");
        let (status, body) = call(
            app,
            "installations",
            Method::GET,
            &path,
            Some(jwt.expose()),
            None,
        )
        .await?;
        let list: Vec<Installed> = match status {
            200 => serde_json::from_slice(&body).map_err(|_| Unavailable)?,
            404 => return Ok(Seen::Gone),
            401 => return Ok(Seen::Refused),
            _ => return Err(Unavailable),
        };
        let last = list.len() < 100;
        found.extend(list);
        if last {
            break;
        }
    }
    let mut all = vec![];
    for one in found {
        let account = one.account.map(|a| a.login).unwrap_or_default();
        if one.suspended_at.is_some_and(|at| !at.is_null()) {
            all.push(Installation {
                id: one.id,
                account,
                repositories: None,
            });
            continue;
        }
        let token = installation_token(app, &jwt, one.id).await?;
        let mut repositories = vec![];
        for page in 1.. {
            // Half a list would switch off what is missing from it.
            if page > PAGES {
                return Err(Unavailable);
            }
            let path = format!("/installation/repositories?per_page=100&page={page}");
            let (status, body) = call(
                app,
                "repositories",
                Method::GET,
                &path,
                Some(token.expose()),
                None,
            )
            .await?;
            if status != 200 {
                return Err(Unavailable);
            }
            let list: Repositories = serde_json::from_slice(&body).map_err(|_| Unavailable)?;
            let last = list.repositories.len() < 100;
            let named = list.repositories.into_iter().map(|r| (r.id, r.full_name));
            repositories.extend(named.filter(|(_, name)| repository_name(name)));
            if last {
                break;
            }
        }
        all.push(Installation {
            id: one.id,
            account,
            repositories: Some(repositories),
        });
    }
    Ok(Seen::All(all))
}

/// Asks GitHub which repositories the app reaches and stores the answer. Events about that only
/// say that something changed, so their order does not matter and no address can claim anything.
pub(crate) async fn refresh(app: &App, workspace: Id) -> Result<(), ErrorCode> {
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    let turn: Option<i64> = sqlx::query_scalar(
        "UPDATE github_apps SET lookups=lookups+1 WHERE workspace_id=$1 AND ended_at IS NULL RETURNING lookups",
    )
    .bind(workspace)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    tx.commit().await.map_err(db)?;
    let (Some(turn), Some(connected)) = (turn, connected(app, workspace).await?) else {
        return Ok(());
    };
    let (seen, trouble) = match look(app, &connected).await? {
        Seen::All(seen) => (seen, None),
        Seen::Gone => (vec![], Some("gone")),
        Seen::Refused => {
            let mut tx = app.scoped(workspace, Id::nil()).await?;
            sqlx::query("UPDATE github_apps SET trouble='refused' WHERE workspace_id=$1 AND id=$2")
                .bind(workspace)
                .bind(connected.id)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            return tx.commit().await.map_err(db);
        }
    };
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    lock(&mut tx, workspace).await?;
    let current = sqlx::query(
        "UPDATE github_apps SET trouble=$4 WHERE workspace_id=$1 AND id=$2 AND lookups=$3 AND ended_at IS NULL",
    )
    .bind(workspace)
    .bind(connected.id)
    .bind(turn)
    .bind(trouble)
    .execute(&mut *tx)
    .await
    .map_err(db)?
    .rows_affected();
    if current != 1 {
        // Somebody asked later and stores a newer answer.
        return Ok(());
    }
    let ids: Vec<i64> = seen.iter().map(|i| i.id).collect();
    sqlx::query("UPDATE github_installations SET state='removed' WHERE workspace_id=$1 AND installation_id<>ALL($2)")
        .bind(workspace)
        .bind(&ids)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let mut reached = vec![];
    for one in &seen {
        sqlx::query(
            "INSERT INTO github_installations(workspace_id,installation_id,account,state) VALUES($1,$2,$3,$4)
             ON CONFLICT (workspace_id,installation_id) DO UPDATE SET account=excluded.account,state=excluded.state",
        )
        .bind(workspace)
        .bind(one.id)
        .bind(&one.account)
        .bind(if one.repositories.is_some() { "active" } else { "suspended" })
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let (repos, names): (Vec<i64>, Vec<&str>) = one
            .repositories
            .iter()
            .flatten()
            .map(|(id, name)| (*id, name.as_str()))
            .unzip();
        sqlx::query(
            "INSERT INTO github_repositories(workspace_id,repo_id,installation_id,full_name)
             SELECT $1,r.id,$2,min(r.name) FROM unnest($3::bigint[],$4::text[]) r(id,name) GROUP BY r.id
             ON CONFLICT (workspace_id,repo_id) DO UPDATE SET installation_id=excluded.installation_id,
               full_name=excluded.full_name,gone=false",
        )
        .bind(workspace)
        .bind(one.id)
        .bind(&repos)
        .bind(names)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        reached.extend(repos);
    }
    // A suspended installation keeps its choices. GitHub sends nothing until it is back.
    sqlx::query(
        "UPDATE github_repositories r SET gone=true WHERE workspace_id=$1 AND repo_id<>ALL($2) AND NOT EXISTS(
           SELECT FROM github_installations i WHERE i.workspace_id=$1 AND i.installation_id=r.installation_id AND i.state='suspended')",
    )
    .bind(workspace)
    .bind(reached)
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    let hint = unbind_gone(&mut tx, workspace).await?;
    tx.commit().await.map_err(db)?;
    hint.into_iter().for_each(|h| app.core.publish_hint(h));
    Ok(())
}
/// Takes away what a signed event says is gone, for the moment GitHub does not answer. Whatever
/// the event adds has to wait for `refresh`.
async fn shrink(app: &App, workspace: Id, event: &GithubEvent) -> Result<bool, ErrorCode> {
    let Some(installation) = &event.installation else {
        return Ok(false);
    };
    let whole = event.action == "deleted";
    let lost: Vec<i64> = event.repositories_removed.iter().map(|r| r.id).collect();
    if !whole && lost.is_empty() {
        return Ok(false);
    }
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    lock(&mut tx, workspace).await?;
    sqlx::query(
        "UPDATE github_repositories SET gone=true WHERE workspace_id=$1 AND installation_id=$2 AND ($3 OR repo_id=ANY($4))",
    )
    .bind(workspace)
    .bind(installation.id)
    .bind(whole)
    .bind(lost)
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    let hint = unbind_gone(&mut tx, workspace).await?;
    tx.commit().await.map_err(db)?;
    hint.into_iter().for_each(|h| app.core.publish_hint(h));
    Ok(true)
}

/// A repository the app reaches, as an admin sees it.
pub(crate) struct Repository {
    pub id: i64,
    pub name: String,
    installation: i64,
    connector: Option<Id>,
    /// Zero without a connector, as `connector.save` expects it.
    pub rev: i64,
    config: Option<Config>,
    pub project: Option<Id>,
    /// The person whose rights the changes used is gone, or took them back.
    pub orphaned: bool,
    pub comments: bool,
}
/// Bound ones first, then by name.
pub(crate) async fn repositories(
    tx: &mut Tx<'_>,
    workspace: Id,
) -> Result<Vec<Repository>, ErrorCode> {
    let rows = sqlx::query(
        "SELECT r.repo_id,r.full_name,r.installation_id,c.id,coalesce(c.rev,0) AS rev,c.config,coalesce(r.comments_rev=c.rev AND r.connector_id=c.id,false) AS comments,
            coalesce(c.enabled AND c.config->>'installation_id'=r.installation_id::text,false) AS bound,r.connection_id,
            n.id IS NOT NULL AND a.enabled AND a.archived_at IS NULL AS kept
         FROM github_repositories r
         JOIN github_installations i ON i.workspace_id=r.workspace_id AND i.installation_id=r.installation_id AND i.state='active'
         LEFT JOIN LATERAL (SELECT * FROM connectors c WHERE c.workspace_id=r.workspace_id AND c.provider='github'
             AND c.archived_at IS NULL AND c.config->>'repo_id'=r.repo_id::text
           ORDER BY c.enabled DESC,c.id IS NOT DISTINCT FROM r.connector_id DESC,c.updated_at DESC,c.id LIMIT 1) c ON true
         LEFT JOIN connections n ON n.workspace_id=r.workspace_id AND n.id=r.connection_id
           AND n.revoked_at IS NULL AND n.archived_at IS NULL AND r.connector_id=c.id
         LEFT JOIN actors a ON a.workspace_id=n.workspace_id AND a.id=n.actor_id
         WHERE r.workspace_id=$1 AND NOT r.gone ORDER BY bound DESC,lower(r.full_name),r.repo_id",
    )
    .bind(workspace)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    Ok(rows
        .iter()
        .map(|row| {
            let config: Option<Config> = row
                .get::<Option<Value>, _>("config")
                .and_then(|c| serde_json::from_value(c).ok());
            let bound = row.get::<bool, _>("bound");
            let project = match &config {
                Some(Config::Github { project, .. }) if bound => Some(*project),
                _ => None,
            };
            Repository {
                id: row.get("repo_id"),
                name: row.get("full_name"),
                installation: row.get("installation_id"),
                connector: row.get("id"),
                rev: row.get("rev"),
                config,
                project,
                comments: row.get("comments"),
                orphaned: bound && row.get::<Option<bool>, _>("kept") != Some(true),
            }
        })
        .collect())
}
/// Binds a repository to a project, or takes it back. `connector.save` decides whether this person
/// may, checks the revision they saw and writes the history. All of it happens in the transaction
/// of the caller, which holds the workspace lock and read `repo` under it: whoever comes too late
/// leaves nothing behind.
pub(crate) async fn bind(
    app: &App,
    tx: &mut Tx<'_>,
    caller: &Caller,
    repo: &Repository,
    project: Option<Id>,
    seen: i64,
) -> Result<Option<Hint>, ErrorCode> {
    let p = caller.principal;
    if repo.rev != seen {
        return Err(StaleRevision);
    }
    let (before, open, merge) = match &repo.config {
        Some(Config::Github {
            project,
            on_open,
            on_merge,
            ..
        }) => (Some(*project), *on_open, *on_merge),
        _ => (None, None, None),
    };
    let Some(target) = project.or(before) else {
        return Ok(None);
    };
    // What somebody configured through the operation stays, as long as it configures anything.
    let (open, merge) = match (open, merge) {
        (None, None) => (Some(Status::InProgress), Some(Status::Done)),
        kept => kept,
    };
    let connector = repo.connector.unwrap_or_else(Id::new_v4);
    if project.is_some() {
        let connection: Option<Id> = sqlx::query_scalar(
            "SELECT id FROM connections WHERE workspace_id=$1 AND actor_id=$2 AND client_id=$3
               AND scopes='{read,write}' AND revoked_at IS NULL AND archived_at IS NULL ORDER BY created_at LIMIT 1",
        )
        .bind(p.workspace)
        .bind(p.actor)
        .bind(CLIENT)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?;
        let connection = match connection {
            Some(id) => id,
            None => sqlx::query_scalar(
                "INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key,scopes)
                 VALUES($1,$2,'GitHub',$3,'','{read,write}') RETURNING id",
            )
            .bind(p.workspace)
            .bind(p.actor)
            .bind(CLIENT)
            .fetch_one(&mut **tx)
            .await
            .map_err(db)?,
        };
        sqlx::query(
            "UPDATE github_repositories SET connector_id=$3,actor_id=$4,connection_id=$5,comments_rev=NULL
             WHERE workspace_id=$1 AND repo_id=$2",
        )
        .bind(p.workspace)
        .bind(repo.id)
        .bind(connector)
        .bind(p.actor)
        .bind(connection)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    }
    let input = Input::ConnectorSave(Box::new(ConnectorSaveInput {
        id: connector,
        expected: Rev::new(seen)?,
        provider: Provider::Github,
        config: Config::Github {
            installation_id: repo.installation.to_string(),
            repo_id: repo.id.to_string(),
            project: target,
            on_open: open,
            on_merge: merge,
        },
        enabled: project.is_some(),
    }));
    let op = operation(input.name()).ok_or(Unavailable)?;
    if !caller.permits(op) || !caller.may_send(&input) {
        return Err(Forbidden);
    }
    let envelope = zack_core::Envelope {
        input,
        idempotency_key: Some(format!("page:{}", Id::new_v4())),
    };
    Ok(app.core.within(tx, p, envelope).await?.1)
}

// Deliveries

/// Every signed delivery gets the same answer. Whether a repository is bound, an issue is private
/// or an author is a stranger stays in Zack.
async fn hook(
    State(app): AppRef,
    Path(workspace): Path<String>,
    request: Request,
) -> Result<Response, Problem> {
    let (parts, body) = read(request).await?;
    let refused = || Problem::new(Unauthenticated, "The webhook signature does not match.");
    let workspace: Id = workspace.parse().map_err(|_| refused())?;
    let connected = connected(&app, workspace).await?.ok_or_else(refused)?;
    let secret = connected.keys.webhook_secret.expose();
    let signature = text(&parts.headers, "x-hub-signature-256");
    if !webhooks::signed(secret, &[&body], signature, "sha256=") {
        return Err(refused());
    }
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    sqlx::query("UPDATE github_apps SET last_event_at=now() WHERE workspace_id=$1 AND id=$2")
        .bind(workspace)
        .bind(connected.id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    tx.commit().await.map_err(db)?;
    let kind = text(&parts.headers, "x-github-event").unwrap_or_default();
    let changed = matches!(
        kind,
        "installation" | "installation_repositories" | "repository"
    );
    if matches!(
        kind,
        "create" | "check_run" | "pull_request_review" | "issue_comment"
    ) {
        let delivery = webhooks::delivery_id(text(&parts.headers, "x-github-delivery"))?;
        activity::receive(&app, workspace, &connected, kind, delivery, &body).await?;
    } else if changed || kind == "pull_request" {
        let delivery = webhooks::delivery_id(text(&parts.headers, "x-github-delivery"))?;
        let event = webhooks::github_event(&body)?;
        if changed {
            if refresh(&app, workspace).await.is_err() && !shrink(&app, workspace, &event).await? {
                return Err(Unavailable.into());
            }
        } else {
            pull_request(&app, workspace, &connected, delivery, &body, event).await?;
        }
    }
    Ok(webhooks::status("accepted"))
}
async fn pull_request(
    app: &App,
    workspace: Id,
    connected: &Connected,
    delivery: &str,
    body: &[u8],
    event: GithubEvent,
) -> Result<(), Problem> {
    let (Some(installation), Some(repository), Some(pull)) =
        (&event.installation, &event.repository, &event.pull_request)
    else {
        return Ok(());
    };
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    let found: Option<(String, Id, Value, bool)> = sqlx::query_as(
        "SELECT r.full_name,c.id,c.config,EXISTS(SELECT FROM github_pulls g
           WHERE g.workspace_id=r.workspace_id AND g.repo_id=r.repo_id AND g.number=$4) FROM github_repositories r
         JOIN github_installations i ON i.workspace_id=r.workspace_id AND i.installation_id=r.installation_id AND i.state='active'
         JOIN connectors c ON c.workspace_id=r.workspace_id AND c.id=r.connector_id AND c.enabled AND c.archived_at IS NULL
           AND c.config->>'repo_id'=r.repo_id::text AND c.config->>'installation_id'=r.installation_id::text
         WHERE r.workspace_id=$1 AND r.repo_id=$2 AND r.installation_id=$3 AND NOT r.gone",
    )
    .bind(workspace)
    .bind(repository.id)
    .bind(installation.id)
    .bind(i64::from(pull.number))
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let Some((mut name, connector, config, known)) = found else {
        return Ok(());
    };
    let named = known
        || !issue_keys::read(
            &mut tx,
            workspace,
            connector,
            &pull.head.branch,
            &pull.title,
        )
        .await?
        .is_empty();
    drop(tx);
    // The id is the repository. Its name follows whatever GitHub calls it now.
    if let Some(now) = event_name(&event).filter(|now| *now != name) {
        now.clone_into(&mut name);
        let mut tx = app.scoped(workspace, Id::nil()).await?;
        sqlx::query(
            "UPDATE github_repositories SET full_name=$3 WHERE workspace_id=$1 AND repo_id=$2",
        )
        .bind(workspace)
        .bind(repository.id)
        .bind(&name)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;
    }
    let inside = pull.head.repo.as_ref().map(|r| r.id) == Some(repository.id);
    let trusted = named && inside && belongs(app, connected, installation.id, &name, pull).await?;
    let names = if trusted {
        webhooks::Names::Read
    } else {
        webhooks::Names::Distrusted
    };
    let receipt = webhooks::receive(
        app,
        "pull_request",
        delivery,
        body,
        &event,
        vec![(workspace, connector, config)],
        names,
    )
    .await?;
    if receipt.new_head {
        // The delivery is committed. A failed scan must not replay the transition.
        let scan = activity::load_checks(
            app,
            workspace,
            connected,
            repository.id,
            installation.id,
            &pull.head.sha,
        );
        if !matches!(
            tokio::time::timeout(Duration::from_secs(4), scan).await,
            Ok(Ok(()))
        ) {
            tracing::warn!(workspace=%workspace, repo=repository.id, "GitHub checks unavailable");
        }
    }
    Ok(())
}
fn event_name(event: &GithubEvent) -> Option<&str> {
    let name = event.repository.as_ref()?.full_name.as_deref()?;
    repository_name(name).then_some(name)
}
/// Whether the author is a member or collaborator. The payload calls people whose membership is
/// not public `CONTRIBUTOR` or `NONE`, so GitHub is asked about everybody it does not vouch for.
/// Its documentation is not clear about which accounts it answers with the right to read metadata.
async fn belongs(
    app: &App,
    connected: &Connected,
    installation: i64,
    repository: &str,
    pull: &PullRequest,
) -> Result<bool, ErrorCode> {
    // Only called after checking that the head repository is the bound repository.
    if pull.user.as_ref().is_some_and(|user| user.kind == "Bot")
        || matches!(
            pull.author_association.as_str(),
            "OWNER" | "MEMBER" | "COLLABORATOR"
        )
    {
        return Ok(true);
    }
    let login = pull.user.as_ref().map_or("", |u| u.login.as_str());
    collaborator(app, connected, installation, repository, login).await
}
async fn collaborator(
    app: &App,
    connected: &Connected,
    installation: i64,
    repository: &str,
    login: &str,
) -> Result<bool, ErrorCode> {
    let valid = (1..=39).contains(&login.len())
        && login
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
    if !valid {
        return Ok(false);
    }
    let ask = async {
        let jwt = app_token(connected)?;
        let token = installation_token(app, &jwt, installation).await?;
        let path = format!("/repos/{repository}/collaborators/{login}");
        let bearer = Some(token.expose());
        call(app, "collaborator", Method::GET, &path, bearer, None).await
    };
    // GitHub waits ten seconds for the whole answer.
    let (status, _) = tokio::time::timeout(Duration::from_secs(6), ask)
        .await
        .map_err(|_| Unavailable)??;
    match status {
        204 => Ok(true),
        // 403: this app may not ask about them. Not known as a member then, and asking again would
        // not change that.
        403 | 404 => Ok(false),
        _ => Err(Unavailable),
    }
}

/// A link that came off.
pub(crate) struct Off {
    pub id: Id,
    pub rev: i64,
    pub issue: Id,
}
/// What new words in a name took back. Both count as closed for their issue.
#[derive(Default)]
pub(crate) struct Taken {
    /// Links whose number is gone.
    pub off: Vec<Off>,
    /// Link and issue of those that a merge would not finish any more.
    pub released: Vec<(Id, Id)>,
}
/// Hangs a pull request onto the issues it names, and off those it does not name any more. Links
/// that are new, or that a merge finishes only now, have reported nothing yet, so the caller finds
/// them moved. Holds the workspace lock from here on.
pub(crate) async fn attach(
    tx: &mut Tx<'_>,
    workspace: Id,
    connector: Id,
    repository: i64,
    action: &str,
    pull: &PullRequest,
) -> Result<Taken, ErrorCode> {
    lock(tx, workspace).await?;
    let merging = pull.merged && action == "closed";
    // A merge is final: whoever edits an old title later moves nothing.
    if pull.merged && !merging {
        return Ok(Taken::default());
    }
    let newest = sqlx::query(
        "INSERT INTO github_pulls(workspace_id,repo_id,number,reported_at,merged) VALUES($1,$2,$3,$4,$5)
         ON CONFLICT (workspace_id,repo_id,number) DO UPDATE SET reported_at=excluded.reported_at,merged=excluded.merged
         WHERE NOT github_pulls.merged AND (excluded.merged OR github_pulls.reported_at<=excluded.reported_at)",
    )
    .bind(workspace)
    .bind(repository)
    .bind(i64::from(pull.number))
    .bind(pull.updated_at)
    .bind(merging)
    .execute(&mut **tx)
    .await
    .map_err(db)?
    .rows_affected()
        == 1;
    if !newest || pull.state != "open" && !merging {
        return Ok(Taken::default());
    }
    let named = issue_keys::read(tx, workspace, connector, &pull.head.branch, &pull.title).await?;
    let (numbers, finishes): (Vec<i64>, Vec<bool>) = named
        .iter()
        .map(|(number, finishes)| (i64::from(*number), *finishes))
        .unzip();
    let finished: Vec<(Id, Id, i64)> = sqlx::query_as(
        "SELECT l.id,l.issue_id,i.number FROM pr_links l JOIN issues i ON i.workspace_id=l.workspace_id AND i.id=l.issue_id
         WHERE l.workspace_id=$1 AND l.connector_id=$2 AND l.repo_id=$3 AND l.pr_number=$4 AND l.by_name AND l.closes
           AND l.archived_at IS NULL",
    )
    .bind(workspace)
    .bind(connector)
    .bind(repository.to_string())
    .bind(i64::from(pull.number))
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let released = finished
        .into_iter()
        .filter(|(.., number)| {
            let now = u32::try_from(*number).ok().and_then(|n| named.get(&n));
            !merging && now == Some(&false)
        })
        .map(|(link, issue, _)| (link, issue))
        .collect();
    sqlx::query(
        "INSERT INTO pr_links(workspace_id,connector_id,repo_id,pr_number,issue_id,state,url,head_sha,
            provider_updated_at,by_name,closes,attached_seq)
         SELECT $1,$2,$3,$4,i.id,'open',$5,'',to_timestamp(0),true,n.closes,w.sync_seq
         FROM unnest($6::bigint[],$7::boolean[]) n(number,closes)
         JOIN workspaces w ON w.id=$1
         JOIN connectors c ON c.workspace_id=$1 AND c.id=$2
         JOIN issues i ON i.workspace_id=$1 AND i.number=n.number AND i.project_id::text=c.config->>'project'
           AND i.scope='workspace' AND i.archived_at IS NULL
         ON CONFLICT (workspace_id,connector_id,repo_id,pr_number,issue_id) DO UPDATE SET
           (closes,archived_at,state,head_sha,provider_updated_at,attached_seq)=(SELECT excluded.closes,NULL::timestamptz,
             CASE WHEN fresh THEN 'open' ELSE pr_links.state END,CASE WHEN fresh THEN '' ELSE pr_links.head_sha END,
             CASE WHEN fresh THEN to_timestamp(0) ELSE pr_links.provider_updated_at END,
             CASE WHEN fresh THEN excluded.attached_seq ELSE pr_links.attached_seq END
             FROM (SELECT pr_links.archived_at IS NOT NULL OR excluded.closes AND NOT pr_links.closes AS fresh) x)
         WHERE pr_links.by_name",
    )
    .bind(workspace)
    .bind(connector)
    .bind(repository.to_string())
    .bind(i64::from(pull.number))
    .bind(&pull.html_url)
    .bind(&numbers)
    .bind(finishes)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    let off: Vec<(Id, i64, Id)> = sqlx::query_as(
        "UPDATE pr_links l SET archived_at=now(),rev=l.rev+1,updated_at=clock_timestamp() FROM issues i
         WHERE l.workspace_id=$1 AND l.connector_id=$2 AND l.repo_id=$3 AND l.pr_number=$4 AND l.by_name
           AND l.archived_at IS NULL AND i.workspace_id=$1 AND i.id=l.issue_id AND i.number<>ALL($5)
         RETURNING l.id,l.rev,l.issue_id",
    )
    .bind(workspace)
    .bind(connector)
    .bind(repository.to_string())
    .bind(i64::from(pull.number))
    .bind(numbers)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let off = off
        .into_iter()
        .map(|(id, rev, issue)| Off { id, rev, issue })
        .collect();
    Ok(Taken { off, released })
}
/// Tells every replica about links that changed and links that came off.
pub(crate) async fn announce(
    tx: &mut Tx<'_>,
    workspace: Id,
    changed: &[(Id, i64)],
    removed: &[Off],
) -> Result<Option<Hint>, ErrorCode> {
    if changed.is_empty() && removed.is_empty() {
        return Ok(None);
    }
    let changed: Vec<_> = changed
        .iter()
        .map(|(id, rev)| ("pr_link", *id, *rev))
        .collect();
    let removed: Vec<_> = removed.iter().map(|l| ("pr_link", l.id, l.rev)).collect();
    advance_with(tx, workspace, &changed, &removed, None)
        .await
        .map(Some)
}

/// What a pull request does to an issue it names.
pub(crate) struct Move {
    pub status: Status,
    pub expected: Rev,
    pub actor: Id,
    pub connection: Id,
}
/// `on` is the state that asks: `open`, `merged`, `closed`, `unnamed` once the number left the
/// title, or `released` once the title only links it. None means nothing was asked for, an error is
/// why it does not happen. This runs when the delivery arrives and again right before the change,
/// each time under the workspace lock.
pub(crate) async fn decide(
    tx: &mut Tx<'_>,
    workspace: Id,
    connector: Id,
    link: Id,
    on: &str,
) -> Result<Option<Result<Move, &'static str>>, ErrorCode> {
    let row = sqlx::query(
        "SELECT i.id AS issue,i.rev,i.status,i.review_required,i.scope='workspace' AS shared,i.archived_at IS NULL AS live,
            coalesce(c.config->>'project'=i.project_id::text,false) AS same_project,c.config,
            c.enabled AND c.archived_at IS NULL AS enabled,l.closes,l.state,l.archived_at IS NULL AS linked,
            r.actor_id,r.connection_id,NOT r.gone AND n.state='active' AS reached,
            coalesce(l.attached_seq,0) AS attached_seq,
            EXISTS(SELECT FROM pr_links o WHERE o.workspace_id=$1 AND o.issue_id=l.issue_id AND o.id<>l.id
              AND o.archived_at IS NULL AND o.state='open' AND (o.closes OR NOT o.by_name)) AS another
         FROM pr_links l JOIN issues i ON i.workspace_id=l.workspace_id AND i.id=l.issue_id
         JOIN connectors c ON c.workspace_id=l.workspace_id AND c.id=l.connector_id
         JOIN github_repositories r ON r.workspace_id=l.workspace_id AND r.connector_id=c.id AND r.repo_id::text=l.repo_id
         JOIN github_installations n ON n.workspace_id=r.workspace_id AND n.installation_id=r.installation_id
         WHERE l.workspace_id=$1 AND l.id=$2 AND l.connector_id=$3 AND l.by_name",
    )
    .bind(workspace)
    .bind(link)
    .bind(connector)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let Some(row) = row else {
        return Ok(Some(Err("connector_changed")));
    };
    let configured = |name: &str| Status::deserialize(&row.get::<Value, _>("config")[name]).ok();
    let wanted = match on {
        "merged" => configured("on_merge"),
        // Closing takes back what opening did.
        _ => configured("on_open"),
    };
    let closes: bool = row.get("closes");
    let (Some(wanted), true) = (wanted, closes || on == "released") else {
        return Ok(None);
    };
    let flag = |name: &str| row.get::<bool, _>(name);
    let current: Status =
        serde_json::from_value(row.get::<&str, _>("status").into()).map_err(|_| Unavailable)?;
    let stands = match on {
        "unnamed" => !flag("linked"),
        "released" => flag("linked") && !closes,
        _ => flag("linked") && row.get::<&str, _>("state") == on,
    };
    let stop = |reason| Ok(Some(Err(reason)));
    for (fine, reason) in [
        (stands, "superseded"),
        (flag("enabled"), "connector_disabled"),
        (flag("reached"), "repository_not_reached"),
        (flag("live"), "issue_archived"),
        (flag("shared"), "issue_private"),
        (flag("same_project"), "project_changed"),
    ] {
        if !fine {
            return stop(reason);
        }
    }
    let (by_hand, last_ours): (bool, bool) = sqlx::query_as(
        // Our own order of events decides who came later, never the clock of GitHub.
        "SELECT coalesce(bool_or(NOT ours AND sync_seq>$3),false),
            coalesce((array_agg(ours ORDER BY sync_seq DESC,id DESC))[1],false)
         FROM (SELECT e.id,e.sync_seq,coalesce(c.client_id=$4,false) AS ours FROM audit_events e
           LEFT JOIN connections c ON c.workspace_id=e.workspace_id AND c.id=e.connection_id
           WHERE e.workspace_id=$1 AND e.subjects @> ARRAY['issue:'||$2::text] AND EXISTS(
             SELECT FROM jsonb_array_elements(e.safe_changes) x
             WHERE x->>'subject'='issue:'||$2::text AND x->>'field'='status' AND x ? 'before')) moves",
    )
    .bind(workspace)
    .bind(row.get::<Id, _>("issue").to_string())
    .bind(row.get::<i64, _>("attached_seq"))
    .bind(CLIENT)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let status = if matches!(on, "open" | "merged") {
        let target = if wanted == Status::Done && flag("review_required") {
            // A merge is not the review that this issue waits for.
            Status::InReview
        } else {
            wanted
        };
        if matches!(current, Status::Done | Status::Canceled) {
            return stop("issue_closed");
        }
        // The order of the statuses is the order of the work.
        if target <= current {
            return stop("unchanged");
        }
        if by_hand {
            return stop("changed_by_hand");
        }
        target
    } else {
        if current != wanted || !last_ours || current <= Status::Todo {
            return stop("not_moved_by_github");
        }
        if flag("another") {
            return stop("another_pull_request");
        }
        Status::Todo
    };
    let (actor, connection) = (row.get("actor_id"), row.get("connection_id"));
    if let Some(reason) = webhooks::source_ended(tx, workspace, actor, connection).await? {
        return stop(reason);
    }
    Ok(Some(Ok(Move {
        status,
        expected: Rev::new(row.get("rev"))?,
        actor,
        connection,
    })))
}
/// The sentence the history keeps. The change itself is recorded for the person whose rights it
/// used, so this is where it says that nobody pressed anything.
pub(crate) fn sentence(status: Status, on: &str, number: u64) -> String {
    let to = match status {
        Status::Triage => "Triage",
        Status::Backlog => "Backlog",
        Status::Todo => "Todo",
        Status::InProgress => "In progress",
        Status::InReview => "In review",
        Status::Done => "Done",
        Status::Canceled => "Canceled",
    };
    match on {
        "open" => format!("GitHub moved it to {to}, #{number} was opened"),
        "merged" => format!("GitHub moved it to {to}, #{number} was merged"),
        "closed" => format!("GitHub moved it back to {to}, #{number} was closed"),
        "released" => format!("GitHub moved it back to {to}, #{number} no longer closes it"),
        _ => format!("GitHub moved it back to {to}, #{number} no longer names it"),
    }
}

/// GitHub requires Contents read for branch creation notifications. No file is fetched.
pub(crate) fn manifest(app: &App, workspace: Id, slug: &str, comments: bool) -> Value {
    let origin = &app.core.public_origin;
    // GitHub allows 34 characters, and no name twice in the world.
    let name: String = format!("Zack for {slug}").chars().take(34).collect();
    json!({
        "name": name.trim_end_matches(['-', ' ']),
        "url": origin,
        "description": t!("github.manifest"),
        "public": false,
        "hook_attributes": { "url": format!("{origin}{HOOK}/{workspace}"), "active": true },
        "redirect_url": format!("{origin}{CALLBACK}"),
        "setup_url": format!("{origin}{SETUP}"),
        "setup_on_update": true,
        "default_permissions": { "metadata": "read", "pull_requests": if comments {"write"} else {"read"}, "contents":"read", "checks":"read", "issues": if comments {"write"} else {"read"} },
        "default_events": ["pull_request", "repository", "create", "check_run", "pull_request_review", "issue_comment"],
    })
}
