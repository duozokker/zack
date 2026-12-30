//! The front page: sign-in, then what waits for this person. Issues and pages of the wiki.
//! Hidden and missing records give the same answer.
use super::{crm, *};
use sqlx::postgres::PgRow;
use zack_core::access::{open_sql, standing_sql};
use zack_core::{account, attachments, issue_acceptor, issue_live, rights};
use zack_proto::{Fact, FactListInput, List, Page, T3, Vouched, VouchedBy, parts::Part};

/// Rows per list.
const ROWS: i64 = 30;
const COMMENTS: i64 = 30;

// Markdown

/// One line of a stored text can be as long as the text.
pub(super) const LINE: usize = 4_000;

#[derive(Clone, Copy, PartialEq)]
enum Block {
    Text,
    Quote,
    Bullets,
    Numbers,
    Pre,
}
impl Block {
    fn tag(self) -> &'static str {
        match self {
            Self::Text => "p",
            Self::Quote => "blockquote",
            Self::Bullets => "ul",
            Self::Numbers => "ol",
            Self::Pre => "pre",
        }
    }
}
struct Writer<'a> {
    out: &'a mut Bounded,
    open: Option<Block>,
}
impl Writer<'_> {
    fn close(&mut self) {
        if let Some(block) = self.open.take() {
            // Past the limit too. The few bytes are part of the reserve of every page.
            let _ = write!(self.out.html, "</{}>", block.tag());
        }
    }
    fn within(&mut self, block: Block) {
        if self.open != Some(block) {
            self.close();
            if self.out.push(&format!("<{}>", block.tag())) {
                self.open = Some(block);
            }
        }
    }
}
/// The common part of Markdown. All text is escaped, so stored HTML stays text.
pub(super) fn markdown(text: &str, out: &mut Bounded) {
    let mut w = Writer { out, open: None };
    let mut fence = None;
    for line in text.lines() {
        if w.out.full {
            break;
        }
        let short: String;
        let line = match line.char_indices().nth(LINE) {
            Some((at, _)) => {
                short = format!("{}…", &line[..at]);
                &short
            }
            None => line,
        };
        let bare = line.trim();
        if let Some(mark) = fence {
            if bare.starts_with(mark) {
                fence = None;
                w.close();
            } else {
                w.out.push(&format!("{}\n", prose(line)));
            }
            continue;
        }
        if let Some(mark) = ["```", "~~~"].into_iter().find(|m| bare.starts_with(m)) {
            fence = Some(mark);
            w.close();
            w.within(Block::Pre);
        } else if bare.is_empty() {
            w.close();
        } else if let Some((level, title)) = heading(bare) {
            w.close();
            let tag = if level < 3 { "h2" } else { "h3" };
            w.out.push(&format!("<{tag}>{}</{tag}>", inline(title)));
        } else if bare.len() >= 3
            && ["-", "*", "_"]
                .iter()
                .any(|c| bare.replace(c, "").is_empty())
        {
            w.close();
            w.out.push("<hr>");
        } else if bare.starts_with('|') {
            // A table keeps its columns in a fixed-width block.
            w.within(Block::Pre);
            w.out.push(&format!("{}\n", prose(bare)));
        } else if let Some(item) = ["- ", "* ", "+ "].iter().find_map(|m| bare.strip_prefix(m)) {
            w.within(Block::Bullets);
            w.out.push(&format!("<li>{}", inline(item)));
        } else if let Some((number, item)) = numbered(bare) {
            w.within(Block::Numbers);
            w.out
                .push(&format!("<li value=\"{number}\">{}", inline(item)));
        } else if let Some(quote) = bare.strip_prefix('>') {
            w.within(Block::Quote);
            w.out.push(&format!("{}\n", inline(quote.trim())));
        } else {
            // A plain line goes on with the paragraph or the list item above it.
            if matches!(w.open, None | Some(Block::Pre)) {
                w.within(Block::Text);
            }
            w.out.push(&format!("{}\n", inline(bare)));
        }
    }
    w.close();
}
/// Escaped, for a text that somebody only reads. Nothing is marked in it.
fn prose(text: &str) -> String {
    tagless(&zack_proto::card::cleaned(text))
}
fn heading(line: &str) -> Option<(usize, &str)> {
    let title = line.trim_start_matches('#');
    let level = line.len() - title.len();
    ((1..=6).contains(&level) && title.starts_with(' ')).then(|| (level, title.trim()))
}
fn numbered(line: &str) -> Option<(u32, &str)> {
    let (number, item) = line.split_once(". ")?;
    let digits = number.len() <= 9 && number.bytes().all(|b| b.is_ascii_digit());
    Some((number.parse().ok().filter(|_| digits)?, item))
}
fn inline(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(at) = rest.find(['`', '*', '[', '!']) {
        out.push_str(&prose(&rest[..at]));
        rest = &rest[at..];
        let (html, used) = span(rest).unwrap_or_else(|| (rest[..1].into(), 1));
        out.push_str(&html);
        rest = &rest[used..];
    }
    out + &prose(rest)
}
/// The span that starts here, and how many bytes of the text it takes.
fn span(text: &str) -> Option<(String, usize)> {
    let between = |open: &str, close: &str| {
        let (inner, _) = text.strip_prefix(open)?.split_once(close)?;
        (!inner.is_empty()).then_some((inner, open.len() + inner.len() + close.len()))
    };
    if let Some((code, used)) = between("`", "`") {
        return Some((format!("<code>{}</code>", prose(code)), used));
    }
    if let Some((bold, used)) = between("**", "**") {
        return Some((format!("<b>{}</b>", prose(bold)), used));
    }
    if let Some((link, used)) = between("[[", "]]") {
        let (slug, label) = link.split_once('|').unwrap_or((link, link));
        let path = wiki_path(slug)?;
        return Some((format!("<a href=\"{path}\">{}</a>", prose(label)), used));
    }
    let picture = text.starts_with("![");
    let start = if picture { "![" } else { "[" };
    let (label, rest) = text.strip_prefix(start)?.split_once("](")?;
    let (url, tail) = rest.split_once(')')?;
    if label.contains(['[', ']']) || (!picture && label.is_empty()) {
        return None;
    }
    // The app marks every file of a comment as a picture. Fetch it only on a click.
    let used = text.len() - tail.len();
    if let Some(path) = file_path(url, picture) {
        let name = if label.is_empty() {
            t!("files.kind_file")
        } else {
            label
        };
        return Some((format!("<a href=\"{path}\">{}</a>", prose(name)), used));
    }
    if picture || url.contains(char::is_whitespace) {
        return None;
    }
    // Version 1 wrote links between pages like this.
    let page = zack_proto::wiki_address(url).and_then(wiki_path);
    let web = url.starts_with("https://")
        || url.starts_with("http://")
        || zack_proto::original::page(url).is_some();
    (web || page.is_some()).then(|| {
        let path = page.unwrap_or_else(|| prose(url));
        (format!("<a href=\"{path}\">{}</a>", prose(label)), used)
    })
}

fn file_path(url: &str, picture: bool) -> Option<String> {
    if let Some(id) = url.strip_prefix("/attachments/") {
        let id: Id = id.parse().ok()?;
        return Some(format!("/attachments/{id}"));
    }
    // Version 1 wrote a picture width in the title, for example "=480".
    let path = match url.split_once(" \"=") {
        Some((path, title)) if picture => {
            let width = title.strip_suffix('"')?;
            if !(2..=4).contains(&width.len()) || !width.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            path
        }
        _ => url,
    };
    zack_proto::original::old(path)?;
    (!path.contains(char::is_whitespace)).then(|| prose(path))
}

// Sign-in

