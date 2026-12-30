//! Services that agents may use. An owner or admin signs in here once and says for whom. Only the
//! browser session of a person gets here, since the sign-in of the app lies in a file that every
//! agent on that computer can read.
use super::*;
use crate::hub::{
    self, Known, SignsIn, Trouble,
    account::{self, Allowed, CALLBACK},
    setup::{self, Change, Mine, Shown, Somebody},
};
use axum::extract::Query;
use zack_core::{
    rights::{Ends, Given, WEEK, end_pass, says},
    services::{whose, words as spelled},
};
use zack_proto::{Level, PassTo, Role};

const PATH: &str = "/tools";
/// To connect one that Zack does not know.
pub(super) const OWN: &str = "/tools/another";
const INTRO: Words = Words(|| intro(t!("hub.intro_title"), t!("hub.intro_text")));

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route(CALLBACK, routing::get(back))
        .route(OWN, routing::get(own_show).post(own_post))
        .route("/tools/{slug}", routing::get(one).post(one_post))
        .route(
            account::CLIENT,
            routing::get(async |State(app): AppRef| {
                axum::Json(account::document(&app.core.public_origin))
            }),
        )
}
fn sign_in(path: &str) -> SignIn<'_> {
    SignIn {
        path,
        intro: INTRO,
        front: false,
        kept: String::new(),
    }
}
fn path(known: &Known) -> String {
    format!("{PATH}/{}", known.slug)
}
/// The same from an address that anybody wrote. Whether it is there is said after the sign-in.
fn at(slug: &str) -> Result<String, ErrorCode> {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    match (1..=40).contains(&slug.len()) && slug.bytes().all(plain) {
        true => Ok(format!("{PATH}/{slug}")),
        false => Err(ErrorCode::NotFound),
    }
}
pub(super) fn wide(status: u16, title: &str, back: (&str, &str), main: &str) -> Response {
    let main = format!(
        "<div class=\"bar\"><p><a href=\"{}\">{}</a></p></div>{main}",
        back.0, back.1
    );
    layout(status, title, " class=\"wide\"", &main)
}

// A service that Zack does not know

