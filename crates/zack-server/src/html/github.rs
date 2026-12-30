//! One button that connects GitHub, then one line per repository. For admins only.
use super::*;
use crate::github::{self, Exchange, exchange_data};
use std::collections::HashMap;

const PATH: &str = "/github";
/// Rows and their project menus. The rest of the page is far below what is left.
const STYLE: &str = include_str!("github.css");
const LIST: usize = CARD - STYLE.len() - 3_600;

/// The signed-in person, if they are an admin.
async fn admin(app: &App, parts: &Parts) -> Result<Result<Caller, Response>, ErrorCode> {
    Ok(match person(app, parts).await? {
        None => Err(notice(
            401,
            t!("github.signin_title"),
            t!("github.signin_body"),
        )),
        Some(caller) if !caller.admin => Err(notice(403, "GitHub", t!("github.admins"))),
        Some(caller) => Ok(caller),
    })
}
fn front() -> SignIn<'static> {
    SignIn {
        path: PATH,
        intro: Words(|| intro(t!("github.connect"), t!("github.sign_in"))),
        front: false,
        kept: String::new(),
    }
}
/// The state that GitHub hands back. It names this person on this browser session.
fn state_holder(caller: &Caller) -> String {
    let p = caller.principal;
    format!("{}/{}", p.actor, p.connection)
}

pub(crate) async fn show(State(app): AppRef, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(front().show(&app, &parts, 200, None));
        };
        if !caller.admin {
            return Ok(notice(403, "GitHub", t!("github.admins")));
        }
        let query = Look::read(&parts);
        overview(&app, &caller, &query, 200, None).await
    };
    run.await.unwrap_or_else(failed)
}

/// What the address may say.
#[derive(Default)]
struct Look {
    /// The answer to the question where the repositories are, as somebody typed it.
    organization: Option<String>,
    /// Asks before it disconnects.
    disconnect: bool,
    comments: bool,
    /// Where the list starts.
    from: usize,
}
impl Look {
    fn read(parts: &Parts) -> Self {
        let value = |name: &str| {
            let query = parts.uri.query()?;
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
        };
        Self {
            organization: value("organization").map(str::to_owned),
            comments: value("comments") == Some("1"),
            disconnect: value("ask") == Some("disconnect"),
            from: value("from").and_then(|n| n.parse().ok()).unwrap_or(0),
        }
    }
}
/// A name that GitHub allows, so it cannot leave the address it goes into.
fn organization_name(name: &str) -> bool {
    (1..=39).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

async fn overview(
    app: &App,
    caller: &Caller,
    look: &Look,
    status: u16,
    message: Option<&str>,
) -> Result<Response, ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let row = sqlx::query(
        "SELECT g.slug,g.account,g.trouble,g.can_comment,w.name AS by,
            to_char(g.last_event_at AT TIME ZONE me.slack_zone,CASE WHEN (g.last_event_at AT TIME ZONE me.slack_zone)::date
              =(now() AT TIME ZONE me.slack_zone)::date THEN 'HH24:MI' ELSE 'Mon FMDD HH24:MI' END)
              ||CASE me.slack_zone WHEN 'UTC' THEN ' UTC' ELSE '' END AS last,
            (SELECT state FROM github_installations i WHERE i.workspace_id=g.workspace_id AND i.state<>'removed'
              ORDER BY i.state LIMIT 1) AS installed
         FROM github_apps g JOIN actors w ON w.workspace_id=g.workspace_id AND w.id=g.connected_by
         JOIN actors me ON me.workspace_id=g.workspace_id AND me.id=$2
         WHERE g.workspace_id=$1 AND g.ended_at IS NULL",
    )
    .bind(p.workspace)
    .bind(p.actor)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let body = match row {
        None => {
            drop(tx);
            let name = workspace_name(app, caller).await?;
            offer(app, caller, look, &name)
        }
        Some(_) if look.disconnect => {
            let bound = github::bound(&mut tx, p.workspace).await?;
            question(app, caller, bound)
        }
        Some(row) => connected(app, caller, look, &row, &mut tx).await?,
    };
    let body = format!(
        r#"<article class="card">{}{body}{BACK}</article>"#,
        note(message)
    );
    // Keep the extra CSS off every other page. They each have a fixed byte budget.
    let mut reply = document(
        status,
        "GitHub",
        "",
        &format!("<style>{STYLE}</style>"),
        &body,
    );
    let hash = STANDARD.encode(sha256(STYLE.as_bytes()));
    // The one form that leaves this server goes to GitHub.
    const FORM_ACTION: &str = "form-action 'self'";
    let policy = text(reply.headers(), "content-security-policy")
        .unwrap_or_default()
        .replace("style-src ", &format!("style-src 'sha256-{hash}' "))
        .replace(FORM_ACTION, &format!("{FORM_ACTION} {}", github::web(app)))
        .parse()
        .map_err(|_| ErrorCode::Unavailable)?;
    reply
        .headers_mut()
        .insert(header::CONTENT_SECURITY_POLICY, policy);
    Ok(reply)
}

