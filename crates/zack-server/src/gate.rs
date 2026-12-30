//! One gate for every yes. While an agent acts at the screen of a computer, nobody can tell whose hand a click there
//! was, so no yes and no decision of its person counts from there. See docs/SCREENS.md.
//!
//! Every door asks here:
//! - [`enter`]: `auth::authenticate`, which every request with a sign-in passes. A route that [`DOORS`] does not name
//!   is closed for a person at such a computer.
//! - [`word`]: every operation, whichever way it came.
//! - [`slack`]: whatever is written as a person because of something in Slack.
use crate::{App, auth, auth::Caller, db};
use axum::extract::MatchedPath;
use axum::http::{Method, request::Parts};
use zack_core::{
    Tx,
    machines::{Place, refuse_driven},
};
use zack_proto::{ErrorCode, Id, Input, Status, dto::Review};

/// What a person does with a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Door {
    /// They say yes or decide something, whatever stands in it.
    Yes,
    /// It depends on what stands in it, and the route asks [`word`] or [`person`] once it knows.
    Asks,
    /// It gives nobody anything. The reason.
    Free(&'static str),
}
use Door::{Asks, Free, Yes};

const ENDS: Door = Free("It only takes away.");
const AGENTS: Door = Free("Only the installation of an agent gets in, never a person.");
const NOBODY: Door = Free("No signed-in person comes this way.");
const ORDINARY: Door = Free("It writes, and is no yes.");

