//! What a person does on the phone besides deciding: find things, write an issue, comment on it,
//! close it and sort it. Every form is written once: a double tap repeats the same write, and the
//! same words sent again after a lost connection lead to the first ones.
use super::{crm, home::*, *};
use axum::extract::Query;
use serde_json::json;
use zack_core::{
    access::{self, Why},
    account, runner,
};
use zack_proto::{
    EntityKind, Fields, FoundBy, IssueCommentInput, IssueCreateInput, IssueTransitionInput,
    IssueUpdateInput, Mode, Priority, SearchInput, SearchOutput, Status, parts::Part,
    runner::Halted,
};

mod edit;
mod task;
mod today;
const TODAY: &str = "/today";
const FIND: &str = "/find";
const NEW: &str = "/issues/new";
const TITLE: usize = 180;
const TEXT: usize = 4_000;

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .merge(edit::routes())
        .route(
            "/issues/{id}/edit",
            routing::get(task::edit).post(task::edit),
        )
        .route(TODAY, routing::get(today::show).post(today::sign_in))
        .route(FIND, routing::get(find).post(find_post))
        .route(NEW, routing::get(blank).post(create))
        .route("/issues/{id}", routing::get(issue).post(issue_post))
}

/// A page with the bar at the bottom. `here` is the tab it belongs to, `extra` the bytes it may
/// have beyond the limit, because somebody typed them or asked for all of a text.
pub(super) fn shell(status: u16, title: &str, here: &str, extra: usize, main: &str) -> Response {
    shell_with(status, title, here, extra, "", main)
}
/// The same with something of its own in the head.
pub(super) fn shell_with(
    status: u16,
    title: &str,
    here: &str,
    extra: usize,
    head: &str,
    main: &str,
) -> Response {
    let tabs = [
        ("/", t!("actions.inbox")),
        (TODAY, t!("time.today")),
        (now::NOW, t!("now.now")),
        (FIND, t!("phone.find")),
        (NEW, t!("actions.new_issue")),
    ];
    let tabs = tabs.map(|(path, name)| {
        let on = if path == here {
            " aria-current=\"page\""
        } else {
            ""
        };
        format!("<a href=\"{path}\"{on}>{name}</a>")
    });
    let main = format!("{main}<nav>{}</nav>", tabs.concat());
    let class = " class=\"wide tabs\"";
    sized(PAGE_LIMIT + extra, status, title, class, head, &main)
}

// Find