const INTRO: Words = Words(|| intro(t!("github.connect"), t!("github.intro")));

/// Asks where the repositories are before anything is created: the app belongs to that account
/// for good, and only it can install it.
fn offer(app: &App, caller: &Caller, look: &Look, workspace: &str) -> String {
    // GitHub has to reach this server, and its keys have to be sealed with something.
    let blocked = if app.core.root.is_none() {
        Some(t!("github.missing_vault"))
    } else if !app.secure() && app.config.github_url.is_none() {
        Some(t!("github.https"))
    } else {
        None
    };
    if let Some(reason) = blocked {
        return format!("{INTRO}<p>{reason}</p>");
    }
    let state = csrf(app, &state_holder(caller), github::CALLBACK);
    let manifest =
        github::manifest(app, caller.principal.workspace, workspace, look.comments).to_string();
    let create = |account: &str, class: &str, label: &str| {
        format!(
            "<form method=\"post\" action=\"{}\"><input type=\"hidden\" name=\"manifest\" value=\"{}\"><button class=\"{class}\">{label}</button></form>",
            esc(&format!(
                "{}{account}/settings/apps/new?state={state}",
                github::web(app)
            )),
            esc(&manifest)
        )
    };
    let keep = if look.comments {
        r#"<input type="hidden" name="comments" value="1">"#
    } else {
        ""
    };
    let scope = if look.comments {
        format!(
            r#"{} <a href="/github">{}</a>"#,
            t!("github.optional"),
            t!("github.read_only")
        )
    } else {
        format!(
            r#"{} <a href="/github?comments=1">{}</a>"#,
            t!("github.read"),
            t!("github.allow_optional")
        )
    };
    let other = format!(
        "<p class=\"back\"><a href=\"/github\">← {}</a></p>",
        t!("github.again")
    );
    match look.organization.as_deref() {
        None => format!(
            "{INTRO}<p><b>{location}</b></p><div class=\"two\">{}<form action=\"/github\">{keep}<button name=\"organization\" value=\"\">{organization}</button></form></div><p class=\"fine\">{example}</p><p class=\"fine\">{permissions}</p><p class=\"fine\">{scope}</p>",
            create("", "", t!("github.own")),
            permissions = t!("github.permissions"),
            example = t!("github.example"),
            organization = t!("github.organization"),
            location = t!("github.where")
        ),
        Some(name) if organization_name(name) => format!(
            "<h1>{}</h1><p>{}</p>{}{other}",
            t!("github.connect_account", account = esc(name)),
            t!("github.confirm"),
            create(&format!("/organizations/{name}"), "p", t!("github.go"))
        ),
        Some(typed) => {
            let wrong = if typed.is_empty() {
                String::new()
            } else {
                format!("<p>{}</p>", t!("github.use_address"))
            };
            format!(
                "<h1>{which}</h1>{wrong}<form action=\"/github\">{keep}<label class=\"f\">{name}<input class=\"t\" name=\"organization\" pattern=\"[A-Za-z0-9\\-]{{1,39}}\" maxlength=\"39\" autocapitalize=\"none\" autocomplete=\"off\" spellcheck=\"false\" required autofocus></label><button class=\"p\">{proceed}</button></form>{other}",
                proceed = t!("github.proceed"),
                name = t!("github.name"),
                which = t!("github.which")
            )
        }
    }
}

fn act(token: &str, action: &str, label: &str, class: &str) -> String {
    format!(
        "<form method=\"post\" action=\"/github\"><input type=\"hidden\" name=\"csrf\" value=\"{token}\"><button class=\"{class}\" name=\"action\" value=\"{action}\">{label}</button></form>"
    )
}
fn question(app: &App, caller: &Caller, bound: i64) -> String {
    let title = match bound {
        0 => t!("github.ask").to_owned(),
        n => tn!("github.stop", n),
    };
    format!(
        "<h1>{title}</h1><p>{delete_keys}</p>{}<p class=\"back\"><a href=\"/github\">← {keep}</a></p>",
        act(
            &csrf(app, &holder(caller), PATH),
            "disconnect",
            t!("github.disconnect"),
            "p"
        ),
        keep = t!("github.keep"),
        delete_keys = t!("github.delete_keys")
    )
}