async fn own_page(
    app: &App,
    caller: &Caller,
    message: Option<&str>,
) -> Result<Response, ErrorCode> {
    if !caller.admin {
        return Err(ErrorCode::Forbidden);
    }
    let csrf = csrf(app, &holder(caller), OWN);
    let main = format!(
        "<section class=\"card\">{}<h1>{another}</h1><form method=\"post\"><input type=\"hidden\" name=\"csrf\" value=\"{csrf}\"><p>{any_mcp}</p><label class=\"f\">{name}<input class=\"t\" name=\"name\" maxlength=\"40\" autocomplete=\"off\" required></label><label class=\"f\">{address}<input class=\"t\" name=\"endpoint\" type=\"url\" placeholder=\"https://mcp.example.com\" autocomplete=\"off\" required></label><label class=\"f\">{key_if_given}<input class=\"t\" name=\"value\" type=\"password\" autocomplete=\"off\"></label><button class=\"p\" name=\"action\" value=\"add\">{connect}</button></form></section>",
        note(message),
        connect = t!("hub.connect"),
        another = t!("access.another_service"),
        name = t!("hub.name"),
        any_mcp = t!("hub.another_text"),
        address = t!("hub.address"),
        key_if_given = t!("hub.key_if_any")
    );
    Ok(wide(
        200,
        t!("access.another_service"),
        (access::PATH, t!("tools.back_to_access")),
        &main,
    ))
}
async fn own_show(State(app): AppRef, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        match person(&app, &parts).await? {
            None => Ok(sign_in(OWN).show(&app, &parts, 200, None)),
            Some(caller) => own_page(&app, &caller, None).await,
        }
    };
    run.await.unwrap_or_else(failed)
}
async fn own_post(State(app): AppRef, request: Request) -> Response {
    let run = async {
        let (parts, form) = submitted(&app, request).await?;
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(sign_in(OWN).post(&app, &parts, &form).await);
        };
        if !csrf_valid(&app, &holder(&caller), OWN, &form.csrf) {
            return Err(ErrorCode::Forbidden);
        }
        add(&app, &caller, &form).await
    };
    run.await.unwrap_or_else(failed)
}
/// A service that Zack does not know, from its name and address.
fn own(name: &str, address: &str) -> Result<Known, &'static str> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let plain = |c: char| c.is_alphanumeric() || " .-_".contains(c);
    let slug = spelled(&name).join("-");
    let ascii = slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !name.chars().all(plain)
        || !ascii
        || !(1..=40).contains(&slug.len())
        || !slug.starts_with(|c: char| c.is_ascii_lowercase())
        // The addresses of pages of their own.
        || slug == "callback"
        || slug == "another"
    {
        return Err(t!("hub.bad_name"));
    }
    let url = reqwest::Url::parse(address.trim()).ok();
    let url =
        url.filter(|url| account::plain(url) && url.query().is_none() && url.fragment().is_none());
    let Some(url) = url.map(String::from).filter(|url| url.len() <= 2000) else {
        return Err(t!("hub.bad_address"));
    };
    Ok(Known {
        slug: slug.into(),
        name: name.into(),
        about: "".into(),
        url: url.into(),
        signs_in: SignsIn::Nobody,
        own: true,
    })
}
async fn add(app: &Arc<App>, caller: &Caller, form: &Form) -> Result<Response, ErrorCode> {
    drop(Change::begin(app, caller).await?);
    let mut known = match own(&form.name, &form.endpoint) {
        Ok(known) => known,
        Err(why) => return own_page(app, caller, Some(why)).await,
    };
    let change = Change::begin(app, caller).await?;
    if !change.free(app, &known.slug).await? {
        let why = t!("hub.name_taken");
        return own_page(app, caller, Some(why)).await;
    }
    let key = form
        .value
        .as_ref()
        .filter(|key| !key.expose().trim().is_empty());
    if let Some(key) = key {
        known.signs_in = SignsIn::Key;
        let Ok(allowed) = Allowed::key(&known, key) else {
            return own_page(app, caller, Some(t!("hub.bad_key"))).await;
        };
        return connect(app, caller, &known, Some(allowed)).await;
    }
    let change = Change::begin(app, caller).await?;
    let server = change.connect(app, caller, &known, None).await?;
    match hub::list(app, caller.principal.workspace, &server).await {
        Ok(()) => Ok(redirect(&path(&known))),
        // It wants to know who asks, and says itself where that is decided.
        Err(Trouble::SignIn) => {
            known.signs_in = SignsIn::Shared(&[]);
            let change = Change::begin(app, caller).await?;
            change.connect(app, caller, &known, None).await?;
            go(app, caller, &known).await
        }
        Err(Trouble::Code(code)) => Err(code),
        Err(trouble) => own_page(app, caller, Some(&words(&known, &trouble))).await,
    }
}

// One service