#[derive(Deserialize, Default)]
#[serde(default)]
struct Look {
    q: String,
    show: String,
    from: i64,
}
async fn find_post(State(app): AppRef, request: Request) -> Response {
    enter(&app, FIND, request).await
}
async fn find(State(app): AppRef, Query(look): Query<Look>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(front(FIND).show(&app, &parts, 200, None));
        };
        let q: String = look.q.trim().chars().take(200).collect();
        let p = caller.principal;
        let mut tx = app.scoped(p.workspace, p.actor).await?;
        let viewer = Viewer::load(&mut tx, p).await?;
        if let Some(id) = numbered(&mut tx, &viewer, &q).await? {
            return Ok(redirect(&format!("/issues/{id}")));
        }
        let lists = [
            ("open", t!("card.open")),
            ("mine", t!("phone.mine")),
            ("triage", t!("phone.triage")),
            ("closed", t!("phone.closed")),
            ("wiki", t!("wiki.wiki")),
        ];
        let wiki = !zack_core::parts::off(&mut tx, p.workspace)
            .await?
            .contains(&Part::Wiki);
        let lists = lists
            .into_iter()
            .filter(|(show, _)| wiki || *show != "wiki");
        let lists: Vec<_> = lists.collect();
        let known = lists.iter().find(|(show, _)| *show == look.show);
        let show = known.map_or("open", |(show, _)| *show);
        let found = if !q.is_empty() {
            drop(tx);
            hits(&app, &caller, &q).await?
        } else if show == "wiki" {
            pages(&mut tx, &viewer, look.from.max(0)).await?
        } else {
            issues(&mut tx, &viewer, show, look.from.max(0)).await?
        };
        let lists = lists.into_iter().map(|(path, name)| {
            let on = q.is_empty() && path == show;
            let on = if on { " aria-current=\"page\"" } else { "" };
            format!("<a href=\"{FIND}?show={path}\"{on}>{name}</a>")
        });
        let lists: String = lists.collect();
        let main = format!(
            "<form class=\"find\" action=\"{FIND}\" role=\"search\"><input class=\"t\" type=\"search\" name=\"q\" value=\"{}\" placeholder=\"{w0}\" aria-label=\"{w1}\" enterkeyhint=\"search\"></form><div class=\"lists\">{}</div><section class=\"card\">{found}</section>",
            tagless(&q),
            lists,
            w0 = t!("phone.search"),
            w1 = t!("phone.search")
        );
        Ok(shell(200, t!("phone.find"), FIND, 0, &main))
    };
    run.await.unwrap_or_else(failed)
}
/// The issue somebody means by `Z-12` or `12`.
async fn numbered(tx: &mut Tx<'_>, viewer: &Viewer, q: &str) -> Result<Option<Id>, ErrorCode> {
    let digits = q.trim_start_matches(['Z', 'z', '-', '#']);
    let Ok(number) = digits.parse::<i64>() else {
        return Ok(None);
    };
    sqlx::query_scalar(&format!(
        "SELECT i.id FROM issues i WHERE i.workspace_id=$1 AND i.number=$5 AND i.archived_at IS NULL AND {}",
        open_sql("'issue'", "i.id")
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(number)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)
}
async fn hits(app: &App, caller: &Caller, q: &str) -> Result<String, ErrorCode> {
    let input = SearchInput {
        query: q.into(),
        project: None,
        kinds: Some(vec![EntityKind::Issue, EntityKind::Page]),
        as_of: None,
        limit: Some(50),
        cursor: None,
    };
    let found = fetch(app, caller, Input::Search(Box::new(input))).await?;
    let found: SearchOutput = serde_json::from_value(found).map_err(|_| ErrorCode::Unavailable)?;
    let more = t!("phone.and_more_search_for_more");
    let total = found.items.len() as i64;
    let issue = |hit: &zack_proto::Hit| match &hit.source.r#ref {
        Ref::Object { kind, id } if kind == "issue" => id.to_string().parse::<Id>().ok(),
        _ => None,
    };
    let ids: Vec<Id> = found.items.iter().filter_map(issue).collect();
    let who = caller.principal;
    let mut tx = app.scoped(who.workspace, who.actor).await?;
    let viewer = Viewer::load(&mut tx, who).await?;
    let named = crm::of_issues(&mut tx, &viewer, &ids, &[]).await?;
    drop(tx);
    Ok(list(
        &found.items,
        total,
        24_000,
        t!("phone.nothing_found"),
        more,
        |hit| {
            let (path, chip) = match &hit.source.r#ref {
                Ref::Object { kind, id } if kind == "issue" => {
                    (format!("/issues/{id}"), t!("state.issue"))
                }
                Ref::Object { id, .. } => (format!("/wiki/{id}"), t!("wiki.wiki")),
                _ => (FIND.into(), ""),
            };
            Item {
                customer: crm::beside(&named, issue(hit), None),
                href: Some(path),
                title: hit.title.clone(),
                detail: hit.excerpt.replace("**", ""),
                from_agent: None,
                chip: match hit.found_by {
                    FoundBy::Words => chip.into(),
                    FoundBy::Similarity => {
                        t!("phone.related", to_lowercase = zack_i18n::lower(chip))
                    }
                },
                until: None,
            }
        },
    ))
}

// Forms