async fn connected(
    app: &App,
    caller: &Caller,
    look: &Look,
    row: &sqlx::postgres::PgRow,
    tx: &mut Tx<'_>,
) -> Result<String, ErrorCode> {
    let token = csrf(app, &holder(caller), PATH);
    let install = format!(
        "{}/apps/{}/installations/new",
        github::web(app),
        row.get::<&str, _>("slug")
    );
    let mut body = format!(
        "<h1>GitHub</h1><p>{}</p>",
        t!(
            "github.connected",
            account = cut(row.get("account"), 60),
            person = cut(row.get("by"), 80)
        )
    );
    let trouble: Option<&str> = row.get("trouble");
    let installed: Option<&str> = row.get("installed");
    match (trouble, installed) {
        (Some("gone"), _) => body.push_str(&format!("<p>{}</p>", t!("github.deleted"))),
        (Some(_), _) => body.push_str(&format!("<p>{}</p>", t!("github.invalid"))),
        (None, None) => {
            let _ = write!(
                body,
                "<p>{choose_body}</p><a class=\"p\" href=\"{}\">{choose}</a>{}",
                esc(&install),
                act(&token, "refresh", t!("github.chosen"), ""),
                choose = t!("github.choose"),
                choose_body = t!("github.choose_body")
            );
        }
        (None, Some("suspended")) => body.push_str(&format!("<p>{}</p>", t!("github.suspended"))),
        (None, Some(_)) => {
            body.push_str(&list(caller, look, &token, tx, row.get("can_comment")).await?);
            let _ = write!(
                body,
                "<div class=\"go\"><a href=\"{}\">{other}</a>{}</div>",
                esc(&install),
                act(&token, "refresh", t!("github.refresh"), ""),
                other = t!("github.other")
            );
        }
    }
    let last = match row.get::<Option<String>, _>("last") {
        Some(at) => t!("github.last", at = esc(&zack_i18n::at(&at))),
        None => t!("github.none").into(),
    };
    let _ = write!(
        body,
        "<hr><p>{last}</p><form action=\"/github\"><button name=\"ask\" value=\"disconnect\">{}</button></form>",
        t!("github.disconnect")
    );
    Ok(body)
}
/// Enough of an id to tell projects apart. Every menu repeats all of them.
fn mark(id: Id) -> String {
    id.simple().to_string()[..12].to_owned()
}
async fn projects(tx: &mut Tx<'_>, workspace: Id) -> Result<Vec<(Id, String)>, ErrorCode> {
    sqlx::query_as(
        "SELECT id,name FROM projects WHERE workspace_id=$1 AND archived_at IS NULL ORDER BY lower(name),id",
    )
    .bind(workspace)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)
}
async fn list(
    caller: &Caller,
    look: &Look,
    token: &str,
    tx: &mut Tx<'_>,
    can_comment: bool,
) -> Result<String, ErrorCode> {
    let workspace = caller.principal.workspace;
    let repositories = github::repositories(tx, workspace).await?;
    let projects = projects(tx, workspace).await?;
    if repositories.is_empty() {
        return Ok(format!("<p>{}</p>", t!("github.uninstalled")));
    }
    let from = if look.from < repositories.len() {
        look.from
    } else {
        0
    };
    let (mut rows, mut shown) = (String::new(), 0);
    let mut actions = String::new();
    for repo in &repositories[from..] {
        let mut menu = format!("<option value=\"\">{}", t!("github.no_project"));
        for (id, name) in &projects {
            let chosen = if repo.project == Some(*id) {
                " selected"
            } else {
                ""
            };
            let _ = write!(
                menu,
                "<option value=\"{}\"{chosen}>{}",
                mark(*id),
                cut(name, 40)
            );
        }
        let (id, name) = (repo.id, cut(&repo.name, 100));
        let paused = if repo.orphaned {
            format!("<small>{}</small>", t!("github.paused"))
        } else {
            String::new()
        };
        let piece = format!(
            "<li><label for=\"p{id}\"><b>{name}</b>{paused}</label><select class=\"t\" id=\"p{id}\" name=\"project.{id}\">{menu}</select><input type=\"hidden\" name=\"rev.{id}\" value=\"{}\"></li>",
            repo.rev
        );
        let mut tools = String::new();
        if repo.project.is_some() && !repo.orphaned {
            let rev = repo.rev;
            let toggle = match (can_comment, repo.comments) {
                (true, true) => {
                    format!(
                        r#"<button name="action" value="stop">{}</button>"#,
                        t!("github.stop_sharing")
                    )
                }
                (true, false) => {
                    format!(
                        r#"<button name="action" value="allow">{}</button>"#,
                        t!("github.allow")
                    )
                }
                _ => String::new(),
            };
            let _ = write!(
                tools,
                r#"<details><summary>{name}</summary><p class="fine">{import_body}</p><form class="go" action="/github" method="post"><input type="hidden" name="csrf" value="{token}"><input type="hidden" name="repo" value="{id}"><input type="hidden" name="rev" value="{rev}"><button name="action" value="import">{import}</button>{toggle}</form></details>"#,
                import = t!("github.import"),
                import_body = t!("github.import_body")
            );
        }
        // At least one, or a workspace with hundreds of projects could never go on.
        if shown > 0 && rows.len() + piece.len() + actions.len() + tools.len() > LIST {
            break;
        }
        rows.push_str(&piece);
        actions.push_str(&tools);
        shown += 1;
    }
    let next = from + shown;
    let more = if next < repositories.len() {
        format!(
            "<p class=\"back\"><a href=\"/github?from={next}\">{}</a></p>",
            t!("github.more", n = repositories.len() - next)
        )
    } else {
        String::new()
    };
    let explanation = if actions.is_empty() {
        String::new()
    } else if can_comment {
        format!(
            "<hr><h2>{}</h2><p class=\"fine\">{}</p>",
            t!("github.issues"),
            t!("github.sharing")
        )
    } else {
        format!(
            r#"<hr><h2>{}</h2><p class="fine">{}</p>"#,
            t!("github.import_issues"),
            t!("github.reconnect")
        )
    };
    Ok(format!(
        "<form method=\"post\" action=\"/github?from={from}\"><input type=\"hidden\" name=\"csrf\" value=\"{token}\"><p>{project}</p><ul class=\"rows repos\">{rows}</ul><button class=\"p\" name=\"action\" value=\"save\">{}</button></form>{more}{explanation}{actions}",
        t!("github.save"),
        project = t!("github.project")
    ))
}