/// Every route that changes something. A test compares it with the router, so a new route has to say here what it is.
/// Until then it counts as `Yes`. A `GET` stands here only if it finishes something that a person allowed elsewhere.
pub(crate) const DOORS: &[(&str, &str, Door)] = &[
    // Operations.
    ("POST", "/api/v1/op/{name}", Asks),
    ("POST", "/mcp", Asks),
    ("DELETE", "/mcp", ENDS),
    ("POST", "/api/v1/key/call", Yes),
    // The app and the command.
    ("POST", "/api/v1/settings", Yes),
    ("POST", "/api/v1/sessions/{id}/nudge", Asks),
    ("POST", "/api/v1/nudges", AGENTS),
    ("POST", "/api/v1/now", AGENTS),
    ("POST", "/api/v1/help/look", Free("It only looks.")),
    ("POST", "/api/v1/access/end", ENDS),
    ("POST", "/api/v1/connections/end", ENDS),
    ("PUT", "/originals/{page}", Yes),
    ("PUT", "/attachments/{file}", ORDINARY),
    ("DELETE", "/attachments/{file}", ENDS),
    ("POST", "/api/v1/runner/stop", AGENTS),
    ("POST", "/api/v1/runner/left", AGENTS),
    ("POST", "/api/v1/runner/arrived", AGENTS),
    ("POST", "/api/v1/runner/account", AGENTS),
    ("POST", "/api/v1/runner/talk", AGENTS),
    ("POST", "/api/v1/folders/answer", AGENTS),
    // Computers.
    ("POST", "/api/v1/computers/first", Yes),
    ("POST", "/api/v1/computers/line", Yes),
    ("POST", "/api/v1/computers/join", Yes),
    ("POST", "/api/v1/computers/sign", Yes),
    ("POST", "/api/v1/computers/close", ENDS),
    ("POST", "/api/v1/computers/agents", ENDS),
    ("POST", "/api/v1/computers/remove", ENDS),
    ("POST", "/api/v1/computers/screen/stop", ENDS),
    (
        "POST",
        "/api/v1/computers/said",
        Free("What a computer reports about itself."),
    ),
    (
        "POST",
        "/api/v1/computers/screen",
        Free("What a computer reports about its screen."),
    ),
    // Signing in. The new sign-in counts for nothing as long as the agent is there, see `refuse_driven`.
    ("POST", "/api/auth/email", NOBODY),
    ("POST", "/api/auth/verify", NOBODY),
    ("POST", "/oauth/device/code", NOBODY),
    ("POST", "/oauth/token", NOBODY),
    ("POST", "/oauth/revoke", ENDS),
    // Pages.
    ("POST", "/", Yes),
    ("POST", "/login", Yes),
    ("POST", "/logout", ENDS),
    ("POST", "/access", ENDS),
    ("POST", "/approve/{id}", Yes),
    (
        "POST",
        "/connect",
        Free("It only finds the question that a code belongs to."),
    ),
    ("POST", "/connect/{code}", Yes),
    ("POST", "/agents", Yes),
    ("POST", "/runner", Yes),
    ("POST", "/ssh-key", Yes),
    ("POST", "/wiki/{*slug}", Yes),
    ("POST", "/keys", Yes),
    ("POST", "/keys/collections", Yes),
    ("POST", "/keys/use", Yes),
    ("POST", "/people", Yes),
    ("POST", "/people/{id}", Yes),
    ("POST", "/start/{token}", Yes),
    ("POST", "/join/{token}", Yes),
    ("POST", "/tools/another", Yes),
    ("POST", "/tools/{slug}", Yes),
    ("GET", "/tools/callback", Yes),
    ("POST", "/folders", Yes),
    ("POST", "/folders/new", Yes),
    ("POST", "/folders/{id}", Yes),
    ("POST", "/google", Yes),
    ("POST", "/google/{purpose}", Yes),
    ("GET", "/google/callback", Yes),
    ("POST", "/github", Yes),
    ("POST", "/github/share", Yes),
    ("GET", "/api/github/callback", Yes),
    ("GET", "/api/github/setup", Yes),
    ("POST", "/help", Yes),
    ("POST", "/help/{id}", Yes),
    ("POST", "/now", Yes),
    ("POST", "/today", Yes),
    ("POST", "/notifications", Yes),
    ("POST", "/find", Yes),
    ("POST", "/issues/new", Yes),
    ("POST", "/issues/{id}", Yes),
    ("POST", "/issues/{id}/details", Yes),
    ("POST", "/issues/{id}/edit", Yes),
    ("POST", "/issues/{id}/comments/{comment}", Yes),
    ("POST", "/crm/{kind}/{id}", Yes),
    ("POST", "/outside", Yes),
    ("POST", "/outside/issue/{id}", Yes),
    ("POST", "/outside/project/{id}", Yes),
    ("POST", "/outside/{id}", Yes),
    ("POST", "/outside/{id}/files", Yes),
    ("POST", "/ask/{token}", NOBODY),
    // Slack signs these three, and `slack` below asks for the person behind them.
    ("POST", "/api/slack/events", NOBODY),
    ("POST", "/api/slack/actions", NOBODY),
    ("POST", "/api/slack/commands", NOBODY),
    // Its page: ending something is free, the rest is not.
    ("POST", "/slack", Asks),
    ("GET", "/api/slack/install", Yes),
    ("GET", "/api/slack/callback", Yes),
    ("POST", "/api/github/webhook", NOBODY),
    ("POST", "/api/github/hook/{workspace}", NOBODY),
    // A mail that arrives: the signature of Resend or the secret of one's own mail server.
    ("POST", "/hooks/mail/resend", NOBODY),
];