/// Who can take an issue and where it can go: the field, the id and the name. What is chosen now is always among it.
/// An agent says where it is and whether it can take this one now, by the same rule as in the app.
async fn choices(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    issue: Option<Id>,
    chosen: [&str; 2],
) -> Result<Vec<(String, Id, String)>, ErrorCode> {
    let project = chosen[1].parse().ok();
    let places = match issue.or(project) {
        Some(_) => runner::places(tx, viewer, issue, project).await?,
        None => vec![],
    };
    let mut all: Vec<(String, Id, String)> = sqlx::query_as(
        "(SELECT 'assignee' AS field,a.id,a.name||' @'||a.handle||coalesce(', agent of '||o.name,'') AS name FROM actors a
          LEFT JOIN actors o ON o.workspace_id=a.workspace_id AND o.id=a.owner_id AND o.id<>$2 AND a.kind='agent'
          WHERE a.workspace_id=$1 AND (a.enabled AND a.archived_at IS NULL OR a.id::text=$3)
          ORDER BY a.id::text=$3 DESC,a.id=$2 DESC,coalesce(a.owner_id=$2,false) DESC,a.kind='agent',lower(a.name),a.id LIMIT 50)
         UNION ALL
         (SELECT 'project',p.id,p.name FROM projects p
          WHERE p.workspace_id=$1 AND (p.archived_at IS NULL OR p.id::text=$4)
          ORDER BY p.id::text=$4 DESC,p.updated_at DESC,p.id LIMIT 50)",
    )
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(chosen[0])
    .bind(chosen[1])
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for (_, id, name) in &mut all {
        if let Some(place) = places.iter().find(|place| place.agent == *id) {
            let state = match place.halted {
                Some(Halted::LimitedUntil(at)) => {
                    let at = account::clock(tx, viewer.workspace, viewer.actor, at).await?;
                    t!("resume.is_limited_until", at = zack_i18n::at(&at))
                }
                Some(Halted::SignedOut) => t!("resume.is_signed_out").into(),
                None => worded(place.state.name()).into_owned(),
            };
            *name = format!("{name} · {} · {state}", place.computers.join(", "));
        }
    }
    Ok(all)
}
/// Assignee, project and priority, with what `form` has chosen.
async fn fields(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    issue: Option<Id>,
    form: &Form,
) -> Result<String, ErrorCode> {
    let all = choices(tx, viewer, issue, [&form.assignee, &form.project]).await?;
    let select = |label: &str, field: &str, chosen: &str, options: &[(String, &str)]| {
        let mut out = Bounded::new(4_500);
        for (id, name) in options {
            let on = if id == chosen { " selected" } else { "" };
            out.push(&format!(
                "<option value=\"{id}\"{on}>{}</option>",
                cut(name, 90)
            ));
        }
        format!(
            "<label class=\"f\">{label}<select class=\"t\" name=\"{field}\">{}</select></label>",
            out.html
        )
    };
    let named = |field: &str, none| {
        let of = all.iter().filter(|c| c.0 == field);
        let of = of.map(|c| (c.1.to_string(), c.2.as_str()));
        [(String::new(), none)].into_iter().chain(of).collect()
    };
    let (people, projects): (Vec<_>, Vec<_>) = (
        named("assignee", t!("lists.nobody")),
        named("project", t!("home.none")),
    );
    let priorities = ["none", "urgent", "high", "medium", "low"];
    let names = priorities.map(priority);
    let priorities: Vec<_> = priorities
        .iter()
        .zip(&names)
        .map(|(code, name)| ((*code).to_owned(), name.as_str()))
        .collect();
    let date = |label: &str, name: &str, value: &Option<String>| {
        let value = tagless(value.as_deref().unwrap_or_default());
        format!(
            r#"<label class="f">{label}<input class="t" type="date" name="{name}" value="{value}"></label>"#
        )
    };
    Ok(
        select(t!("state.assignee_2"), "assignee", &form.assignee, &people)
            + &select(t!("actions.project"), "project", &form.project, &projects)
            + &select(
                t!("actions.priority"),
                "priority",
                &form.priority,
                &priorities,
            )
            + &date(t!("overlays.start_date"), "planned_on", &form.planned_on)
            + &date(t!("actions.due_date"), "due_on", &form.due_on),
    )
}
fn opening(app: &App, caller: &Caller, path: &str) -> String {
    format!(
        "<form method=\"post\" action=\"{path}\" autocomplete=\"off\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><input type=\"hidden\" name=\"by\" value=\"{}\">",
        csrf(app, &holder(caller), path),
        caller.principal.actor
    )
}
/// The forms on the page of an issue: a comment, its status, and where it belongs.
pub(super) async fn forms(
    app: &App,
    caller: &Caller,
    (tx, viewer): (&mut Tx<'_>, &Viewer),
    id: Id,
    row: &sqlx::postgres::PgRow,
    typed: &str,
) -> Result<[String; 2], ErrorCode> {
    let open = opening(app, caller, &format!("/issues/{id}"));
    let form = format!(
        "{open}<input type=\"hidden\" name=\"rev\" value=\"{}\">",
        row.get::<i64, _>("rev")
    );
    let comment = format!(
        "{open}<textarea class=\"t\" name=\"text\" rows=\"2\" required aria-label=\"{w0}\" placeholder=\"{w1}\">\n{}</textarea><button name=\"action\" value=\"comment\">{w2}</button></form>",
        tagless(typed),
        w0 = t!("inspector.comment"),
        w1 = t!("inspector.comment"),
        w2 = t!("overlays.send")
    );
    let status: &str = row.get("status");
    let button = |status: &str, class: &str, name: &str| {
        format!(
            "<button class=\"{class}\" name=\"action\" value=\"status:{status}\">{name}</button>"
        )
    };
    if matches!(status, "done" | "canceled") {
        return Ok([
            format!("{form}{}</form>", button("todo", "", t!("phone.reopen"))),
            comment,
        ]);
    }
    let text = |name| row.get::<Option<Id>, _>(name).map(|id| id.to_string());
    let now = Form {
        assignee: text("assignee_id").unwrap_or_default(),
        project: text("project_id").unwrap_or_default(),
        planned_on: row
            .get::<Option<zack_proto::Date>, _>("planned_on")
            .map(|d| d.to_string()),
        due_on: row
            .get::<Option<zack_proto::Date>, _>("due_on")
            .map(|d| d.to_string()),
        priority: row.get("priority"),
        ..Form::default()
    };
    let moves = ["todo", "in_progress", "in_review", "backlog", "canceled"];
    let moves = moves.into_iter().filter(|to| *to != status);
    let moves: String = moves.map(|to| button(to, "", &words(to))).collect();
    let sort = format!(
        "{form}{}</form><details{}><summary>{w0}</summary>{form}<div class=\"moves\">{moves}</div></form>{form}{}<button name=\"action\" value=\"save\">{w1}</button></form></details>",
        button("done", "p", t!("phone.mark_as_done")),
        if status == "triage" { " open" } else { "" },
        fields(tx, viewer, Some(id), &now).await?,
        w0 = t!("actions.sort"),
        w1 = t!("phone.save")
    );
    Ok([sort, comment])
}

// Writing

/// A tab in Markdown can start a code block. Keep it across a round trip through a form.
fn editable(text: &str) -> String {
    text.replace("\r\n", "\n")
        .split('\t')
        .map(tagless)
        .collect::<Vec<_>>()
        .join("&#9;")
}

// Remember what was shown without sending a second copy of a long description.
// This only selects fields. The operation still checks access and the revision.
fn fingerprint(field: &str, value: &str) -> String {
    let mut shown = editable(value);
    if field == "title" {
        shown.retain(|c| c != '\n');
    }
    hex::encode(sha256(shown.as_bytes()))
}

fn original(field: &str, value: &str) -> String {
    let hash = fingerprint(field, value);
    format!(r#"<input type="hidden" name="base_{field}" value="{hash}">"#)
}

impl Form {
    fn unchanged(&self, field: &str, value: &str) -> bool {
        self.ticks
            .get(&format!("base_{field}"))
            .is_some_and(|base| *base == fingerprint(field, value))
    }

    /// What somebody typed, for a form that comes back.
    pub(super) fn kept(&self) -> String {
        let empty = String::new();
        let fields = [
            ("title", &self.title),
            ("text", &self.text),
            ("answer", &self.answer),
            ("assignee", &self.assignee),
            ("project", &self.project),
            ("priority", &self.priority),
            ("planned_on", self.planned_on.as_ref().unwrap_or(&empty)),
            ("due_on", self.due_on.as_ref().unwrap_or(&empty)),
            ("by", &self.by),
        ];
        let fields = fields.into_iter().filter(|(_, value)| !value.is_empty());
        let bases = [
            "base_title",
            "base_text",
            "base_goal",
            "base_done",
            "base_next",
            "base_where",
            "base_open",
        ];
        let bases = bases
            .into_iter()
            .filter_map(|key| self.ticks.get(key).map(|v| (key, v)));
        let fields = fields.chain(task::kept(self)).chain(bases);
        fields.fold(String::new(), |out, (name, value)| {
            out + &format!(
                "<input type=\"hidden\" name=\"{name}\" value=\"{}\">",
                editable(value)
            )
        })
    }
}
/// The sign-in below a form somebody has filled in. Then the form is there again, with all of it.
pub(super) async fn back_in(
    app: &Arc<App>,
    parts: &mut Parts,
    form: &Form,
    door: SignIn<'_>,
    draw: impl AsyncFnOnce(&Caller, &str) -> Result<Response, ErrorCode>,
) -> Result<Response, ErrorCode> {
    let reply = door.post(app, parts, form).await;
    let cookie = reply.headers().get(header::SET_COOKIE).cloned();
    let typed = [&form.title, &form.text, &form.answer];
    let Some(cookie) = cookie.filter(|_| {
        reply.status() == 303
            && (typed.iter().any(|t| !t.is_empty()) || task::kept(form).next().is_some())
    }) else {
        return Ok(reply);
    };
    parts.headers.insert(header::COOKIE, cookie.clone());
    match person(app, parts).await? {
        // What somebody typed is for them, not for whoever signs in next.
        Some(caller) if caller.principal.actor.to_string() == form.by => {
            let message = t!("phone.you_are_signed_in_again");
            let mut drawn = draw(&caller, message).await?;
            drawn.headers_mut().insert(header::SET_COOKIE, cookie);
            Ok(drawn)
        }
        _ => Ok(reply),
    }
}
/// Runs what a form asks for. The same form is the same write.
pub(super) async fn write(
    app: &App,
    caller: &Caller,
    form: &Form,
    input: Input,
) -> Result<api::Reply, ErrorCode> {
    let op = operation(input.name()).ok_or(ErrorCode::Unavailable)?;
    let key = format!("page:{}", hex::encode(sha256(form.csrf.as_bytes())));
    let deadline = Deadline::now() + DEADLINE;
    let source = api::Source::Rest(None);
    api::run(app, caller, op, input, Some(key), deadline, source).await
}
/// The id of what this form creates.
pub(super) fn born(form: &Form) -> Id {
    let digest = sha256(format!("born {}", form.csrf).as_bytes());
    uuid::Builder::from_random_bytes(digest[..16].try_into().expect("32 bytes")).into_uuid()
}
pub(super) fn too_long(text: &str, limit: usize) -> Option<String> {
    let count = text.chars().count();
    (count > limit).then(|| t!("phone.this_is_too_long_of", count = count, limit = limit))
}
fn refused(code: ErrorCode) -> &'static str {
    match (code, access::why()) {
        (ErrorCode::StaleRevision | ErrorCode::IdempotencyConflict, _) => {
            t!("phone.this_issue_changed_while_the")
        }
        (_, Some(Why::Children(_))) => {
            t!("phone.its_sub_issues_are_in")
        }
        (ErrorCode::InvalidTransition, _) => {
            t!("phone.not_possible_now_another_issue")
        }
        (ErrorCode::Forbidden, _) => t!("phone.you_may_not_do_this"),
        (ErrorCode::RateLimited, _) => t!("phone.too_many_changes_wait_a"),
        _ => t!("phone.zack_could_not_save_this"),
    }
}

async fn issue_post(State(app): AppRef, Path(id): Path<String>, request: Request) -> Response {
    let run = async {
        let path = issue_path(&id).ok_or(ErrorCode::NotFound)?;
        let id: Id = id.parse().map_err(|_| ErrorCode::NotFound)?;
        let (mut parts, form) = submitted(&app, request).await?;
        let text = form.text.replace("\r\n", "\n");
        let again = async |caller: &Caller, status, message: &str| {
            issue_page(&app, caller, id, false, status, Some(message), &text).await
        };
        let Some(caller) = person(&app, &parts).await? else {
            let door = SignIn {
                kept: form.kept(),
                ..front(&path)
            };
            let draw = async |caller: &Caller, message: &str| again(caller, 200, message).await;
            return back_in(&app, &mut parts, &form, door, draw).await;
        };
        if !csrf_valid(&app, &holder(&caller), &path, &form.csrf) {
            return again(&caller, 403, t!("phone.this_page_was_open_too")).await;
        }
        let comments = format!("{path}#comments");
        let expected = form.rev.ok_or(ErrorCode::InvalidInput);
        let input = match form.action.as_str() {
            "comment" => {
                let body = text.trim();
                if body.is_empty() {
                    return again(&caller, 400, t!("phone.write_a_comment_first")).await;
                }
                if let Some(wrong) = too_long(body, TEXT) {
                    return again(&caller, 413, &wrong).await;
                }
                if said(&app, &caller, id, body).await? {
                    return Ok(redirect(&comments));
                }
                Input::IssueComment(Box::new(IssueCommentInput {
                    id: born(&form),
                    issue: id,
                    body: body.into(),
                    evidence: None,
                    link_pr: None,
                }))
            }
            "save" => Input::IssueUpdate(Box::new(IssueUpdateInput {
                id,
                expected: expected?,
                patch: form.patch()?,
                evidence: None,
            })),
            action => {
                let status = action.strip_prefix("status:").unwrap_or_default();
                Input::IssueTransition(Box::new(IssueTransitionInput {
                    id,
                    expected: expected?,
                    status: access::unwire::<Status>(status)
                        .map_err(|_| ErrorCode::InvalidInput)?,
                    evidence: None,
                }))
            }
        };
        match write(&app, &caller, &form, input).await {
            Ok(reply) if reply.staged() => {
                again(&caller, 200, t!("phone.the_owner_of_this_agent")).await
            }
            Ok(_) if form.action == "comment" => Ok(redirect(&comments)),
            Ok(_) => Ok(redirect(&path)),
            Err(ErrorCode::NotFound) => Err(ErrorCode::NotFound),
            Err(code) => again(&caller, code.http_status(), refused(code)).await,
        }
    };
    run.await.unwrap_or_else(unread)
}
/// Whether this person just wrote these words there. The answer to the first form may be lost.
async fn said(app: &App, caller: &Caller, issue: Id, body: &str) -> Result<bool, ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM comments WHERE workspace_id=$1 AND issue_id=$2 AND author_id=$3
           AND body=$4 AND archived_at IS NULL AND created_at>now()-interval '10 minutes')",
    )
    .bind(p.workspace)
    .bind(issue)
    .bind(p.actor)
    .bind(body)
    .fetch_one(&mut *tx)
    .await
    .map_err(db)
}