pub(crate) async fn save(State(app): AppRef, request: Request) -> Response {
    let run = async {
        let (parts, body): (Parts, Bytes) = read(request).await.map_err(|p: Problem| p.0.code)?;
        let form = text(&parts.headers, "content-type")
            .is_some_and(|t| t.starts_with("application/x-www-form-urlencoded"));
        if !auth::same_origin(&app, &parts.headers) {
            return Err(ErrorCode::Forbidden);
        }
        if !form {
            return Err(ErrorCode::InvalidInput);
        }
        let Some(caller) = person(&app, &parts).await? else {
            let form: Form = fields(&parts.headers, &body).await?;
            return Ok(front().post(&app, &parts, &form).await);
        };
        if !caller.admin {
            return Ok(notice(403, "GitHub", t!("github.admins")));
        }
        let form: HashMap<String, String> = fields(&parts.headers, &body).await?;
        let field = |name: &str| form.get(name).map_or("", String::as_str);
        let look = Look::read(&parts);
        if !csrf_valid(&app, &holder(&caller), PATH, field("csrf")) {
            let message = t!("github.expired");
            return overview(&app, &caller, &look, 403, Some(message)).await;
        }
        let number = |key: &str| {
            field(key)
                .parse::<i64>()
                .map_err(|_| ErrorCode::InvalidInput)
        };
        let done = match field("action") {
            "allow" | "stop" => {
                exchange_data::consent(
                    &app,
                    &caller,
                    number("repo")?,
                    number("rev")?,
                    field("action") == "allow",
                )
                .await
            }
            "import" => {
                let (repo, rev) = (number("repo")?, number("rev")?);
                let current = form
                    .get("page")
                    .and_then(|v| v.parse::<u32>().ok())
                    .unwrap_or(1)
                    .clamp(1, 100000);
                match exchange_data::import(&app, &caller, repo, rev, current).await {
                    Ok((count, more)) => {
                        let token = csrf(&app, &holder(&caller), PATH);
                        let next = current + 1;
                        let again = if more {
                            format!(
                                r#"<form method="post" action="/github"><input type="hidden" name="csrf" value="{token}"><input type="hidden" name="repo" value="{repo}"><input type="hidden" name="rev" value="{rev}"><input type="hidden" name="page" value="{next}"><button class="p" name="action" value="import">{proceed}</button></form>"#,
                                proceed = t!("github.next")
                            )
                        } else {
                            String::new()
                        };
                        let message = match count {
                            0 => t!("github.empty").into(),
                            n => tn!("github.imported", n),
                        };
                        return Ok(page(
                            200,
                            "GitHub",
                            &format!(
                                r#"<h1>{message}</h1>{again}<p><a href="/github">{back}</a></p>"#,
                                back = t!("github.back")
                            ),
                        ));
                    }
                    Err(e) => Err(e),
                }
            }
            "save" => choose(&app, &caller, &form).await,
            "refresh" => github::refresh(&app, caller.principal.workspace).await,
            "disconnect" => github::disconnect(&app, &caller).await,
            _ => return Err(ErrorCode::InvalidInput),
        };
        let message = match done {
            Ok(()) => return Ok(redirect(&format!("{PATH}?from={}", look.from))),
            Err(ErrorCode::StaleRevision) => {
                t!("github.stale")
            }
            Err(ErrorCode::Unavailable) if matches!(field("action"), "refresh" | "import") => {
                t!("github.unreached")
            }
            Err(ErrorCode::InvalidInput | ErrorCode::NotFound) => {
                t!("github.gone")
            }
            Err(code) => return Err(code),
        };
        overview(&app, &caller, &look, 409, Some(message)).await
    };
    run.await.unwrap_or_else(failed)
}
/// Saves what differs from the page, all of it or nothing. The list is read again under the
/// workspace lock, so nobody binds a repository between that and the change.
async fn choose(
    app: &App,
    caller: &Caller,
    form: &HashMap<String, String>,
) -> Result<(), ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    github::lock(&mut tx, p.workspace).await?;
    let repositories = github::repositories(&mut tx, p.workspace).await?;
    let projects = projects(&mut tx, p.workspace).await?;
    let mut hints = vec![];
    for (name, value) in form {
        let Some(id) = name.strip_prefix("project.") else {
            continue;
        };
        let repo = repositories
            .iter()
            .find(|r| r.id.to_string() == id)
            .ok_or(ErrorCode::NotFound)?;
        let project = match value.as_str() {
            "" => None,
            value => Some(
                projects
                    .iter()
                    .find(|(id, _)| mark(*id) == value)
                    .ok_or(ErrorCode::NotFound)?
                    .0,
            ),
        };
        let seen = form
            .get(&format!("rev.{id}"))
            .and_then(|rev| rev.parse().ok())
            .ok_or(ErrorCode::InvalidInput)?;
        if project == repo.project && !(repo.orphaned && project.is_some()) {
            continue;
        }
        hints.extend(github::bind(app, &mut tx, caller, repo, project, seen).await?);
    }
    tx.commit().await.map_err(db)?;
    hints.into_iter().for_each(|h| app.core.publish_hint(h));
    Ok(())
}

