//! Work that begins in Slack: an issue made from a message or with `/zack`. The person has the rights
//! they have in Zack, and words of a message stay marked as the words of somebody else.
use super::*;
use crate::{json as reply, keys::sha256, lang, problem};
use axum::response::Response;
use std::sync::Arc;
use zack_core::{
    Envelope as Write, Output,
    access::{Why, explained},
};
use zack_proto::{Fields, Hint, Input, IssueCreateInput, Mode};

/// Slack waits three seconds.
const PATIENCE: Duration = Duration::from_millis(2500);
pub(crate) const MAKE: &str = "zack.issue";

/// Somebody in Slack whom Zack knows, checked with Slack a moment ago.
pub(super) struct Person {
    pub ws: Id,
    pub actor: Id,
    pub role: String,
    pub connector: Id,
    pub bot: Secret,
    /// As they set it in Slack: `de-DE`.
    pub language: Option<String>,
}
pub(super) type Said<T> = Result<T, &'static str>;

pub(super) fn busy(_: ErrorCode) -> &'static str {
    words::busy()
}
/// The connection to this Slack.
pub(super) async fn installed(app: &App, team: &str) -> Result<Option<PgRow>, ErrorCode> {
    let mut tx = app.at_home().await?;
    sqlx::query(
        "SELECT * FROM connectors WHERE workspace_id=zack_current_workspace() AND slack_bot IS NOT NULL AND enabled
         AND archived_at IS NULL AND external_account_id=$1",
    )
    .bind(team)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)
}
pub(super) async fn who(app: &App, team: &str, uid: &str) -> Said<Person> {
    let row = installed(app, team)
        .await
        .map_err(busy)?
        .ok_or(words::apart())?;
    let (ws, connector): (Id, Id) = (row.get("workspace_id"), row.get("id"));
    let bot = token(app.core.root.as_ref().ok_or(words::busy())?, &row).map_err(busy)?;
    let user = app
        .slack
        .call(
            &bot,
            "users.info",
            json!({"user":uid,"include_locale":true}),
        )
        .await;
    let user = match user {
        Ok(user) => user,
        Err(Failure::Permanent("user_unavailable")) => return Err(words::stranger()),
        Err(_) => return Err(words::busy()),
    };
    let (_, email) = member(&user["user"], team)
        .filter(|(id, _)| *id == uid)
        .ok_or(words::stranger())?;
    let mut tx = app.scoped(ws, Id::nil()).await.map_err(busy)?;
    let found: Vec<(Id, String)> = sqlx::query_as(&format!(
        "SELECT a.id,a.role FROM actors a WHERE a.workspace_id=$1 AND a.kind='human' AND lower(a.verified_email)=lower($2) AND {}",
        zack_core::auth::welcome_sql("a")
    ))
    .bind(ws)
    .bind(email)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| busy(db(e)))?;
    let [(actor, role)] = <[_; 1]>::try_from(found).map_err(|_| words::stranger())?;
    Ok(Person {
        ws,
        actor,
        role,
        connector,
        bot,
        language: user["user"]["locale"].as_str().map(str::to_owned),
    })
}

/// Who gets messages from Zack in Slack also works from there. For everybody else it is not on yet.
pub(super) fn listed(app: &App, person: &Person) -> Said<()> {
    enabled_for(app, person.actor)
        .then_some(())
        .ok_or(words::not_on())
}
/// While nothing may be sent, nothing is made or changed either. Slack says that it did not work.
pub(crate) fn off() -> Response {
    reply(503, "")
}

