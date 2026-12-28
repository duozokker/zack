//! The links that bring somebody in, and the list of people. Only the browser session of a person
//! gets here. `crate::people` reads again whether it is an owner.
use super::*;
use crate::people::{self as team, Link, No, Person, Team};

const PATH: &str = "/people";
const ROLES: [(&str, &str); 3] = [("member", "Member"), ("admin", "Admin"), ("owner", "Owner")];

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/start/{token}", routing::get(open).post(open_post))
        .route("/join/{token}", routing::get(open).post(open_post))
        .route(PATH, routing::get(list).post(list_post))
        .route("/people/{id}", routing::get(one).post(one_post))
}
/// The front page of a server that waits for its first owner.
pub(super) fn nobody_yet() -> Response {
    let body = "The log of this server has a link. Whoever opens it becomes the owner. It works once, for one hour. Restart the server to get a new one.";
    page(
        200,
        "Nobody is here yet",
        &format!("<h1>Nobody is here yet</h1><p>{body}</p>"),
    )
}
pub(super) fn no_mail() -> Response {
    let body = format!(
        "<h1>This server sends no mail yet</h1><p>Whoever runs it can print a sign-in link:</p><pre>zack-server --sign-in-link ADDRESS</pre>{BACK}"
    );
    page(503, "No mail", &body)
}

// Opening a link

fn gone() -> Response {
    let body = "It was used, it has expired, or there is a newer one. Ask for a new link.";
    notice(404, "This link does not work", body)
}
fn field(label: &str, value: &str, more: &str) -> String {
    let value = cut(value, 254);
    format!("<label class=\"f\">{label}<input class=\"t\" value=\"{value}\" {more}></label>")
}
/// One line of plain text a person typed as a name.
fn clean_name(text: &str) -> Option<&str> {
    let name = text.trim();
    ((1..=80).contains(&name.chars().count()) && !crate::deceives(name)).then_some(name)
}
fn join_page(
    app: &App,
    parts: &Parts,
    link: &Link,
    status: u16,
    message: Option<&str>,
    typed: &Form,
) -> Response {
    let pre = pre_cookie(app, parts).map_or_else(|| b64(&random::<16>()), str::to_owned);
    let path = parts.uri.path();
    let (name, maker) = (
        cut(&link.name, 80),
        cut(link.maker.as_deref().unwrap_or_default(), 80),
    );
    let mut fields = String::new();
    let (intro, button) = if link.joined {
        (format!("<h1>Sign in as {name}</h1>"), "Sign in")
    } else if link.first() {
        fields += &field(
            "Name",
            &typed.name,
            "name=\"name\" autocomplete=\"name\" required maxlength=\"80\"",
        );
        let intro = "<h1>This server is yours</h1><p>You are the first one here, so you become the owner.</p>";
        (intro.into(), "Start")
    } else {
        let only = link.email.as_ref().map_or(String::new(), |email| {
            format!(" You sign in as <b>{}</b>.", cut(email, 254))
        });
        let intro = format!("<h1>Join Zack as {name}</h1><p>{maker} invited you.{only}</p>");
        (intro, "Join")
    };
    if !link.joined && link.email.is_none() {
        fields += &field(
            "Your email, to sign in on other devices",
            &typed.email,
            "type=\"email\" name=\"email\" autocomplete=\"email\" required maxlength=\"254\"",
        );
    }
    let body = format!(
        "{LOGO}{}{intro}<form method=\"post\" action=\"{}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\">{fields}<button class=\"p\" name=\"action\" value=\"join\">{button}</button></form>",
        note(message),
        esc(path),
        csrf(app, &pre, path)
    );
    let mut reply = page(status, "Join", &body);
    let cookie = auth::set_cookie(app, &auth::cookie_name(app, PRE_COOKIE), &pre, 3600);
    reply.headers_mut().insert(header::SET_COOKIE, cookie);
    reply
}
/// Only shows. Mail scanners and chat previews open every link they see.
async fn open(State(app): AppRef, Path(token): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        auth::throttle(&app, &parts, "link", 120)?;
        let Some(link) = team::find(&app, &token).await? else {
            return Ok(gone());
        };
        if let Some(caller) = person(&app, &parts).await?.filter(|_| !link.joined) {
            // Or the owner who tries their own link becomes somebody else.
            let body = format!(
                "<h1>This link is for {}</h1><p>You are signed in as {}. Send the link on, it still works.</p><form method=\"post\" action=\"/logout\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><button>Sign out</button></form>{BACK}",
                cut(&link.name, 80),
                cut(&caller.name, 80),
                csrf(&app, &holder(&caller), "/logout")
            );
            return Ok(page(200, "Join", &body));
        }
        let typed = Form::default();
        Ok(join_page(&app, &parts, &link, 200, None, &typed))
    };
    run.await.unwrap_or_else(failed)
}
async fn open_post(State(app): AppRef, Path(token): Path<String>, request: Request) -> Response {
    let run = async {
        let (parts, form) = submitted(&app, request).await?;
        auth::throttle(&app, &parts, "link", 120)?;
        let pre = pre_cookie(&app, &parts)
            .filter(|pre| csrf_valid(&app, pre, parts.uri.path(), &form.csrf))
            .ok_or(ErrorCode::Forbidden)?;
        // Gone here may still be the second of two presses, which `join` knows.
        let link = team::find(&app, &token).await?;
        let again = |status, message| match &link {
            Some(link) => join_page(&app, &parts, link, status, Some(message), &form),
            None => gone(),
        };
        let name = clean_name(&form.name);
        if name.is_none() && link.as_ref().is_some_and(Link::first) {
            return Ok(again(400, "Enter your name."));
        }
        let name = name.filter(|_| link.as_ref().is_some_and(Link::first));
        let asked = |link: &Link| !link.joined && link.email.is_none();
        let email = auth::address(&form.email);
        if email.is_err() && link.as_ref().is_some_and(asked) {
            return Ok(again(400, "Enter a complete email address."));
        }
        let email = email.unwrap_or_default();
        match team::join(&app, &parts, &token, name, &email, pre).await {
            Ok(cookie) => {
                let mut reply = redirect("/");
                reply.headers_mut().insert(header::SET_COOKIE, cookie);
                Ok(reply)
            }
            Err(No::Taken) => Ok(again(409, "Somebody here has this address already.")),
            Err(No::Code(code)) => Err(code),
            Err(No::Gone | No::LastOwner) => Ok(gone()),
        }
    };
    run.await.unwrap_or_else(failed)
}