/// GitHub sends the person back here with a one-time code for the app they just named.
pub(crate) async fn callback(State(app): AppRef, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        #[derive(Deserialize)]
        struct Back {
            code: Option<String>,
            state: Option<String>,
        }
        let caller = match admin(&app, &parts).await? {
            Ok(caller) => caller,
            Err(refused) => return Ok(refused),
        };
        let again = |status, title: &str, why: &str| {
            page(
                status,
                title,
                &format!(
                    "<h1>{title}</h1><p>{why}</p><p class=\"back\"><a href=\"/github\">← {}</a></p>",
                    t!("github.back_page")
                ),
            )
        };
        let axum::extract::Query(back) = axum::extract::Query::<Back>::try_from_uri(&parts.uri)
            .map_err(|_| ErrorCode::InvalidInput)?;
        let state = back.state.unwrap_or_default();
        let wrong = t!("github.spent_body");
        // It is spent by its text, so only one way to write it may count.
        if !csrf_valid(&app, &state_holder(&caller), github::CALLBACK, &state) {
            return Ok(again(403, t!("github.spent"), wrong));
        }
        let p = caller.principal;
        let spent = app
            .keys
            .macs("github-state", &[p.workspace.as_bytes(), state.as_bytes()]);
        let keep = TimeDelta::minutes(61);
        if !auth::burn(&app, p.workspace, "oauth_state", &spent, keep).await? {
            return Ok(again(403, t!("github.spent"), wrong));
        }
        let Some(code) = back.code else {
            return Ok(again(
                200,
                t!("github.canceled"),
                t!("github.canceled_body"),
            ));
        };
        Ok(match github::exchange(&app, &caller, &code).await {
            Ok(Exchange::Connected(slug)) => redirect(&format!(
                "{}/apps/{slug}/installations/new",
                github::web(&app)
            )),
            Ok(Exchange::Expired) => again(410, t!("github.late"), t!("github.late_body")),
            Ok(Exchange::Second(slug)) => again(
                409,
                t!("github.second"),
                &t!("github.second_body", slug = esc(&slug)),
            ),
            Err(ErrorCode::Unavailable) => {
                again(503, t!("github.failed"), t!("github.failed_body"))
            }
            Err(code) => return Err(code),
        })
    };
    run.await.unwrap_or_else(failed)
}
/// GitHub sends the person here after they chose repositories. The address claims an
/// installation, and anybody can write an address, so GitHub itself is asked.
pub(crate) async fn setup(State(app): AppRef, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        let caller = match admin(&app, &parts).await? {
            Ok(caller) => caller,
            Err(refused) => return Ok(refused),
        };
        match github::refresh(&app, caller.principal.workspace).await {
            Ok(()) => Ok(redirect(PATH)),
            Err(ErrorCode::Unavailable) => {
                overview(
                    &app,
                    &caller,
                    &Look::default(),
                    503,
                    Some(t!("github.unreached")),
                )
                .await
            }
            Err(code) => Err(code),
        }
    };
    run.await.unwrap_or_else(failed)
}

