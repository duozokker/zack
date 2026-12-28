//! One button that connects GitHub, then one line per repository. For admins only.
use super::*;
use crate::github::{self, Exchange};
use std::collections::HashMap;

const PATH: &str = "/github";
/// Rows and their project menus. The rest of the page is far below what is left.
const LIST: usize = 36_000;

const ADMINS: &str = "Only an admin can connect GitHub. Ask one of them.";
const UNREACHED: &str = "GitHub did not answer. Nothing was changed. Try again in a moment.";

/// The signed-in person, if they are an admin.
async fn admin(app: &App, parts: &Parts) -> Result<Result<Caller, Response>, ErrorCode> {
    Ok(match person(app, parts).await? {
        None => Err(notice(
            401,
            "Sign in first",
            "Sign in to Zack, then start again on the GitHub page. Nothing was changed.",
        )),
        Some(caller) if !caller.admin => Err(notice(403, "GitHub", ADMINS)),
        Some(caller) => Ok(caller),
    })
}
fn front() -> SignIn<'static> {
    SignIn {
        path: PATH,
        intro: "<h1>Connect GitHub</h1><p>Sign in first.</p>",
        front: false,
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
            return Ok(notice(403, "GitHub", ADMINS));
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
        "SELECT g.slug,g.account,g.trouble,w.name AS by,
            to_char(g.last_event_at AT TIME ZONE me.slack_zone,CASE WHEN (g.last_event_at AT TIME ZONE me.slack_zone)::date
              =(now() AT TIME ZONE me.slack_zone)::date THEN 'HH24:MI' ELSE 'DD Mon HH24:MI' END)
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
    let body = format!("{}{body}{BACK}", note(message));
    let mut reply = page(status, "GitHub", &body);
    // The one form that leaves this server goes to GitHub.
    let policy = text(reply.headers(), "content-security-policy")
        .unwrap_or_default()
        .replace(
            "form-action 'self'",
            &format!("form-action 'self' {}", github::web(app)),
        )
        .parse()
        .map_err(|_| ErrorCode::Unavailable)?;
    reply
        .headers_mut()
        .insert(header::CONTENT_SECURITY_POLICY, policy);
    Ok(reply)
}

const INTRO: &str = "<h1>Connect GitHub</h1><p>Pull requests that name an issue move it along.</p>";