pub(super) fn receiver(team: &[Somebody], me: Id, to: &PassTo) -> String {
    let named = |id: &Id| team.iter().find(|one| one.id == *id);
    match to {
        PassTo::Everyone => t!("hub.everyone").into(),
        PassTo::Role(Role::Owner) => t!("hub.owners").into(),
        PassTo::Role(Role::Admin) => t!("hub.admins").into(),
        PassTo::Role(Role::Member) => t!("hub.members").into(),
        PassTo::Person(id) if *id == me => t!("hub.you_and_agents").into(),
        PassTo::Person(id) => named(id).map_or(t!("hub.somebody").into(), |one| {
            t!("hub.and_agents", who = short(&one.name, 60))
        }),
        PassTo::Agent(id) => named(id).map_or(t!("hub.an_agent").into(), |one| match &one.of {
            Some(of) => t!(
                "hub.agent_of",
                who = short(&one.name, 60),
                of = short(of, 60)
            ),
            None => short(&one.name, 60),
        }),
    }
}
/// How a form names a receiver.
pub(super) fn chosen(text: &str) -> Option<PassTo> {
    Some(match text.split_once(':') {
        None if text == "everyone" => PassTo::Everyone,
        None if text == "owners" => PassTo::Role(Role::Owner),
        None if text == "admins" => PassTo::Role(Role::Admin),
        None if text == "members" => PassTo::Role(Role::Member),
        Some(("person", id)) => PassTo::Person(id.parse().ok()?),
        Some(("agent", id)) => PassTo::Agent(id.parse().ok()?),
        _ => return None,
    })
}
/// When a pass ends, for the list.
fn ends(shown: &Shown, pass: &Given) -> String {
    let issue = pass.issue.and_then(|id| shown.issues.get(&id));
    match (issue, pass.until) {
        (Some(number), _) => t!("hub.ends_with", issue = number),
        (None, Some(at)) => t!(
            "hub.ends_at",
            when = format!(
                "{}{}",
                worded(&at.format("%b %-d").to_string()),
                at.format(", %H:%M UTC")
            )
        ),
        (None, None) => t!("hub.ends_never").into(),
    }
}
/// How long the pressed button gives access. What changes things ends by itself if nobody says more.
fn lasts(form: &Form) -> Result<Ends<'_>, ErrorCode> {
    let action = form.action.as_str();
    Ok(match (action, form.ticks.get(action).map(String::as_str)) {
        ("give" | "work", Some("8h")) => Ends::After(TimeDelta::hours(8)),
        ("give" | "work", Some("7d")) | ("work", None) => Ends::After(WEEK),
        ("give" | "work", Some("stop")) | (_, None) => Ends::Never,
        _ => return Err(ErrorCode::InvalidInput),
    })
}
/// The choice of that for one button.
fn how_long(action: &str, preset: &str) -> String {
    let mut options = String::new();
    for (value, text) in [
        ("8h", t!("hub.for_8_hours")),
        ("7d", t!("hub.for_7_days")),
        ("stop", t!("hub.until_i_stop")),
    ] {
        let on = if value == preset { " selected" } else { "" };
        let _ = write!(options, "<option value=\"{value}\"{on}>{text}</option>");
    }
    format!(
        "<label class=\"f\">{how_long}<select class=\"t\" name=\"{action}\">{options}</select></label>",
        how_long = t!("hub.how_long")
    )
}
/// The room for tools and for people, in bytes.
const TOOLS: usize = 16_000;
const PEOPLE: usize = 9_000;