const INTRO: Words = Words(|| intro(t!("html.sign_in_to_zack"), t!("home.we_mail_you_a_code")));

/// Below the sign-in and at the end of the home page.
pub(super) const GET_ZACK: Words = Words(|| {
    format!(
        "<p class=\"more\"><a href=\"/download\">{w0}</a><a href=\"/connect\">{w1}</a></p>",
        w0 = t!("html.get_the_zack_app"),
        w1 = t!("home.enter_a_code")
    )
});
pub(super) fn front(path: &str) -> SignIn<'_> {
    SignIn {
        path,
        intro: INTRO,
        front: true,
        kept: String::new(),
    }
}
/// The two sign-in steps on a page that takes no other form.
pub(super) async fn enter(app: &Arc<App>, path: &str, request: Request) -> Response {
    let run = async {
        let (parts, form) = submitted(app, request).await?;
        Ok(match person(app, &parts).await? {
            Some(_) => redirect(path),
            None => front(path).post(app, &parts, &form).await,
        })
    };
    run.await.unwrap_or_else(failed)
}

pub(super) async fn home(State(app): AppRef, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        match person(&app, &parts).await? {
            Some(caller) if parts.uri.query() == Some(ALL) => {
                let mut tx = app
                    .scoped(caller.principal.workspace, caller.principal.actor)
                    .await?;
                let list = computers(&app, &mut tx, &caller, 28_000).await?;
                let body = format!(
                    "<h1>{w0}</h1>{list}{BACK}",
                    w0 = t!("home.signed_in_as_you")
                );
                Ok(page(200, t!("home.signed_in_as_you"), &body))
            }
            Some(caller) => overview(&app, &caller).await,
            None if crate::people::waiting(&app).await? => Ok(people::nobody_yet()),
            None => Ok(front("/").show(&app, &parts, 200, None)),
        }
    };
    run.await.unwrap_or_else(failed)
}
pub(super) async fn home_post(State(app): AppRef, request: Request) -> Response {
    let run = async {
        let (parts, form) = submitted(&app, request).await?;
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(front("/").post(&app, &parts, &form).await);
        };
        let Some(id) = form.action.strip_prefix("end:") else {
            return Ok(redirect("/"));
        };
        if !csrf_valid(&app, &holder(&caller), "/logout", &form.csrf) {
            return Err(ErrorCode::Forbidden);
        }
        let id = id.parse().map_err(|_| ErrorCode::NotFound)?;
        oauth::end_own(&app, &caller, id, false).await?;
        Ok(redirect("/#computers"))
    };
    run.await.unwrap_or_else(failed)
}
pub(super) async fn logout(State(app): AppRef, request: Request) -> Response {
    let run = async {
        let (parts, form) = submitted(&app, request).await?;
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(signed_out(&app, "/"));
        };
        if !csrf_valid(&app, &holder(&caller), "/logout", &form.csrf) {
            return Err(ErrorCode::Forbidden);
        }
        Ok(sign_out(&app, &caller, "/").await)
    };
    run.await.unwrap_or_else(failed)
}

// Home

async fn overview(app: &App, caller: &Caller) -> Result<Response, ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let viewer = Viewer::load(&mut tx, p).await?;
    let needs = needs_you(&mut tx, &viewer).await?;
    let road = on_the_road(&mut tx, &viewer).await?;
    let computers = computers(app, &mut tx, caller, 5_000).await?;
    drop(tx);
    let customers = crm::entry(app, caller).await;
    let main = format!(
        "<section class=\"card\"><h1>{w0}</h1>{needs}</section>{customers}
<details class=\"card you\" id=\"road\"><summary>{act}</summary><p class=\"fine\">{as_of}</p>{road}</details>
<details class=\"card you\"><summary><span>{w1} <b>{}</b></span></summary>
<div class=\"ways\"><a href=\"/access\">{access}</a><a href=\"/agents\">{w4}</a><a href=\"/people\">{w3}</a><a href=\"/notifications\">{w2}</a><a href=\"/slack\">{}Slack</a>{}</div>
<section id=\"computers\"><h2>{w6}</h2>{computers}</section>
<form method=\"post\" action=\"/logout\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><button class=\"q\">{w5}</button></form></details>
{GET_ZACK}<script>{FRESH}</script>",
        cut(&caller.name, 80),
        mark::one("slack"),
        if viewer.admin {
            format!("<a href=\"/github\">{}GitHub</a>", mark::one("github"))
        } else {
            String::new()
        },
        csrf(app, &holder(caller), "/logout"),
        w0 = t!("model.needs_you"),
        w1 = t!("home.signed_in_as"),
        w2 = t!("home.notifications"),
        w3 = t!("state.people"),
        w4 = t!("state.agents"),
        w5 = t!("home.sign_out"),
        w6 = t!("home.signed_in_as_you"),
        act = t!("map.current_activity"),
        as_of = t!("map.as_of", time = clock(Utc::now())),
        access = t!("access.access")
    );
    let mut page = phone::shell(200, t!("actions.inbox"), "/", 0, &main);
    page.headers_mut()
        .insert(header::CONTENT_SECURITY_POLICY, WITH_FRESH.clone());
    Ok(page)
}
/// What this page says is true for a moment. Whoever comes back to it gets it anew, and every time
/// stands there as the phone's own clock shows it.
pub(super) const FRESH: &str = r#"const l=document.documentElement.lang;for(const t of document.querySelectorAll("time")){const d=new Date(t.dateTime),o={hour:"2-digit",minute:"2-digit"};if(d.toDateString()!=new Date().toDateString())o.month="short",o.day="numeric";t.textContent=d.toLocaleString(navigator.language.startsWith(l)?[]:l,o)}addEventListener("pageshow",e=>{if(e.persisted)location.reload()});document.addEventListener("visibilitychange",()=>{if(!document.hidden)location.reload()})"#;
pub(super) static WITH_FRESH: LazyLock<HeaderValue> = LazyLock::new(|| policy_with(FRESH));
/// A day and a time where the page has no way to know the clock of whoever reads it.
pub(super) fn dated(at: Time) -> String {
    let day = at.format("%b %-d").to_string();
    format!("{}, {}", worded(&day), at.format("%H:%M UTC"))
}
/// A time that stays true while the page lies open. Escaped.
pub(super) fn clock(at: Time) -> String {
    let mut words = at.format("%H:%M UTC").to_string();
    if at.date_naive() != Utc::now().date_naive() {
        words = dated(at);
    }
    format!(
        "<time datetime=\"{}\">{words}</time>",
        at.format("%Y-%m-%dT%H:%M:%SZ")
    )
}
/// The query that shows every computer.
const ALL: &str = "computers=all";