/// Text that Slack shows as it is.
pub(super) fn literal(text: &str) -> String {
    let text = crate::spelled(text);
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
/// Where a message is. The parts come from Slack, but they become a link that somebody presses.
pub(super) fn place(domain: &str, channel: &str) -> Option<String> {
    let plain = |s: &str, extra: &str| {
        (1..=80).contains(&s.len())
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
    };
    (plain(domain, "-.") && plain(channel, ""))
        .then(|| format!("https://{domain}.slack.com/archives/{channel}"))
}
pub(super) fn link(place: &str, ts: &str, thread: Option<&str>) -> Option<String> {
    let stamp = |s: &&str| s.bytes().all(|b| b.is_ascii_digit() || b == b'.') && s.len() <= 40;
    let ts = Some(ts).filter(stamp)?;
    let mut link = format!("{place}/p{}", ts.replace('.', ""));
    if let Some(thread) = thread.filter(stamp).filter(|t| *t != ts) {
        let channel = place.rsplit('/').next()?;
        link += &format!("?thread_ts={thread}&cid={channel}");
    }
    Some(link)
}

pub(crate) fn whisper(text: &str) -> Value {
    json!({"response_type":"ephemeral","text":text})
}
fn answer(value: &Value) -> Response {
    reply(200, value.to_string())
}
/// The later answer to a command. Only Slack's own address may get it.
pub(crate) async fn later(app: &App, url: &str, body: Value) {
    let Ok(to) = app.slack.out(url, "https://hooks.slack.com/") else {
        return;
    };
    if to.json(&body).send().await.is_err() {
        tracing::warn!("Slack did not take a late answer");
    }
}

/// What a line behind `/zack` means.
#[derive(Debug, PartialEq)]
pub(super) enum Order {
    Help,
    Belongs(String),
    Stop,
    Issue {
        title: String,
        project: Option<String>,
        who: Option<String>,
    },
}
/// Names compare without case, spaces and dashes, as people type them.
pub(super) fn same(name: &str) -> String {
    let kept = name.chars().filter(|c| c.is_alphanumeric());
    kept.flat_map(char::to_lowercase).collect()
}
/// `<@U1|anna>` and `<#C1|general>`, if the app is set to send mentions that way.
fn mention(word: &str) -> Option<(char, &str)> {
    let word = word.trim_end_matches([',', '.', ';', ':', '!', '?']);
    if let Some(inner) = word.strip_prefix('<').and_then(|w| w.strip_suffix('>')) {
        let sign = inner.chars().next().filter(|c| matches!(c, '@' | '#'))?;
        let (id, name) = inner[1..].split_once('|').unwrap_or((&inner[1..], ""));
        return Some((sign, if name.is_empty() { id } else { name }));
    }
    let sign = word.chars().next().filter(|c| matches!(c, '@' | '#'))?;
    let name = &word[1..];
    // `#12` is a number in a sentence.
    name.starts_with(char::is_alphabetic)
        .then_some((sign, name))
}
/// A person says it in their language, and Slack has only one command for all.
const STARTS: [&str; 4] = [
    "this channel belongs to ",
    "belongs to ",
    "dieser channel gehört zu ",
    "gehört zu ",
];
impl Order {
    pub fn read(line: &str) -> Self {
        let line = line.trim();
        let low = line.to_lowercase();
        if line.is_empty() || matches!(&*low, "help" | "hilfe") {
            return Self::Help;
        }
        if matches!(&*low, "stop" | "stopp") {
            return Self::Stop;
        }
        for start in STARTS {
            // The same bytes: these letters have no other length in lower case.
            if line
                .get(..start.len())
                .is_some_and(|s| s.to_lowercase() == start)
            {
                let name = line[start.len()..].trim().trim_start_matches('#');
                return Self::Belongs(name.trim_end_matches('.').to_owned());
            }
        }
        let (mut title, mut project, mut who) = (vec![], None, None);
        for word in line.split_whitespace() {
            match mention(word) {
                Some(('#', name)) if project.is_none() => project = Some(name.to_owned()),
                Some(('@', name)) if who.is_none() => who = Some(name.to_owned()),
                _ => title.push(word),
            }
        }
        Self::Issue {
            title: title.join(" "),
            project,
            who,
        }
    }
}

/// A project by the name somebody typed.
pub(super) async fn project(tx: &mut Tx<'_>, ws: Id, name: &str) -> Result<(Id, String), String> {
    let rows: Vec<(Id, String, String, Option<String>)> = sqlx::query_as(
        "SELECT id,name,slug,prefix FROM projects WHERE workspace_id=$1 AND archived_at IS NULL",
    )
    .bind(ws)
    .fetch_all(&mut **tx)
    .await
    .map_err(|e| busy(db(e)).to_owned())?;
    let prefix = rows
        .iter()
        .find(|r| {
            r.3.as_ref()
                .is_some_and(|p| p.eq_ignore_ascii_case(name.trim()))
        })
        .map(|r| (r.0, r.1.clone()));
    match meant(rows, name, |r| [&r.2, &r.1]) {
        Ok(row) => Ok((row.0, row.1)),
        Err(true) => Err(words::two_projects(&literal(name))),
        Err(false) => prefix.ok_or_else(|| words::no_project(&literal(name))),
    }
}
/// The one that is meant: by its short name as it is written, otherwise by a short or full name that
/// only one has. `Err(true)` if several are called that.
fn meant<T>(all: Vec<T>, typed: &str, names: impl Fn(&T) -> [&String; 2]) -> Result<T, bool> {
    let (short, loose) = (typed.trim().to_lowercase(), same(typed));
    let mut found = vec![];
    for one in all {
        let of = names(&one);
        if of[0].to_lowercase() == short {
            return Ok(one);
        }
        if !loose.is_empty() && of.iter().any(|n| same(n) == loose) {
            found.push(one);
        }
    }
    let several = found.len() > 1;
    found.pop().filter(|_| !several).ok_or(several)
}
/// Everybody who can have an issue: the person first, then people, then agents.
async fn everybody(
    tx: &mut Tx<'_>,
    person: &Person,
) -> Result<Vec<(Id, String, String, Option<String>)>, ErrorCode> {
    sqlx::query_as(&format!(
        "SELECT a.id,a.name,a.handle,a.slack_user_id FROM actors a WHERE a.workspace_id=$1 AND {}
         ORDER BY a.id<>$2,a.owner_id IS DISTINCT FROM $2,a.kind<>'human',lower(a.name),a.id",
        zack_core::auth::welcome_sql("a")
    ))
    .bind(person.ws)
    .bind(person.actor)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)
}
/// The project this channel belongs to.
async fn here(tx: &mut Tx<'_>, person: &Person, channel: &str) -> Result<Option<Id>, ErrorCode> {
    sqlx::query_scalar(
        "SELECT s.project_id FROM slack_channels s JOIN projects p ON p.workspace_id=s.workspace_id AND p.id=s.project_id
         AND p.archived_at IS NULL WHERE s.workspace_id=$1 AND s.connector_id=$2 AND s.channel=$3",
    )
    .bind(person.ws)
    .bind(person.connector)
    .bind(channel)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)
}