fn connect_page(
    app: &App,
    caller: &Caller,
    known: &Known,
    mine: Option<&Mine>,
    message: Option<&str>,
) -> Response {
    let (name, about) = (esc(&known.name), esc(&worded(&known.about)));
    let how = match known.signs_in {
        SignsIn::Shared(_) => t!("hub.how_shared", name = name),
        SignsIn::Key => t!("hub.how_key").into(),
        SignsIn::Each(_) => t!("hub.how_each", name = name),
        SignsIn::Nobody => t!("hub.how_none", name = name),
    };
    let body = match caller.admin {
        true if mine.is_some_and(|mine| mine.client.is_none()) => format!(
            "<p>{how}</p><p>{google_first}</p><a class=\"p\" href=\"/google\">{set_up_google}</a>",
            google_first = t!("hub.google_first"),
            set_up_google = t!("hub.set_up_google")
        ),
        true => format!(
            "<p>{how}</p><form method=\"post\"><input type=\"hidden\" name=\"csrf\" value=\"{}\">{}<button class=\"p\" name=\"action\" value=\"connect\">{connect_it}</button></form>",
            csrf(app, &holder(caller), &path(known)),
            key_field(known),
            connect_it = t!("hub.connect_it", name = name)
        ),
        false => format!(
            "<p>{nobody_connected}</p>",
            nobody_connected = t!("hub.nobody_connected")
        ),
    };
    let main = format!(
        "<article class=\"card\">{}<h1>{}{name}</h1><p>{about}</p>{body}</article>",
        note(message),
        mark::service(&known.name)
    );
    wide(
        200,
        &known.name,
        (access::PATH, t!("tools.back_to_access")),
        &main,
    )
}
fn key_field(known: &Known) -> String {
    match known.signs_in {
        SignsIn::Key => {
            format!(
                "<label class=\"f\">{key}<input class=\"t\" name=\"value\" type=\"password\" autocomplete=\"off\" required></label>",
                key = t!("hub.key")
            )
        }
        _ => String::new(),
    }
}
fn service_page(
    app: &App,
    caller: &Caller,
    known: &Known,
    shown: &Shown,
    mine: Option<&Mine>,
    message: Option<&str>,
) -> Response {
    let me = caller.principal.actor;
    let name = esc(&known.name);
    let each = matches!(known.signs_in, SignsIn::Each(_));
    let token = csrf(app, &holder(caller), &path(known));
    let form = |inner: &str| {
        format!(
            "<form method=\"post\"><input type=\"hidden\" name=\"csrf\" value=\"{token}\">{inner}</form>"
        )
    };
    let open = |pass: &&Given| pass.level > Level::Ask;
    // Whoever may only ask learns its name, and neither where it is nor how it stands.
    let sees = caller.admin || shown.level > Some(Level::Ask);
    let about = match sees {
        true => format!("<p>{}</p>", esc(&worded(&known.about))),
        false => String::new(),
    };
    let mut main = format!(
        "<section class=\"card\">{}<h1>{}{name}</h1>{about}",
        note(message),
        mark::service(&known.name)
    );
    if sees && shown.signed_out {
        let _ = write!(main, "<p>{ended}</p>", ended = t!("hub.ended", name = name));
        if caller.admin {
            main += &form(&format!(
                "{}<button class=\"p\" name=\"action\" value=\"connect\">{again}</button>",
                key_field(known),
                again = t!("hub.again")
            ));
        }
    }
    // The one question after connecting. Until it is answered, nobody can use anything.
    if caller.admin && !shown.given.iter().any(|pass| open(&pass)) {
        let _ = write!(
            main,
            "<h2>{who_may}</h2><p>{}</p>{}",
            match each {
                true => t!("hub.who_each"),
                false => t!("hub.who_look"),
            },
            form(&format!(
                "<button class=\"p\" name=\"action\" value=\"me\">{only_me}</button><button name=\"action\" value=\"everyone\">{everyone}</button>",
                everyone = t!("hub.everyone"),
                only_me = t!("hub.only_me")
            )),
            who_may = t!("hub.who_may", name = name)
        );
    }
    main += "</section>";
    if let (SignsIn::Each(purpose), Some(mine)) = (known.signs_in, mine) {
        let client = mine.client.as_deref();
        main += &google::card(app, caller, purpose, client, mine.signed_in.as_ref(), None);
    }
    let mut rows = Bounded::new(PEOPLE);
    for pass in &shown.given {
        let theirs = match pass.to {
            PassTo::Person(id) => id == me,
            PassTo::Agent(id) => shown.team.iter().any(|one| one.id == id && one.mine),
            _ => false,
        };
        let everybody = matches!(pass.to, PassTo::Everyone | PassTo::Role(Role::Member));
        if !caller.admin && !theirs && !everybody {
            continue;
        }
        let level = match pass.level {
            Level::Ask => t!("hub.may_ask"),
            Level::Look => t!("hub.may_look"),
            Level::Work => t!("hub.may_work"),
        };
        let end = match caller.admin || theirs {
            true => form(&format!(
                "<input type=\"hidden\" name=\"value\" value=\"{}\"><button name=\"action\" value=\"end\">{end}</button>",
                pass.id,
                end = t!("hub.end")
            )),
            false => String::new(),
        };
        let row = format!(
            "<li><div><span><b>{}</b><small>{level}. {}</small></span>{end}</div></li>",
            esc(&receiver(&shown.team, me, &pass.to)),
            esc(&ends(shown, pass))
        );
        if !rows.push(&row) {
            break;
        }
    }
    if !rows.html.is_empty() {
        let _ = write!(
            main,
            "<section class=\"card\"><h2>{access}</h2><ul class=\"rows ends\">{}</ul>",
            rows.html,
            access = t!("hub.access")
        );
        if caller.admin {
            let mut people = Bounded::new(PEOPLE);
            for one in shown.team.iter().filter(|one| one.id != me) {
                let kind = if one.human { "person" } else { "agent" };
                let to = match one.human {
                    true => PassTo::Person(one.id),
                    false => PassTo::Agent(one.id),
                };
                let option = format!(
                    "<option value=\"{kind}:{}\">{}</option>",
                    one.id,
                    esc(&receiver(&shown.team, me, &to))
                );
                if !people.push(&option) {
                    break;
                }
            }
            let give = format!(
                "<label class=\"f\">{give_to}<select class=\"t\" name=\"role\"><option value=\"person:{me}\">{you_and_agents}</option><option value=\"everyone\">{everyone}</option><option value=\"owners\">{owners}</option><option value=\"admins\">{admins}</option><option value=\"members\">{members}</option>{}</select></label>{look_long}<button name=\"action\" value=\"give\">{may_look}</button>{}<button class=\"q\" name=\"action\" value=\"ask\">{may_ask_it}</button>",
                people.html,
                match each {
                    true => String::new(),
                    false => format!(
                        "{work_long}<button name=\"action\" value=\"work\">{may_work}</button><p class=\"fine\">{asks_each}</p>",
                        work_long = how_long("work", "7d"),
                        may_work = t!("hub.may_work"),
                        asks_each = t!("hub.asks_each")
                    ),
                },
                look_long = how_long("give", "stop"),
                you_and_agents = t!("hub.you_and_agents"),
                everyone = t!("hub.everyone"),
                owners = t!("hub.owners"),
                admins = t!("hub.admins"),
                members = t!("hub.members"),
                may_ask_it = t!("hub.may_ask_it"),
                may_look = t!("hub.may_look"),
                give_to = t!("hub.give_to")
            );
            let _ = write!(
                main,
                "<details><summary>{give}</summary>{}</details>",
                form(&give),
                give = t!("hub.give")
            );
        }
        main += "</section>";
    }
    if sees {
        main += &tools_card(caller, shown, &form);
    }
    if caller.admin {
        let _ = write!(
            main,
            "<section class=\"card\"><details><summary>{disconnect}</summary><p>{nobody} {}</p>{}</details></section>",
            match known.signs_in {
                SignsIn::Shared(_) => t!("hub.gone_shared", name = name),
                SignsIn::Key => t!("hub.gone_key", name = name),
                SignsIn::Each(_) => t!("hub.gone_each").into(),
                SignsIn::Nobody => t!("hub.gone_none").into(),
            },
            form(&format!(
                "<button class=\"p\" name=\"action\" value=\"disconnect\">{disconnect_it}</button>",
                disconnect_it = t!("hub.disconnect_it", name = name)
            )),
            disconnect = t!("hub.disconnect"),
            nobody = t!("hub.nobody_more", name = name)
        );
    }
    wide(
        200,
        &known.name,
        (access::PATH, t!("tools.back_to_access")),
        &main,
    )
}
fn tools_card(caller: &Caller, shown: &Shown, form: &dyn Fn(&str) -> String) -> String {
    let mut out = format!(
        "<section class=\"card\"><h2>{tools}</h2>",
        tools = t!("hub.tools")
    );
    let of = |state: &str| {
        let state = state.to_owned();
        let fits = move |tool: &&setup::Listed| tool.state == state;
        shown.tools.iter().filter(fits)
    };
    let mut room = Bounded::new(TOOLS);
    // Whatever needs a decision comes first and is not folded away.
    for (state, title, button) in [
        ("waits", t!("hub.changed"), t!("hub.switch_on")),
        ("off", t!("hub.switched_off"), t!("hub.switch_on")),
        ("on", t!("hub.switched_on"), t!("hub.switch_off")),
    ] {
        let count = of(state).count();
        if count == 0 {
            continue;
        }
        let fold = if state == "waits" { " open" } else { "" };
        let mut rows =
            format!("<details{fold}><summary>{title}: {count}</summary><ul class=\"rows ends\">");
        for tool in of(state) {
            let press = match caller.admin {
                true => form(&format!(
                    "<input type=\"hidden\" name=\"name\" value=\"{}\"><button name=\"action\" value=\"{}\">{button}</button>",
                    esc(&tool.name),
                    if state == "on" { "off" } else { "on" }
                )),
                false => String::new(),
            };
            let kind = match (tool.read_only, tool.destructive) {
                (true, _) => "",
                (_, false) => t!("hub.changes"),
                _ => t!("hub.asks_first"),
            };
            let row = format!(
                "<li><div><span><b>{}</b><small>{kind} {}</small></span>{press}</div></li>",
                esc(&tool.name),
                cut(&tool.about, 160)
            );
            if !room.push(&row) {
                let _ = write!(
                    rows,
                    "<li><div><small>{}</small></div></li>",
                    t!("hub.more")
                );
                break;
            }
            rows += &row;
        }
        out += &rows;
        out += "</ul></details>";
    }
    out + "</section>"
}
/// The service behind an address. One that somebody added here is only there for those who may use it.
async fn named(app: &App, caller: &Caller, slug: &str) -> Result<Known, ErrorCode> {
    if let Some(known) = hub::known(slug) {
        return Ok(known.clone());
    }
    let found = setup::show(app, caller, slug).await?;
    let found = found.ok_or(ErrorCode::NotFound)?;
    match (caller.admin, found.level) {
        (true, _) | (_, Some(Level::Look | Level::Work)) => Ok(found.server.known()),
        // Its host is no news for whoever may only ask, on no page of it.
        (_, Some(Level::Ask)) => Ok(Known {
            about: "".into(),
            ..found.server.known()
        }),
        (_, None) => Err(ErrorCode::NotFound),
    }
}
/// Whichever page this person gets of this service.
async fn shown(
    app: &App,
    caller: &Caller,
    known: &Known,
    message: Option<&str>,
) -> Result<Response, ErrorCode> {
    let mine = match known.signs_in {
        SignsIn::Each(purpose) => Some(setup::mine(app, caller, purpose).await?),
        _ => None,
    };
    let mine = mine.as_ref();
    let found = setup::show(app, caller, &known.slug).await?;
    if let Some(found) = found.filter(|found| found.server.listed_at.is_some())
        && (caller.admin || found.level.is_some())
    {
        return Ok(service_page(app, caller, known, &found, mine, message));
    }
    Ok(connect_page(app, caller, known, mine, message))
}
async fn one(State(app): AppRef, Path(slug): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        match person(&app, &parts).await? {
            None => Ok(sign_in(&at(&slug)?).show(&app, &parts, 200, None)),
            Some(caller) => {
                let known = named(&app, &caller, &slug).await?;
                shown(&app, &caller, &known, None).await
            }
        }
    };
    run.await.unwrap_or_else(failed)
}