/// What this request is. Whatever nobody named is a yes.
fn door(method: &Method, path: Option<&str>) -> Door {
    // `/{code}` and whatever is not there answer any method, and no person is asked for there.
    let reads = matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    let method = if reads { "GET" } else { method.as_str() };
    let named = DOORS
        .iter()
        .find(|(m, p, _)| *m == method && Some(*p) == path);
    match named {
        Some((.., door)) => *door,
        None if reads => Free("It only reads."),
        None => Yes,
    }
}
/// Every request with a sign-in, before anything else looks at it.
pub(crate) async fn enter(app: &App, parts: &Parts, caller: &Caller) -> Result<(), ErrorCode> {
    let path = parts.extensions.get::<MatchedPath>();
    match door(&parts.method, path.map(MatchedPath::as_str)) {
        Yes => person(app, caller).await,
        Asks | Free(_) => Ok(()),
    }
}
/// Refuses if this person may sit at a computer that an agent uses now. Agents never decide as a person, so they pass.
pub(crate) async fn person(app: &App, caller: &Caller) -> Result<(), ErrorCode> {
    if !caller.human {
        return Ok(());
    }
    let p = caller.principal;
    let here = match caller.via {
        auth::Via::Cookie => Place::Browser(p.connection, caller.system),
        auth::Via::Bearer | auth::Via::ApiToken => Place::Connection(p.connection),
    };
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    refuse_driven(&mut tx, p.workspace, p.actor, here).await
}
/// The same for whatever a person does in Slack. Slack does not say on which computer that was.
pub(crate) async fn slack(tx: &mut Tx<'_>, ws: Id, person: Id) -> Result<(), ErrorCode> {
    refuse_driven(tx, ws, person, Place::Unknown).await
}
/// One operation of whoever this is.
pub(crate) async fn word(app: &App, caller: &Caller, input: &Input) -> Result<(), ErrorCode> {
    if !caller.human {
        return Ok(());
    }
    let yes = match weigh(input) {
        Word::Yes => true,
        Word::No => false,
        Word::Work(about) => gives_work(app, caller, about).await?,
    };
    match yes {
        true => person(app, caller).await,
        false => Ok(()),
    }
}