/// Creates the issue as this person. The same key makes no second one.
async fn make(
    app: &App,
    person: &Person,
    key: &[&str],
    fields: Fields,
) -> Result<(String, String), ErrorCode> {
    let digest = sha256(json!(key).to_string().as_bytes());
    let id = uuid::Builder::from_random_bytes(digest[..16].try_into().map_err(|_| Unavailable)?)
        .into_uuid();
    let (project, assignee) = (fields.project.flatten(), fields.assignee);
    let mut tx = app.scoped(person.ws, person.actor).await?;
    lock(&mut tx, person.ws).await?;
    let connection = hand(&mut tx, person.ws, person.actor).await?;
    let who = Principal {
        workspace: person.ws,
        actor: person.actor,
        connection,
        private: false,
    };
    let input = Input::IssueCreate(Box::new(IssueCreateInput {
        id,
        fields,
        mode: Mode::Commit,
        evidence: None,
    }));
    let write = Write {
        input,
        idempotency_key: Some(format!("slack-{}", hex::encode(&digest[..20]))),
    };
    let (output, hint): (Output, Option<Hint>) = app.core.within(&mut tx, who, write).await?;
    let Output::Public(saved) = output else {
        return Err(Unavailable);
    };
    let name = |table: &str, id: Option<Id>| {
        let sql = format!("SELECT name FROM {table} WHERE workspace_id=$1 AND id=$2");
        (sql, id)
    };
    let mut names = vec![];
    for (sql, id) in [name("actors", assignee), name("projects", project)] {
        let found: Option<String> = sqlx::query_scalar(&sql)
            .bind(person.ws)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
        names.push(found.map(|n| literal(&n)));
    }
    let told = if saved["type"] == "proposal" {
        let reviewer: Id = zack_core::access::unjson(saved["value"]["reviewer"].clone())?;
        let reviewer: String =
            sqlx::query_scalar("SELECT name FROM actors WHERE workspace_id=$1 AND id=$2")
                .bind(person.ws)
                .bind(reviewer)
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
        (words::asked(&literal(&reviewer)), String::new())
    } else {
        if hint.is_some() {
            zack_core::announce_made(&mut tx, person.ws, id, person.actor).await?;
        }
        let number = zack_proto::card::issue_key(&saved["value"]).ok_or(Unavailable)?;
        (
            words::made(&number, names[0].as_deref(), names[1].as_deref()),
            format!("{}/issues/{id}", app.core.public_origin),
        )
    };
    release(&mut tx, person.ws, connection).await?;
    tx.commit().await.map_err(db)?;
    if let Some(hint) = hint {
        app.core.publish_hint(hint);
    }
    Ok(told)
}
fn why(code: ErrorCode) -> String {
    match code {
        _ if zack_core::access::why() == Some(Why::Driven) => words::driven().into(),
        Unavailable => words::busy().into(),
        code => words::refused(&problem(code, None).message),
    }
}