fn words(known: &Known, trouble: &Trouble) -> String {
    let name = &known.name;
    tracing::warn!(
        service = &*known.slug,
        trouble = trouble.kind(),
        "a service was not connected"
    );
    match trouble {
        Trouble::SignIn | Trouble::Rejected(_) => {
            t!("hub.refused", name = name)
        }
        Trouble::Barred => {
            t!("hub.not_public", name = name)
        }
        _ => t!("hub.away", name = name),
    }
}
/// Connects a service, with the sign-in if it needs one, and reads its tools.
async fn connect(
    app: &Arc<App>,
    caller: &Caller,
    known: &Known,
    allowed: Option<account::Allowed>,
) -> Result<Response, ErrorCode> {
    let change = Change::begin(app, caller).await?;
    let server = change.connect(app, caller, known, allowed.as_ref()).await?;
    match hub::list(app, caller.principal.workspace, &server).await {
        // Reloading the page that follows sends nothing again.
        Ok(()) => Ok(redirect(&path(known))),
        Err(Trouble::Code(code)) => Err(code),
        Err(trouble) => shown(app, caller, known, Some(&words(known, &trouble))).await,
    }
}
/// Begins the sign-in at a service.
async fn go(app: &App, caller: &Caller, known: &Known) -> Result<Response, ErrorCode> {
    match account::begin(app, caller, known).await {
        Ok(address) => Ok(onward(&known.name, &address)),
        Err(Trouble::Code(code)) => Err(code),
        Err(trouble) => shown(app, caller, known, Some(&words(known, &trouble))).await,
    }
}
/// The way to another site. A form may not lead there itself, so the page does.
pub(super) fn onward(name: &str, address: &str) -> Response {
    let (name, address) = (esc(name), esc(address));
    let head = format!("<meta http-equiv=\"refresh\" content=\"0;url={address}\">");
    let body = format!(
        "<article class=\"card\"><h1>{on_to}</h1><p>{press_allow}</p><a class=\"p\" href=\"{address}\">{continue_to}</a></article>",
        on_to = t!("hub.on_to", name = name),
        press_allow = t!("hub.press_allow"),
        continue_to = t!("hub.continue_to", name = name)
    );
    document(200, t!("hub.on_to_title"), "", &head, &body)
}
async fn one_post(State(app): AppRef, Path(slug): Path<String>, request: Request) -> Response {
    let run = async {
        let path = at(&slug)?;
        let (parts, form) = submitted(&app, request).await?;
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(sign_in(&path).post(&app, &parts, &form).await);
        };
        if !csrf_valid(&app, &holder(&caller), &path, &form.csrf) {
            return Err(ErrorCode::Forbidden);
        }
        let known = named(&app, &caller, &slug).await?;
        let value = || form.value.as_ref().map_or("", |value| value.expose());
        if form.action == "end" {
            // Whoever has it may end it as well.
            let id = value().parse().map_err(|_| ErrorCode::InvalidInput)?;
            let here = setup::show(&app, &caller, &known.slug).await?;
            if !here.is_some_and(|here| here.given.iter().any(|pass| pass.id == id)) {
                return Err(ErrorCode::NotFound);
            }
            let p = caller.principal;
            let mut tx = app.scoped(p.workspace, p.actor).await?;
            end_pass(&mut tx, p.workspace, p.actor, id).await?;
            tx.commit().await.map_err(db)?;
            return Ok(redirect(&path));
        }
        let mut change = Change::begin(&app, &caller).await?;
        if form.action == "connect" {
            drop(change);
            return match (known.signs_in, &form.value) {
                (SignsIn::Shared(_), _) => go(&app, &caller, &known).await,
                (SignsIn::Key, Some(key)) => {
                    let allowed = Allowed::key(&known, key)?;
                    connect(&app, &caller, &known, Some(allowed)).await
                }
                (SignsIn::Key, None) => Err(ErrorCode::InvalidInput),
                _ => connect(&app, &caller, &known, None).await,
            };
        }
        let found = change.shown(&known.slug).await?;
        let found = found.ok_or(ErrorCode::NotFound)?;
        let (server, me) = (found.server.id, caller.principal.actor);
        let connected = found.server.listed_at.is_some();
        let to = match form.action.as_str() {
            "me" => Some(PassTo::Person(me)),
            "everyone" => Some(PassTo::Everyone),
            "give" | "work" | "ask" => Some(chosen(&form.role).ok_or(ErrorCode::InvalidInput)?),
            _ => None,
        };
        match (to, form.action.as_str()) {
            // There is nothing to change with the sign-ins of people.
            (_, "work") if matches!(known.signs_in, SignsIn::Each(_)) => {
                return Err(ErrorCode::InvalidInput);
            }
            (Some(to), action) if connected => {
                let level = match action {
                    "ask" => Level::Ask,
                    "work" => Level::Work,
                    _ => Level::Look,
                };
                let ends = lasts(&form)?;
                // Kept as one language, whoever reads it later.
                let who = async { receiver(&found.team, me, &to) };
                let who = crate::lang::follow(Some("en"), who).await;
                let each = matches!(known.signs_in, SignsIn::Each(_));
                let decision = says(&who, &whose(&known.name, each), level, ends);
                let until = match ends {
                    Ends::After(time) => Some(Utc::now() + time),
                    _ => None,
                };
                let change = change.give(&app, server, to, level, until, &decision);
                change.await?;
            }
            (_, "on" | "off") => {
                let on = form.action == "on";
                change.switch(&app, server, &form.name, on).await?;
            }
            (_, "disconnect") => {
                change.disconnect(&app, server).await?;
                return Ok(redirect(access::PATH));
            }
            _ => return Err(ErrorCode::InvalidInput),
        }
        Ok(redirect(&path))
    };
    run.await.unwrap_or_else(failed)
}

/// What a service adds to the address when it sends the browser back.
#[derive(Deserialize)]
pub(super) struct Back {
    pub state: Option<String>,
    pub code: Option<String>,
    pub iss: Option<String>,
}
async fn back(State(app): AppRef, Query(back): Query<Back>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(redirect(access::PATH));
        };
        let state = back.state.as_deref().unwrap_or_default();
        let (code, issuer) = (back.code.as_deref(), back.iss.as_deref());
        match account::finish(&app, &caller, state, code, issuer).await {
            Ok(Ok(allowed)) => {
                let known = allowed.known.clone();
                connect(&app, &caller, &known, Some(allowed)).await
            }
            Ok(Err((known, trouble))) => {
                shown(&app, &caller, &known, Some(&words(&known, &trouble))).await
            }
            Err(ErrorCode::Expired) => Ok(notice(410, t!("hub.over"), t!("hub.over_text"))),
            Err(code) => Err(code),
        }
    };
    run.await.unwrap_or_else(failed)
}