const SHARE: &str = "/github/share";
pub(super) fn share_form(
    app: &App,
    caller: &Caller,
    comment: Id,
    comment_rev: i64,
    target: &exchange_data::Target,
) -> String {
    let (repo, name, number, rev) = target;
    let token = csrf(
        app,
        &holder(caller),
        &format!("{SHARE}/{comment}/{comment_rev}/{repo}/{number}/{rev}"),
    );
    format!(
        r#"<form method="post" action="{SHARE}"><input type="hidden" name="csrf" value="{token}"><input type="hidden" name="comment" value="{comment}"><input type="hidden" name="comment_rev" value="{comment_rev}"><input type="hidden" name="repo" value="{repo}"><input type="hidden" name="number" value="{number}"><input type="hidden" name="rev" value="{rev}"><button>{}</button></form>"#,
        t!("github.post", repo = esc(name), number = number)
    )
}
pub(crate) async fn share(State(app): AppRef, request: Request) -> Response {
    #[derive(Deserialize)]
    struct Share {
        csrf: String,
        comment: Id,
        comment_rev: i64,
        repo: i64,
        number: i64,
        rev: i64,
    }
    let run = async {
        let (parts, body) = read(request).await.map_err(|p| p.0.code)?;
        if !auth::same_origin(&app, &parts.headers)
            || !text(&parts.headers, "content-type")
                .is_some_and(|v| v.starts_with("application/x-www-form-urlencoded"))
        {
            return Err(ErrorCode::Forbidden);
        }
        let caller = person(&app, &parts).await?.ok_or(ErrorCode::Forbidden)?;
        let Share {
            csrf,
            comment,
            comment_rev,
            repo,
            number,
            rev,
        } = fields(&parts.headers, &body).await?;
        if !csrf_valid(
            &app,
            &holder(&caller),
            &format!("{SHARE}/{comment}/{comment_rev}/{repo}/{number}/{rev}"),
            &csrf,
        ) {
            return Err(ErrorCode::Forbidden);
        }
        match exchange_data::share(&app, &caller, comment, comment_rev, repo, number, rev).await {
            Ok(exchange_data::Post::Sent(issue)) => {
                Ok(redirect(&format!("/issues/{issue}#comments")))
            }
            Ok(exchange_data::Post::Refused(issue)) => Ok(page(
                409,
                "GitHub",
                &format!(
                    r#"<h1>{}</h1><p>{}</p><p><a href="/issues/{issue}#comments">{}</a></p>"#,
                    t!("github.refused"),
                    t!("github.refused_body"),
                    t!("github.back_comments")
                ),
            )),
            Err(ErrorCode::Unavailable) => {
                Ok(notice(503, t!("github.check"), t!("github.check_body")))
            }
            Err(e) => Err(e),
        }
    };
    run.await.unwrap_or_else(failed)
}