/// The form fields of a command that are used here.
#[derive(serde::Deserialize, Clone)]
pub(crate) struct Command {
    #[serde(default)]
    team_id: String,
    #[serde(default)]
    team_domain: String,
    #[serde(default)]
    channel_id: String,
    #[serde(default)]
    channel_name: String,
    #[serde(default)]
    user_id: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    trigger_id: String,
    #[serde(default)]
    response_url: String,
}
/// `/zack …`. What takes longer than Slack waits is finished anyway and answered afterwards.
pub(crate) async fn command(app: &Arc<App>, sent: Command) -> Response {
    if sent.team_id.is_empty() || sent.user_id.is_empty() {
        // Slack checks the address this way.
        return reply(200, "");
    }
    if !app.slack.sends() {
        return off();
    }
    let (task_app, order) = (app.clone(), sent.clone());
    let mut task = tokio::spawn(explained(async move { ordered(&task_app, &order).await }));
    if let Ok(done) = tokio::time::timeout(PATIENCE, &mut task).await {
        return answer(&done.unwrap_or_else(|_| whisper(words::busy())));
    }
    let app = app.clone();
    tokio::spawn(async move {
        let done = task.await.unwrap_or_else(|_| whisper(words::busy()));
        later(&app, &sent.response_url, done).await;
    });
    answer(&whisper(words::working()))
}
async fn ordered(app: &App, sent: &Command) -> Value {
    let order = Order::read(&sent.text);
    if order == Order::Help {
        return whisper(words::help());
    }
    let person = match who(app, &sent.team_id, &sent.user_id).await {
        Ok(person) => person,
        Err(no) => return whisper(no),
    };
    let done = async {
        // Who may end something always can, and tying a channel asks this itself.
        if !matches!(order, Order::Stop | Order::Belongs(_))
            && let Err(no) = listed(app, &person)
        {
            return whisper(no);
        }
        obeyed(app, &person, sent, order).await
    };
    lang::follow(person.language.as_deref(), done).await
}
async fn obeyed(app: &App, person: &Person, sent: &Command, order: Order) -> Value {
    let at = channels::Sent {
        channel: &sent.channel_id,
        called: &sent.channel_name,
        press: &sent.trigger_id,
    };
    let done = match order {
        Order::Help => Ok(words::help().into()),
        Order::Belongs(name) => {
            let place = place(&sent.team_domain, &sent.channel_id);
            channels::tie(app, person, at, place, &name).await
        }
        Order::Stop => channels::stop(app, person, at).await,
        Order::Issue {
            title,
            project,
            who,
        } => issue(app, person, sent, title, project, who).await,
    };
    match done {
        Ok(text) | Err(text) => whisper(&text),
    }
}
async fn issue(
    app: &App,
    person: &Person,
    sent: &Command,
    title: String,
    named: Option<String>,
    who: Option<String>,
) -> Result<String, String> {
    if title.is_empty() {
        return Err(words::no_title().into());
    }
    if title.chars().count() > 180 {
        return Err(words::long_title().into());
    }
    let late = |e| busy(e).to_owned();
    let mut tx = app.scoped(person.ws, person.actor).await.map_err(late)?;
    let project = match named {
        Some(name) => Some(project(&mut tx, person.ws, &name).await?.0),
        None => here(&mut tx, person, &sent.channel_id)
            .await
            .map_err(late)?,
    };
    let assignee = match who {
        Some(name) => {
            let all = everybody(&mut tx, person).await.map_err(late)?;
            let linked = all.iter().find(|a| a.3.as_deref() == Some(&*name));
            let hit = match linked.map(|a| a.0) {
                Some(id) => id,
                None => {
                    meant(all, &name, |a| [&a.2, &a.1])
                        .map_err(|several| match several {
                            true => words::two_people(&literal(&name)),
                            false => words::no_person(&literal(&name)),
                        })?
                        .0
                }
            };
            Some(hit)
        }
        None => None,
    };
    drop(tx);
    let body =
        place(&sent.team_domain, &sent.channel_id).filter(|_| !sent.channel_id.starts_with('D'));
    let fields = fields(plain(&title), body, project, assignee);
    let key = ["command", &sent.team_id, &sent.user_id, &sent.trigger_id];
    let (told, url) = make(app, person, &key, fields).await.map_err(why)?;
    Ok(match url.is_empty() {
        true => told,
        false => format!("{told} <{url}|{}>", words::open()),
    })
}
fn fields(
    title: String,
    body: Option<String>,
    project: Option<Id>,
    assignee: Option<Id>,
) -> Fields {
    Fields {
        title,
        body,
        project: project.map(Some),
        assignee,
        side: None,
        priority: None,
        parent: None,
        labels: None,
        milestone: None,
        cycle: None,
        scope: None,
        stand: None,
        due_on: None,
        planned_on: None,
        about: None,
        task: None,
        due_time: None,
    }
}

