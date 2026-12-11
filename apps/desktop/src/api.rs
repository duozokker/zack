pub mod agents;
pub mod profile;
pub mod history;
pub mod projects;
pub mod graph;
pub mod ideas;
pub mod asse;
pub mod time;
pub mod keys;
pub mod meetings;
mod requests;

use crate::i18n::messages;
use crate::config::Config;
use chrono::{DateTime, Utc};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::time::Duration;


/// The app's sign-in ended: revoked, or 30 days without use. Signing in again starts a new one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Draft,
    Backlog,
    #[default]
    Todo,
    Doing,
    Review,
    Done,
    Trash,
    #[serde(other)]
    Unknown,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Draft => messages::labels_status_draft(),
            Self::Backlog => messages::labels_status_backlog(),
            Self::Todo => messages::labels_status_todo(),
            Self::Doing => messages::labels_status_doing(),
            Self::Review => messages::desktop_api_status_review(),
            Self::Done => messages::labels_status_done(),
            Self::Trash => messages::labels_status_trash(),
            Self::Unknown => messages::desktop_api_unknown(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    Low,
    #[default]
    Mid,
    High,
    #[serde(other)]
    Unknown,
}

impl Priority {
    pub fn label(self) -> &'static str {
        match self {
            Self::High => messages::labels_priority_high(),
            Self::Mid => messages::labels_priority_mid(),
            Self::Low => messages::labels_priority_low(),
            Self::Unknown => messages::desktop_api_unknown(),
        }
    }
}

pub fn weight_label(weight: Option<&str>) -> &'static str {
    match weight {
        Some("big") => messages::labels_weight_big(),
        Some("hard") => messages::labels_weight_hard(),
        _ => messages::labels_weight_easy(),
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Actor {
    pub language: Option<String>,
    #[serde(rename = "workspaceLanguage")]
    pub workspace_language: Option<String>,
    pub id: String,
    pub handle: String,
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub disabled_at: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub owner_id: Option<String>,
    #[serde(default)]
    pub role: String,
    #[serde(default = "default_signed_in")]
    pub signed_in: bool,
    #[serde(default)]
    pub hourly_rate_cents: Option<i64>,
    #[serde(default)]
    pub cost_rate_cents: Option<i64>,
    #[serde(default)]
    pub daily_capacity_minutes: Option<i64>,
    pub autonomy_preset: Option<String>,
    pub capability_profile: Option<agents::CapabilityProfile>,
    #[serde(default)]
    pub action_policy: Option<std::collections::BTreeMap<String, String>>,
}

fn default_signed_in() -> bool {
    true
}

impl Actor {
    pub fn workspace_lang(&self) -> crate::i18n::Lang {
        self.workspace_language.as_deref().and_then(crate::i18n::Lang::parse).unwrap_or(crate::i18n::Lang::En)
    }

    pub fn agent(&self) -> bool {
        self.kind == "agent"
    }
    /// Agents are named by handle so they never read like people.
    pub fn display(&self) -> &str {
        if self.agent() { &self.handle } else { &self.name }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Link {
    pub from: u32,
    pub to: u32,
    pub kind: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub num: u32,
    pub title: String,
    pub body: Option<String>,
    pub preview: Option<String>,
    pub status: Status,
    pub priority: Priority,
    pub assignee_id: Option<String>,
    pub assignee: Option<String>,
    pub assignee_kind: Option<String>,
    pub creator_id: Option<String>,
    pub creator: Option<String>,
    pub creator_kind: Option<String>,
    pub project_id: Option<String>,
    pub project: Option<String>,
    pub side: Option<String>,
    pub weight: Option<String>,
    pub blocker: Option<String>,
    pub due_on: Option<String>,
    pub planned_on: Option<String>,
    pub updated_at: Option<String>,
    #[serde(default, deserialize_with = "timestamp")]
    pub expires_at: Option<DateTime<Utc>>,
    pub options: Option<Vec<String>>,
    pub answer: Option<String>,
    pub stand: Option<Stand>,
    pub clarifications: Option<Vec<Clarification>>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub links: Option<Vec<Link>>,
    pub source_id: Option<String>,
    pub voice_file_id: Option<String>,
    pub trashed_at: Option<String>,
    #[serde(default)]
    pub idea: Option<u32>,
    #[serde(default)]
    pub routine: Option<asse::TaskRoutineRef>,
    #[serde(default)]
    pub tracked_seconds: i64,
    #[serde(default)]
    pub timing: Vec<String>,
    #[serde(default)]
    pub time: Option<time::TaskTimeSummary>,
    /// From `task.get` while the runner area is on: the run that may have left changes.
    #[serde(default)]
    pub uncertain_run_id: Option<String>,
    /// Which agent, machine and harness the task is planned for.
    #[serde(default)]
    pub run_preference: Option<agents::RunPreference>,
    /// "slack" or "webhook" when the assigned agent hears about work that way.
    #[serde(default)]
    pub agent_delivery: Option<String>,
}

impl Task {
    pub fn agent_refusal(&self) -> Option<&'static str> {
        match self.weight.as_deref() {
            Some("hard") => Some(messages::task_drag_hard_needs_person()),
            Some("big") if self.assignee.is_none() && self.assignee_id.is_none() && matches!(self.status, Status::Todo | Status::Doing | Status::Backlog) => Some(messages::task_drag_big_needs_person()),
            _ => None,
        }
    }

    pub fn offers_status(&self, next: Status) -> bool {
        match self.status {
            Status::Draft | Status::Trash => false,
            Status::Done => next == Status::Todo,
            Status::Backlog if next == Status::Todo => true,
            Status::Review if next == Status::Doing => false,
            _ => crate::shell::task_commands(self, false).iter().any(|(_, cmd)|
                matches!(cmd, crate::shell::TaskCommand::Status(s) if *s == next)),
        }
    }

    fn same_plan(&self, day: Option<&str>) -> bool {
        let settled = match day {
            Some(_) => (self.assignee_id.is_some() || self.assignee.is_some())
                && matches!(self.status, Status::Todo | Status::Doing),
            None => self.status == Status::Backlog && self.due_on.is_some(),
        };
        settled && self.planned_on.as_deref() == day && self.expires_at.is_none()
    }

    pub fn status_after_change(&self, status: Status, by_agent: bool) -> Status {
        if by_agent && status == Status::Done && self.weight.as_deref() == Some("big") {
            Status::Review
        } else {
            status
        }
    }

    pub fn reference(&self) -> String {
        format!("Z-{}", self.num)
    }
    pub fn row_key(&self) -> String {
        format!("task-{}", self.id)
    }
    pub fn by_agent(&self) -> bool {
        self.creator_kind.as_deref() == Some("agent")
    }
    pub fn for_agent(&self) -> bool {
        self.assignee_kind.as_deref() == Some("agent")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InboxKind {
    Assigned,
    Draft,
    Expiry,
    Answer,
    Approval,
    Suggestion,
    Mention,
    #[serde(rename = "experiment_due")]
    ExperimentDue,
    #[serde(rename = "idea_revisit")]
    IdeaRevisit,
    #[serde(rename = "idea_draft")]
    IdeaDraft,
    #[serde(rename = "idea_suggestion")]
    IdeaSuggestion,
    #[serde(rename = "time_submitted")]
    TimeSubmitted,
    #[serde(rename = "time_rejected")]
    TimeRejected,
    #[serde(rename = "time_reminder")]
    TimeReminder,
    #[serde(rename = "time_runaway")]
    TimeRunaway,
    #[serde(rename = "time_budget")]
    TimeBudget,
    /// An agent's question, approval, takeover or handoff (`request.*`). Only sent to callers
    /// that ask for every kind (`includeAllKinds`).
    Request,
    /// The daily wiki digest: lines to settle in place, a blocker while one is open.
    #[serde(rename = "memory_digest")]
    MemoryDigest,
    /// A key grant ended: what was fetched. Only to read.
    #[serde(rename = "key_ended")]
    KeyEnded,
    /// A new agent connected. Only to read.
    #[serde(rename = "agent_connected")]
    AgentConnected,
    /// This person's own agent changed one of their wiki pages; applied, with one step back.
    #[serde(rename = "doc_change")]
    DocChange,
    /// The background AI's sentence. Only to read.
    Notice,
    /// A meeting's one card for its owner: whether Zack may read it, or its proposals.
    Meeting,
    /// A kind this version does not draw: shown as a plain card to take note of, as the web's
    /// registry does with a row no card type claims.
    #[default]
    #[serde(other)]
    Unknown,
}

impl InboxKind {
    /// The kind of an `inbox.list` row; one this version does not know is `Unknown`.
    pub fn parse(kind: &str) -> Self {
        serde_json::from_value(Value::String(kind.into())).unwrap_or_default()
    }

    /// Every time item; the time area shows them itself (a week card and Notiert rows).
    pub fn is_time_kind(self) -> bool {
        matches!(self, Self::TimeSubmitted) || self.is_time_record()
    }

    /// Time records (a returned week, a runaway timer, a start reminder, a budget
    /// warning) are Notiert rows: shown, never counted, like the web Inbox.
    pub fn is_time_record(self) -> bool {
        matches!(self, Self::TimeRejected | Self::TimeRunaway | Self::TimeReminder | Self::TimeBudget)
    }
}

/// Whether a card waits for this person, as the server decides it for every row
/// (`packages/core/src/inbox-cards.ts`). The desktop never decides it itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Waits for the person: a card in the pile, counted.
    #[default]
    Blocker,
    /// Blocks nobody: a row under "Notiert", never counted.
    Record,
}

/// A task's read-back handover, also shown in part on an assignment card.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Stand {
    pub goal: String,
    pub done: String,
    pub next: String,
    #[serde(rename = "where")]
    pub where_: String,
    pub open: String,
    pub current: bool,
    pub taken_over_at: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Clarification {
    pub question: String,
    pub answer: String,
}

/// One line of the daily wiki digest.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DigestLine {
    pub id: String,
    /// `dormant_project`, `stale_doc`, `doc_suggestion`, `doc_draft`, `lint` or `more`.
    pub kind: String,
    pub label: String,
    /// The page's slug or the project's slug the line is about.
    #[serde(rename = "ref")]
    pub reference: String,
    pub action_id: String,
    pub resolved: bool,
    pub resolution: Option<String>,
    /// A nightly correction, shown in full so accepting it in place is honest.
    pub correction: Option<Correction>,
}

/// What the nightly source check would change: the passage of the Stand, its replacement,
/// the source and its literal words.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Correction {
    pub passage: String,
    pub replacement: String,
    pub label: String,
    pub quote: String,
}

impl DigestLine {
    /// Whether the line still asks for a click (`digestLineWaits` in
    /// `packages/core/src/inbox-cards.ts`): "more", already-dormant projects
    /// and the hints (broken links, tasks that look alike, a statement no
    /// source backs) never make the digest wait.
    pub fn waits(&self) -> bool {
        !self.resolved
            && !matches!(
                self.kind.as_str(),
                "more" | "task_duplicates" | "fact_flag" | "lint" | "dormant_project"
            )
    }

    /// The resolution a line settled in place records: confirmed, woken or taken over.
    pub fn settled_as(&self) -> &'static str {
        match self.kind.as_str() {
            "stale_doc" => "verified",
            "dormant_project" => "woken",
            _ => "applied",
        }
    }
}