/// The computers, browsers and agents of this person, each with the button that signs it out.
async fn computers(
    app: &App,
    tx: &mut Tx<'_>,
    caller: &Caller,
    limit: usize,
) -> Result<String, ErrorCode> {
    let p = caller.principal;
    let rows = sqlx::query(
        "SELECT *,count(*) OVER () AS total FROM (
           SELECT c.id,a.id=$2 AS me,a.name,coalesce(c.host,c.device_label) AS place,c.client_id='zack-web' AS web,
                  coalesce(t.last_used_at,c.last_used_at) AS used,c.created_at,
                  (SELECT s.t3 FROM agent_sessions s WHERE s.workspace_id=c.workspace_id AND s.connection_id=c.id
                    AND s.t3 IS NOT NULL AND s.archived_at IS NULL ORDER BY s.last_seen DESC,s.id LIMIT 1) AS t3,
                  c.signed_out,CASE WHEN c.limited_until>now() THEN c.limited_until END AS limited
           FROM connections c JOIN actors a ON a.workspace_id=c.workspace_id AND a.id=c.actor_id
           LEFT JOIN token_families f ON f.workspace_id=c.workspace_id AND f.connection_id=c.id
           LEFT JOIN api_tokens t ON t.workspace_id=c.workspace_id AND t.id=c.id
           WHERE c.workspace_id=$1 AND $2 IN (a.id,a.owner_id) AND c.revoked_at IS NULL AND c.archived_at IS NULL
             AND a.enabled AND a.archived_at IS NULL
             AND (f.revoked_at IS NULL AND f.expires_at>now() OR t.id IS NOT NULL AND t.revoked_at IS NULL)
           UNION ALL
           SELECT t.id,a.id=$2,a.name,t.name,false,t.last_used_at,t.created_at,NULL,false,NULL
           FROM api_tokens t JOIN actors a ON a.workspace_id=t.workspace_id AND a.id=t.actor_id
           WHERE t.workspace_id=$1 AND $2 IN (a.id,a.owner_id) AND t.revoked_at IS NULL
             AND a.enabled AND a.archived_at IS NULL
             AND NOT EXISTS(SELECT FROM connections c WHERE c.workspace_id=t.workspace_id AND c.id=t.id)
         ) signed_in ORDER BY id=$3 DESC,coalesce(used,created_at) DESC,id LIMIT 200",
    )
    .bind(p.workspace)
    .bind(p.actor)
    .bind(p.connection)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut out = Bounded::new(limit);
    let mut shown = 0;
    for row in &rows {
        let (id, me): (Id, bool) = (row.get("id"), row.get("me"));
        let (name, place): (&str, &str) = (row.get("name"), row.get("place"));
        let logo = match (row.get("web"), me) {
            (false, false) => mark::one(name),
            _ => mark::known(place),
        };
        let title = match (row.get("web"), me) {
            (true, _) => cut(&worded(place), 80),
            (_, true) => t!("home.you_on", place = cut(place, 80)),
            (_, false) => t!("sync.on", client = cut(name, 80), machine = cut(place, 80)),
        };
        let used = match row.get::<Option<Time>, _>("used") {
            Some(at) => t!("home.last_used", at = ago(at)),
            None => t!("home.signed_in", get = ago(row.get("created_at"))),
        };
        let end = if id == p.connection {
            format!(
                "<span class=\"chip\">{w0}</span>",
                w0 = t!("home.this_browser")
            )
        } else {
            format!(
                "<button name=\"action\" value=\"end:{id}\">{w0}</button>",
                w0 = t!("home.sign_out")
            )
        };
        let whose = if me { "" } else { t!("home.your_agent") };
        // The thread there that was heard of last.
        let t3: Option<serde_json::Value> = row.get("t3");
        let t3 = t3.and_then(|t3| serde_json::from_value::<T3>(t3).ok());
        let t3 = t3.map_or_else(String::new, |t3| {
            let (link, label) = (esc(&t3.link()), cut(&t3.label, 100));
            format!("<small><a href=\"{link}\" rel=\"noreferrer\">T3 · {label}</a></small>")
        });
        // What its computer said about its account.
        let account = match row.get::<Option<Time>, _>("limited") {
            _ if row.get("signed_out") => format!(" · {}", t!("resume.its_client_is_signed_out")),
            Some(at) => {
                let at = account::clock(tx, p.workspace, p.actor, at).await?;
                format!(" · {}", t!("resume.limited_until", at = zack_i18n::at(&at)))
            }
            None => String::new(),
        };
        let piece = format!(
            "<li><div><span><b>{logo}{title}</b><small>{whose}{used}{account}</small>{t3}</span>{end}</div></li>"
        );
        if !out.push(&piece) {
            break;
        }
        shown += 1;
    }
    let total = rows.first().map_or(0, |r| r.get::<i64, _>("total"));
    let more = if total > shown {
        format!(
            "<p class=\"fine\">{w0} <a href=\"/?{ALL}\">{w1}</a></p>",
            w0 = t!("home.more", shown = total - shown),
            w1 = t!("model.show_all")
        )
    } else {
        String::new()
    };
    Ok(format!(
        "<form method=\"post\" action=\"/\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><ul class=\"rows ends\">{}</ul></form>{more}",
        csrf(app, &holder(caller), "/logout"),
        out.html
    ))
}
pub(super) fn ago(at: Time) -> String {
    let minutes = (Utc::now() - at).num_minutes();
    match minutes {
        ..=0 => t!("home.just_now").into(),
        1..=59 => tn!("home.minutes_ago", minutes),
        60..=1439 => tn!("home.hours_ago", minutes / 60),
        _ => tn!("home.days_ago", minutes / 1440),
    }
}
/// `Dec 27, 2026` as the reader writes it.
fn day(at: Time) -> String {
    worded(&at.format("%b %-d, %Y").to_string()).into_owned()
}
/// How far a time is that comes. A page without a script does not know the clock of its reader.
pub(super) fn ahead(at: Time) -> String {
    let minutes = (at - Utc::now()).num_minutes();
    match minutes {
        ..=0 => t!("age.now").into(),
        1..=59 => tn!("first-morning.in_minutes", minutes),
        60..=1439 => tn!("first-morning.in_hours", minutes / 60),
        _ => tn!("first-morning.in_days", minutes / 1440),
    }
}
/// A list of links within `limit` bytes. `more` says what follows it, with `#` for the number of
/// A list of rows, links where they lead somewhere, within `limit` bytes. `more` says what follows it, with `#` for the number of
/// rows that are left.
pub(super) fn list<T>(
    rows: &[T],
    total: i64,
    limit: usize,
    empty: &str,
    more: &str,
    item: impl Fn(&T) -> Item,
) -> String {
    if rows.is_empty() {
        return format!("<p>{empty}</p>");
    }
    let mut out = Bounded::new(limit);
    let mut shown = 0;
    let mut styled = false;
    for row in rows {
        let Item {
            href,
            title,
            detail,
            from_agent,
            chip,
            until,
            customer,
        } = item(row);
        // What no page has more of is here in full.
        let (open, close, room) = match &href {
            Some(href) => (format!("<a href=\"{}\">", esc(href)), "</a>", 180),
            None => ("<div>".into(), "</div>", 1_000),
        };
        let title = cut(&title, room);
        let detail = format!(
            "<small>{}{}</small>",
            logo(from_agent.as_deref()),
            cut(&detail, 160)
        );
        let chip = format!(
            "<span class=\"chip\">{}{}</span>",
            esc(&chip),
            until.map(clock).unwrap_or_default()
        );
        // A link cannot hold another, so the customer's name stands under the row, after its words.
        let piece = match customer.zip(href.as_deref()) {
            None => format!("<li>{open}<span><b>{title}</b>{detail}</span>{chip}{close}</li>"),
            Some(((to, name), href)) => format!(
                "<li class=\"cu\">{}{open}<span><b>{title}</b></span>{chip}{close}<p><a href=\"{}\" tabindex=\"-1\">{detail}</a><a class=\"cust\" href=\"{to}\">{}</a></p></li>",
                crm::name_style(&mut styled),
                esc(href),
                cut(&name, 60)
            ),
        };
        if !out.push(&piece) {
            break;
        }
        shown += 1;
    }
    let more = if total > shown {
        let more = more.replace('#', &(total - shown).to_string());
        format!("<p class=\"more\">{more}</p>")
    } else {
        String::new()
    };
    format!("<ul class=\"rows\">{}</ul>{more}", out.html)
}
/// The rows after `from`, and the way to those after them. Every row carries the `total`.
fn paged(rows: &[PgRow], show: &str, from: i64, item: impl Fn(&PgRow) -> Item) -> String {
    let total = rows.first().map_or(0, |row| row.get::<i64, _>("total")) - from;
    let next = from + ROWS.min(rows.len() as i64);
    let more = format!(
        "<a href=\"/find?show={show}&amp;from={next}\">{w0}</a>",
        w0 = t!("home.show_more")
    );
    list(rows, total, 28_000, t!("home.nothing_here"), &more, item)
}
pub(super) struct Item {
    pub href: Option<String>,
    pub title: String,
    pub detail: String,
    /// For an agent the detail names first: the word its logo, which leads the line, goes by.
    pub from_agent: Option<String>,
    pub chip: String,
    /// A time that follows the chip's words.
    pub until: Option<Time>,
    /// The customer an issue is about: the way to their page, and their name.
    pub customer: Option<(String, String)>,
}
fn joined(parts: &[Option<String>]) -> String {
    let parts: Vec<&str> = parts.iter().flatten().map(String::as_str).collect();
    parts.join(" · ")
}
/// `in_progress` as people read it.
pub(super) fn words(code: &str) -> String {
    let mut text = code.replace('_', " ");
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    worded(&text).into_owned()
}
/// A priority in words. In German "None" depends on what there is none of.
pub(super) fn priority(code: &str) -> String {
    match code {
        "none" => t!("home.none_priority").into(),
        _ => words(code),
    }
}