/// Undoes what Slack does to text: `&lt;`, `<https://x|label>`, `<@U1|anna>`. Names that are not in
/// the text itself stay as their ID.
pub(super) fn plain(text: &str) -> String {
    named(text, &Default::default())
}
pub(super) fn named(text: &str, names: &std::collections::HashMap<String, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('<') {
        out += before;
        let Some((inner, next)) = after.split_once('>') else {
            out.push('<');
            rest = after;
            continue;
        };
        let (what, label) = match inner.split_once('|') {
            Some((what, label)) => (what, Some(label).filter(|l| !l.is_empty())),
            None => (inner, None),
        };
        let mut chars = what.chars();
        match chars.next() {
            Some('@') => {
                let id = chars.as_str();
                out.push('@');
                out += label.or(names.get(id).map(String::as_str)).unwrap_or(id);
            }
            Some('#') => {
                out.push('#');
                out += label.unwrap_or(chars.as_str());
            }
            Some('!') => match label {
                Some(label) => out += label,
                None => {
                    out.push('@');
                    out += chars.as_str();
                }
            },
            _ => out += label.unwrap_or(what),
        }
        rest = next;
    }
    out += rest;
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn text(text: &str) -> Value {
    json!({"type":"plain_text","text":text})
}
/// At most `most` characters, for the limits of Slack.
fn cut(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}
fn section(words: &str) -> Value {
    json!({"type":"section","text":text(words)})
}
/// A window that only says something.
fn notice(words: &str, url: &str) -> Value {
    let mut blocks = vec![section(words)];
    if !url.is_empty() {
        blocks.push(
            json!({"type":"actions","elements":[{"type":"button","action_id":"zack.open",
            "text":text(words::open()),"url":url}]}),
        );
    }
    json!({"type":"modal","title":text(words::form()),"close":text(words::close()),"blocks":blocks})
}
fn choice(id: &str, label: &str, options: Vec<Value>, first: Option<Value>) -> Value {
    let mut select = json!({"type":"static_select","action_id":"pick","options":options});
    if let Some(first) = first {
        select["initial_option"] = first;
    }
    json!({"type":"input","block_id":id,"optional":true,"label":text(label),"element":select})
}
fn option(id: Id, name: &str) -> Value {
    json!({"text":text(&cut(&crate::spelled(name), 75)),"value":id})
}
/// The window over a message.
async fn form(app: &App, person: &Person, payload: &Value) -> Result<Value, ErrorCode> {
    let message = &payload["message"];
    let channel = payload["channel"]["id"].as_str().unwrap_or_default();
    let said = channels::spoken(app, person.ws, &person.bot, message).await;
    let link = payload["team"]["domain"]
        .as_str()
        .and_then(|d| place(d, channel))
        .and_then(|p| link(&p, message["ts"].as_str()?, message["thread_ts"].as_str()));
    let mut tx = app.scoped(person.ws, person.actor).await?;
    let projects: Vec<(Id, String)> = sqlx::query_as(
        "SELECT id,name FROM (SELECT id,name FROM projects WHERE workspace_id=$1 AND archived_at IS NULL
         ORDER BY updated_at DESC,id LIMIT 100) p ORDER BY lower(name),id",
    )
    .bind(person.ws)
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;
    let here = here(&mut tx, person, channel).await?;
    let people = everybody(&mut tx, person).await?;
    drop(tx);
    let title = zack_core::sources::short(&said.text, 180);
    let input = |id: &str, label: &str, value: &str, most: usize, lines: bool| {
        json!({"type":"input","block_id":id,"label":text(label),"optional":lines,"element":{"type":"plain_text_input",
            "action_id":"text","multiline":lines,"max_length":most,"initial_value":cut(value, most)}})
    };
    let mut blocks = vec![input("title", words::title(), &title, 180, false)];
    if !projects.is_empty() {
        let first = projects
            .iter()
            .find(|p| Some(p.0) == here)
            .map(|p| option(p.0, &p.1));
        let options = projects.iter().map(|p| option(p.0, &p.1)).collect();
        blocks.push(choice("project", words::project(), options, first));
    }
    let options = people.iter().take(100).map(|p| option(p.0, &p.1)).collect();
    blocks.push(choice("for", words::for_whom(), options, None));
    blocks.push(input("words", words::words(), &said.text, 3000, true));
    let author = said.author.as_deref().unwrap_or(words::somebody());
    let from = json!({"author":cut(author, 160),"link":link});
    Ok(
        json!({"type":"modal","callback_id":MAKE,"private_metadata":from.to_string(),
        "title":text(words::form()),"submit":text(words::make()),"close":text(words::close()),"blocks":blocks}),
    )
}
/// *Make an issue* on a message. Slack gets its empty answer, the window opens beside it.
pub(crate) async fn pressed(app: &Arc<App>, payload: Value) -> Response {
    let app = app.clone();
    let open = tokio::spawn(async move {
        let sent = |path: &Value| path.as_str().unwrap_or_default().to_owned();
        let (team, uid) = (sent(&payload["team"]["id"]), sent(&payload["user"]["id"]));
        let url = sent(&payload["response_url"]);
        let person = match who(&app, &team, &uid).await {
            Ok(person) => person,
            Err(no) => return later(&app, &url, whisper(no)).await,
        };
        let view = async {
            listed(&app, &person)?;
            form(&app, &person, &payload).await.map_err(busy)
        };
        let view = match lang::follow(person.language.as_deref(), view).await {
            Ok(view) => view,
            Err(no) => return later(&app, &url, whisper(no)).await,
        };
        let args = json!({"trigger_id":payload["trigger_id"],"view":view});
        if app
            .slack
            .call(&person.bot, "views.open", args)
            .await
            .is_err()
        {
            later(&app, &url, whisper(words::busy())).await;
        }
    });
    let _ = tokio::time::timeout(PATIENCE, open).await;
    reply(200, "")
}
/// The window came back.
pub(crate) async fn submitted(app: &Arc<App>, payload: Value) -> Response {
    let app = app.clone();
    let task = tokio::spawn(explained(async move { filled(&app, &payload).await }));
    let done = match tokio::time::timeout(PATIENCE, task).await {
        Ok(done) => done.unwrap_or_else(|_| Err(words::busy().into())),
        Err(_) => Err(words::again().into()),
    };
    answer(&match done {
        Ok(view) => json!({"response_action":"update","view":view}),
        Err(why) => json!({"response_action":"errors","errors":{"title":plain(&why)}}),
    })
}
async fn filled(app: &App, payload: &Value) -> Result<Value, String> {
    let part = |name: &str| payload[name]["id"].as_str().unwrap_or_default();
    let person = who(app, part("team"), part("user")).await?;
    let done = async {
        listed(app, &person)?;
        saved(app, &person, payload).await
    };
    lang::follow(person.language.as_deref(), done).await
}
async fn saved(app: &App, person: &Person, payload: &Value) -> Result<Value, String> {
    let sent = |path: &Value| path.as_str().unwrap_or_default().to_owned();
    let (team, uid) = (sent(&payload["team"]["id"]), sent(&payload["user"]["id"]));
    let view = &payload["view"];
    let values = &view["state"]["values"];
    let picked = |id: &str| -> Result<Option<Id>, String> {
        match values[id]["pick"]["selected_option"]["value"].as_str() {
            Some(value) => value.parse().map(Some).map_err(|_| words::busy().into()),
            None => Ok(None),
        }
    };
    let title = sent(&values["title"]["text"]["value"]).trim().to_owned();
    if title.is_empty() {
        return Err(words::no_title().into());
    }
    if title.chars().count() > 180 {
        return Err(words::long_title().into());
    }
    let (project, assignee) = (picked("project")?, picked("for")?);
    let from: Value = serde_json::from_str(view["private_metadata"].as_str().unwrap_or("{}"))
        .map_err(|_| words::busy())?;
    let body = quoted(
        &sent(&values["words"]["text"]["value"]),
        from["author"].as_str().unwrap_or(words::somebody()),
        from["link"].as_str(),
    );
    let id = sent(&view["id"]);
    let key = ["window", &team, &uid, &id];
    let made = make(app, person, &key, fields(title, body, project, assignee)).await;
    let (told, url) = made.map_err(why)?;
    // A window shows text as it is.
    Ok(notice(&plain(&told), &url))
}
/// The words of a message inside an issue, with whose they are and where they stand.
fn quoted(said: &str, author: &str, link: Option<&str>) -> Option<String> {
    let link = link.unwrap_or_default();
    let said = said.trim();
    if said.is_empty() {
        return (!link.is_empty()).then(|| link.to_owned());
    }
    let head = words::from_slack(&zack_core::sources::short(author, 160));
    let quote = crate::quoted(said);
    let room = 3990 - head.chars().count() - link.chars().count();
    Some(
        format!("{head}\n\n{}\n\n{link}", cut(quote.trim_end(), room))
            .trim_end()
            .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_says_what_is_meant() {
        let issue = |title: &str, project: Option<&str>, who: Option<&str>| Order::Issue {
            title: title.into(),
            project: project.map(Into::into),
            who: who.map(Into::into),
        };
        for (line, order) in [
            ("", Order::Help),
            (" Help ", Order::Help),
            ("stop", Order::Stop),
            (
                "stop the old server",
                issue("stop the old server", None, None),
            ),
            ("belongs to #big-site", Order::Belongs("big-site".into())),
            (
                "This channel belongs to Big Site.",
                Order::Belongs("Big Site".into()),
            ),
            (
                "Fix the login #website @claude",
                issue("Fix the login", Some("website"), Some("claude")),
            ),
            ("Gehört zu website", Order::Belongs("website".into())),
            (
                "Look at #12 @ noon, a@b.test",
                issue("Look at #12 @ noon, a@b.test", None, None),
            ),
            (
                "Fix <#C1|web> <@U7|>",
                issue("Fix", Some("web"), Some("U7")),
            ),
        ] {
            assert_eq!(Order::read(line), order, "{line}");
        }
    }
    #[test]
    fn a_short_name_as_written_comes_first() {
        let all = [
            ("web-app", "Shop"),
            ("webapp", "Desk"),
            ("two", "Site"),
            ("three", "site"),
        ];
        let all = all.map(|(slug, name)| (slug.to_owned(), name.to_owned()));
        let back: Vec<_> = all.iter().rev().cloned().collect();
        for list in [all.to_vec(), back] {
            let find = |typed: &str| meant(list.clone(), typed, |r| [&r.0, &r.1]).map(|r| r.0);
            assert_eq!(find("web-app"), Ok("web-app".into()));
            assert_eq!(find("Webapp"), Ok("webapp".into()));
            assert_eq!(find("desk"), Ok("webapp".into()));
            assert_eq!(find("Web App"), Err(true));
            assert_eq!(find("site"), Err(true));
            assert_eq!(find("-"), Err(false));
        }
    }
    #[test]
    fn slack_text_reads_like_text() {
        assert_eq!(
            plain(
                "a &lt;b&gt; &amp;amp; <https://x.test|docs> <https://y.test> <@U1> <#C1|web> <!here> 1 < 2"
            ),
            "a <b> &amp; docs https://y.test @U1 #web @here 1 < 2"
        );
        assert_eq!(literal("<!channel> & co"), "&lt;!channel&gt; &amp; co");
    }
    #[test]
    fn a_link_is_made_of_plain_parts() {
        let at = place("acme", "C1").unwrap();
        assert_eq!(
            link(&at, "1354.0050", None).unwrap(),
            "https://acme.slack.com/archives/C1/p13540050"
        );
        assert_eq!(
            link(&at, "1355.1", Some("1354.0050")).unwrap(),
            "https://acme.slack.com/archives/C1/p13551?thread_ts=1354.0050&cid=C1"
        );
        for (domain, channel) in [("evil.test/", "C1"), ("acme", "../C1"), ("", "C1")] {
            assert_eq!(place(domain, channel), None);
        }
        assert_eq!(link(&at, "1<script>", None), None);
    }
    #[test]
    fn a_quote_fits_and_says_whose_it_is() {
        let text = quoted("Hello\r\nNext\u{2028}line", "Anna", None).unwrap();
        assert!(text.ends_with("> Hello\n> Next\\u{2028}line"), "{text}");
        let body = quoted(
            &"line\n".repeat(700),
            "Anna",
            Some("https://acme.slack.com/archives/C1/p1"),
        )
        .unwrap();
        assert!(body.chars().count() <= 4000);
        assert!(body.starts_with("From Slack. Anna wrote this") && body.ends_with("/p1"));
        assert!(
            body.lines()
                .filter(|l| l.contains("line"))
                .all(|l| l.starts_with("> "))
        );
    }
}