/// Asks where the repositories are before anything is created: the app belongs to that account
/// for good, and only it can install it.
fn offer(app: &App, caller: &Caller, look: &Look, workspace: &str) -> String {
    // GitHub has to reach this server, and its keys have to be sealed with something.
    let blocked = if app.core.root.is_none() {
        Some("This server has no vault key yet. Set ZACK_REQUEST_SECRET_KEY first.")
    } else if !app.secure() && app.config.github_url.is_none() {
        Some("GitHub can only reach a server with an https address.")
    } else {
        None
    };
    if let Some(reason) = blocked {
        return format!("{INTRO}<p>{reason}</p>");
    }
    let state = csrf(app, &state_holder(caller), github::CALLBACK);
    let manifest = github::manifest(app, caller.principal.workspace, workspace).to_string();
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
    let other = "<p class=\"back\"><a href=\"/github\">← Choose again</a></p>";
    match look.organization.as_deref() {
        None => format!(
            "{INTRO}<p><b>Where are your repositories?</b></p><div class=\"two\">{}<form action=\"/github\"><button name=\"organization\" value=\"\">An organization</button></form></div><p class=\"fine\">With a branch <code>z-12-printer</code>, issue Z-12 is In progress when the pull request opens and Done when it is merged. Zack may read pull requests and the names of the repositories you choose. It sees no code and writes nothing.</p>",
            create("", "", "My own account")
        ),
        Some(name) if organization_name(name) => format!(
            "<h1>Connect {}</h1><p>GitHub asks you to confirm it.</p>{}{other}",
            esc(name),
            create(&format!("/organizations/{name}"), "p", "Continue on GitHub")
        ),
        Some(typed) => {
            let wrong = if typed.is_empty() {
                ""
            } else {
                "<p>Use the name from its address: github.com/<b>name</b></p>"
            };
            format!(
                "<h1>Which organization?</h1>{wrong}<form action=\"/github\"><label class=\"f\">Its name on GitHub<input class=\"t\" name=\"organization\" pattern=\"[A-Za-z0-9\\-]{{1,39}}\" maxlength=\"39\" autocapitalize=\"none\" autocomplete=\"off\" spellcheck=\"false\" required autofocus></label><button class=\"p\">Continue</button></form>{other}"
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
        0 => "Disconnect GitHub?".to_owned(),
        1 => "Stop moving issues for 1 repository?".to_owned(),
        n => format!("Stop moving issues for {n} repositories?"),
    };
    format!(
        "<h1>{title}</h1><p>The keys here are deleted at once. Issues and their history stay.</p>{}<p class=\"back\"><a href=\"/github\">← Keep it connected</a></p>",
        act(
            &csrf(app, &holder(caller), PATH),
            "disconnect",
            "Disconnect",
            "p"
        )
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
        "<h1>GitHub</h1><p>Connected to <b>{}</b> by {}.</p>",
        cut(row.get("account"), 60),
        cut(row.get("by"), 80)
    );
    let trouble: Option<&str> = row.get("trouble");
    let installed: Option<&str> = row.get("installed");
    match (trouble, installed) {
        (Some("gone"), _) => body.push_str("<p>The app was deleted on GitHub. Disconnect here, then connect again.</p>"),
        (Some(_), _) => body.push_str("<p>GitHub does not accept the key of this app any more. Disconnect here, then connect again.</p>"),
        (None, None) => {
            let _ = write!(
                body,
                "<p>One step is left: choose the repositories on GitHub.</p><a class=\"p\" href=\"{}\">Choose repositories</a>{}",
                esc(&install),
                act(&token, "refresh", "I have chosen them", "")
            );
        }
        (None, Some("suspended")) => body.push_str("<p>The app is suspended on GitHub. Your choices stay, and it goes on once somebody lifts that there.</p>"),
        (None, Some(_)) => {
            body.push_str(&list(caller, look, &token, tx).await?);
            let _ = write!(
                body,
                "<div class=\"go\"><a href=\"{}\">Choose other repositories on GitHub</a>{}</div>",
                esc(&install),
                act(&token, "refresh", "Check GitHub again", "")
            );
        }
    }
    let last = match row.get::<Option<String>, _>("last") {
        Some(at) => format!("Last event {}", esc(&at)),
        None => "Nothing has arrived yet".into(),
    };
    let _ = write!(
        body,
        "<hr><p>{last}</p><form action=\"/github\"><button name=\"ask\" value=\"disconnect\">Disconnect</button></form>"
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
) -> Result<String, ErrorCode> {
    let workspace = caller.principal.workspace;
    let repositories = github::repositories(tx, workspace).await?;
    let projects = projects(tx, workspace).await?;
    if repositories.is_empty() {
        return Ok("<p>The app reaches no repository yet.</p>".into());
    }
    let from = if look.from < repositories.len() {
        look.from
    } else {
        0
    };
    let (mut rows, mut shown) = (String::new(), 0);
    for repo in &repositories[from..] {
        let mut menu = String::from("<option value=\"\">No project");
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
            "<small>Paused. Save to let it go on in your name.</small>"
        } else {
            ""
        };
        let piece = format!(
            "<li><label for=\"p{id}\"><b>{name}</b>{paused}</label><select class=\"t\" id=\"p{id}\" name=\"project.{id}\">{menu}</select><input type=\"hidden\" name=\"rev.{id}\" value=\"{}\"></li>",
            repo.rev
        );
        // At least one, or a workspace with hundreds of projects could never go on.
        if shown > 0 && rows.len() + piece.len() > LIST {
            break;
        }
        rows.push_str(&piece);
        shown += 1;
    }
    let next = from + shown;
    let more = if next < repositories.len() {
        format!(
            "<p class=\"back\"><a href=\"/github?from={next}\">Show {} more</a></p>",
            repositories.len() - next
        )
    } else {
        String::new()
    };
    Ok(format!(
        "<form method=\"post\" action=\"/github?from={from}\"><input type=\"hidden\" name=\"csrf\" value=\"{token}\"><p>Choose the project whose issues a repository may move.</p><ul class=\"rows repos\">{rows}</ul><button class=\"p\" name=\"action\" value=\"save\">Save</button></form>{more}"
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
            return Ok(notice(403, "GitHub", ADMINS));
        }
        let form: HashMap<String, String> = fields(&parts.headers, &body).await?;
        let field = |name: &str| form.get(name).map_or("", String::as_str);
        let look = Look::read(&parts);
        if !csrf_valid(&app, &holder(&caller), PATH, field("csrf")) {
            let message = "This page was open too long. Check it and try again.";
            return overview(&app, &caller, &look, 403, Some(message)).await;
        }
        let done = match field("action") {
            "save" => choose(&app, &caller, &form).await,
            "refresh" => github::refresh(&app, caller.principal.workspace).await,
            "disconnect" => github::disconnect(&app, &caller).await,
            _ => return Err(ErrorCode::InvalidInput),
        };
        let message = match done {
            Ok(()) => return Ok(redirect(&format!("{PATH}?from={}", look.from))),
            Err(ErrorCode::StaleRevision) => {
                "Somebody else changed a repository meanwhile. Nothing was saved. Here is the current choice."
            }
            Err(ErrorCode::Unavailable) if field("action") == "refresh" => UNREACHED,
            Err(ErrorCode::InvalidInput | ErrorCode::NotFound) => {
                "One of these repositories or projects is gone. Nothing was saved. Check the list and save again."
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
                    "<h1>{title}</h1><p>{why}</p><p class=\"back\"><a href=\"/github\">← Back to the GitHub page</a></p>"
                ),
            )
        };
        let axum::extract::Query(back) = axum::extract::Query::<Back>::try_from_uri(&parts.uri)
            .map_err(|_| ErrorCode::InvalidInput)?;
        let state = back.state.unwrap_or_default();
        let wrong = "This link was used before, or it belongs to another browser. Nothing was changed. Start again.";
        // It is spent by its text, so only one way to write it may count.
        let canonical = crate::keys::unb64(&state).is_some_and(|bytes| b64(&bytes) == state);
        if !canonical || !csrf_valid(&app, &state_holder(&caller), github::CALLBACK, &state) {
            return Ok(again(403, "This link does not work", wrong));
        }
        let p = caller.principal;
        let spent = app
            .keys
            .macs("github-state", &[p.workspace.as_bytes(), state.as_bytes()]);
        let keep = TimeDelta::minutes(61);
        if !auth::burn(&app, p.workspace, "oauth_state", &spent, keep).await? {
            return Ok(again(403, "This link does not work", wrong));
        }
        let Some(code) = back.code else {
            return Ok(again(
                200,
                "GitHub is not connected",
                "It was canceled on GitHub. Nothing was changed.",
            ));
        };
        Ok(match github::exchange(&app, &caller, &code).await {
            Ok(Exchange::Connected(slug)) => redirect(&format!(
                "{}/apps/{slug}/installations/new",
                github::web(&app)
            )),
            Ok(Exchange::Expired) => again(
                410,
                "This took too long",
                "GitHub keeps a new app open for one hour. Start again, and delete the unused app on GitHub.",
            ),
            Ok(Exchange::Second(slug)) => again(
                409,
                "GitHub is already connected",
                &format!(
                    "Another admin was faster. Nobody needs the app {} that you just created. You can delete it on GitHub.",
                    esc(&slug)
                ),
            ),
            Err(ErrorCode::Unavailable) => again(
                503,
                "GitHub did not answer",
                "Nothing was connected. Start again in a moment.",
            ),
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
                overview(&app, &caller, &Look::default(), 503, Some(UNREACHED)).await
            }
            Err(code) => Err(code),
        }
    };
    run.await.unwrap_or_else(failed)
}
