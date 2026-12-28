//! The front page: sign-in, then what waits for this person, open issues and the wiki.
//! Issues and pages open read-only. Hidden and missing records give the same answer.
use super::*;
use sqlx::postgres::PgRow;
use zack_core::access::{open_sql, standing_sql};
use zack_core::rights;
use zack_proto::{
    Fact, FactListInput, IssueTransitionInput, List, Page, Status, Vouched, VouchedBy,
};

/// Rows per list on the front page.
const ROWS: i64 = 20;
const COMMENTS: i64 = 30;

// Markdown

/// One line of a stored text can be as long as the text.
const LINE: usize = 4_000;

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
fn markdown(text: &str, out: &mut Bounded) {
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
    while let Some(at) = rest.find(['`', '*', '[']) {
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
    let (label, _) = between("[", "](")?;
    let (url, _) = text[label.len() + 3..].split_once(')')?;
    let web = url.starts_with("https://") || url.starts_with("http://");
    (web && !label.contains(['[', ']']) && !url.contains(char::is_whitespace)).then(|| {
        (
            format!("<a href=\"{}\">{}</a>", prose(url), prose(label)),
            label.len() + url.len() + 4,
        )
    })
}

// Sign-in

const INTRO: &str = "<h1>Sign in to Zack</h1><p>We mail you a code. There is no password.</p>";

/// Below the sign-in and at the end of the home page.
pub(super) const GET_ZACK: &str = "<p class=\"more\"><a href=\"/download\">Get the Zack app</a><a href=\"/connect\">Enter a code</a></p>";
pub(super) fn front(path: &str) -> SignIn<'_> {
    SignIn {
        path,
        intro: INTRO,
        front: true,
    }
}
/// The two sign-in steps on a page that takes no other form.
async fn enter(app: &Arc<App>, path: &str, request: Request) -> Response {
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
                let body = format!("<h1>Signed in as you</h1>{list}{BACK}");
                Ok(page(200, "Signed in as you", &body))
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
        oauth::end_own(&app, &caller, id).await?;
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
    let issues = open_issues(&mut tx, &viewer).await?;
    let pages = recent_pages(&mut tx, &viewer).await?;
    let computers = computers(app, &mut tx, caller, 5_000).await?;
    drop(tx);
    let main = format!(
        "<div class=\"bar\"><p>Signed in as <b>{}</b></p><a href=\"/people\">People</a><a href=\"/agents\">Agents</a><a href=\"/slack\">Slack</a><form method=\"post\" action=\"/logout\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><button>Sign out</button></form></div>
<section class=\"card\"><h1>Needs you</h1>{needs}</section>
<section class=\"card\"><h2>Open issues</h2>{issues}</section>
<section class=\"card\"><h2>Wiki</h2>{pages}</section>
<section class=\"card\" id=\"computers\"><h2>Signed in as you</h2>{computers}</section>
{GET_ZACK}",
        cut(&caller.name, 80),
        csrf(app, &holder(caller), "/logout")
    );
    Ok(layout(200, "Home", " class=\"wide\"", &main))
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
                  coalesce(t.last_used_at,c.last_used_at) AS used,c.created_at
           FROM connections c JOIN actors a ON a.workspace_id=c.workspace_id AND a.id=c.actor_id
           LEFT JOIN token_families f ON f.workspace_id=c.workspace_id AND f.connection_id=c.id
           LEFT JOIN api_tokens t ON t.workspace_id=c.workspace_id AND t.id=c.id
           WHERE c.workspace_id=$1 AND $2 IN (a.id,a.owner_id) AND c.revoked_at IS NULL AND c.archived_at IS NULL
             AND a.enabled AND a.archived_at IS NULL
             AND (f.revoked_at IS NULL AND f.expires_at>now() OR t.id IS NOT NULL AND t.revoked_at IS NULL)
           UNION ALL
           SELECT t.id,a.id=$2,a.name,t.name,false,t.last_used_at,t.created_at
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
        let title = match (row.get("web"), me) {
            (true, _) => cut(place, 80),
            (_, true) => format!("You on {}", cut(place, 80)),
            (_, false) => format!("{} on {}", cut(name, 80), cut(place, 80)),
        };
        let used = match row.get::<Option<Time>, _>("used") {
            Some(at) => format!("Last used {}", ago(at)),
            None => format!("Signed in {}", ago(row.get("created_at"))),
        };
        let end = if id == p.connection {
            "<span class=\"chip\">This browser</span>".into()
        } else {
            format!("<button name=\"action\" value=\"end:{id}\">Sign out</button>")
        };
        let whose = if me { "" } else { "Your agent · " };
        let piece = format!(
            "<li><div><span><b>{title}</b><small>{whose}{used}</small></span>{end}</div></li>"
        );
        if !out.push(&piece) {
            break;
        }
        shown += 1;
    }
    let total = rows.first().map_or(0, |r| r.get::<i64, _>("total"));
    let more = if total > shown {
        format!(
            "<p class=\"fine\">{} more. <a href=\"/?{ALL}\">Show all</a></p>",
            total - shown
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
    let (n, unit) = match minutes {
        ..=0 => return "just now".into(),
        1..=59 => (minutes, "minute"),
        60..=1439 => (minutes / 60, "hour"),
        _ => (minutes / 1440, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}
/// A list of links within `limit` bytes. Every row carries the `total` of its query.
fn list(rows: &[PgRow], limit: usize, empty: &str, item: impl Fn(&PgRow) -> Item) -> String {
    let Some(first) = rows.first() else {
        return format!("<p>{empty}</p>");
    };
    let mut out = Bounded::new(limit);
    let mut shown = 0;
    for row in rows {
        let Item {
            href,
            title,
            detail,
            chip,
        } = item(row);
        let piece = format!(
            "<li><a href=\"{}\"><span><b>{}</b><small>{}</small></span><span class=\"chip\">{}</span></a></li>",
            esc(&href),
            cut(&title, 180),
            cut(&detail, 160),
            esc(&chip)
        );
        if !out.push(&piece) {
            break;
        }
        shown += 1;
    }
    let more = first.get::<i64, _>("total") - shown;
    let more = if more > 0 {
        format!("<p class=\"fine\">And {more} more in the Zack app.</p>")
    } else {
        String::new()
    };
    format!("<ul class=\"rows\">{}</ul>{more}", out.html)
}
struct Item {
    href: String,
    title: String,
    detail: String,
    chip: String,
}
fn joined(parts: &[Option<String>]) -> String {
    let parts: Vec<&str> = parts.iter().flatten().map(String::as_str).collect();
    parts.join(" · ")
}
/// `in_progress` as people read it.
fn words(code: &str) -> String {
    let mut text = code.replace('_', " ");
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}

/// Everything `/approve/{id}` would let this person decide now, by the rules of
/// `decision` and of the inbox in Core. A request on an issue that is hidden from them
/// cannot be decided there, so it is left out. Whoever approves keys still sees those,
/// without the issue.
async fn needs_you(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<String, ErrorCode> {
    let rows = sqlx::query(&format!(
        "SELECT *,count(*) OVER () AS total FROM (
           SELECT r.id,r.kind,r.created_at AS at,who.name AS requester,worker.name AS receiver,i.number,
                  coalesce(jsonb_array_length(b.refs),0) AS keys,
                  CASE r.kind WHEN 'ask' THEN r.body->>'question' WHEN 'takeover' THEN r.body->>'instruction' END AS title,
                  CASE r.kind WHEN 'handoff' THEN r.body->>'need' END AS detail
           FROM requests r
           JOIN actors who ON who.workspace_id=r.workspace_id AND who.id=r.requester_id
           LEFT JOIN key_batches b ON b.workspace_id=r.workspace_id AND b.id=r.id
           LEFT JOIN actors worker ON worker.workspace_id=r.workspace_id
             AND worker.id=coalesce(b.target_actor_id,r.claimed_by,r.target_id)
           LEFT JOIN issues i ON i.workspace_id=r.workspace_id AND i.id=r.issue_id AND {known}
             WHERE r.workspace_id=$1 AND r.archived_at IS NULL
             AND (r.snoozed_until IS NULL OR r.snoozed_until<=now())
             AND (r.kind='key' OR r.issue_id IS NULL OR i.id IS NOT NULL)
             AND {DECIDES}
             AND CASE r.kind
               WHEN 'handoff' THEN r.state='pending_release' AND coalesce(r.deadline>now(),true)
               WHEN 'ask' THEN r.state='fallback' OR r.state='pending'
                 AND (coalesce(r.deadline>now(),true) OR r.body->>'fallback' IS NOT NULL)
               WHEN 'takeover' THEN r.state='pending' AND EXISTS(SELECT FROM requests p
                 WHERE p.workspace_id=$1 AND p.id=r.parent_id AND p.state='released' AND p.deadline>now())
               ELSE r.state='pending' AND coalesce(r.deadline>now(),true) END
           UNION ALL
           SELECT p.id,p.op,p.created_at,who.name,NULL,i.number,0,
                  CASE p.op WHEN 'issue.create' THEN p.frozen_input->'fields'->>'title'
                    WHEN 'page.save' THEN p.frozen_input->>'title'
                    WHEN 'project.save' THEN p.frozen_input->>'name'
                    WHEN 'label.save' THEN p.frozen_input->>'name'
                    WHEN 'issue.transition' THEN p.frozen_input->>'status' END,NULL
           FROM proposals p
           JOIN actors who ON who.workspace_id=p.workspace_id AND who.id=p.author_id
           LEFT JOIN issues i ON i.workspace_id=p.workspace_id AND i.id=p.target_id AND p.op IN ('issue.update','issue.transition') AND {known}
             WHERE p.workspace_id=$1 AND p.reviewer_id=$2 AND p.archived_at IS NULL
             AND p.state='pending' AND p.expires_at>now()
         ) waiting ORDER BY at DESC,id LIMIT $5",
        // What was asked about an issue outlives it. Only an issue that is not for them closes it.
        known = format!("{}<2", standing_sql("'issue'", "i.id"))
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ROWS)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let empty = "All clear. Nothing waiting on you.";
    Ok(list(&rows, 8_000, empty, |row| {
        let text = |name: &str| row.get::<Option<String>, _>(name);
        let receiver = text("receiver").unwrap_or_default();
        let title = text("title").unwrap_or_default();
        let keys = usize::try_from(row.get::<i32, _>("keys")).unwrap_or_default();
        let (chip, title) = match row.get("kind") {
            "key" => ("Key", key_question(&receiver, keys)),
            "handoff" => ("Handoff", release_question(&receiver)),
            "ask" => ("Question", title),
            "takeover" => ("Takeover", title),
            "approval" => ("Approval", APPROVAL_QUESTION.into()),
            op => ("Proposal", proposal_question(op, &title, Some(&title))),
        };
        let number = row.get::<Option<i64>, _>("number");
        Item {
            href: format!("/approve/{}", row.get::<Id, _>("id")),
            title,
            detail: joined(&[
                text("requester").map(|name| format!("From {name}")),
                number.map(|n| format!("Z-{n}")),
                text("detail"),
            ]),
            chip: chip.into(),
        }
    }))
}
async fn open_issues(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<String, ErrorCode> {
    let rows = sqlx::query(&format!(
        "SELECT i.id,i.number,i.title,i.status,p.name AS project,count(*) OVER () AS total FROM issues i
         LEFT JOIN projects p ON p.workspace_id=i.workspace_id AND p.id=i.project_id
         WHERE i.workspace_id=$1 AND i.status NOT IN ('done','canceled') AND i.archived_at IS NULL AND {open}
         ORDER BY array_position(ARRAY['in_progress','in_review','todo','triage','backlog'],i.status),
           i.updated_at DESC,i.number DESC LIMIT $5",
        open = open_sql("'issue'", "i.id")
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ROWS)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    Ok(list(&rows, 6_000, "No open issues.", |row| Item {
        href: format!("/issues/{}", row.get::<Id, _>("id")),
        title: row.get("title"),
        detail: joined(&[
            Some(format!("Z-{}", row.get::<i64, _>("number"))),
            row.get("project"),
        ]),
        chip: words(row.get("status")),
    }))
}
async fn recent_pages(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<String, ErrorCode> {
    // A shared name wins over a private one, so a private page behind it needs its id.
    let rows = sqlx::query(&format!(
        "SELECT p.slug,p.title,p.scope,count(*) OVER () AS total,
                CASE WHEN p.scope='private' AND EXISTS(SELECT FROM page_aliases a WHERE a.workspace_id=$1
                  AND a.slug=p.slug AND a.scope='workspace' AND a.page_id<>p.id) THEN p.id::text ELSE p.slug END AS name
         FROM pages p WHERE p.workspace_id=$1 AND p.archived_at IS NULL AND {open}
         ORDER BY p.updated_at DESC,p.id LIMIT $5",
        open = open_sql("'page'", "p.id")
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ROWS)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    Ok(list(&rows, 5_000, "No pages yet.", |row| Item {
        href: format!("/wiki/{}", row.get::<&str, _>("name")),
        title: row.get("title"),
        detail: row.get("slug"),
        chip: match row.get("scope") {
            "private" => "Private".into(),
            _ => "Shared".into(),
        },
    }))
}

// Issues and pages

/// The same words for a record that is hidden, archived or was never there.
fn missing() -> Response {
    page(
        404,
        "Not found",
        &format!(
            "<h1>Nothing to see here</h1><p>The link is wrong, or you have no access to what it names.</p>{BACK}"
        ),
    )
}
fn issue_path(id: &str) -> Option<String> {
    let id: Id = id.parse().ok()?;
    Some(format!("/issues/{id}"))
}
/// Only for what can be the name of a page, so the path is safe in a header and a link.
fn wiki_path(slug: &str) -> Option<String> {
    let name: Ref = format!("wiki:{slug}").parse().ok()?;
    matches!(name, Ref::Wiki(_)).then(|| format!("/wiki/{slug}"))
}
pub(super) async fn issue_post(
    State(app): AppRef,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let run = async {
        let path = issue_path(&id).ok_or(ErrorCode::NotFound)?;
        let (parts, form) = submitted(&app, request).await?;
        match person(&app, &parts).await? {
            Some(caller) if form.action == "reopen" => {
                let id = id.parse().map_err(|_| ErrorCode::NotFound)?;
                reopen(&app, &caller, id, &path, &form).await
            }
            Some(_) => Ok(redirect(&path)),
            None => Ok(front(&path).post(&app, &parts, &form).await),
        }
    };
    run.await.unwrap_or_else(unread)
}
/// The person takes a closed issue back to todo, if it is still the one they were looking at.
async fn reopen(
    app: &App,
    caller: &Caller,
    id: Id,
    path: &str,
    form: &Form,
) -> Result<Response, ErrorCode> {
    if !csrf_valid(app, &holder(caller), path, &form.csrf) {
        let message = "This page was open too long. Try again.";
        return issue_page(app, caller, id, 403, Some(message)).await;
    }
    let input = Input::IssueTransition(Box::new(IssueTransitionInput {
        id,
        expected: form.rev.ok_or(ErrorCode::InvalidInput)?,
        status: Status::Todo,
        evidence: None,
    }));
    let op = operation(input.name()).ok_or(ErrorCode::Unavailable)?;
    // A double tap is the same write.
    let key = format!("page:{}", hex::encode(sha256(form.csrf.as_bytes())));
    let deadline = Deadline::now() + DEADLINE;
    match api::run(
        app,
        caller,
        op,
        input,
        Some(key),
        deadline,
        api::Source::Rest(None),
    )
    .await
    {
        Ok(_) => Ok(redirect(path)),
        Err(
            code @ (ErrorCode::StaleRevision
            | ErrorCode::InvalidTransition
            | ErrorCode::IdempotencyConflict),
        ) => {
            let message = "This issue changed while the page was open. Here is the current version, nothing was reopened.";
            issue_page(app, caller, id, code.http_status(), Some(message)).await
        }
        Err(code) => Err(code),
    }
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
                issue_page(&app, &caller, id, 200, None).await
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
            Some(caller) => wiki_page(&app, &caller, slug).await,
            None => Ok(front(&path).show(&app, &parts, 200, None)),
        }
    };
    run.await.unwrap_or_else(unread)
}
fn unread(code: ErrorCode) -> Response {
    match code {
        ErrorCode::NotFound => missing(),
        code => failed(code),
    }
}
/// Whose word a proof is, and what they cite. An agent stays an agent, whoever it cites.
fn whose(proof: &Vouched, name: Option<&str>) -> String {
    let cites = proof.cites.as_deref().map(|c| format!(", citing {c}"));
    match (proof.by, name) {
        (VouchedBy::PullRequest, _) => "The pull request was merged".into(),
        (_, Some(name)) => format!("{name}{}", cites.unwrap_or_default()),
        (VouchedBy::Person, None) => "A person".into(),
        (VouchedBy::Agent, None) => "An agent".into(),
    }
}
const CUT: &str = "<p class=\"fine\">This is not all of it. Open it in the Zack app.</p>";

async fn issue_page(
    app: &App,
    caller: &Caller,
    id: Id,
    status: u16,
    message: Option<&str>,
) -> Result<Response, ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let viewer = Viewer::load(&mut tx, p).await?;
    let issue = sqlx::query(&format!(
        "SELECT i.rev,i.number,i.title,i.body,i.status,i.priority,i.scope,i.stand,p.name AS project,a.name AS assignee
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
        "SELECT c.body,c.created_at,a.name,count(*) OVER () AS total FROM comments c
         JOIN actors a ON a.workspace_id=c.workspace_id AND a.id=c.author_id
         WHERE c.workspace_id=$1 AND c.issue_id=$2 AND c.archived_at IS NULL
         ORDER BY c.created_at DESC,c.id DESC LIMIT $3",
    )
    .bind(viewer.workspace)
    .bind(id)
    .bind(COMMENTS)
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;
    // It is none if this person may not read what it rests on.
    let proof = rights::vouched(&mut tx, &viewer, id).await?;
    let (mut cited, mut who) = (None, None);
    if let Some(proof) = &proof {
        cited = rights::cited(&mut tx, &viewer, Some(id), &proof.source_ref).await?;
        if let Some(actor) = proof.who {
            who = Some(actor_name(&mut tx, viewer.workspace, actor).await?);
        }
    }
    drop(tx);

    let number: i64 = issue.get("number");
    let mut facts = Bounded::new(9_000);
    let mut fact = |label: &str, text: &str| {
        if !text.is_empty() {
            facts.push(&format!("<dt>{label}</dt><dd>{}</dd>", cut(text, 800)));
        }
    };
    let or = |name: &str, none: &str| {
        issue
            .get::<Option<String>, _>(name)
            .unwrap_or_else(|| none.into())
    };
    fact("Priority", &words(issue.get("priority")));
    fact("Project", &or("project", "None"));
    fact("Assignee", &or("assignee", "Nobody"));
    let stand: Option<Value> = issue.get("stand");
    for (label, name) in [
        ("Goal", "goal"),
        ("Done", "done"),
        ("Next", "next"),
        ("Where", "where"),
        ("Open", "open"),
    ] {
        let text = stand.as_ref().and_then(|s| s[name].as_str());
        fact(label, text.unwrap_or_default());
    }
    if let Some(proof) = proof {
        let canceled = issue.get::<&str, _>("status") == "canceled";
        fact(if canceled { "Reason" } else { "Proof" }, &proof.note);
        fact("Whose word", &whose(&proof, who.as_deref()));
        fact("Quote", proof.quote.as_deref().unwrap_or_default());
    }
    if let Some(source) = cited {
        let text = cut(&source.text, 200);
        facts.push(&match source.path {
            Some(link) => format!(
                "<dt>Source</dt><dd><a href=\"{}\">{text}</a></dd>",
                esc(&link)
            ),
            None => format!("<dt>Source</dt><dd>{text}</dd>"),
        });
    }
    let mut body = Bounded::new(10_000);
    markdown(&or("body", ""), &mut body);
    let private = if issue.get::<&str, _>("scope") == "private" {
        "<span class=\"chip\">Private</span>"
    } else {
        ""
    };
    let again = if matches!(issue.get("status"), "done" | "canceled") {
        let path = format!("/issues/{id}");
        format!(
            "<form method=\"post\" action=\"{path}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><input type=\"hidden\" name=\"rev\" value=\"{}\"><button name=\"action\" value=\"reopen\">Reopen</button></form>",
            csrf(app, &holder(caller), &path),
            issue.get::<i64, _>("rev")
        )
    } else {
        String::new()
    };
    let mut main = format!(
        "<div class=\"bar\"><p><a href=\"/\">← Back to inbox</a></p></div>
<article class=\"card\">{}<div class=\"top\"><b>Z-{number}</b><span class=\"chip\">{}</span>{private}</div><h1>{}</h1><dl>{}</dl>{}{}{again}</article>",
        note(message),
        words(issue.get("status")),
        cut(issue.get("title"), 180),
        facts.html,
        body.html,
        if body.full || facts.full { CUT } else { "" }
    );
    if let Some(first) = comments.first() {
        let mut out = Bounded::new(12_000);
        let mut shown = 0;
        for comment in &comments {
            let at: Time = comment.get("created_at");
            let mut piece = Bounded::new(6_000);
            markdown(comment.get("body"), &mut piece);
            let fits = out.push(&format!(
                "<div class=\"say\"><p class=\"fine\"><b>{}</b> · {}</p>{}{}</div>",
                cut(comment.get("name"), 80),
                at.format("%b %-d, %Y, %H:%M UTC"),
                piece.html,
                if piece.full { CUT } else { "" }
            ));
            if !fits {
                break;
            }
            shown += 1;
        }
        let total: i64 = first.get("total");
        let older = if total > shown {
            format!(
                "<p class=\"fine\">{} older in the Zack app.</p>",
                total - shown
            )
        } else {
            String::new()
        };
        let _ = write!(
            main,
            "<section class=\"card\"><h2>Comments, newest first</h2>{}{older}</section>",
            out.html
        );
    }
    let title = format!("Z-{number}");
    Ok(layout(status, &title, " class=\"wide\"", &main))
}

/// Core reads the page and its facts. A fact also needs access to all it was taken from.
async fn wiki_page(app: &App, caller: &Caller, slug: String) -> Result<Response, ErrorCode> {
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

    let mut text = Bounded::new(18_000);
    markdown(&page.markdown, &mut text);
    let mut main = format!(
        "<div class=\"bar\"><p><a href=\"/\">← Back to inbox</a></p></div>
<article class=\"card\"><div class=\"top\"><code>{}</code><span>Updated {}</span></div><h1>{}</h1>{}{}</article>",
        cut(&page.slug, 120),
        page.updated_at.format("%b %-d, %Y"),
        cut(&page.title, 180),
        text.html,
        if text.full { CUT } else { "" }
    );
    let mut facts = Bounded::new(10_000);
    for fact in known.items.iter().filter(|f| f.valid_until.is_none()) {
        let kind = serde_json::to_value(fact.kind).map_err(|_| ErrorCode::Unavailable)?;
        facts.push(&format!(
            "<li><div><span>{}<small>Since {}</small></span><span class=\"chip\">{}</span></div></li>",
            cut(&fact.text, 800),
            fact.valid_from.format("%b %-d, %Y"),
            words(kind.as_str().unwrap_or_default())
        ));
    }
    if !facts.html.is_empty() {
        let more = if facts.full || known.cursor.is_some() {
            CUT
        } else {
            ""
        };
        let _ = write!(
            main,
            "<section class=\"card\"><h2>Known facts</h2><ul class=\"rows\">{}</ul>{more}</section>",
            facts.html
        );
    }
    Ok(layout(200, &page.title, " class=\"wide\"", &main))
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