/// An agent's applied change to a wiki page (`doc_change` row meta, `recordAppliedChange`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct DocChange {
    pub doc: Option<String>,
    pub doc_title: Option<String>,
    pub agent: Option<String>,
    pub source: Option<String>,
    pub fields: Vec<String>,
    /// The event `history.revert` takes back; none when there is nothing to take back.
    pub event_id: Option<String>,
    /// The Stand before and after (clipped by the server); sent when the Stand changed.
    pub before: Option<String>,
    pub after: Option<String>,
    pub quote: Option<String>,
}

impl DocChange {
    /// Whether the Stand changed, so before and after are shown (the web's `before !== undefined`).
    pub fn stand_changed(&self) -> bool {
        self.fields.iter().any(|field| field == "standMd")
    }
}

/// The daily wiki digest a `memory_digest` row carries.
#[derive(Clone, Debug, Default)]
pub struct Digest {
    pub day: Option<String>,
    pub lines: Vec<DigestLine>,
    pub summary: Option<String>,
}

impl Digest {
    /// Lines that still ask for a click (`digestLineWaits`).
    pub fn open(&self) -> usize {
        self.lines.iter().filter(|line| line.waits()).count()
    }
}

#[derive(Clone, Debug, Default)]
pub struct InboxItem {
    pub id: String,
    pub kind: InboxKind,
    /// The server's card key (`inbox-cards.ts`): rows with the same key are one card.
    pub card: String,
    /// Whether the card waits for the person, from the server.
    pub role: Role,
    /// The kind as the server named it (for a kind this version does not draw).
    pub kind_name: String,
    /// A burst card's drafts, oldest first (`burst:` keys): the card stands for all of them.
    /// Empty on every other card.
    pub rows: Vec<InboxItem>,
    pub stand: Option<Stand>,
    /// The action recorded on the row (`withdrawn` for a request taken back).
    pub action: Option<String>,
    pub digest: Option<Digest>,
    pub task: Option<Task>,
    pub comment_id: Option<String>,
    pub from: Option<String>,
    pub from_kind: Option<String>,
    pub assignment_agent: Option<String>,
    pub comment: Option<String>,
    pub patch: Option<Value>,
    pub created_at: Option<String>,
    /// Other unread items about the same task, shown as this one card. An action clears only
    /// the kinds it covers; the rest come back as the task's next card.
    pub also: Vec<(String, InboxKind)>,
    pub idea: Option<ideas::InboxIdea>,
    pub title: Option<String>,
    pub time_week_id: Option<String>,
    pub week: Option<String>,
    pub week_actor: Option<String>,
    /// The timer a runaway record is about.
    pub time_entry_id: Option<String>,
    /// The request a `Request` item points at, from `request.list`; `None` when this version
    /// could not read it (the card can then only be taken note of).
    pub request: Option<Box<crate::requests::Request>>,
    /// The meeting a `Meeting` card is about, read with `meeting.get` on every refresh.
    pub meeting: Option<Box<meetings::MeetingCard>>,
}

impl InboxItem {
    /// A burst: drafts one agent made for this person in one go, one card for all of them.
    pub fn is_burst(&self) -> bool {
        self.card.starts_with("burst:")
    }

    pub fn is_record(&self) -> bool {
        self.role == Role::Record
    }

    /// The applied change a `doc_change` row records.
    pub fn doc_change(&self) -> Option<DocChange> {
        (self.kind == InboxKind::DocChange).then(|| self.patch.clone().and_then(|meta| serde_json::from_value(meta).ok()).unwrap_or_default())
    }

    /// Every inbox row this card stands for.
    pub fn row_ids(&self) -> Vec<String> {
        if self.is_burst() {
            return self.rows.iter().map(|row| row.id.clone()).collect();
        }
        std::iter::once(self.id.clone()).chain(self.also.iter().map(|(id, _)| id.clone())).collect()
    }
}

/// One card per server card key (`inbox-cards.ts`, stamped on every `inbox.list` row): the rows
/// of one key are one card, in the order their first row came. A task card is shown as its most
/// important kind, as on the web (`cards/task.card.tsx`); a burst stands for all its drafts and
/// is keyed by its card key, which the pile keeps while drafts are taken. The card waits when
/// any of its rows does (`inboxCards`); every row of a card carries the card's role anyway.
pub fn cards(items: Vec<InboxItem>) -> Vec<InboxItem> {
    use InboxKind::*;
    let rank = |kind: InboxKind| match kind {
        Draft | IdeaDraft => 0,
        Approval | ExperimentDue => 1,
        Expiry | IdeaRevisit => 2,
        Suggestion | IdeaSuggestion => 3,
        Answer => 4,
        Assigned => 5,
        Mention => 6,
        _ => 9,
    };
    let mut groups: Vec<(String, Vec<InboxItem>)> = Vec::new();
    for item in items {
        // An older server stamps no card: each row is its own card.
        let key = if item.card.is_empty() { format!("item:{}", item.id) } else { item.card.clone() };
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, group)) => group.push(item),
            None => groups.push((key, vec![item])),
        }
    }
    groups
        .into_iter()
        .map(|(key, mut group)| {
            let role = if group.iter().any(|item| item.role == Role::Blocker) { Role::Blocker } else { Role::Record };
            let oldest = group.iter().filter_map(|item| item.created_at.clone()).min();
            if key.starts_with("burst:") {
                group.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));
                let mut card = group[0].clone();
                card.id = key.clone();
                card.card = key;
                card.role = role;
                card.created_at = oldest;
                card.also = Vec::new();
                card.rows = group;
                return card;
            }
            group.sort_by_key(|item| rank(item.kind));
            let mut lead = group.remove(0);
            lead.also = group.into_iter().map(|item| (item.id, item.kind)).collect();
            lead.created_at = oldest;
            lead.card = key;
            lead.role = role;
            lead
        })
        .collect()
}

/// The card's items an action clears with `inbox.clear`, and the action recorded on them, as
/// the web does it (`clears` in `apps/web/src/inbox/resolve.ts`). The operation behind the action
/// clears its own items on the server: task.extend the expiry notice, task.answer the question,
/// task.assign and task.decline the assignment, approve and reject the draft or approval, the
/// suggestion ops their suggestion, and a status change out of the backlog the expiry notice.
/// Everything else on the card stays unread and comes back as the task's next card.
pub fn inbox_clears(item: &InboxItem, action: &InboxAction) -> (Vec<String>, &'static str) {
    use InboxKind::{Answer, Assigned, ExperimentDue, IdeaRevisit, Mention};
    if item.idea.is_some() {
        return match (item.kind, action) {
            (ExperimentDue, InboxAction::Accept) => (vec![item.id.clone()], "opened"),
            (ExperimentDue, InboxAction::Drop) => (vec![item.id.clone()], "cleared"),
            (IdeaRevisit, InboxAction::Drop) => (vec![item.id.clone()], "kept_parked"),
            _ => (Vec::new(), "cleared"),
        };
    }
    if item.task.is_none() {
        return (vec![item.id.clone()], "read");
    }
    let (kinds, label): (&[InboxKind], _) = match (item.kind, action) {
        (_, InboxAction::Answer(_)) => (&[Assigned], "answered"),
        (Assigned | Answer, InboxAction::Accept) => (&[Assigned, Answer], "accepted"),
        (Assigned | Answer, InboxAction::Later) => (&[Assigned, Answer], "later"),
        (Mention, InboxAction::Accept) => (&[Mention], "opened"),
        (Mention, InboxAction::Drop) => (&[Mention], "read"),
        _ => return (Vec::new(), "cleared"),
    };
    let ids = std::iter::once((&item.id, item.kind))
        .chain(item.also.iter().map(|(id, kind)| (id, *kind)))
        .filter(|(_, kind)| kinds.contains(kind))
        .map(|(id, _)| id.clone())
        .collect();
    (ids, label)
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    pub author_id: Option<String>,
    pub author: Option<String>,
    pub actor_kind: Option<String>,
    pub body: String,
    #[serde(default)]
    pub patch: Option<Value>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub resolved_at: Option<String>,
}