/// What an operation is when a person does it themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Word {
    /// Somebody may have or do something that they could not before, or it speaks for the person.
    Yes,
    /// Ordinary work, a no, or an end.
    No,
    /// A yes if it accepts work, or gives some to an agent.
    Work(Work),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Work {
    /// Decided, if it was handed in.
    Accept(Id),
    /// Ready to start: an order to its agent. If it was handed in, it is decided too.
    Start(Id),
    /// Something changes that decides whether and what the agent of this issue does.
    Order(Id),
    /// The same on either end of a link.
    Either(Id, Id),
    /// It lands on this assignee.
    On(Id),
}
/// Whoever adds an operation says here what it is. There is no other branch on purpose.
pub(crate) fn weigh(input: &Input) -> Word {
    let yes = |yes: bool| if yes { Word::Yes } else { Word::No };
    let person = || yes(auth::needs(input) != auth::Needs::Rights);
    match input {
        Input::ProposalResolve(v) => yes(v.decision == Review::Approve),
        Input::KeyGrant(v) => yes(v.decision == Review::Approve),
        // Progress is a report. Whatever else is said speaks for the person.
        Input::RequestAnswer(_) => person(),
        // The house rules are orders to every agent, and a server is trusted by its key.
        Input::PageSave(_) | Input::KeySsh(_) => person(),
        Input::KeyExtend(_)
        | Input::KeyCollection(_)
        | Input::KeySet(_)
        // They hand over keys or a whole issue.
        | Input::RequestHandoff(_)
        | Input::RequestDeliver(_)
        | Input::ConnectorSave(_)
        // It acts at a service without the question that an agent has to ask.
        | Input::ToolCall(_)
        // It can bring back anything, also what a person took away.
        | Input::EventUndo(_) => Word::Yes,
        // Only a person closes one.
        Input::MilestoneSave(v) => yes(v.archived.is_some()),
        Input::IssueTransition(v) => match v.status {
            Status::Todo => Word::Work(Work::Start(v.id)),
            Status::InReview => Word::No,
            // Every way out of the review. Once it is out, nobody would ask at the step to done.
            Status::Done
            | Status::Triage
            | Status::Backlog
            | Status::InProgress
            | Status::Canceled => Word::Work(Work::Accept(v.id)),
        },
        Input::IssueCreate(v) => v
            .fields
            .assignee
            .map_or(Word::No, |on| Word::Work(Work::On(on))),
        Input::IssueUpdate(v) => {
            let p = &v.patch;
            // The runner starts what its person said, and these are the words. See `zack_core::runner`.
            let order = p.title.is_some()
                || p.body.is_some()
                || p.project.is_some()
                || p.scope.is_some()
                || p.stand.is_some()
                || p.parent.is_some()
                || p.archived == Some(false);
            match p.assignee.flatten() {
                Some(on) => Word::Work(Work::On(on)),
                None if order && p.assignee.is_none() => Word::Work(Work::Order(v.id)),
                None => Word::No,
            }
        }
        // What was blocked can start.
        Input::IssueRelate(v) if v.remove => Word::Work(Work::Either(v.id, v.to)),
        Input::KeyRevoke(_)
        | Input::RequestStop(_)
        | Input::IssueRelate(_)
        | Input::IssueComment(_)
        | Input::CommentEdit(_)
        | Input::RequestAsk(_)
        | Input::RequestClaim(_)
        | Input::FeedbackSend(_)
        | Input::KeyRequest(_)
        | Input::KeyRedeem(_)
        | Input::KeyReceive(_)
        | Input::SessionBeat(_)
        | Input::ProjectSave(_)
        | Input::CycleSave(_)
        | Input::LabelSave(_)
        | Input::ViewSave(_)
        | Input::ContactSave(_)
        | Input::NoteSave(_)
        | Input::CompanySave(_)
        | Input::DealSave(_)
        | Input::CrmSave(_)
        | Input::CrmMerge(_)
        | Input::CrmImport(_)
        | Input::TimeSave(_)
        | Input::FactRecord(_) => Word::No,
        Input::Prime(_)
        | Input::Ops(_)
        | Input::Search(_)
        | Input::Directory(_)
        | Input::InboxList(_)
        | Input::EventList(_)
        | Input::ProjectList(_)
        | Input::ContactList(_)
        | Input::NoteList(_)
        | Input::CompanyList(_)
        | Input::DealList(_)
        | Input::CrmSetup(_)
        | Input::TimeList(_)
        | Input::IssueList(_)
        | Input::IssueToday(_)
        | Input::IssueNext(_)
        | Input::IssueGet(_)
        | Input::TalkRead(_)
        | Input::ProposalList(_)
        | Input::PageGet(_)
        | Input::PageHistory(_)
        | Input::FactList(_)
        | Input::RequestList(_)
        | Input::RequestWait(_)
        | Input::KeyList(_)
        | Input::KeyGet(_)
        | Input::ConnectorList(_)
        | Input::ToolFind(_)
        | Input::FileFind(_)
        | Input::FileRead(_) => Word::No,
    }
}
/// Whether this accepts work that was handed in, or is an order to an agent.
async fn gives_work(app: &App, caller: &Caller, work: Work) -> Result<bool, ErrorCode> {
    let (of, sql) = match work {
        Work::Accept(id) => (
            vec![id],
            "SELECT EXISTS(SELECT FROM issues WHERE workspace_id=$1 AND id=ANY($2) AND status='in_review')",
        ),
        Work::Start(id) => (
            vec![id],
            "SELECT EXISTS(SELECT FROM issues i LEFT JOIN actors a ON a.workspace_id=i.workspace_id AND a.id=i.assignee_id
               WHERE i.workspace_id=$1 AND i.id=ANY($2) AND (i.status='in_review' OR a.kind='agent'))",
        ),
        Work::Order(id) => (vec![id], ORDERED),
        Work::Either(from, to) => (vec![from, to], ORDERED),
        Work::On(actor) => (
            vec![actor],
            "SELECT EXISTS(SELECT FROM actors WHERE workspace_id=$1 AND id=ANY($2) AND kind='agent')",
        ),
    };
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    sqlx::query_scalar(sql)
        .bind(p.workspace)
        .bind(of)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)
}
const ORDERED: &str = "SELECT EXISTS(SELECT FROM issues i JOIN actors a ON a.workspace_id=i.workspace_id AND a.id=i.assignee_id
   WHERE i.workspace_id=$1 AND i.id=ANY($2) AND a.kind='agent')";