// The people

fn role_field(chosen: &str) -> String {
    let mut out = String::from("<fieldset><legend>Role</legend><div class=\"seg three\">");
    for (role, name) in ROLES {
        let on = if role == chosen { " checked" } else { "" };
        let _ = write!(
            out,
            "<label><input type=\"radio\" name=\"role\" value=\"{role}\"{on}><span>{name}</span></label>"
        );
    }
    out + "</div></fieldset><p class=\"fine\">Admins also connect Slack and GitHub. Owners also decide who is here.</p>"
}
fn chip(who: &Person) -> &str {
    match (who.joined, who.invited) {
        (true, _) => ROLES.iter().find(|r| r.0 == who.role).map_or("", |r| r.1),
        (_, true) => "Invited",
        _ => "Link expired",
    }
}
fn agents(who: &Person) -> String {
    match who.agents {
        1 => "1 agent".into(),
        n => format!("{n} agents"),
    }
}
fn refused(no: No) -> Response {
    match no {
        No::Code(code) => failed(code),
        No::Taken => notice(409, "Nothing was changed", "This address is here already."),
        No::LastOwner => notice(
            409,
            "Nothing was changed",
            "The last owner has to stay one.",
        ),
        No::Gone => notice(
            404,
            "Nothing was changed",
            "This person is not on the list, or has joined.",
        ),
    }
}
async fn list_page(
    app: &App,
    caller: &Caller,
    status: u16,
    message: Option<&str>,
    typed: &Form,
) -> Result<Response, No> {
    let team = Team::open(app, caller).await?;
    let owner = team.owner();
    let mut rows = String::new();
    for who in team.all.iter().take(200) {
        // Only an owner gets addresses and a way to change something.
        let detail = [
            who.email.clone().filter(|_| owner),
            (who.agents > 0).then(|| agents(who)),
        ];
        let inner = format!(
            "<span><b>{}</b><small>{}</small></span><span class=\"chip\">{}</span>",
            cut(&who.name, 80),
            cut(
                &detail.into_iter().flatten().collect::<Vec<_>>().join(" · "),
                200
            ),
            chip(who)
        );
        let _ = if owner {
            write!(rows, "<li><a href=\"/people/{}\">{inner}</a></li>", who.id)
        } else {
            write!(rows, "<li><div>{inner}</div></li>")
        };
    }
    let mut main = format!(
        "<div class=\"bar\"><p><a href=\"/\">← Back to home</a></p></div><section class=\"card\"><h1>People</h1><ul class=\"rows\">{rows}</ul></section>"
    );
    if owner {
        let role = ROLES.iter().find(|r| r.0 == typed.role);
        let role = role.map_or("member", |r| r.0);
        let _ = write!(
            main,
            "<section class=\"card\"><h2>Invite somebody</h2>{}<form method=\"post\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><input type=\"hidden\" name=\"challenge\" value=\"{}\">{}{}{}<button class=\"p\" name=\"action\" value=\"invite\">Create link</button></form></section>",
            note(message),
            csrf(app, &holder(caller), PATH),
            Id::new_v4(),
            field(
                "Name",
                &typed.name,
                "name=\"name\" autocomplete=\"off\" required maxlength=\"80\""
            ),
            field(
                "Email",
                &typed.email,
                "type=\"email\" name=\"email\" autocomplete=\"off\" maxlength=\"254\" placeholder=\"Optional\""
            ),
            role_field(role)
        );
    }
    Ok(layout(status, "People", " class=\"wide\"", &main))
}
/// The link, once. The server keeps only its digest.
fn link_page(link: &str) -> Response {
    let body = format!(
        "<h1>Send this link</h1><pre class=\"link\">{}</pre><p>It works once, for 7 days. You see it only now.</p><p class=\"back\"><a href=\"/people\">← Back to people</a></p>",
        esc(link)
    );
    page(200, "Invitation", &body)
}
async fn list(State(app): AppRef, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(home::front(PATH).show(&app, &parts, 200, None));
        };
        let shown = list_page(&app, &caller, 200, None, &Form::default()).await;
        Ok(shown.unwrap_or_else(refused))
    };
    run.await.unwrap_or_else(failed)
}
async fn list_post(State(app): AppRef, request: Request) -> Response {
    let run = async {
        let (parts, form) = submitted(&app, request).await?;
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(home::front(PATH).post(&app, &parts, &form).await);
        };
        if !csrf_valid(&app, &holder(&caller), PATH, &form.csrf) {
            return Err(ErrorCode::Forbidden);
        }
        let page = form.challenge.unwrap_or_else(Id::new_v4);
        if form.action != "invite" || !ROLES.iter().any(|r| r.0 == form.role) {
            return Err(ErrorCode::InvalidInput);
        }
        let email = Some(form.email.trim()).filter(|typed| !typed.is_empty());
        let email = email.map(auth::address).transpose();
        let made = match (clean_name(&form.name), &email) {
            (None, _) => Err("Enter a name."),
            (_, Err(_)) => Err("Enter a complete email address, or none."),
            (Some(name), Ok(email)) => {
                match team::invite(&app, &caller, page, name, &form.role, email.as_deref()).await {
                    Err(No::Taken) => Err("This address is here already. See the list above."),
                    done => Ok(done),
                }
            }
        };
        Ok(match made {
            Ok(done) => done.map_or_else(refused, |link| link_page(&link)),
            Err(message) => list_page(&app, &caller, 409, Some(message), &form)
                .await
                .unwrap_or_else(refused),
        })
    };
    run.await.unwrap_or_else(failed)
}
fn person_page(app: &App, caller: &Caller, who: &Person, last: bool) -> Response {
    let path = format!("/people/{}", who.id);
    let token = csrf(app, &holder(caller), &path);
    let form = |inner: &str| {
        format!(
            "<form method=\"post\"><input type=\"hidden\" name=\"csrf\" value=\"{token}\">{inner}</form>"
        )
    };
    let name = cut(&who.name, 80);
    let mut body = format!(
        "<div class=\"top\"><span class=\"chip\">{}</span></div><h1>{name}</h1><p>{}</p>",
        chip(who),
        cut(who.email.as_deref().unwrap_or_default(), 254)
    );
    if !who.joined {
        body += &form("<button class=\"p\" name=\"action\" value=\"link\">New link</button>");
    }
    if last {
        body += "<p>The only owner. Make somebody else an owner before this one goes.</p>";
    } else {
        body += &form(&format!(
            "{}<button name=\"action\" value=\"role\">Save role</button>",
            role_field(&who.role)
        ));
        let keys = match who.closes {
            0 => String::new(),
            1 => "<p>1 key collection that only they can open stays closed.</p>".into(),
            n => format!("<p>{n} key collections that only they can open stay closed.</p>"),
        };
        let _ = write!(
            body,
            "<details><summary>Remove…</summary><p>{name} and all their agents lose access now, for good. What they shared stays.</p>{keys}{}</details>",
            form(&format!(
                "<button class=\"p\" name=\"action\" value=\"remove\">Remove {name}</button>"
            ))
        );
    }
    let main = format!(
        "<div class=\"bar\"><p><a href=\"/people\">← Back to people</a></p></div><article class=\"card\">{body}</article>"
    );
    layout(200, &who.name, " class=\"wide\"", &main)
}
async fn one(State(app): AppRef, Path(id): Path<Id>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(home::front(&format!("/people/{id}")).show(&app, &parts, 200, None));
        };
        let shown = Team::open(&app, &caller).await.and_then(|team| {
            let (who, last) = team.one(id)?;
            Ok(person_page(&app, &caller, who, last))
        });
        Ok(shown.unwrap_or_else(refused))
    };
    run.await.unwrap_or_else(failed)
}
async fn one_post(State(app): AppRef, Path(id): Path<Id>, request: Request) -> Response {
    let run = async {
        let path = format!("/people/{id}");
        let (parts, form) = submitted(&app, request).await?;
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(home::front(&path).post(&app, &parts, &form).await);
        };
        if !csrf_valid(&app, &holder(&caller), &path, &form.csrf) {
            return Err(ErrorCode::Forbidden);
        }
        let done = match form.action.as_str() {
            "role" if ROLES.iter().any(|r| r.0 == form.role) => {
                let saved = team::set_role(&app, &caller, id, &form.role).await;
                saved.map(|()| redirect(PATH))
            }
            "link" => {
                let made = team::relink(&app, &caller, id).await;
                made.map(|link| link_page(&link))
            }
            "remove" => {
                let removed = team::remove(&app, &caller, id).await;
                removed.map(|()| redirect(PATH))
            }
            _ => return Err(ErrorCode::InvalidInput),
        };
        Ok(done.unwrap_or_else(refused))
    };
    run.await.unwrap_or_else(failed)
}