async fn new_page(
    app: &App,
    caller: &Caller,
    form: &Form,
    status: u16,
    message: Option<&str>,
) -> Result<Response, ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let viewer = Viewer::load(&mut tx, p).await?;
    let main = format!(
        "<article class=\"card\">{}<h1>{w0}</h1>{}<label class=\"f\">{w1}<input class=\"t\" name=\"title\" value=\"{}\" required enterkeyhint=\"next\"></label><label class=\"f\">{w2}<textarea class=\"t\" name=\"text\" rows=\"4\">\n{}</textarea></label>{}<button class=\"p\">{w3}</button></form></article>",
        note(message),
        opening(app, caller, NEW),
        tagless(&form.title),
        tagless(&form.text.replace("\r\n", "\n")),
        fields(&mut tx, &viewer, None, form).await?,
        w0 = t!("actions.new_issue"),
        w1 = t!("inspector.title"),
        w2 = t!("overlays.details"),
        w3 = t!("state.create")
    );
    let extra = 6 * (form.title.len() + form.text.len());
    Ok(shell(status, t!("actions.new_issue"), NEW, extra, &main))
}
async fn blank(State(app): AppRef, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        match person(&app, &parts).await? {
            Some(caller) => new_page(&app, &caller, &Form::default(), 200, None).await,
            None => Ok(front(NEW).show(&app, &parts, 200, None)),
        }
    };
    run.await.unwrap_or_else(failed)
}
async fn create(State(app): AppRef, request: Request) -> Response {
    let run = async {
        let (mut parts, form) = submitted(&app, request).await?;
        let again = async |caller: &Caller, status, message: &str| {
            new_page(&app, caller, &form, status, Some(message)).await
        };
        let Some(caller) = person(&app, &parts).await? else {
            let door = SignIn {
                kept: form.kept(),
                ..front(NEW)
            };
            let draw = async |caller: &Caller, message: &str| again(caller, 200, message).await;
            return back_in(&app, &mut parts, &form, door, draw).await;
        };
        if !csrf_valid(&app, &holder(&caller), NEW, &form.csrf) {
            return again(&caller, 403, t!("phone.this_page_was_open_too")).await;
        }
        let text = form.text.replace("\r\n", "\n");
        let (title, text) = (form.title.trim(), text.trim());
        if title.is_empty() {
            return again(&caller, 400, t!("phone.give_the_issue_a_title")).await;
        }
        if let Some(wrong) = too_long(title, TITLE).or_else(|| too_long(text, TEXT)) {
            return again(&caller, 413, &wrong).await;
        }
        let p = caller.principal;
        let mut tx = app.scoped(p.workspace, p.actor).await?;
        // The answer to the first form may be lost.
        let first: Option<Id> = sqlx::query_scalar(
            "SELECT id FROM issues WHERE workspace_id=$1 AND creator_id=$2 AND title=$3 AND coalesce(body,'')=$4
               AND archived_at IS NULL AND created_at>now()-interval '10 minutes' LIMIT 1",
        )
        .bind(p.workspace)
        .bind(p.actor)
        .bind(title)
        .bind(text)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        drop(tx);
        if let Some(id) = first {
            return Ok(redirect(&format!("/issues/{id}")));
        }
        let id = born(&form);
        let input = IssueCreateInput {
            id,
            fields: Fields {
                title: title.into(),
                body: (!text.is_empty()).then(|| text.into()),
                project: form.project.parse().ok().map(Some),
                priority: Some(form.priority()?),
                assignee: form.assignee.parse().ok(),
                side: None,
                parent: None,
                labels: None,
                milestone: None,
                cycle: None,
                scope: None,
                stand: None,
                due_on: day(&form.due_on)?,
                planned_on: day(&form.planned_on)?,
                about: None,
                task: None,
                due_time: None,
            },
            mode: Mode::Commit,
            evidence: None,
        };
        match write(&app, &caller, &form, Input::IssueCreate(Box::new(input))).await {
            Ok(reply) if reply.staged() => {
                let done = format!(
                    "<h1>{w0}</h1><p>{w1}</p>",
                    w0 = t!("phone.sent"),
                    w1 = t!("phone.the_owner_of_this_agent")
                );
                let card = format!("<article class=\"card\">{done}</article>");
                Ok(shell(200, t!("phone.sent"), NEW, 0, &card))
            }
            Ok(_) => Ok(redirect(&format!("/issues/{id}"))),
            Err(code) => again(&caller, code.http_status(), refused(code)).await,
        }
    };
    run.await.unwrap_or_else(failed)
}
fn day(value: &Option<String>) -> Result<Option<zack_proto::Date>, ErrorCode> {
    value
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().map_err(|_| ErrorCode::InvalidInput))
        .transpose()
}

impl Form {
    fn patch(&self) -> Result<zack_proto::Patch, ErrorCode> {
        let mut patch = json!({
            "project": self.project.parse::<Id>().ok(),
            "assignee": self.assignee.parse::<Id>().ok(),
            "priority": self.priority()?,
        });
        // A form from an earlier version leaves the dates alone. Clearing a field sends null.
        for (name, value) in [("planned_on", &self.planned_on), ("due_on", &self.due_on)] {
            if value.is_some() {
                patch[name] = json!(day(value)?);
            }
        }
        serde_json::from_value(patch).map_err(|_| ErrorCode::InvalidInput)
    }
    fn priority(&self) -> Result<Priority, ErrorCode> {
        let code = Some(self.priority.as_str()).filter(|p| !p.is_empty());
        access::unwire(code.unwrap_or("none")).map_err(|_| ErrorCode::InvalidInput)
    }
}