/// Where a list of what waits is read.
pub(super) enum Shown {
    /// On a page of this server.
    Here,
    /// In a mail or in a message through somebody else's service. A report about Zack and its answer
    /// never leave this server, not even as a number.
    Elsewhere,
}
/// Everything `/approve/{id}` would let this person decide now, by the rules of
/// `decision` and of the inbox in Core. A request on an issue that is hidden from them
/// cannot be decided there, so it is left out. Whoever approves keys still sees those,
/// without the issue.
pub(super) async fn needs(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    limit: i64,
    shown: Shown,
) -> Result<Vec<PgRow>, ErrorCode> {
    sqlx::query(&format!(
        "SELECT *,count(*) OVER () AS total FROM (
           SELECT r.id,CASE WHEN r.body->>'mention' IS NULL THEN r.kind ELSE 'mention' END AS kind,r.created_at AS at,who.name AS requester,worker.name AS receiver,i.number,
                  CASE WHEN who.kind='agent' THEN coalesce(who.policy->>'client',who.name) END AS tool,
                  coalesce(jsonb_array_length(b.refs),0) AS keys,
                  CASE r.kind WHEN 'ask' THEN r.body->>'question' END AS title,
                  CASE r.kind WHEN 'handoff' THEN r.body->>'need' END AS detail,false AS replaces,
                  (SELECT o.id FROM rooms o WHERE o.workspace_id=r.workspace_id AND o.notice_id=r.id) AS room
           FROM requests r
           JOIN actors who ON who.workspace_id=r.workspace_id AND who.id=r.requester_id
           LEFT JOIN key_batches b ON b.workspace_id=r.workspace_id AND b.id=r.id
           LEFT JOIN actors worker ON worker.workspace_id=r.workspace_id
             AND worker.id=coalesce(b.target_actor_id,r.claimed_by,r.target_id)
           LEFT JOIN issues i ON i.workspace_id=r.workspace_id AND i.id=r.issue_id AND {known}
             WHERE r.workspace_id=$1 AND r.archived_at IS NULL
             AND (r.snoozed_until IS NULL OR r.snoozed_until<=now())
             AND (r.kind='key' OR r.issue_id IS NULL OR i.id IS NOT NULL)
             AND ($6 OR r.body->>'feedback' IS NULL)
             AND {DECIDES}
             AND NOT EXISTS(SELECT FROM key_yeses y WHERE y.workspace_id=$1 AND y.batch_id=r.id AND y.actor_id=$2)
             AND CASE r.kind
               WHEN 'handoff' THEN r.state='pending_release' AND coalesce(r.deadline>now(),true)
               WHEN 'ask' THEN r.state='fallback' OR r.state='pending'
                 AND (coalesce(r.deadline>now(),true) OR r.body->>'fallback' IS NOT NULL)
               WHEN 'takeover' THEN false
               ELSE r.state='pending' AND coalesce(r.deadline>now(),true) END
           UNION ALL
           SELECT p.id,p.op,p.created_at,who.name,NULL,i.number,CASE WHEN who.kind='agent' THEN coalesce(who.policy->>'client',who.name) END,0,
                  CASE p.op WHEN 'issue.create' THEN p.frozen_input->'fields'->>'title'
                    WHEN 'page.save' THEN p.frozen_input->>'title'
                    WHEN 'project.save' THEN p.frozen_input->>'name'
                    WHEN 'label.save' THEN p.frozen_input->>'name'
                    WHEN 'issue.transition' THEN p.frozen_input->>'status' END,NULL,p.base_rev<>0,NULL::uuid
           FROM proposals p
           JOIN actors who ON who.workspace_id=p.workspace_id AND who.id=p.author_id
           LEFT JOIN issues i ON i.workspace_id=p.workspace_id AND i.id=p.target_id AND p.op IN ('issue.update','issue.transition') AND {known}
             WHERE p.workspace_id=$1 AND p.reviewer_id=$2 AND p.archived_at IS NULL
             AND p.state='pending' AND p.expires_at>now()
           UNION ALL
           SELECT i.id,'review',i.review_at,who.name,NULL,i.number,CASE WHEN who.kind='agent' THEN coalesce(who.policy->>'client',who.name) END,0,
                  i.title,NULL,true,NULL::uuid FROM issues i
           JOIN actors who ON who.workspace_id=i.workspace_id AND who.id=coalesce(i.assignee_id,i.creator_id)
           WHERE i.workspace_id=$1 AND i.review_at IS NOT NULL AND {live} AND {open} AND {acceptor}=$2
         ) waiting ORDER BY at DESC,id LIMIT $5",
        // What was asked about an issue outlives it. Only an issue that is not for them closes it.
        known = format!("{}<2", standing_sql("'issue'", "i.id")),
        open = open_sql("'issue'", "i.id"),
        live = issue_live!(),
        acceptor = issue_acceptor!()
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(limit)
    .bind(matches!(shown, Shown::Here))
    .fetch_all(&mut **tx)
    .await
    .map_err(db)
}
/// Where a person decides about a row of `needs`. The page of an issue shows finished work.
pub(super) fn place(row: &PgRow) -> String {
    // What came from outside is read where it stands.
    if let Some(room) = row.get::<Option<Id>, _>("room") {
        return format!("/outside/{room}");
    }
    let page = match row.get("kind") {
        "review" => "issues",
        _ => "approve",
    };
    format!("/{page}/{}", row.get::<Id, _>("id"))
}
/// What a row of `needs` is, in one word.
pub(super) fn chip(kind: &str) -> &'static str {
    match kind {
        "key" => t!("agents.key"),
        "handoff" => t!("home.handoff"),
        "ask" => t!("overlays.question"),
        "mention" => t!("inspector.mention"),
        "approval" => t!("home.approval"),
        "review" => t!("home.finished_work"),
        _ => t!("home.proposal"),
    }
}
/// What a row of `needs` asks, in one sentence.
pub(super) fn question(row: &PgRow) -> String {
    let text = |name: &str| row.get::<Option<String>, _>(name).unwrap_or_default();
    let (receiver, title) = (text("receiver"), text("title"));
    let keys = usize::try_from(row.get::<i32, _>("keys")).unwrap_or_default();
    match row.get("kind") {
        "key" => key_question(&receiver, keys),
        "handoff" => release_question(&receiver),
        "ask" if row.get::<Option<Id>, _>("room").is_some() => {
            zack_proto::card::announced(&zack_i18n::own(&title))
                .0
                .to_owned()
        }
        "ask" => zack_i18n::own(&title).into_owned(),
        "review" | "mention" => title,
        "approval" => t!("html.approve_this_change").into(),
        op => proposal_question(op, &title, Some(&title), row.get("replaces")),
    }
}
async fn needs_you(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<String, ErrorCode> {
    let rows = needs(tx, viewer, ROWS, Shown::Here).await?;
    let empty = t!("home.all_clear_nothing_waiting_on");
    let total = rows.first().map_or(0, |row| row.get("total"));
    let more = t!("home.and_more_in_the_zack");
    let numbers: Vec<i64> = rows.iter().filter_map(|row| row.get("number")).collect();
    let named = crm::of_issues(tx, viewer, &[], &numbers).await?;
    Ok(list(&rows, total, 8_000, empty, more, |row| {
        let text = |name: &str| row.get::<Option<String>, _>(name);
        let kind = row.get("kind");
        let title = question(row);
        let number = row.get::<Option<i64>, _>("number");
        Item {
            href: Some(place(row)),
            title,
            detail: joined(&[
                text("requester").map(|name| t!("home.from", name = name)),
                number.map(|n| format!("Z-{n}")),
                text("detail"),
            ]),
            from_agent: row.get("tool"),
            chip: match row.get::<Option<Id>, _>("room") {
                Some(_) => t!("home.answer"),
                None => chip(kind),
            }
            .into(),
            until: None,
            customer: crm::beside(&named, None, number),
        }
    }))
}
/// The middle of the app's map as a list: who works on what, and which keys are open. Work on an issue
/// this person may not see is left out, and so is a key they neither asked for nor gave. A computer is
/// called what everybody calls it: how it calls itself only its owner may know.
async fn on_the_road(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<String, ErrorCode> {
    let rows = sqlx::query(&format!(
        "SELECT *,count(*) OVER () AS total FROM (
           SELECT * FROM (SELECT DISTINCT ON (c.id,i.id) i.id,a.name AS who,coalesce(a.policy->>'client',a.name) AS tool,i.number,i.title,
                  c.device_label AS place,s.state,NULL::timestamptz AS ends,s.last_seen AS at,NULL::jsonb AS refs,false AS decides
           FROM agent_sessions s
           JOIN connections c ON c.workspace_id=s.workspace_id AND c.id=s.connection_id AND c.revoked_at IS NULL
           JOIN actors a ON a.workspace_id=c.workspace_id AND a.id=c.actor_id AND a.kind='agent' AND a.enabled
           JOIN issues i ON i.workspace_id=s.workspace_id AND i.id=s.issue_id AND i.archived_at IS NULL AND {open}
           WHERE s.workspace_id=$1 AND s.archived_at IS NULL AND s.state<>'idle'
             AND s.last_seen>now()-interval '90 seconds'
           ORDER BY c.id,i.id,s.state='waiting_for_human' DESC,s.last_seen DESC,s.id
         ) work
           UNION ALL
           SELECT r.id,a.name,coalesce(a.policy->>'client',a.name),NULL,NULL,NULL,'key',l.expires_at,l.created_at,l.refs,{DECIDES}
           FROM key_leases l
           JOIN requests r ON r.workspace_id=l.workspace_id AND r.id=l.batch_id
           LEFT JOIN key_batches b ON b.workspace_id=r.workspace_id AND b.id=r.id
           JOIN actors a ON a.workspace_id=l.workspace_id AND a.id=l.target_actor_id
           WHERE l.workspace_id=$1 AND l.state='active' AND l.revoked_at IS NULL AND l.expires_at>now()
             AND l.root_id=l.id AND $2 IN (l.target_actor_id,r.requester_id,r.target_id)
         ) road ORDER BY ends IS NULL DESC,at DESC,id LIMIT $5",
        open = open_sql("'issue'", "i.id"),
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ROWS)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let total = rows.first().map_or(0, |row| row.get("total"));
    let empty = t!("map.nothing_page");
    let ids: Vec<Id> = rows.iter().map(|row| row.get("id")).collect();
    let named = crm::of_issues(tx, viewer, &ids, &[]).await?;
    Ok(list(
        &rows,
        total,
        6_000,
        empty,
        t!("home.and_more_in_the_zack"),
        |row| {
            let who: String = row.get("who");
            let ends = row.get::<Option<Time>, _>("ends");
            let id: Id = row.get("id");
            Item {
                href: match ends {
                    // The decision that opened it says everything about it.
                    Some(_) => row
                        .get::<bool, _>("decides")
                        .then(|| format!("/approve/{id}")),
                    None => Some(format!("/issues/{id}")),
                },
                detail: joined(&[
                    Some(match row.get::<Option<String>, _>("place") {
                        Some(place) => t!("map.who_on", who = who, place = place),
                        None => who,
                    }),
                    row.get::<Option<i64>, _>("number")
                        .map(|n| format!("Z-{n}")),
                ]),
                title: match row.get::<Option<Value>, _>("refs") {
                    Some(refs) => named_keys(&refs),
                    None => row.get::<Option<String>, _>("title").unwrap_or_default(),
                },
                from_agent: row.get("tool"),
                chip: match (ends, row.get("state")) {
                    (Some(_), _) => t!("map.until").into(),
                    (_, "waiting_for_human") => t!("model.waiting").into(),
                    (_, "handing_off") => t!("model.handing_off").into(),
                    _ => t!("model.working").into(),
                },
                until: ends,
                customer: crm::beside(&named, Some(id), None),
            }
        },
    ))
}
/// Every key of one grant. With several the number goes first, so it is there where the names are cut.
fn named_keys(refs: &Value) -> String {
    let names = refs.as_array().into_iter().flatten();
    let names: Vec<&str> = names.filter_map(|r| r["ref"].as_str()).collect();
    match names[..] {
        [one] => one.into(),
        _ => t!(
            "map.keys_named",
            count = names.len(),
            names = names.join(", ")
        ),
    }
}
pub(super) async fn issues(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    show: &str,
    from: i64,
) -> Result<String, ErrorCode> {
    let which = match show {
        "mine" => "i.status NOT IN ('done','canceled') AND i.assignee_id=$2",
        "triage" => "i.status='triage'",
        "closed" => "i.status IN ('done','canceled')",
        _ => "i.status NOT IN ('done','canceled')",
    };
    let rows = sqlx::query(&format!(
        "SELECT i.id,i.number,i.title,i.status,p.name AS project,count(*) OVER () AS total FROM issues i
         LEFT JOIN projects p ON p.workspace_id=i.workspace_id AND p.id=i.project_id
         WHERE i.workspace_id=$1 AND {which} AND i.archived_at IS NULL AND {open}
         ORDER BY array_position(ARRAY['in_progress','in_review','todo','triage','backlog'],i.status),
           i.updated_at DESC,i.number DESC LIMIT $5 OFFSET $6",
        open = open_sql("'issue'", "i.id")
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ROWS)
    .bind(from)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let ids: Vec<Id> = rows.iter().map(|row| row.get("id")).collect();
    let named = crm::of_issues(tx, viewer, &ids, &[]).await?;
    Ok(paged(&rows, show, from, |row| Item {
        customer: crm::beside(&named, Some(row.get("id")), None),
        href: Some(format!("/issues/{}", row.get::<Id, _>("id"))),
        title: row.get("title"),
        detail: joined(&[
            Some(format!("Z-{}", row.get::<i64, _>("number"))),
            row.get("project"),
        ]),
        from_agent: None,
        chip: words(row.get("status")),
        until: None,
    }))
}
pub(super) async fn pages(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    from: i64,
) -> Result<String, ErrorCode> {
    // A shared name wins over a private one, so a private page behind it needs its id.
    let rows = sqlx::query(&format!(
        "SELECT p.slug,p.title,p.scope,count(*) OVER () AS total,
                CASE WHEN p.scope='private' AND EXISTS(SELECT FROM page_aliases a WHERE a.workspace_id=$1
                  AND a.slug=p.slug AND a.scope='workspace' AND a.page_id<>p.id) THEN p.id::text ELSE p.slug END AS name
         FROM pages p WHERE p.workspace_id=$1 AND p.archived_at IS NULL AND {open}
         ORDER BY p.updated_at DESC,p.id LIMIT $5 OFFSET $6",
        open = open_sql("'page'", "p.id")
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ROWS)
    .bind(from)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    Ok(paged(&rows, "wiki", from, |row| Item {
        href: Some(format!("/wiki/{}", row.get::<&str, _>("name"))),
        title: row.get("title"),
        detail: row.get("slug"),
        from_agent: None,
        chip: match row.get("scope") {
            "private" => t!("widgets.private").into(),
            _ => t!("home.shared").into(),
        },
        until: None,
        customer: None,
    }))
}

// Issues and pages

/// The same words for a record that is hidden, archived or was never there.
fn missing() -> Response {
    page(
        404,
        t!("home.not_found"),
        &format!(
            "<h1>{w0}</h1><p>{w1}</p>{BACK}",
            w0 = t!("home.nothing_to_see_here"),
            w1 = t!("home.the_link_is_wrong_or")
        ),
    )
}
pub(super) fn issue_path(id: &str) -> Option<String> {
    let id: Id = id.parse().ok()?;
    Some(format!("/issues/{id}"))
}
/// Only for what can be the name of a page, so the path is safe in a header and a link.
fn wiki_path(slug: &str) -> Option<String> {
    let name: Ref = format!("wiki:{slug}").parse().ok()?;
    matches!(name, Ref::Wiki(_)).then(|| format!("/wiki/{slug}"))
}
pub(super) async fn wiki_post(
    State(app): AppRef,
    Path(slug): Path<String>,
    request: Request,
) -> Response {
    match wiki_path(&slug) {
        Some(path) => enter(&app, &path, request).await,
        None => missing(),
    }
}

pub(super) async fn issue(
    State(app): AppRef,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        let path = issue_path(&id).ok_or(ErrorCode::NotFound)?;
        match person(&app, &parts).await? {
            Some(caller) => {
                let id = id.parse().map_err(|_| ErrorCode::NotFound)?;
                issue_page(&app, &caller, id, all(&parts), 200, None, "").await
            }
            None => Ok(front(&path).show(&app, &parts, 200, None)),
        }
    };
    run.await.unwrap_or_else(unread)
}
pub(super) async fn wiki(
    State(app): AppRef,
    Path(slug): Path<String>,
    request: Request,
) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        let path = wiki_path(&slug).ok_or(ErrorCode::NotFound)?;
        match person(&app, &parts).await? {
            Some(caller) if api::hidden(&app, &caller).await?.contains(&Part::Wiki) => {
                let kept = t!("company.off_is_kept");
                Ok(notice(403, t!("company.wiki_is_off"), kept))
            }
            Some(caller) => wiki_page(&app, &caller, slug, all(&parts)).await,
            None => Ok(front(&path).show(&app, &parts, 200, None)),
        }
    };
    run.await.unwrap_or_else(unread)
}
pub(super) fn unread(code: ErrorCode) -> Response {
    match code {
        ErrorCode::NotFound => missing(),
        code => failed(code),
    }
}
/// Whose word a proof is, and what they cite. An agent stays an agent, whoever it cites.
fn whose(proof: &Vouched, name: Option<&str>) -> String {
    let cites = proof
        .cites
        .as_deref()
        .map(|c| t!("suggestion.citing", c = zack_i18n::cited(c)));
    match (proof.by, name) {
        (VouchedBy::PullRequest, _) => t!("suggestion.the_pull_request_was_merged").into(),
        (_, Some(name)) => format!("{name}{}", cites.unwrap_or_default()),
        (VouchedBy::Person, None) => t!("suggestion.a_person").into(),
        (VouchedBy::Agent, None) => t!("suggestion.an_agent").into(),
    }
}
/// Somebody asked for all of a long text.
fn all(parts: &Parts) -> bool {
    parts.uri.query() == Some("all=1")
}
fn part(full: bool) -> String {
    if full {
        format!(
            "<p class=\"fine\">{w0}</p>",
            w0 = t!("home.this_is_not_all_of_2")
        )
    } else {
        format!(
            "<p class=\"more\"><a href=\"?all=1\">{w0}</a></p>",
            w0 = t!("home.this_is_not_all_of")
        )
    }
}

/// `typed` is a comment that was not taken.
pub(super) async fn issue_page(
    app: &App,
    caller: &Caller,
    id: Id,
    full: bool,
    status: u16,
    message: Option<&str>,
    typed: &str,
) -> Result<Response, ErrorCode> {
    let room = |short| if full { WHOLE } else { short };
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let viewer = Viewer::load(&mut tx, p).await?;
    let issue = sqlx::query(&format!(
        "SELECT i.rev,i.number,i.title,i.body,i.status,i.priority,i.scope,i.stand,i.planned_on,i.due_on,i.due_time,i.project_id,i.assignee_id,p.name AS project,a.name AS assignee
         FROM issues i
         LEFT JOIN projects p ON p.workspace_id=i.workspace_id AND p.id=i.project_id
         LEFT JOIN actors a ON a.workspace_id=i.workspace_id AND a.id=i.assignee_id
         WHERE i.workspace_id=$1 AND i.id=$5 AND i.archived_at IS NULL AND {open}",
        open = open_sql("'issue'", "i.id")
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?
    .ok_or(ErrorCode::NotFound)?;
    // The issue was just found visible, and its comments share its audience.
    let comments = sqlx::query(
        "SELECT c.id,c.rev,c.updated_at,c.body,c.created_at,c.author_id,c.github_origin,a.name,count(*) OVER () AS total FROM comments c
         JOIN actors a ON a.workspace_id=c.workspace_id AND a.id=c.author_id
         WHERE c.workspace_id=$1 AND c.issue_id=$2 AND c.archived_at IS NULL
         ORDER BY c.created_at DESC,c.id DESC LIMIT $3",
    )
    .bind(viewer.workspace)
    .bind(id)
    .bind(if full { 500 } else { COMMENTS })
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;
    // It is none if this person may not read what it rests on.
    let proof = rights::vouched(&mut tx, &viewer, id).await?;
    let (mut cited, mut who) = (None, None);
    if let Some(proof) = &proof {
        cited = rights::cited(&mut tx, &viewer, Some(id), &proof.source_ref).await?;
        if let Some(actor) = proof.who {
            who = Some(super::actor(&mut tx, viewer.workspace, actor).await?.0);
        }
    }
    let links = zack_core::issues::pr_links(&mut tx, &viewer, "p.issue_id", &[id]).await?;
    let targets = crate::github::exchange_data::targets(&mut tx, p.workspace, id).await?;
    let within = (&mut tx, &viewer);
    let [moves, write] = phone::forms(app, caller, within, id, &issue, typed).await?;
    let closed = matches!(issue.get("status"), "done" | "canceled");
    let asked = rooms::on_issue(&mut tx, &viewer, id, closed).await?;
    let files = attachments::of(&mut tx, p.workspace, attachments::Subject::Issue(id)).await?;
    let named = crm::of_issues(&mut tx, &viewer, &[id], &[]).await?;
    drop(tx);

    let number: i64 = issue.get("number");
    let mut facts = Bounded::new(room(9_000));
    let or = |name: &str, none: &str| {
        issue
            .get::<Option<String>, _>(name)
            .unwrap_or_else(|| none.into())
    };
    for (label, text) in [
        (t!("actions.priority"), priority(issue.get("priority"))),
        (t!("actions.project"), or("project", t!("home.none"))),
    ] {
        facts.push(&format!(
            "<dt>{label}</dt><dd>{}</dd>",
            cut(&text, room(800))
        ));
    }
    // A property like the project.
    if let Some(customer) = named.first() {
        facts.push(&format!(
            "<dt>{}</dt><dd>{}<a class=\"cust\" href=\"{}\">{}</a></dd>",
            t!("crm_phone.customer"),
            crm::name_style(&mut false),
            customer.href,
            cut(&customer.name, 80)
        ));
    }
    let mut fact = |label: &str, text: &str| {
        if !text.is_empty() {
            facts.push(&format!(
                "<dt>{label}</dt><dd>{}</dd>",
                cut(text, room(800))
            ));
        }
    };
    fact(t!("state.assignee_2"), &or("assignee", t!("lists.nobody")));
    for (field, label) in [
        ("planned_on", t!("overlays.start_date")),
        ("due_on", t!("actions.due_date")),
    ] {
        if let Some(day) = issue.get::<Option<zack_proto::Date>, _>(field) {
            let mut when = day.to_string();
            if field == "due_on"
                && let Some(time) = issue.get::<Option<String>, _>("due_time")
            {
                let _ = write!(when, " {time}");
            }
            fact(label, &when);
        }
    }
    let stand: Option<Value> = issue.get("stand");
    for (label, name) in [
        (t!("inspector.goal"), "goal"),
        (t!("model.done"), "done"),
        (t!("inbox.next"), "next"),
        (t!("agents.where"), "where"),
        (t!("actions.open"), "open"),
    ] {
        let text = stand.as_ref().and_then(|s| s[name].as_str());
        fact(label, text.unwrap_or_default());
    }
    if let Some(proof) = proof {
        let canceled = issue.get::<&str, _>("status") == "canceled";
        fact(
            if canceled {
                t!("suggestion.reason")
            } else {
                t!("inspector.proof")
            },
            &match &proof.source_ref {
                Ref::Object { kind, .. } if kind == "pr_link" || kind == "connector" => {
                    zack_i18n::github::proof(&proof.note)
                }
                _ => proof.note.as_str().into(),
            },
        );
        fact(t!("home.whose_word"), &whose(&proof, who.as_deref()));
        fact(t!("wiki.quote"), proof.quote.as_deref().unwrap_or_default());
    }
    for (_, _, pr) in links {
        let summary = pr.summary(zack_i18n::github::label);
        let value = if pr.url.starts_with("https://github.com/") {
            format!(r#"<a href="{}">{summary}</a>"#, esc(&pr.url))
        } else {
            summary
        };
        facts.push(&format!("<dt>GitHub</dt><dd>{value}</dd>"));
    }
    if let Some(source) = cited {
        let text = cut(&zack_i18n::cited(&source.text), 200);
        facts.push(&match source.path {
            Some(link) => format!(
                "<dt>{w0}</dt><dd><a href=\"{}\">{text}</a></dd>",
                esc(&link),
                w0 = t!("inspector.source")
            ),
            None => format!("<dt>{w0}</dt><dd>{text}</dd>", w0 = t!("inspector.source")),
        });
    }
    let mut body = Bounded::new(room(10_000));
    markdown(&or("body", ""), &mut body);
    if !files.is_empty() {
        let heading = t!("linear-edit.files_2");
        if body.push(&format!("<h2>{heading}</h2><ul class=\"files\">")) {
            for file in files {
                let name = cut(&file.name, 200);
                let path = format!("/attachments/{}", file.id);
                if !body.push(&format!("<li><a href=\"{path}\" download>{name}</a></li>")) {
                    break;
                }
            }
            body.html.push_str("</ul>");
        }
    }
    let private = if issue.get::<&str, _>("scope") == "private" {
        &format!(
            "<span class=\"chip\">{w0}</span>",
            w0 = t!("widgets.private")
        )
    } else {
        ""
    };
    let mut main = format!(
        "<article class=\"card\">{}<div class=\"top\"><b>Z-{number}</b><span class=\"chip\">{}</span>{private}</div><h1>{}</h1><p><a href=\"/issues/{id}/details\">{details}</a> · <a href=\"/issues/{id}/edit\">{task}</a></p><dl>{}</dl>{}{}{moves}{asked}</article><section class=\"card\" id=\"comments\"><h2>{w0}</h2>{write}",
        note(message),
        words(issue.get("status")),
        cut(issue.get("title"), 180),
        facts.html,
        body.html,
        if body.full || facts.full {
            part(full)
        } else {
            String::new()
        },
        details = t!("edit.details"),
        task = t!("edit.task"),
        w0 = t!("home.comments")
    );
    if let Some(first) = comments.first() {
        let left = room(CARD.saturating_sub(main.len()));
        let mut out = Bounded::new(left);
        let mut shown = 0;
        for comment in &comments {
            let at: Time = comment.get("created_at");
            let mut piece = Bounded::new(room(left.saturating_sub(700).min(6_000)));
            let origin = comment.get::<Option<&str>, _>("github_origin");
            let mut details = ago(at);
            if comment.get::<i64, _>("rev") > 1 {
                let _ = write!(
                    details,
                    " · {}",
                    t!("edit.edited", at = ago(comment.get("updated_at")))
                );
            }
            let body: &str = comment.get("body");
            if comment.get::<Id, _>("author_id") == p.actor
                && !origin.is_some_and(|key| key.starts_with("in:"))
                && !zack_core::rooms::handed_on(body)
            {
                let key: Id = comment.get("id");
                let _ = write!(
                    details,
                    r#" · <a href="/issues/{id}/comments/{key}">{}</a>"#,
                    t!("contacts.edit")
                );
            }
            // Only a comment received through the connector can replace the member's name.
            let (author, text) = match origin {
                Some(key) if key.starts_with("in:") => body
                    .split_once("\n\n")
                    .filter(|(head, _)| head.starts_with("GitHub · "))
                    .unwrap_or(("GitHub", body)),
                _ => (comment.get("name"), body),
            };
            markdown(&zack_i18n::own(text), &mut piece);
            if comment.get::<Id, _>("author_id") == p.actor && origin.is_none() {
                for target in &targets {
                    if !piece.push(&github::share_form(
                        app,
                        caller,
                        comment.get("id"),
                        comment.get("rev"),
                        target,
                    )) {
                        break;
                    }
                }
            }
            let fits = out.push(&format!(
                "<div class=\"say\"><p class=\"fine\"><b>{}</b> · {}</p>{}{}</div>",
                cut(author, 80),
                details,
                piece.html,
                if piece.full {
                    part(full)
                } else {
                    String::new()
                }
            ));
            if !fits {
                break;
            }
            shown += 1;
        }
        let total: i64 = first.get("total");
        let older = if total > shown {
            let older = total - shown;
            if full {
                format!(
                    "<p class=\"fine\">{w0}</p>",
                    w0 = t!("home.older_in_the_zack_app", older = older)
                )
            } else {
                format!(
                    "<p class=\"more\"><a href=\"?all=1\">{w0}</a></p>",
                    w0 = t!("home.show_older", older = older)
                )
            }
        } else {
            String::new()
        };
        let _ = write!(main, "{}{older}", out.html);
    }
    main.push_str("</section>");
    let extra = 6 * typed.len() + if full { 4 * WHOLE } else { 0 };
    Ok(phone::shell(
        status,
        &format!("Z-{number}"),
        "",
        extra,
        &main,
    ))
}

/// Core reads the page and its facts. A fact also needs access to all it was taken from.
async fn wiki_page(
    app: &App,
    caller: &Caller,
    slug: String,
    full: bool,
) -> Result<Response, ErrorCode> {
    let room = |short| if full { WHOLE } else { short };
    let input = PageGetInput {
        r#ref: Ref::Wiki(slug),
        version: None,
    };
    let page = fetch(app, caller, Input::PageGet(Box::new(input))).await?;
    let page: Page = serde_json::from_value(page).map_err(|_| ErrorCode::Unavailable)?;
    let input = FactListInput {
        page: page.id,
        as_of: None,
        history: None,
        limit: Some(50),
        cursor: None,
    };
    let known = fetch(app, caller, Input::FactList(Box::new(input))).await?;
    let known: List<Fact> = serde_json::from_value(known).map_err(|_| ErrorCode::Unavailable)?;

    let mut text = Bounded::new(room(18_000));
    markdown(&page.markdown, &mut text);
    let mut main = format!(
        "<article class=\"card\"><div class=\"top\"><code>{}</code><span>{w0}</span></div><h1>{}</h1>{}{}</article>",
        cut(&page.slug, 120),
        cut(&page.title, 180),
        text.html,
        if text.full { part(full) } else { String::new() },
        w0 = t!("home.updated", updated_at = day(page.updated_at))
    );
    let mut facts = Bounded::new(room(10_000));
    for fact in known.items.iter().filter(|f| f.valid_until.is_none()) {
        let kind = serde_json::to_value(fact.kind).map_err(|_| ErrorCode::Unavailable)?;
        facts.push(&format!(
            "<li><div><span>{}<small>{w0}</small></span><span class=\"chip\">{}</span></div></li>",
            cut(&fact.text, 800),
            words(kind.as_str().unwrap_or_default()),
            w0 = t!("home.since", valid_from = day(fact.valid_from))
        ));
    }
    if !facts.html.is_empty() {
        let more = if facts.full || known.cursor.is_some() {
            part(full)
        } else {
            String::new()
        };
        let _ = write!(
            main,
            "<section class=\"card\"><h2>{w0}</h2><ul class=\"rows\">{}</ul>{more}</section>",
            facts.html,
            w0 = t!("home.known_facts")
        );
    }
    let extra = if full { 2 * WHOLE } else { 0 };
    Ok(phone::shell(200, &page.title, "", extra, &main))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(text: &str, limit: usize) -> Bounded {
        let mut out = Bounded::new(limit);
        markdown(text, &mut out);
        out
    }

    #[test]
    fn markdown_becomes_plain_blocks() {
        let text = "# Top\nOne\ntwo\n\n### Low\n- a `x<y`\n- **b**\n  more\n3. three\n> said\n---\n```sh\n# no <b>\n```\n| a | b |\n[[ops/deploy|Deploy]] [site](https://x.test/?a=1&b=2)";
        let html = render(text, 5_000).html.replace('\n', "");
        assert_eq!(
            html,
            "<h2>Top</h2><p>Onetwo</p><h3>Low</h3><ul><li>a <code>x&lt;y</code><li><b>b</b>more</ul>\
             <ol><li value=\"3\">three</ol><blockquote>said</blockquote><hr><pre># no &lt;b&gt;</pre>\
             <pre>| a | b |</pre><p><a href=\"/wiki/ops/deploy\">Deploy</a> \
             <a href=\"https://x.test/?a=1&amp;b=2\">site</a></p>"
        );
    }
    #[test]
    fn markdown_injects_nothing() {
        for text in [
            "<script>alert(1)</script>",
            "[x](javascript:alert(1))",
            "[x](https://a\"onclick=b)",
            "[[\"><script>]]",
            "`<script>` **<img src=x>**",
            "- <script>\n1. <script>\n> <script>\n| <script>\n# <script>",
            "```\n</pre><script>",
        ] {
            let html = render(text, 5_000).html;
            for bad in ["<script", "<img", "href=\"javascript", "\"onclick"] {
                assert!(!html.contains(bad), "{text}: {html}");
            }
        }
    }
    #[test]
    fn a_file_of_version_1_is_a_link_to_it() {
        let html = |text: &str| render(text, 3_000).html;
        let at = zack_proto::original::old_path(zack_proto::Id::nil());
        let link = format!("<a href=\"{at}\">Plan</a>");
        for text in [format!("[Plan]({at})"), format!("![Plan]({at})")] {
            assert_eq!(html(&text), format!("<p>{link}\n</p>"));
        }
        for no in ["/api/v1/files/x", "/api/v1/ops", "//x.test/api/v1/files/1"] {
            assert!(!html(&format!("[Plan]({no})")).contains("<a"), "{no}");
        }
    }
    #[tokio::test]
    async fn links_to_files_keep_their_place_in_the_text() {
        let old = zack_proto::original::old_path(Id::nil());
        let file = format!("/attachments/{}", Id::nil());
        let text = format!("**Here** ![]({old} \"=480\") and [A&B]({file}) `![code]({file})`");
        for (lang, name) in [("en", "file"), ("de", "Datei")] {
            let html = crate::lang::follow(Some(lang), async { inline(&text) }).await;
            assert_eq!(
                html,
                format!(
                    "<b>Here</b> <a href=\"{old}\">{name}</a> and <a href=\"{file}\">A&amp;B</a> <code>![code]({file})</code>"
                )
            );
        }
        for bad in [
            format!("{old} \"=480\" onload=\"x\""),
            format!("{old} \"=-5\""),
            format!("{file}/more"),
            format!("//example.org{file}"),
            "/attachments/no-id".into(),
        ] {
            assert!(!inline(&format!("![x]({bad})")).contains("<a"), "{bad}");
        }
    }
    #[test]
    fn links_of_version_1_lead_to_their_page() {
        let html = |text: &str| render(text, 3_000).html.replace('\n', "");
        assert_eq!(
            html("[Fees & more](/wiki/ops/fees)"),
            "<p><a href=\"/wiki/ops/fees\">Fees &amp; more</a></p>"
        );
        assert!(html("- [a](/wiki/fees/#top)").contains("<a href=\"/wiki/fees\">a</a>"));
        for text in [
            "[a](/wiki/)",
            "[a](/wiki/A\"b)",
            "[a](/issues/1)",
            "[a](//x/wiki/b)",
        ] {
            assert!(!html(text).contains("<a"), "{text}");
        }
    }
    #[test]
    fn markdown_stays_within_its_size() {
        for text in [
            "'".repeat(200_000),
            "a line of text\n".repeat(20_000),
            "- item\n".repeat(20_000),
            format!("```\n{}", "x\n".repeat(20_000)),
            "[".repeat(200_000),
        ] {
            let out = render(&text, 3_000);
            // At most one closing tag goes past the limit.
            assert!(out.full && out.html.len() <= 3_020, "{}", out.html.len());
            assert_eq!(
                out.html.matches("<ul>").count(),
                out.html.matches("</ul>").count()
            );
        }
        assert!(render("é", 100).html.contains('é'));
        assert!(!render("short", 100).full);
    }
    #[test]
    fn paths_are_safe() {
        assert_eq!(wiki_path("ops/a_b-1").as_deref(), Some("/wiki/ops/a_b-1"));
        for bad in [
            "",
            "Ops",
            "a b",
            "é",
            "a\r\nx",
            "a\"",
            "/a",
            &"a".repeat(121),
        ] {
            assert_eq!(wiki_path(bad), None, "{bad}");
        }
        assert_eq!(issue_path("nope"), None);
        assert_eq!(words("in_progress"), "In progress");
    }
}