impl Comment {
    pub fn suggestion(&self) -> bool {
        self.kind.as_deref() == Some("suggestion")
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    #[serde(default)]
    pub sort: i32,
    pub id: String,
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub tier: Option<String>,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    pub focus: Option<String>,
    pub status_text: Option<String>,
    pub status_at: Option<String>,
    pub status_by: Option<String>,
    pub open: Option<projects::ProjectCounts>,
    #[serde(default)]
    pub billable: bool,
    #[serde(default)]
    pub hourly_rate_cents: Option<i64>,
    #[serde(default)]
    pub budget_minutes: Option<i64>,
    #[serde(default)]
    pub budget_cents: Option<i64>,
    #[serde(default)]
    pub budget_monthly: bool,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client: Option<time::ProjectClient>,
    #[serde(default)]
    pub dormant_at: Option<String>,
    #[serde(default)]
    pub archived_at: Option<String>,
}

/// A wiki document as `search` returns it, for the palette.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct DocSummary {
    pub slug: String,
    pub title: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEvent {
    pub id: String,
    pub at: String,
    pub actor: Option<String>,
    pub actor_kind: Option<String>,
    pub op: String,
    pub entity: String,
    #[serde(default)]
    pub before: Value,
    #[serde(default)]
    pub after: Value,
    pub actor_id: Option<String>,
    pub for_owner_id: Option<String>,
    pub via: Option<String>,
    pub reverts_id: Option<String>,
    #[serde(default)]
    pub keys: Option<Value>,
    pub summary: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Hits {
    #[serde(default)]
    pub tasks: Vec<TaskHit>,
    #[serde(default)]
    pub projects: Vec<ProjectHit>,
    #[serde(default)]
    pub docs: Vec<DocSummary>,
    #[serde(default)]
    pub ideas: Vec<ideas::IdeaHit>,
    #[serde(default)]
    pub assets: Vec<asse::AssetHit>,
    #[serde(default)]
    pub wins: Vec<asse::WinHit>,
    /// People by handle or name, with their open tasks (`search` enriches them).
    #[serde(default)]
    pub actors: Vec<ActorHit>,
    /// A date or range the query names, from `time.parse`; the palette offers it.
    #[serde(skip)]
    pub date: Option<DateParse>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActorHit {
    pub handle: String,
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub open_count: Option<u32>,
    #[serde(default)]
    pub open_tasks: Vec<TaskHit>,
}

/// `time.parse`: what the text names, against the workspace's today.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct DateParse {
    pub today: String,
    #[serde(rename = "match")]
    pub found: Option<DateMatch>,
}

/// What `time.parse` read from the words: the day or range, and how to say it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct DateMatch {
    pub raw: String,
    pub label: String,
    pub date: Option<String>,
    pub range: Option<DateRange>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct DateRange {
    pub from: String,
    pub to: String,
}

/// A project as `search` returns it: no id, so not a [`Project`].
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ProjectHit {
    pub slug: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct TaskHit {
    pub num: u32,
    pub title: String,
    pub status: Status,
}

#[derive(Clone, Debug, Deserialize)]
pub struct AreaSetting {
    pub id: String,
    pub name: String,
    pub description: String,
    pub hides: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub areas: Vec<AreaSetting>,
    pub area_review: Option<String>,
    pub me: Actor,
    /// Every open task of the team (draft to review), not only mine.
    pub tasks: Vec<Task>,
    /// My tasks finished today, for the day blocks.
    pub done: Vec<Task>,
    pub inbox: Vec<InboxItem>,
    /// Waiting cards the server left out past its limit (`waitingLeft`): counted, not shown.
    pub waiting_left: usize,
    /// A request a link opened that asks the person but is not among `inbox` (past the limit):
    /// its card, next to the counted rows and not in them, as `waiting_left` already counts it.
    pub linked: Option<InboxItem>,
    pub actors: Vec<Actor>,
    pub projects: Vec<Project>,
}

impl Snapshot {
    /// Every card: the listed ones and the one a link opened.
    pub fn items(&self) -> impl Iterator<Item = &InboxItem> {
        self.inbox.iter().chain(self.linked.iter())
    }
    pub fn actor(&self, id: Option<&str>, handle: Option<&str>) -> Option<&Actor> {
        self.actors.iter().find(|a| {
            (id.is_some() && id == Some(a.id.as_str()))
                || (handle.is_some() && handle == Some(a.handle.as_str()))
        })
    }
    pub fn project(&self, task: &Task) -> Option<&Project> {
        self.projects.iter().find(|p| {
            task.project_id.as_deref() == Some(p.id.as_str())
                || task.project.as_deref() == Some(p.slug.as_str())
        })
    }
    pub fn mine(&self, task: &Task) -> bool {
        task.assignee_id.as_deref() == Some(self.me.id.as_str())
            || task.assignee.as_deref() == Some(self.me.handle.as_str())
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct ApiError {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub hint: Option<String>,
}

impl ApiError {
    pub fn local(message: impl Into<String>) -> Self {
        Self {
            code: "desktop".into(),
            message: message.into(),
            hint: None,
        }
    }

    pub fn offline() -> Self {
        Self::transport(messages::desktop_api_unreachable())
    }

    fn transport(message: impl Into<String>) -> Self {
        Self { code: "desktop_transport".into(), ..Self::local(message) }
    }

    fn permanently_rejected_revert(&self) -> bool {
        matches!(self.code.as_str(), "not_found" | "forbidden")
            || (self.code == "conflict" && [
                // i18n-ignore: legacy server error discriminants.
                "This event has already been reverted.",
                "Use run.cancel to stop active execution.", // i18n-ignore: legacy server error discriminant
                "A signed-in human's identity cannot be removed through history.", // i18n-ignore: legacy server error discriminant
                "Source processing cannot be reverted.", // i18n-ignore: legacy server error discriminant
            ].iter().any(|message| self.message.starts_with(message)))
    }

    pub fn one_line(&self) -> String {
        let message = if self.code == "unauthorized" {
            messages::login_device_expired()
        } else if self.code == "conflict"
            && self.message == messages::server_playbooks_prototype_demand_warning_in(crate::i18n::Lang::En)
        {
            messages::server_playbooks_prototype_demand_warning()
        } else {
            &self.message
        };
        let hint = self.hint.as_deref().filter(|hint| !message.contains(hint));
        std::iter::once(message)
            .chain(hint)
            .flat_map(str::split_whitespace)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

pub type Result<T> = std::result::Result<T, ApiError>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewTask {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<Priority>,
    pub status: Status,
    #[serde(skip)]
    pub unassigned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due_on: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<String>>,
}

impl NewTask {
    pub fn payload(self) -> Value {
        let mut payload = json!(&self);
        if self.unassigned {
            payload["assignee"] = Value::Null;
        }
        payload
    }
}

/// The four directions of an inbox card, and the answer keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InboxAction {
    Accept,
    Later,
    /// Hand the task to someone else (`None` takes the assignment away).
    Pass(Option<String>),
    Drop,
    Answer(usize),
}

/// A field of a task the detail panel edits through `task.update`.
#[derive(Clone, Debug)]
pub enum Field {
    Priority(Priority),
    Weight(&'static str),
    Due(Option<String>),
    Project(Option<String>),
    Side(&'static str),
}

#[derive(Clone, Debug)]
pub enum Edit {
    Selection(Vec<TaskJob>),
    /// The optional note is the line of evidence that goes with closing.
    Status(Task, Status, Option<String>),
    Approve(Task),
    Reject(Task),
    Create(NewTask),
    Comment(Task, String),
    Claim(Task),
    Release(Task),
    Assign(Task, Option<String>),
    Block(Task, String),
    Unblock(Task),
    Update(Task, Field),
    /// Plan the task for a day (`todo.plan`); `None` takes it back to the backlog.
    Plan(Task, Option<String>),
    Answer(Task, String),
    /// Apply (`true`) or dismiss a suggestion comment.
    Suggestion(Task, String, bool),
    Inbox(InboxItem, InboxAction),
    Undo(Undo),
    Agents(agents::AgentsEdit),
    Profile(profile::ProfileEdit),
    Language(Option<&'static str>, bool),
    Area(String, String, bool),
    DismissAreaReview(String),
    RevertHistory(String),
    Project(projects::ProjectEdit),
    AddTimeline(projects::NewTimelineEntry),
    RemoveTimeline(String),
    Graph(graph::GraphEdit),
    Ingest(Value),
    RetrySource(String),
    Voice(Value),
    Panel(crate::task_detail::Write),
    Extend(Task),
    Restore(Task, String, Status),
    Idea(ideas::IdeaEdit),
    Asse(asse::AsseEdit),
    Time(time::TimeEdit),
    /// Answer, decide or take note of an agent's request.
    Request(Box<crate::requests::RequestEdit>),
    /// "Alle festschreiben": keep every listed record (approve the drafts, read the rest).
    Records(Vec<InboxItem>),
    /// Only take note of a card: `inbox.clear` with this action on every row it stands for.
    Clear(InboxItem, &'static str),
    /// "Zurücknehmen" on an agent's applied wiki change: `history.revert` on its event, then the
    /// record cleared as `reverted`, undone together.
    RevertChange(InboxItem, String),
    /// A burst's drafts, by row id: all taken (`task.approve`) or all discarded (`task.reject`),
    /// one after the other, undone together.
    Drafts { card: InboxItem, approve: bool, rows: Vec<String> },
    /// One line of the wiki digest settled in place: a page confirmed (`doc.verify`) or a
    /// sleeping project woken (`project.restore`). The digest row and the line's id.
    DigestLine { row: String, line: DigestLine },
    /// A write on the key store (`key.*`).
    Keys(keys::KeysEdit),
    /// A meeting decided, shared, filed, deleted or added, or the area set up (`meeting.*`).
    Meetings(meetings::MeetingEdit),
    /// Withdraw one's own request with a reason, or stop a hand-over or block its delivery
    /// without one (`request.stop`).
    StopRequest { id: String, reason: Option<String> },
}

pub type TaskJob = (u32, std::result::Result<Option<Edit>, String>);

pub fn selection_outcome(jobs: Vec<TaskJob>, mut apply: impl FnMut(Edit) -> Result<Outcome>) -> Outcome {
    let mut changed = Vec::new();
    let mut failures = Vec::new();
    let mut events = Vec::new();
    let mut mock = false;
    for (num, job) in jobs {
        if let Ok(Some(Edit::Plan(task, day))) = &job && task.same_plan(day.as_deref()) {
            continue;
        }
        match job.and_then(|edit| edit.map(&mut apply).transpose().map_err(|error| error.one_line())) {
            Ok(Some(Outcome { undo: Some(Undo::Remote {events: ids, ..}), .. })) if !ids.is_empty() => {
                changed.push(num);
                events.push(ids);
            }
            Ok(Some(Outcome { undo: Some(Undo::Mock), .. })) => {
                changed.push(num);
                mock = true;
            }
            Ok(_) => {}
            Err(reason) => failures.push(format!("Z-{num} · {reason}")),
        }
    }
    let notice = if !failures.is_empty() {
        messages::task_selection_failed(changed.len(), failures.len(), failures.join(", "))
    } else if changed.is_empty() {
        messages::task_selection_no_change().into()
    } else {
        messages::task_selection_applied(changed.len())
    };
    Outcome {
        changed,
        notice: Some(notice),
        undo: if mock {
            Some(Undo::Mock)
        } else {
            Undo::events(events.into_iter().rev().flatten().collect())
        },
        ..Outcome::default()
    }
}

impl Edit {
    /// The tasks of the drafts a `Drafts` edit decides, oldest first.
    pub fn draft_tasks(card: &InboxItem, rows: &[String]) -> Vec<Task> {
        card.rows.iter().filter(|row| rows.contains(&row.id)).filter_map(|row| row.task.clone()).collect()
    }
}

#[derive(Clone, Debug)]
pub enum Undo {
    Remote {
        events: Vec<String>,
        inverse: Option<(Task, Status)>,
    },
    Mock,
    ProjectMock(projects::ProjectUndo),
    GraphMock(graph::GraphEdit),
    /// A wiki move, archive or version restore; the wiki takes it back itself.
    Wiki(crate::wiki::UndoAction),
    IdeasMock,
    AsseMock,
    TimeMock,
}

impl Undo {
    pub fn events(events: Vec<String>) -> Option<Self> {
        (!events.is_empty()).then_some(Self::Remote { events, inverse: None })
    }
}

#[derive(Default)]
pub struct Outcome {
    pub changed: Vec<u32>,
    pub undo: Option<Undo>,
    pub warning: Option<ApiError>,
    pub fresh_token: Option<agents::FreshToken>,
    pub agents: Option<agents::AgentsReply>,
    pub source_id: Option<String>,
    pub created: Option<u32>,
    pub suggested: bool,
    pub idea: Option<ideas::IdeaOutcome>,
    pub created_id: Option<String>,
    pub time_export: Option<time::ExportFile>,
    /// A batch of time writes, item by item: saved, refused (with the server's reason),
    /// unclear (no reply), not sent.
    pub time_batch: Option<time::BatchReport>,
    /// What to tell the person when the write went through (a key decision's result).
    pub notice: Option<String>,
    /// A key value fetched with `key.reveal`, for the one person who asked. Never logged.
    pub revealed: Option<crate::requests::Secret>,
    /// The meeting `meeting.add` made, to open it.
    pub meeting: Option<String>,
}

impl ApiError {
    /// No answer from the server, or one the desktop could not read: a write may have
    /// gone through or not. Only a reload tells.
    pub fn outcome_unknown(&self) -> bool {
        matches!(self.code.as_str(), "invalid_response" | "desktop_transport")
    }
}

/// The date field a plain-words date goes into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateTarget {
    /// The composer's "Fällig" field.
    Compose,
    /// The detail panel's due date of a task.
    Due(u32),
    /// The day a task is planned for.
    Plan(u32),
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct DateWords {
    #[serde(rename = "match")]
    found: Option<DateMatch>,
}

/// Pages that load on demand rather than with every refresh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    History(history::HistoryQuery),
    Search(String, crate::i18n::Lang),
    Agents(agents::AgentsPage),
    HistoryIndex,
    Timeline(Vec<String>),
    TimelineSource(String),
    Graph(Option<String>),
    ProjectTasks(String),
    ArchivedProjects,
    Sources(bool),
    Source(String, bool),
    LinkSearch(u32, String),
    TaskHistory(u32),
    Runs(Option<u32>),
    Trash,
    DoneTasks,
    Ideas(ideas::IdeasPage),
    Asse(asse::AssePage),
    Time(time::TimePage),
    Keys(keys::KeysPage),
    Meetings(meetings::MeetingsPage),
    /// A page of the hand-overs or of the person's own open requests (`request.list`).
    Requests(crate::views::handoffs::LogQuery),
    /// One request by its id, as it stands (`request.list {id}`): a link to a settled card.
    Request(String),
    /// A date typed in plain words, read by the server (`time.parse`) for one date field.
    DateWords(DateTarget, String),
}

#[derive(Clone, Debug)]
pub enum Loaded {
    Asse(asse::AsseLoaded),
    History(history::HistoryPage),
    Search(String, Hits),
    Agents(agents::AgentsData),
    HistoryIndex(Vec<Task>),
    Timeline(Vec<projects::TimelineEntry>),
    TimelineSource(String),
    Graph(Vec<Link>),
    ProjectTasks(Vec<Task>),
    ArchivedProjects(Vec<Project>),
    Sources(Vec<crate::transcripts::Source>),
    Source(crate::transcripts::Source),
    LinkHits(Vec<TaskHit>),
    TaskHistory(Vec<HistoryEvent>),
    Runs(Vec<crate::task_detail::Run>),
    TaskList(Vec<Task>),
    Ideas(ideas::IdeasLoaded),
    Time(time::TimeLoaded),
    Keys(keys::KeysData),
    Meetings(meetings::MeetingsData),
    /// The requests and the cursor of the next, older page.
    Requests(Vec<crate::requests::Request>, Option<String>),
    DateWords(Option<DateMatch>),
}

pub trait Api {
    fn snapshot(&mut self) -> Result<Snapshot>;
    fn task(&mut self, task: &Task) -> Result<Task>;
    fn comments(&mut self, task: &Task) -> Result<Vec<Comment>>;
    fn edit(&mut self, edit: Edit) -> Result<Outcome>;
    fn load(&mut self, page: &Page) -> Result<Loaded>;
}

pub struct Http {
    client: Client,
    config: Config,
    workspace_language: crate::i18n::Lang,
    // Preserve the receipt when the task write succeeds but clearing the card fails.
    partial_inbox: Option<PartialInbox>,
}

impl Http {
    pub fn new(config: Config) -> Result<Self> {
        Self::waiting(config, Duration::from_secs(8))
    }

    /// A client that waits longer for its answer, for work like writing down a recording.
    pub fn waiting(config: Config, timeout: Duration) -> Result<Self> {
        Ok(Self {
            client: client_builder()
                .timeout(timeout)
                .build()
                .map_err(|_| ApiError::local(messages::desktop_api_http_startup()))?,
            config,
            workspace_language: crate::i18n::Lang::En,
            partial_inbox: None,
        })
    }

    fn call<T: DeserializeOwned>(&self, op: &str, body: impl Serialize) -> Result<T> {
        self.send(op, body).map(|(data, _)| data)
    }

    /// The words of an uploaded recording (`source.transcribe`); the server keeps no audio.
    pub fn transcribe(&self, file: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct Written {
            #[serde(default)]
            text: String,
        }
        let written: Written = self.call("source.transcribe", json!({ "fileId": file }))?;
        Ok(written.text)
    }

    /// The op's data and the ids of the audit events its write created (the envelope's `events`).
    fn send<T: DeserializeOwned>(&self, op: &str, body: impl Serialize) -> Result<(T, Vec<String>)> {
        #[derive(Deserialize)]
        struct Response<T> {
            ok: bool,
            data: Option<T>,
            error: Option<ApiError>,
            #[serde(default)]
            events: Option<Vec<String>>,
        }
        let mut request = self.client.post(format!("{}/api/v1/op/{op}", self.config.url));
        if op == "inbox.list" {
            request = request.header(reqwest::header::ACCEPT_LANGUAGE, crate::i18n::lang().code());
            if let Some(language) = crate::i18n::forced_language() {
                request = request.query(&[("lang", language.code())]);
            }
        }
        let response = request
            .bearer_auth(&self.config.token)
            .json(&body)
            .send()
            .map_err(|_| ApiError::offline())?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(ApiError { code: "unauthorized".into(), ..ApiError::local(messages::login_device_expired()) });
        }
        let invalid = |message| ApiError {
            code: if status.is_success() { "invalid_response".into() } else { "desktop_transport".into() },
            ..ApiError::local(message)
        };
        let reply = response.json::<Response<T>>().map_err(|_| {
            invalid(messages::desktop_api_unreadable_response(op, status))
        })?;
        if reply.ok {
            let events = reply.events.unwrap_or_default();
            reply
                .data
                .map(|data| (data, events))
                .ok_or_else(|| invalid(messages::desktop_api_no_response_data(op)))
        } else {
            Err(reply
                .error
                .unwrap_or_else(|| ApiError::transport(messages::desktop_api_http_failure(status))))
        }
    }

    fn decode_rows<T: DeserializeOwned>(op: &str, reply: Result<Vec<Value>>) -> Result<Vec<T>> {
        // Decode the envelope and array before decoding individual rows.
        let rows: Vec<Value> = match reply {
            Ok(rows) => rows,
            Err(error) if error.code == "invalid_response" => {
                eprintln!("{}", error.message);
                return Ok(Vec::new());
            }
            Err(error) => return Err(error),
        };
        Ok(rows.into_iter().enumerate().filter_map(|(index, row)| {
            match serde_json::from_value(row) {
                Ok(row) => Some(row),
                Err(_) => {
                    eprintln!("Skipping unreadable {op} row {}.", index + 1);
                    None
                }
            }
        }).collect())
    }

    fn write(&self, op: &str, body: Value) -> Result<Value> {
        self.call(op, body)
    }

    /// A write and its audit event ids, newest first, ready for `history.revert` in that order.
    fn audited(&self, op: &str, body: Value) -> Result<Vec<String>> {
        let (_, mut events) = self.send::<Value>(op, body)?;
        events.reverse();
        Ok(events)
    }
}

pub fn client_builder() -> reqwest::blocking::ClientBuilder {
    Client::builder()
        .connect_timeout(Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::none())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InboxRow {
    id: String,
    #[serde(default)]
    review_areas: bool,
    #[serde(default)]
    waiting_left: usize,
    kind: String,
    #[serde(default)]
    card: Option<String>,
    #[serde(default)]
    role: Option<Role>,
    #[serde(default)]
    stand: Option<Stand>,
    #[serde(default)]
    action: Option<String>,
    #[serde(default)]
    digest_day: Option<String>,
    #[serde(default)]
    digest_lines: Option<Vec<DigestLine>>,
    #[serde(default)]
    digest_summary: Option<String>,
    task_id: Option<String>,
    task: Option<u32>,
    title: Option<String>,
    options: Option<Vec<String>>,
    comment_id: Option<String>,
    from: Option<String>,
    from_kind: Option<String>,
    assignment_agent: Option<String>,
    source_id: Option<String>,
    comment: Option<String>,
    patch: Option<Value>,
    created_at: Option<String>,
    body: Option<String>,
    idea: Option<u32>,
    idea_quote: Option<String>,
    revisit_trigger: Option<String>,
    revisit_on: Option<String>,
    experiment_id: Option<String>,
    experiment_title: Option<String>,
    experiment_hypothesis: Option<String>,
    experiment_threshold: Option<String>,
    experiment_due_on: Option<String>,
    idea_comment_id: Option<String>,
    idea_comment: Option<String>,
    idea_patch: Option<Value>,
    time_week_id: Option<String>,
    week: Option<String>,
    week_actor: Option<String>,
    meta: Option<Value>,
    time_entry_id: Option<String>,
    request_id: Option<String>,
    #[serde(default)]
    meeting_id: Option<String>,
    #[serde(default)]
    meeting_state: Option<String>,
    #[serde(default)]
    meeting_proposals: Option<u32>,
    #[serde(default)]
    meeting_late: bool,
}

struct PartialInbox {
    id: String,
    action: String,
    events: Vec<String>,
    inverse: Option<(Task, Status)>,
    /// Card items still to clear with `inbox.clear`, and the action recorded on them.
    pending: Vec<String>,
    label: &'static str,
}

/// Today's date in local time as the server writes dates (`YYYY-MM-DD`).
pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

impl Api for Http {
    fn snapshot(&mut self) -> Result<Snapshot> {
        let mut me: Actor = self.call("me", json!({}))?;
        self.workspace_language = me.workspace_lang();
        let areas = match self.call("area.list", json!({})) {
            Ok(areas) => areas,
            // Older servers have a fixed, enabled surface.
            Err(error) if error.code == "not_found" => Vec::new(),
            Err(error) => return Err(error),
        };
        let mut tasks: Vec<Task> = Self::decode_rows(
            "task.list",
            self.call("task.list", json!({
                "statuses": ["todo", "doing", "draft", "backlog", "review"], "limit": 500
            })),
        )?;
        let today = today();
        let done: Vec<Task> = Self::decode_rows::<Task>(
                "task.list",
                self.call("task.list", json!({ "mine": true, "status": "done", "limit": 200 })),
            )
            .unwrap_or_default()
            .into_iter()
            .filter(|task| {
                task.updated_at
                    .as_deref()
                    .and_then(parse_time)
                    .is_some_and(|at| at.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string() == today)
            })
            .collect();
        // Exactly what the web asks for (`shell/data.ts`), so both list the same rows and count
        // the same cards.
        let inbox_reply = match self.call("inbox.list", json!({ "includeAllKinds": true })) {
            // Older servers validate the input before running the operation.
            Err(error) if error.code == "validation" => self.call("inbox.list", json!({})),
            result => result,
        };
        let rows: Vec<InboxRow> = Self::decode_rows("inbox.list", inbox_reply)?;
        let area_review = rows.iter().find(|row| row.review_areas).map(|row| row.id.clone());
        let waiting_left = rows.iter().map(|row| row.waiting_left).max().unwrap_or(0);
        let inbox: Vec<_> = rows
            .into_iter()
            .filter(|row| !row.review_areas)
            .map(|row| {
                let kind = InboxKind::parse(&row.kind);
                let row_title = row.title.clone();
                let task = row.task_id.zip(row.task).map(|(id, num)| {
                    let mut task =
                        tasks
                            .iter()
                            .find(|t| t.id == id)
                            .cloned()
                            .unwrap_or_else(|| Task {
                                id,
                                num,
                                title: row.title.clone().unwrap_or_default(),
                                ..Task::default()
                            });
                    task.options = row.options;
                    task.source_id = row.source_id;
                    task
                });
                let idea = row.task.is_none().then(|| row.idea).flatten().map(|num| ideas::InboxIdea {
                    num,
                    title: row.title.clone().unwrap_or_default(),
                    body: row.body.clone(),
                    quote: row.idea_quote.clone(),
                    revisit_trigger: row.revisit_trigger.clone(),
                    revisit_on: row.revisit_on.clone(),
                    experiment_id: row.experiment_id.clone(),
                    experiment_title: row.experiment_title.clone(),
                    experiment_hypothesis: row.experiment_hypothesis.clone(),
                    experiment_threshold: row.experiment_threshold.clone(),
                    experiment_due_on: row.experiment_due_on.clone(),
                    comment_id: row.idea_comment_id.clone(),
                    comment: row.idea_comment.clone(),
                    patch: row.idea_patch.clone(),
                });
                let patch = row.patch.or(row.meta);
                // A doc_change row names its agent only in its meta; it is the sender.
                let agent = (kind == InboxKind::DocChange && row.from.is_none())
                    .then(|| patch.as_ref()?.get("agent")?.as_str().map(str::to_string))
                    .flatten();
                let from_kind = if agent.is_some() { Some("agent".to_string()) } else { row.from_kind };
                InboxItem {
                    id: row.id,
                    kind,
                    card: row.card.unwrap_or_default(),
                    role: row.role.unwrap_or_default(),
                    kind_name: row.kind,
                    rows: Vec::new(),
                    stand: row.stand,
                    action: row.action,
                    digest: (kind == InboxKind::MemoryDigest).then(|| Digest {
                        day: row.digest_day,
                        lines: row.digest_lines.unwrap_or_default(),
                        summary: row.digest_summary,
                    }),
                    task,
                    comment_id: row.comment_id,
                    from: row.from.or(agent),
                    from_kind,
                    assignment_agent: row.assignment_agent,
                    comment: row.comment,
                    patch,
                    created_at: row.created_at,
                    also: Vec::new(),
                    idea,
                    title: row_title,
                    time_week_id: row.time_week_id,
                    week: row.week,
                    week_actor: row.week_actor,
                    time_entry_id: row.time_entry_id,
                    request: row.request_id.map(|id| Box::new(crate::requests::Request { id, ..Default::default() })),
                    meeting: row.meeting_id.filter(|_| kind == InboxKind::Meeting).map(|id| {
                        Box::new(meetings::MeetingCard {
                            id,
                            state: row.meeting_state,
                            open: row.meeting_proposals.unwrap_or_default(),
                            late: row.meeting_late,
                            data: None,
                        })
                    }),
                }
            })
            .collect();
        let inbox = self.attach_requests(inbox);
        let inbox = self.attach_meetings(inbox);
        let mut inbox = cards(inbox);
        // Oldest first: the card that has waited longest is on top.
        inbox.sort_by(|a, b| a.created_at.cmp(&b.created_at));

        // The list payload is compact. Only the visible inbox card needs its full task.
        if let Some(task) = inbox.first_mut().and_then(|item| item.task.as_mut()) {
            if let Ok(detail) = self.task(task) {
                if let Some(row) = tasks.iter_mut().find(|row| row.id == detail.id) {
                    row.body.clone_from(&detail.body);
                }
                let options = task.options.take();
                *task = detail;
                task.options = task.options.take().or(options);
            }
        }
        let actors = Self::decode_rows::<Actor>(
            "actor.list", self.call("actor.list", json!({ "disabled": true })),
        ).unwrap_or_default();
        if let Some(person) = actors.iter().find(|actor| actor.id == me.id) {
            me.autonomy_preset.clone_from(&person.autonomy_preset);
        }
        let projects = Self::decode_rows(
            "project.list", self.call("project.list", json!({ "archived": false, "limit": 500 })),
        ).unwrap_or_default();
        Ok(Snapshot {
            areas,
            area_review,
            me,
            tasks,
            done,
            inbox,
            waiting_left,
            linked: None,
            actors,
            projects,
        })
    }

    fn task(&mut self, task: &Task) -> Result<Task> {
        self.call("task.get", json!({ "id": task.num }))
    }

    fn comments(&mut self, task: &Task) -> Result<Vec<Comment>> {
        let mut comments: Vec<Comment> = self.call("comment.list", json!({ "id": task.num }))?;
        // The server lists newest first; a thread reads oldest first.
        comments.reverse();
        Ok(comments)
    }

    fn load(&mut self, page: &Page) -> Result<Loaded> {
        Ok(match page {
            Page::History(query) => Loaded::History(self.load_history(query)?),
            Page::Search(query, language) => {
                let mut hits: Hits = self.call("search", json!({ "query": query }))?;
                // A date the query names, as the web palette reads it; without it the rest stands.
                hits.date = self.call("time.parse", json!({ "text": query, "locale": language.code() })).ok();
                Loaded::Search(query.clone(), hits)
            }
            Page::Agents(page) => Loaded::Agents(self.load_agents(page)?),
            Page::Keys(page) => Loaded::Keys(self.load_keys(page)?),
            Page::Meetings(page) => Loaded::Meetings(self.load_meetings(page)?),
            Page::Requests(query) => {
                let mut input = json!({ "limit": 15 });
                input[if query.outgoing { "outgoing" } else { "handoffs" }] = json!(true);
                if let Some(before) = &query.before {
                    input["before"] = json!(before);
                }
                let page: crate::requests::RequestPage = self.call("request.list", input)?;
                Loaded::Requests(page.readable(), page.before)
            }
            Page::Request(id) => {
                let page: crate::requests::RequestPage = self.call("request.list", json!({ "id": id }))?;
                Loaded::Requests(page.readable(), None)
            }
            Page::DateWords(_, text) => {
                let parsed: DateWords = self.call("time.parse", json!({ "text": text, "locale": crate::i18n::lang().code() }))?;
                Loaded::DateWords(parsed.found.filter(|found| found.date.is_some()))
            }
            Page::HistoryIndex => Loaded::HistoryIndex(self.load_history_index()?),
            Page::Timeline(projects) => Loaded::Timeline(self.load_timeline(projects)?),
            Page::TimelineSource(id) => Loaded::TimelineSource(self.load_source_title(id)?),
            Page::Graph(project) => Loaded::Graph(self.load_links(project)?),
            Page::ProjectTasks(slug) => Loaded::ProjectTasks(self.load_project_tasks(slug)?),
            Page::ArchivedProjects => Loaded::ArchivedProjects(self.archived_projects()?),
            Page::Sources(processing) => Loaded::Sources(self.call("source.list", if *processing {
                json!({ "limit": 100, "status": "processing" })
            } else {
                json!({ "limit": 5 })
            })?),
            Page::Source(id, text) => Loaded::Source(self.call("source.get", json!({ "id": id, "text": text }))?),
            Page::LinkSearch(_, query) => {
                let hits: Hits = self.call("search", json!({ "query": query, "limit": 8 }))?;
                Loaded::LinkHits(hits.tasks)
            }
            Page::TaskHistory(num) => Loaded::TaskHistory(self.call("history.list", json!({ "task": num, "limit": 50 }))?),
            Page::Runs(task) => Loaded::Runs(self.call("run.list", match task {
                Some(task) => json!({ "task": task }),
                None => json!({ "active": true, "limit": 500 }),
            })?),
            Page::Trash => Loaded::TaskList(self.call("task.list", json!({ "statuses": ["trash"], "limit": 200 }))?),
            Page::DoneTasks => Loaded::TaskList(self.call("task.list", json!({ "statuses": ["done"], "limit": 500 }))?),
            Page::Ideas(page) => Loaded::Ideas(self.load_ideas(page)?),
            Page::Asse(page) => Loaded::Asse(self.load_asse(page)?),
            Page::Time(page) => Loaded::Time(self.load_time(page)?),
        })
    }

    fn edit(&mut self, edit: Edit) -> Result<Outcome> {
        let id = |task: &Task| json!({ "id": task.num });
        let events = match edit {
            Edit::Selection(jobs) => return Ok(selection_outcome(jobs, |one| self.edit(one))),
            Edit::DismissAreaReview(id) => self.audited("inbox.clear", json!({ "id": id }))?,
            Edit::Area(area, _, enabled) => self.audited("area.set", json!({ "area": area, "enabled": enabled }))?,
            Edit::Status(task, status, note) => {
                let mut body = json!({ "id": task.num, "status": status });
                if let Some(note) = note.filter(|n| !n.trim().is_empty()) {
                    body["note"] = json!(note.trim());
                }
                self.audited("task.status", body)?
            }
            Edit::Approve(task) => {
                self.audited("task.approve", id(&task))?
            }
            Edit::Reject(task) => {
                self.audited("task.reject", id(&task))?
            }
            Edit::Create(task) => {
                let created: Task = self.call("task.create", task.payload())?;
                return Ok(Outcome { created: Some(created.num), ..Outcome::default() });
            }
            Edit::Comment(task, text) => {
                self.audited("comment.add", json!({ "id": task.num, "text": text }))?
            }
            Edit::Claim(task) => {
                self.audited("task.claim", id(&task))?
            }
            Edit::Release(task) => {
                self.audited("task.release", id(&task))?
            }
            Edit::Assign(task, assignee) => {
                self.audited("task.assign", json!({ "id": task.num, "assignee": assignee }))?
            }
            Edit::Block(task, text) => {
                self.audited("task.block", json!({ "id": task.num, "text": text }))?
            }
            Edit::Unblock(task) => {
                self.audited("task.unblock", id(&task))?
            }
            Edit::Update(task, field) => {
                let mut body = id(&task);
                match field {
                    Field::Priority(priority) => body["priority"] = json!(priority),
                    Field::Weight(weight) => body["weight"] = json!(weight),
                    Field::Due(due) => body["dueOn"] = json!(due),
                    Field::Project(project) => body["project"] = json!(project),
                    Field::Side(side) => body["side"] = json!(side),
                }
                self.audited("task.update", body)?
            }
            Edit::Answer(task, answer) => {
                self.audited("task.answer", json!({ "id": task.num, "answer": answer }))?
            }
            Edit::Suggestion(_, comment, apply) => {
                let op = if apply { "suggestion.apply" } else { "suggestion.dismiss" };
                self.audited(op, json!({ "id": comment }))?
            }
            Edit::Inbox(item, action) => return self.clear_card(item, action),
            Edit::Clear(item, action) => return self.take_note(item, action),
            Edit::RevertChange(item, event) => return self.revert_change(item, &event),
            Edit::Drafts { card, approve, rows } => return self.decide_drafts(&card, approve, &rows),
            Edit::DigestLine { line, .. } => return self.settle_digest_line(&line),
            Edit::Undo(Undo::Remote { events, inverse }) => return self.undo_card(events, inverse),
            Edit::Undo(Undo::Mock) => return Err(ApiError::local(messages::desktop_api_undo_unavailable())),
            Edit::Agents(edit) => return self.edit_agents(edit),
            Edit::Keys(edit) => return self.edit_keys(edit),
            Edit::Meetings(edit) => return self.edit_meetings(edit),
            Edit::StopRequest { id, reason } => {
                let mut input = json!({ "id": id });
                if let Some(reason) = reason {
                    input["reason"] = json!(reason);
                }
                self.audited("request.stop", input)?;
                return Ok(Outcome::default());
            }
            Edit::Profile(edit) => return self.edit_profile(edit),
            Edit::Language(language, workspace) => {
                self.call::<Value>("language.set", json!({ "language": language, "workspace": workspace }))?;
                return Ok(Outcome::default());
            }
            Edit::RevertHistory(id) | Edit::Panel(crate::task_detail::Write::Revert(id)) => {
                self.revert_event(&id).map_err(history::revert_error)?;
                return Ok(Outcome::default());
            }
            Edit::Project(edit) => return self.edit_project(edit),
            Edit::AddTimeline(entry) => return self.add_timeline_entry(entry),
            Edit::RemoveTimeline(id) => return self.admin_audited("timeline.remove", json!({"id": id})),
            Edit::Undo(Undo::ProjectMock(_)) => return Err(ApiError::local(messages::desktop_api_undo_unavailable())),
            Edit::Graph(edit) => return self.edit_graph(edit),
            Edit::Undo(Undo::GraphMock(_)) => return Err(ApiError::local(messages::desktop_api_undo_unavailable())),
            Edit::Undo(Undo::Wiki(_)) => return Err(ApiError::local(messages::desktop_api_undo_unavailable())),
            Edit::Undo(Undo::IdeasMock) => return Err(ApiError::local(messages::desktop_api_undo_unavailable())),
            Edit::Idea(edit) => return self.edit_idea(edit),
            Edit::Undo(Undo::TimeMock) => return Err(ApiError::local(messages::desktop_api_undo_unavailable())),
            Edit::Ingest(payload) => return self.source_write("source.ingest", payload),
            Edit::RetrySource(id) => return self.source_write("source.retry", json!({ "id": id })),
            Edit::Voice(payload) => {
                let task: Task = self.call("source.voice", payload)?;
                return Ok(Outcome { created: Some(task.num), ..Outcome::default() });
            }
            Edit::Panel(write) => {
                let (op, payload) = write.payload();
                let (result, mut events) = self.send::<Value>(op, payload)?;
                events.reverse();
                return Ok(Outcome {
                    undo: (!matches!(op, "history.revert" | "run.cancel")).then(|| Undo::events(events)).flatten(),
                    suggested: op == "task.update" && result.get("suggestion").is_some_and(|value| !value.is_null()),
                    ..Outcome::default()
                });
            }
            Edit::Extend(task) => self.audited("task.extend", id(&task))?,
            Edit::Plan(task, on) => self.audited("todo.plan", json!({ "id": task.num, "on": on }))?,
            Edit::Restore(task, reason, status) => {
                let mut input = json!({ "id": task.num, "status": status });
                if !reason.is_empty() { input["reason"] = json!(reason); }
                self.audited("task.restore", input)?
            }
            Edit::Asse(edit) => return self.edit_asse(edit),
            Edit::Undo(Undo::AsseMock) => return Err(ApiError::local(messages::desktop_api_undo_unavailable())),
            Edit::Time(edit) => return self.edit_time(edit),
            Edit::Request(edit) => return self.answer_request(*edit),
            Edit::Records(items) => return self.keep_records(items),
        };
        Ok(Outcome { undo: Undo::events(events), ..Outcome::default() })
    }
}

impl Http {
    fn source_write(&self, op: &str, payload: Value) -> Result<Outcome> {
        #[derive(Deserialize)]
        struct Receipt { id: String }
        let receipt: Receipt = self.call(op, payload)?;
        Ok(Outcome { source_id: Some(receipt.id), ..Outcome::default() })
    }

    fn clear_card(&mut self, item: InboxItem, action: InboxAction) -> Result<Outcome> {
        let action_name = match action {
            InboxAction::Accept => "desktop.accept",
            InboxAction::Later => "desktop.later",
            InboxAction::Pass(_) => "desktop.pass",
            InboxAction::Drop => "desktop.drop",
            InboxAction::Answer(_) => "desktop.answer",
        };
        let receipt = self
            .partial_inbox
            .take()
            .filter(|receipt| receipt.id == item.id);
        if receipt
            .as_ref()
            .is_some_and(|receipt| receipt.action != action_name)
        {
            self.partial_inbox = receipt;
            return Err(ApiError::local(
                messages::desktop_api_repeat_inbox_action(),
            ));
        }
        let mut receipt = match receipt {
            Some(receipt) => receipt,
            None => self.apply_card(&item, &action, action_name)?,
        };
        // Then the card's items its operation leaves for the inbox to clear.
        while let Some(id) = receipt.pending.first().cloned() {
            match self.audited("inbox.clear", json!({ "id": id, "action": receipt.label })) {
                Ok(events) => {
                    receipt.events.splice(0..0, events);
                    receipt.pending.remove(0);
                }
                Err(error) => {
                    self.partial_inbox = Some(receipt);
                    return Err(error);
                }
            }
        }
        Ok(Outcome {
            undo: (!receipt.events.is_empty() || receipt.inverse.is_some()).then_some(
                Undo::Remote {
                    events: receipt.events,
                    inverse: receipt.inverse,
                },
            ),
            warning: None,
            ..Outcome::default()
        })
    }

    fn apply_card(
        &self,
        item: &InboxItem,
        action: &InboxAction,
        action_name: &str,
    ) -> Result<PartialInbox> {
        use InboxAction::{Accept, Answer, Drop, Later, Pass};
        use InboxKind::{Approval, Assigned, Draft, Expiry, Suggestion};
        let (pending, label) = inbox_clears(item, action);
        let mut receipt = PartialInbox {
            id: item.id.clone(),
            action: action_name.into(),
            events: vec![],
            inverse: None,
            pending,
            label,
        };
        if let Some(idea) = &item.idea {
            let (op, body) = match (item.kind, action) {
                (InboxKind::IdeaRevisit, Accept) => ("idea.reopen", json!({ "id": idea.num })),
                (InboxKind::IdeaDraft, Accept) => ("idea.approve", json!({ "id": idea.num })),
                (InboxKind::IdeaDraft, Drop) => ("idea.reject", json!({ "id": idea.num })),
                (InboxKind::IdeaSuggestion, Accept | Drop) => {
                    let id = idea
                        .comment_id
                        .as_ref()
                        .ok_or_else(|| ApiError::local(messages::desktop_api_suggestion_missing()))?;
                    let op = if *action == Accept {
                        "idea.suggestion.apply"
                    } else {
                        "idea.suggestion.dismiss"
                    };
                    (op, json!({ "id": id }))
                }
                _ => return Ok(receipt),
            };
            let events = self.audited(op, body)?;
            if !events.is_empty() {
                receipt.events.extend(events);
            }
            return Ok(receipt);
        }
        let Some(task) = &item.task else {
            return Ok(receipt);
        };
        let task_ref = json!({ "id": task.num });
        let (op, body) = match (item.kind, action) {
            (_, Pass(assignee)) => (
                "task.assign",
                json!({ "id": task.num, "assignee": assignee }),
            ),
            (Assigned | InboxKind::Answer, Drop) => ("task.decline", task_ref),
            (Assigned | InboxKind::Answer, Accept | Later) | (Expiry, Drop) => {
                // Accepting only moves a task out of the backlog; otherwise it clears the card.
                // A note of one's own agent is only seen: the task stays as the agent made it.
                let status = if *action == Accept {
                    (task.status == Status::Backlog && !item.is_record()).then_some(Status::Todo)
                } else {
                    crate::state::inbox_status(item.kind, action)
                };
                let Some(status) = status else {
                    return Ok(receipt);
                };
                if task.status == status {
                    return Ok(receipt);
                }
                receipt.inverse = Some((task.clone(), status));
                ("task.status", json!({ "id": task.num, "status": status }))
            }
            (Draft | Approval, Accept) => ("task.approve", task_ref),
            (Draft | Approval, Drop) => ("task.reject", task_ref),
            (Expiry, Accept) => ("task.extend", task_ref),
            (_, Answer(index)) => {
                let answer = task
                    .options
                    .as_ref()
                    .and_then(|options| options.get(*index))
                    .ok_or_else(|| ApiError::local(messages::desktop_api_answer_unavailable()))?;
                ("task.answer", json!({ "id": task.num, "answer": answer }))
            }
            (Suggestion, Accept | Drop) => {
                let id = item
                    .comment_id
                    .as_ref()
                    .ok_or_else(|| ApiError::local(messages::desktop_api_suggestion_missing()))?;
                let op = if *action == Accept {
                    "suggestion.apply"
                } else {
                    "suggestion.dismiss"
                };
                (op, json!({ "id": id }))
            }
            _ => return Ok(receipt),
        };
        let events = self.audited(op, body)?;
        if !events.is_empty() {
            receipt.events.extend(events);
            receipt.inverse = None;
        }
        Ok(receipt)
    }

    fn undo_card(&mut self, events: Vec<String>, inverse: Option<(Task, Status)>) -> Result<Outcome> {
        let (outstanding, warning) = revert_receipt(&events, |id| self.revert_event(id));
        if !outstanding.is_empty() {
            return Ok(Outcome { undo: Some(Undo::Remote { events: outstanding, inverse }), warning, ..Outcome::default() });
        }
        if let Some((task, status)) = inverse {
            if self
                .call::<Task>("task.get", json!({ "id": task.num }))?
                .status
                != status
            {
                return Err(ApiError::local(messages::desktop_api_task_changed()));
            }
            if status == Status::Trash
                && matches!(task.status, Status::Todo | Status::Backlog | Status::Doing)
            {
                let restored = if task.status == Status::Doing {
                    Status::Todo
                } else {
                    task.status
                };
                self.write("task.restore", json!({ "id": task.num, "status": restored, "reason": messages::desktop_api_inbox_action_undone_in(self.workspace_language) }))?;
                if task.status == Status::Doing {
                    self.write(
                        "task.status",
                        json!({ "id": task.num, "status": task.status }),
                    )?;
                }
            } else {
                self.write(
                    "task.status",
                    json!({ "id": task.num, "status": task.status }),
                )?;
            }
            return Ok(Outcome {
                undo: None,
                warning: warning.or_else(|| events.is_empty().then(|| {
                    ApiError::local(messages::desktop_api_task_restored_inbox_read())
                })),
                ..Outcome::default()
            });
        }
        Ok(Outcome { warning, ..Outcome::default() })
    }
}

fn revert_receipt(events: &[String], mut revert: impl FnMut(&str) -> Result<()>) -> (Vec<String>, Option<ApiError>) {
    let mut outstanding = Vec::new();
    let mut warning = None;
    for id in events {
        if let Err(error) = revert(id) {
            // i18n-ignore: legacy server conflict identifies an event reverted in history.
            if error.code == "conflict" && error.message == "This event has already been reverted." {
                continue;
            }
            if !error.permanently_rejected_revert() { outstanding.push(id.clone()); }
            warning = Some(history::revert_error(error));
        }
    }
    (outstanding, warning)
}

pub fn parse_time(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .or_else(|_| DateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S%.f%#z"))
        .ok()
        .map(|date| date.with_timezone(&Utc))
}

fn timestamp<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<DateTime<Utc>>, D::Error> {
    Option::<String>::deserialize(input)?
        .map(|value| {
            parse_time(&value).ok_or_else(|| serde::de::Error::custom(messages::desktop_api_invalid_timestamp()))
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_plan_can_finish_after_the_newer_plan_is_undone() {
        let older = ["three", "two", "one"].map(String::from);
        let newer = ["five", "four"].map(String::from);
        let mut reverted = Vec::new();
        let mut revert = |id: &str| {
            if id == "two" && !reverted.iter().any(|e| e == "four") {
                return Err(ApiError::local("superseded"));
            }
            reverted.push(id.to_string());
            Ok(())
        };
        let (remaining, error) = revert_receipt(&older, &mut revert);
        assert!(error.is_some());
        assert_eq!(remaining, ["two"]);
        assert!(revert_receipt(&newer, &mut revert).0.is_empty());
        assert!(revert_receipt(&remaining, &mut revert).0.is_empty());
        assert_eq!(reverted, ["three", "one", "five", "four", "two"]);
        let (terminal, warning) = revert_receipt(&newer, |_| Err(ApiError { code: "forbidden".into(), ..ApiError::local("denied") }));
        assert!(terminal.is_empty() && warning.is_some());
        let mut state = crate::State::new();
        let mut mock = crate::mock::Mock::new();
        let task = mock.snapshot().unwrap().tasks[0].clone();
        let action = mock.edit(Edit::Status(task.clone(), Status::Trash, None)).unwrap();
        state.record_undo(action.undo.unwrap(), None);
        state.model.data = mock.snapshot().ok();
        state.mock = Some(mock);
        state.record_undo(Undo::events(newer.to_vec()).unwrap(), None);
        state.finish_undo(Undo::events(terminal));
        state.undo_last(&mut rune::Tx::default());
        assert_eq!(state.model.data.unwrap().tasks.iter().find(|t| t.num == task.num).unwrap().status, task.status);
    }

    #[test]
    fn snapshot_keeps_readable_rows_from_each_list() {
        use std::{io::{BufRead, BufReader, Read, Write}, net::TcpListener, thread};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = listener.local_addr().unwrap();
        let replies = [
            ("me", json!({"id": "p1", "handle": "reader", "name": "Reader"})),
            ("area.list", json!([])),
            ("task.list", json!([
                {"id": "t1", "num": 1, "title": "Known", "status": "todo", "priority": "mid"},
                {"id": "t2", "num": 2, "title": "Future", "status": "future", "priority": "new"},
                {"id": "t3", "num": 3, "status": "todo", "priority": "mid"},
            ])),
            ("task.list", json!([])),
            ("inbox.list", json!([
                {"id": "i1", "kind": "mention"},
                {"id": "i2", "kind": "someday"},
                {"id": "review", "kind": "mention", "reviewAreas": true},
            ])),
            ("actor.list", json!([
                {"id": "p1", "handle": "reader", "name": "Reader"},
                {"id": "p2", "handle": "missing-name"},
            ])),
            ("project.list", json!([
                {"id": "p1", "name": "Project", "slug": "project"},
                {"id": "p2", "slug": "missing-name"},
            ])),
        ];
        let mock = thread::spawn(move || {
            for (op, data) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with(&format!("POST /api/v1/op/{op} ")));
                let mut length = 0;
                loop {
                    line.clear();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" { break; }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                if op == "inbox.list" {
                    let input: Value = serde_json::from_slice(&body).unwrap();
                    // The web's own input (`shell/data.ts`): the same rows, the same count.
                    assert_eq!(input, json!({ "includeAllKinds": true }));
                }
                let reply = json!({"ok": true, "data": data}).to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}", reply.len()).unwrap();
            }
        });

        let snapshot = Http::new(Config {
            url: format!("http://{server}"),
            token: "mock".into(),
            id: "p1".into(),
            app: false,
        }).unwrap().snapshot().unwrap();
        mock.join().unwrap();

        assert_eq!(snapshot.tasks.len(), 2);
        assert_eq!(snapshot.tasks[1].status, Status::Unknown);
        assert_eq!(snapshot.tasks[1].priority, Priority::Unknown);
        // A kind this version does not draw is still a card (to take note of), as on the web.
        assert_eq!(snapshot.inbox.len(), 2);
        assert_eq!(snapshot.inbox[1].kind, InboxKind::Unknown);
        assert_eq!(snapshot.inbox[1].kind_name, "someday");
        assert_eq!(snapshot.area_review.as_deref(), Some("review"));
        assert_eq!(snapshot.actors.len(), 1);
        assert_eq!(snapshot.projects.len(), 1);
    }

    /// Serves one snapshot: each operation's reply in the order `snapshot` asks for them.
    fn serve_snapshot(replies: Vec<(&'static str, Value)>) -> Snapshot {
        use std::{io::{BufRead, BufReader, Read, Write}, net::TcpListener, thread};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = listener.local_addr().unwrap();
        let mock = thread::spawn(move || {
            for (op, data) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with(&format!("POST /api/v1/op/{op} ")), "{op}: {line}");
                let mut length = 0;
                loop {
                    line.clear();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" { break; }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let reply = json!({"ok": true, "data": data}).to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}", reply.len()).unwrap();
            }
        });
        let snapshot = Http::new(Config { url: format!("http://{server}"), token: "mock".into(), id: "owner".into(), app: false })
            .unwrap()
            .snapshot()
            .unwrap();
        mock.join().unwrap();
        snapshot
    }

    /// The rows `inbox.list {includeAllKinds: true}` gives the owner in the web's count test
    /// (`apps/web/src/server/inbox-count.test.ts`, "shows one number for the pile everywhere"),
    /// with the `card` and `role` the server stamps on them there.
    fn count_fixture() -> Vec<Value> {
        let row = |id: &str, kind: &str, card: &str, role: &str, extra: Value| {
            let mut row = json!({ "id": id, "kind": kind, "card": card, "role": role, "createdAt": "2026-06-02T08:00:00Z" });
            row.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            row
        };
        vec![
            // Listed first by the server: the oldest row has no task, so no `task.get` follows.
            row("i-ended", "key_ended", "key_ended:i-ended", "record", json!({ "title": "Zugriff von @helper auf EXPORT_KEY beendet", "createdAt": "2026-06-01T07:00:00Z" })),
            // 1. A draft from another person's agent.
            row("i-1", "draft", "task:t1", "blocker", json!({ "taskId": "t1", "task": 1, "title": "Review the export mapping", "from": "their-agent", "fromKind": "agent" })),
            // 2. A task with answer options: an assigned and an answer row, one card.
            row("i-2a", "assigned", "task:t2", "blocker", json!({ "taskId": "t2", "task": 2, "title": "Pick the export format", "from": "colleague" })),
            row("i-2b", "answer", "task:t2", "blocker", json!({ "taskId": "t2", "task": 2, "title": "Pick the export format", "from": "colleague", "options": ["CSV", "XLSX"] })),
            // 3. A standalone question.
            row("i-3", "request", "request:q1", "blocker", json!({ "requestId": "q1", "from": "helper" })),
            // 4. A terminal-only harness prompt: only to acknowledge.
            row("i-4", "request", "request:q2", "record", json!({ "requestId": "q2", "from": "helper" })),
            // 5. A returned hand-over.
            row("i-5", "request", "request:q3", "record", json!({ "requestId": "q3", "from": "helper" })),
            // 6. A notice, 7. a time-budget notice, 8. a new agent connection.
            row("i-6", "notice", "notice:i-6", "record", json!({ "title": "Das KI-Budget ist zu 80 % verbraucht." })),
            row("i-7", "time_budget", "time:i-7", "record", json!({ "title": "Export: 90 % des Budgets" })),
            row("i-8", "agent_connected", "agent_connected:i-8", "record", json!({ "title": "Claude Code ist verbunden" })),
            // 8. A harvested draft: from a source, it waits.
            row("i-9", "draft", "task:t4", "blocker", json!({ "taskId": "t4", "task": 4, "title": "Export prüfen", "from": "helper", "fromKind": "agent", "sourceId": "s1" })),
            // 9. Today's digest with a line to settle waits; yesterday's settled one is a record.
            row("i-10", "memory_digest", "memory_digest:d1", "blocker", json!({ "digestDay": "2026-06-02", "digestLines": [
                { "id": "l1", "kind": "doc_suggestion", "label": "Vorschlag zu Export-Handbuch", "ref": "export-handbuch", "actionId": "a1" },
                { "id": "l2", "kind": "doc_suggestion", "label": "Vorschlag zu Export-Handbuch", "ref": "export-handbuch", "actionId": "a2", "resolved": true, "resolution": "applied" }
            ] })),
            row("i-11", "memory_digest", "memory_digest:d2", "record", json!({ "digestDay": "2026-06-01", "digestLines": [
                { "id": "l3", "kind": "doc_suggestion", "label": "Vorschlag zu Export-Handbuch", "ref": "export-handbuch", "actionId": "a3", "resolved": true, "resolution": "applied" }
            ] })),
            // 10. A key request from the owner's own agent.
            row("i-12", "request", "request:k1", "blocker", json!({ "requestId": "k1", "from": "helper" })),
            // 11. A digest with only a hint (tasks that look alike) asks nothing: a record.
            row("i-13", "memory_digest", "memory_digest:d3", "record", json!({ "digestDay": "2026-05-31", "digestLines": [
                { "id": "task_duplicates:1-2", "kind": "task_duplicates", "label": "Sehen gleich aus: Z-1 und Z-2.", "ref": "Z-1", "actionId": "tasks:1-2" }
            ] })),
            // 12. The own agent's sourced change to a page: applied, a record with one step back.
            row("i-14", "doc_change", "doc_change:i-14", "record", json!({ "title": "@helper hat „Export-Handbuch“ geändert",
                "meta": { "doc": "export-handbuch", "agent": "helper", "source": "eigene Seite", "fields": ["standMd"], "eventId": "ev-9",
                          "before": "Alt.", "after": "Neu." } })),
        ]
    }

    fn count_replies(inbox: Vec<Value>) -> Vec<(&'static str, Value)> {
        let request = |id: &str, state: &str, extra: Value| {
            let mut request = json!({ "id": id, "state": state, "ownerId": "owner", "deadline": "2099-01-01T00:00:00Z",
                "question": { "question": "Soll der Export nachts laufen?", "options": ["Ja", "Nein"], "recommended": "Ja" } });
            request.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            request
        };
        vec![
            ("me", json!({"id": "owner", "handle": "owner", "name": "Owner"})),
            ("area.list", json!([])),
            ("task.list", json!([])),
            ("task.list", json!([])),
            ("inbox.list", Value::Array(inbox)),
            ("request.list", json!({ "requests": [
                request("q1", "pending", json!({})),
                request("q2", "pending", json!({ "prompt": { "harness": "claude", "machine": "laptop", "cwd": "/work", "session": "s-1", "interactive": false } })),
                request("q3", "answered", json!({ "answer": "Kein Zugriff auf das Repo", "handoff": { "form": "text", "evidenceNeeded": "Link zum Commit", "returnedAt": "2026-06-02T08:00:00Z" } })),
                request("k1", "pending", json!({ "approval": { "review": { "batch": "b1", "stage": "person", "keys": ["EXPORT_KEY"] } } })),
            ], "before": null })),
            ("actor.list", json!([{"id": "owner", "handle": "owner", "name": "Owner"}])),
            ("project.list", json!([])),
        ]
    }

    #[test]
    fn the_desktop_counts_the_cards_the_web_counts() {
        let mut model = crate::state::Model::default();
        model.replace(serve_snapshot(count_replies(count_fixture())));
        // `waitingCards` on the web's rows is 6: the draft, the task with answers, the
        // question, the harvested draft, the open digest and the key request.
        assert_eq!(model.waiting(), 6);
        let pile: Vec<&str> = model.inbox().iter().map(|card| card.card.as_str()).collect();
        assert_eq!(pile.len(), 6, "{pile:?}");
        for card in ["task:t1", "task:t2", "request:q1", "task:t4", "memory_digest:d1", "request:k1"] {
            assert!(pile.contains(&card), "{card} missing in {pile:?}");
        }
        // The rest is under Notiert (time notices live with the time area).
        let noted: Vec<&str> = model.records().iter().map(|card| card.card.as_str()).collect();
        for card in ["key_ended:i-ended", "request:q2", "request:q3", "notice:i-6", "agent_connected:i-8", "memory_digest:d2", "memory_digest:d3", "doc_change:i-14"] {
            assert!(noted.contains(&card), "{card} missing in {noted:?}");
        }
        // `digestLineWaits`: a hint never counts as a point to settle.
        let hint = model.records().into_iter().find(|card| card.card == "memory_digest:d3").unwrap();
        assert_eq!(hint.digest.as_ref().unwrap().open(), 0);
        let record = model.records().into_iter().find(|card| card.card == "doc_change:i-14").unwrap();
        // The row has no sender of its own; the agent in its meta is the sender.
        assert_eq!((record.from.as_deref(), record.from_kind.as_deref()), (Some("helper"), Some("agent")));
        let change = record.doc_change().unwrap();
        assert_eq!((change.event_id.as_deref(), change.stand_changed(), change.after.as_deref()), (Some("ev-9"), true, Some("Neu.")));
        assert!(!noted.contains(&"time:i-7"));
        // Waiting cards past the server's limit (`waitingLeft` on every row) count too.
        let mut past_limit = count_fixture();
        for row in &mut past_limit {
            row["waitingLeft"] = json!(250);
        }
        model.replace(serve_snapshot(count_replies(past_limit)));
        assert_eq!(model.waiting(), 256);

        // "counts a burst of drafts as one card on every surface": twelve drafts, one card.
        let mut rows = count_fixture();
        for n in 1..=12 {
            rows.push(json!({ "id": format!("b-{n}"), "kind": "draft", "card": "burst:burster:b-1", "role": "blocker",
                "taskId": format!("tb{n}"), "task": 100 + n, "title": format!("Aus dem Meeting {n}"),
                "from": "burster", "fromKind": "agent", "createdAt": format!("2026-06-02T09:{n:02}:00Z") }));
        }
        let mut model = crate::state::Model::default();
        model.replace(serve_snapshot(count_replies(rows)));
        assert_eq!(model.waiting(), 7);
        let burst = model.inbox().into_iter().find(|card| card.is_burst()).unwrap();
        assert_eq!(burst.rows.len(), 12);
        assert_eq!(crate::card::burst_title(burst), "12 Entwürfe von @burster");
    }

    #[test]
    fn reads_a_search_response_with_project_and_wiki_hits() {
        // The shape `search` returns: projects carry slug, name and tier, no id.
        let hits: Hits = serde_json::from_value(json!({
            "tasks": [{ "num": 12, "title": "Angebot", "status": "doing" }],
            "projects": [{ "slug": "flockentakt", "name": "Töpferei Flockentakt", "tier": "beratung" }],
            "docs": [{ "slug": "onboarding", "title": "Onboarding" }],
        }))
        .unwrap();
        assert_eq!(hits.tasks[0].num, 12);
        assert_eq!(hits.projects[0].slug, "flockentakt");
        assert_eq!(hits.docs[0].title, "Onboarding");
    }

    #[test]
    fn accepts_postgres_and_rfc3339_timestamps() {
        for expiry in ["2026-12-14 17:09:00.744+00", "2026-12-14T17:09:00.744Z"] {
            let item: Task = serde_json::from_value(json!({
                "id": "test", "num": 8, "title": "Frist", "status": "backlog", "priority": "mid",
                "expiresAt": expiry,
            }))
            .unwrap();
            assert_eq!(item.expires_at.unwrap().timestamp_millis(), 1797268140744);
        }
    }

    #[test]
    fn reads_the_full_task_with_links_and_comment_kinds() {
        let task: Task = serde_json::from_value(json!({
            "id": "t", "num": 1, "title": "A", "status": "doing", "priority": "high",
            "tags": ["demo"], "answer": null, "links": [{"id": "l", "from": 1, "to": 16, "kind": "relates"}],
        }))
        .unwrap();
        assert_eq!(task.links.unwrap()[0].to, 16);
        let comment: Comment = serde_json::from_value(json!({
            "id": "c", "kind": "suggestion", "body": "Suggested task edit.",
            "patch": {"title": "B", "base": {"title": "A"}}, "author": "claude-toni", "actorKind": "agent",
        }))
        .unwrap();
        assert!(comment.suggestion());
    }
}
