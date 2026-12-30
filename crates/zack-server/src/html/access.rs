//! Who may use what, until when, in one list, and every line ends with one press. What there is
//! comes from `crate::access`. This page knows no thing of its own.
use super::*;
use crate::{
    access, hub,
    road::{self, Asker, Beside},
};
use zack_proto::{
    access::{End, Reads, Receiver, Stands, Thing, Way, What},
    screen::{Did, Ended, TurnState, What as Act},
};

pub(super) const PATH: &str = "/access";

pub(super) fn routes() -> Router<Arc<App>> {
    let here = || routing::get(async || redirect(PATH));
    Router::new()
        .route(PATH, routing::get(show).post(save))
        // What were lists of their own once.
        .route("/tools", here())
        .route("/computers", here())
}
const INTRO: Words = Words(|| format!("<h1>{}</h1>", t!("access.sign_in")));
fn sign_in() -> SignIn<'static> {
    SignIn {
        path: PATH,
        intro: INTRO,
        front: false,
        kept: String::new(),
    }
}
const ADD: &str = "<code>zack computer add</code>";
/// The words above a kind of thing, and what stands there while there is none.
fn kinds() -> [(What, &'static str, String); 6] {
    let none = String::new;
    [
        (
            What::Machine,
            t!("access.computers"),
            t!("access.no_computers", command = ADD),
        ),
        (What::Screen, t!("access.screens"), none()),
        (
            What::Service,
            t!("access.services"),
            t!("access.no_services").into(),
        ),
        (What::Shelf, t!("access.folders"), none()),
        (
            What::Visit,
            t!("access.visitors"),
            t!("access.no_visitors").into(),
        ),
        (
            What::Key,
            t!("access.keys"),
            t!("access.no_key_open").into(),
        ),
    ]
}
/// The names of keys are there in full, as far as they have room at all.
const KEYS: usize = 1000;
/// To whom, escaped. A name stays as it was written.
fn who(to: &Receiver) -> String {
    let words = to.words();
    match to {
        Receiver::Person {
            me: false,
            agents: false,
            ..
        } => cut(&words, 140),
        _ => cut(&worded(&words), 140),
    }
}
/// The name of a thing as it was written, or words where nobody here knows one. Escaped.
fn title(thing: &Thing, most: usize) -> String {
    match thing.name.is_empty() {
        true => cut(&worded(thing.title()), most),
        false => cut(thing.title(), most),
    }
}
/// How far a way goes and when it ends. Escaped.
fn terms(thing: &Thing, way: &Way) -> String {
    if way.ending {
        return worded(thing.asked()).into_owned();
    }
    let mut all = vec![match thing.kind {
        What::Key => {
            let machine = cut(thing.at.as_deref().unwrap_or_default(), 120);
            let sealed = cut(&thing.sealed.join(", "), KEYS);
            match thing.reads() {
                Reads::All => t!("access.key_on", machine = machine),
                Reads::Some => t!("access.key_some_on", machine = machine, sealed = sealed),
                Reads::Nothing => t!("access.key_used_on", machine = machine),
            }
        }
        _ if thing.state == Stands::Waiting => worded(thing.says()).into_owned(),
        _ => worded(thing.may(way.level)).into_owned(),
    }];
    all.extend(
        way.part
            .as_ref()
            .map(|part| t!("access.only_part", part = cut(part, 120))),
    );
    all.push(match (way.until, way.issue) {
        (Some(until), _) => t!("access.until", time = home::clock(until)),
        (None, Some(issue)) => {
            t!(
                "access.until_the_issue_closes",
                issue = way
                    .issue_key
                    .clone()
                    .unwrap_or_else(|| format!("Z-{issue}"))
            )
        }
        (None, None) => t!("access.until_somebody_ends_it").into(),
    });
    all.extend(
        way.used
            .map(|at| t!("access.last_used", at = home::ago(at))),
    );
    all.join(" · ")
}
/// How a button names what it ends.
fn value(action: &str, thing: &Thing, way: Option<&Way>) -> String {
    let way = way.map_or(String::new(), |way| way.id.to_string());
    let kind = zack_core::access::wire(&thing.kind);
    format!("{action}:{kind}:{}:{way}", thing.id)
}
/// The same for a page that ends one thing by itself.
pub(super) fn ends(kind: What, thing: Id, way: Id) -> String {
    format!("end:{}:{thing}:{way}", zack_core::access::wire(&kind))
}
fn pressed(action: &str) -> Option<End> {
    let mut parts = action.splitn(4, ':');
    let what = parts.next()?;
    let end = End {
        kind: zack_core::access::unwire(parts.next()?).ok()?,
        thing: parts.next()?.parse().ok()?,
        way: match (what, parts.next()?) {
            ("end", way) => Some(way.parse().ok()?),
            ("remove", "") => None,
            _ => return None,
        },
    };
    Some(end)
}
fn tick(computer: Id) -> String {
    format!("others-{computer}")
}
/// Whatever else is signed in on this computer would stay behind when it is removed. So it is named, and
/// goes as well as long as nobody says otherwise.
fn others(beside: &[Beside], computer: Id) -> String {
    let mut names: Vec<String> = vec![];
    for one in beside.iter().filter(|one| one.computer == computer) {
        let name = match one.own {
            true => t!("road.the_app").into(),
            false => cut(&one.name, 80),
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    if names.is_empty() {
        return String::new();
    }
    format!(
        "<label class=\"c\"><input type=\"checkbox\" name=\"{}\" value=\"1\" checked><span>{}</span></label>",
        tick(computer),
        t!("road.beside", names = names.join(", "))
    )
}
/// `failed` is the press that did not work: its row says so.
fn block(thing: &Thing, beside: &[Beside], failed: Option<End>) -> String {
    let here = |way: Option<Id>| {
        let this = End {
            kind: thing.kind,
            thing: thing.id,
            way,
        };
        match failed == Some(this) {
            true => note(Some(t!("access.still_open"))),
            false => String::new(),
        }
    };
    let name = title(
        thing,
        match thing.kind {
            What::Key => KEYS,
            _ => 120,
        },
    );
    // The logo is that of the system of a computer. Its name is what a person called it.
    let logo = mark::known(match thing.kind {
        What::Machine | What::Screen => &thing.about,
        What::Visit => "",
        _ => &thing.name,
    });
    let linked = match &thing.page {
        Some(page) => format!("<a href=\"{}\">{name}</a>", esc(page)),
        None => name.clone(),
    };
    let about = match thing.about.as_str() {
        "" => String::new(),
        about => format!("{} · ", cut(&worded(about), 120)),
    };
    let says = worded(thing.says());
    let mut out = format!(
        "<li class=\"thing\"><p><b>{logo}{linked}</b><small>{about}{says}</small></p>{}",
        here(None)
    );
    for way in &thing.ways {
        let end = match way.ends {
            true => format!(
                "<button name=\"action\" value=\"{}\" aria-label=\"{}\">{}</button>",
                value("end", thing, Some(way)),
                t!(
                    "access.end_for",
                    what = title(thing, 60),
                    who = who(&way.to)
                ),
                t!("access.end")
            ),
            false => String::new(),
        };
        let _ = write!(
            out,
            "<div><span>{}<small>{}</small></span>{end}</div>{}",
            who(&way.to),
            terms(thing, way),
            here(Some(way.id))
        );
    }
    if thing.ways.is_empty() && !matches!(thing.state, Stands::Leaving) {
        let _ = write!(out, "<div><small>{}</small></div>", t!("access.nobody_may"));
    }
    if thing.removable {
        let _ = write!(
            out,
            "<details><summary>{}</summary><p>{}</p>{}<button name=\"action\" value=\"{}\">{}</button></details>",
            t!("access.remove_more"),
            t!("access.remove_about"),
            others(beside, thing.id),
            value("remove", thing, None),
            t!("access.remove_name", name = name)
        );
    }
    out + "</li>"
}

/// What agents wanted and did at the screens, for the person whose computers these are.
fn history(all: &[(String, Did)]) -> String {
    let mut list = Bounded::new(24_000);
    for (to, did) in all.iter().take(50) {
        let (agent, from, to) = (esc(&did.agent), esc(&did.from), esc(to));
        let what = match did.what {
            Act::Now(TurnState::Asks) => t!("screens.did_ask"),
            Act::Now(TurnState::Looks) => t!("screens.did_look"),
            Act::Now(TurnState::Acts) => t!("screens.did_act"),
            Act::Ended(Ended::Refused) => t!("screens.did_refused"),
            Act::Ended(Ended::Unanswered) => t!("screens.did_unanswered"),
            Act::Ended(Ended::Stopped) => t!("screens.did_stopped"),
            Act::Ended(Ended::Escape) => t!("screens.did_escape"),
            Act::Ended(Ended::Off) => t!("screens.did_off"),
            Act::Ended(Ended::Time) => t!("screens.did_time"),
            Act::Ended(Ended::Left) => t!("screens.did_left"),
            Act::Ended(Ended::Unheard) => t!("screens.did_unheard"),
        };
        list.push(&format!(
            "<li><p><b>{}</b><small>{what} · {}</small></p></li>",
            t!("screens.did_who", agent = agent, from = from, to = to),
            home::clock(did.at),
        ));
    }
    format!(
        "<details><summary>{}</summary><ul class=\"rows\">{}</ul></details>",
        t!("screens.history"),
        list.html
    )
}
/// What belongs to a kind and is looked at once in a while. This is the only way there.
fn more(pages: &[(&str, &str)]) -> String {
    let links = pages
        .iter()
        .map(|(page, name)| format!("<a href=\"{page}\">{name}</a>"));
    format!("<p class=\"more\">{}</p>", links.collect::<String>())
}

/// With a press that did not work it is the same list, with its row saying so. Without that row there
/// is nothing left to say it at.
async fn page(
    app: &App,
    caller: &Caller,
    failed: Option<(End, ErrorCode)>,
) -> Result<Response, ErrorCode> {
    let all = access::all(app, caller).await?.things;
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let asker = Asker::of(&mut tx, p, true).await?;
    let beside = road::beside(&mut tx, &asker).await?;
    let log = asker.log(&mut tx).await?;
    drop(tx);
    if let Some((end, code)) = failed {
        let way = |t: &Thing| end.way.is_none_or(|id| t.ways.iter().any(|w| w.id == id));
        let there = |t: &Thing| t.kind == end.kind && t.id == end.thing && way(t);
        if !all.iter().any(there) {
            return Err(code);
        }
    }
    let status = failed.map_or(200, |(_, code)| code.http_status());
    let token = csrf(app, &holder(caller), PATH);
    let mut main = format!(
        "<div class=\"bar\"><p><a href=\"/\">{}</a></p></div><section class=\"card\" id=\"access\"><h1>{}</h1><p>{}</p><p class=\"fine\">{}</p></section>",
        t!("html.back_to_inbox"),
        t!("access.access"),
        t!("access.intro"),
        t!("map.as_of", time = home::clock(Utc::now()))
    );
    let mut room = Bounded::new(30_000);
    for (kind, title, none) in kinds() {
        let things: Vec<&Thing> = all.iter().filter(|thing| thing.kind == kind).collect();
        let more = match kind {
            What::Service if caller.admin => offers(&things),
            What::Machine if !things.is_empty() => {
                format!(
                    "{}<p class=\"fine\">{}</p>{}",
                    if log.is_empty() {
                        String::new()
                    } else {
                        history(&log)
                    },
                    t!("access.about_the_way", add = ADD),
                    more(&[
                        ("/runner", t!("runner.automatic_start")),
                        ("/ssh-key", t!("trust.ssh_key")),
                    ])
                )
            }
            What::Visit => more(&[
                ("/help", t!("access.help_a_customer")),
                ("/outside", t!("rooms.open_to_people_outside")),
            ]),
            What::Key => more(&[
                ("/keys", t!("access.stored_keys")),
                ("/keys/use", t!("trust.keys_in_use")),
            ]),
            _ => String::new(),
        };
        if things.is_empty() && none.is_empty() {
            continue;
        }
        let mut card = format!("<section class=\"card\"><h2>{title}</h2>");
        if things.is_empty() {
            if more.is_empty() || kind != What::Service {
                let _ = write!(card, "<p>{none}</p>");
            }
        } else {
            let mut rows = String::new();
            for thing in &things {
                let row = block(thing, &beside, failed.map(|one| one.0));
                if !room.push(&row) {
                    break;
                }
                rows += &row;
            }
            let _ = write!(
                card,
                "<form method=\"post\" action=\"{PATH}\"><input type=\"hidden\" name=\"csrf\" value=\"{token}\"><ul class=\"rows ends\">{rows}</ul></form>"
            );
            // Whoever ends agents at a computer also ends what it hands out.
            if kind == What::Machine && things.iter().any(|t| t.ways.iter().any(|way| way.ends)) {
                let _ = write!(card, "<p class=\"fine\">{}</p>", t!("road.shares_end"));
            }
            if room.full {
                let _ = write!(card, "<p>{}</p>", t!("access.there_are_more"));
            }
        }
        main += &card;
        main += &more;
        main += "</section>";
    }
    let main = format!("{main}<script>{}</script>", home::FRESH);
    let mut page = layout(status, t!("access.access"), " class=\"wide\"", &main);
    page.headers_mut()
        .insert(header::CONTENT_SECURITY_POLICY, home::WITH_FRESH.clone());
    Ok(page)
}
/// What an owner or admin can still connect.
fn offers(connected: &[&Thing]) -> String {
    let mut rows = String::new();
    for known in &hub::KNOWN {
        let page = format!("/tools/{}", known.slug);
        if connected.iter().all(|one| one.page.as_ref() != Some(&page)) {
            let _ = write!(
                rows,
                "<li><a href=\"{page}\"><span><b>{}{}</b><small>{}</small></span><span class=\"chip\">{}</span></a></li>",
                mark::known(&known.name),
                known.name,
                worded(&known.about),
                t!("access.connect")
            );
        }
    }
    let own = format!(
        "<p class=\"more\"><a href=\"{}\">{}</a></p>",
        tools::OWN,
        t!("access.another_service")
    );
    // Whoever has one already came for that one.
    match (rows.is_empty(), connected.is_empty()) {
        (true, _) => own,
        (_, true) => format!("<ul class=\"rows\">{rows}</ul>{own}"),
        _ => format!(
            "<details><summary>{}</summary><ul class=\"rows\">{rows}</ul>{own}</details>",
            t!("access.connect_a_service")
        ),
    }
}
async fn show(State(app): AppRef, request: Request) -> Response {
    let run = async {
        let (parts, _) = request.into_parts();
        match person(&app, &parts).await? {
            Some(caller) => page(&app, &caller, None).await,
            None => Ok(sign_in().show(&app, &parts, 200, None)),
        }
    };
    run.await.unwrap_or_else(failed)
}
async fn save(State(app): AppRef, request: Request) -> Response {
    let run = async {
        let (parts, form) = submitted(&app, request).await?;
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(sign_in().post(&app, &parts, &form).await);
        };
        if !csrf_valid(&app, &holder(&caller), PATH, &form.csrf) {
            return Err(ErrorCode::Forbidden);
        }
        let what = pressed(&form.action).ok_or(ErrorCode::InvalidInput)?;
        let beside = form.ticks.contains_key(&tick(what.thing));
        match access::end(&app, &caller, what, beside).await {
            // It ended by itself in between, or in another window. That is what they wanted.
            Ok(()) | Err(ErrorCode::NotFound) => Ok(redirect(PATH)),
            Err(code) => page(&app, &caller, Some((what, code))).await,
        }
    };
    run.await.unwrap_or_else(failed)
}
