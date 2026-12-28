//! Closed wire records shared by all transports.
use crate::types::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub type OpKind = Kind;
pub type SecretMap = std::collections::BTreeMap<String, Secret>;

fn checked_text<E: serde::de::Error, const MAX: usize>(s: String) -> Result<String, E> {
    if s.chars().count() > MAX || (MAX == 180 && s.trim().is_empty()) {
        return Err(E::custom("invalid text length"));
    }
    Ok(s)
}
fn text<'de, D: serde::Deserializer<'de>, const MAX: usize>(d: D) -> Result<String, D::Error> {
    checked_text::<_, MAX>(String::deserialize(d)?)
}
fn optional_text<'de, D: serde::Deserializer<'de>, const MAX: usize>(
    d: D,
) -> Result<Option<String>, D::Error> {
    text::<_, MAX>(d).map(Some)
}
fn clearable_text<'de, D: serde::Deserializer<'de>, const MAX: usize>(
    d: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d)?
        .map(checked_text::<_, MAX>)
        .transpose()
        .map(Some)
}

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub id: Id,
    pub rev: Rev,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Private,
    Workspace,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    Issue,
    Project,
    Page,
    Fact,
    Actor,
    Comment,
    Contact,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Read,
    Write,
    Destructive,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Presence {
    Working,
    WaitingForHuman,
    HandingOff,
    Idle,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ActorKind {
    Human,
    Agent,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Actor {
    pub id: Id,
    pub rev: Rev,
    #[schemars(length(min = 1, max = 180))]
    pub name: String,
    pub handle: String,
    pub kind: ActorKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub owner: Option<Id>,
    pub capabilities: Vec<String>,
    pub enabled: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ActorDetail {
    pub id: Id,
    pub rev: Rev,
    #[schemars(length(min = 1, max = 180))]
    pub name: String,
    pub handle: String,
    pub kind: ActorKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub owner: Option<Id>,
    pub capabilities: Vec<String>,
    pub enabled: bool,
    pub targets: Vec<Destination>,
    pub sessions: Vec<AgentSession>,
    pub keys: Vec<PublicKey>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentSession {
    pub id: Id,
    pub rev: Rev,
    pub connection: Id,
    pub actor: Id,
    pub state: Presence,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub issue: Option<Id>,
    pub listener: bool,
    pub last_seen: Time,
    pub acked: Seq,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Brief {
    pub actor: Id,
    pub through: Seq,
    pub open: Vec<Id>,
    pub unread: Vec<Id>,
    pub changes: Vec<Ref>,
    pub more: bool,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum OpChannel {
    Public,
    Private,
    Mixed,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpSpec {
    #[schemars(length(min = 1, max = 180))]
    pub name: String,
    pub kind: Kind,
    pub input_schema: serde_json::Map<String, serde_json::Value>,
    pub output_schema: serde_json::Map<String, serde_json::Value>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub group: Option<String>,
    pub channel: OpChannel,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Hit {
    pub source: VersionedRef,
    #[schemars(length(min = 1, max = 180))]
    pub title: String,
    pub excerpt: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Ref")]
    pub source_ref: Option<Ref>,
    pub rrf: f64,
    pub at: Time,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub id: Id,
    pub seq: Seq,
    pub actor: Id,
    pub op: String,
    pub subjects: Vec<Ref>,
    pub at: Time,
    pub changes: Vec<Change>,
    pub undoable: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub inverse_of: Option<Id>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub subject: Ref,
    pub field: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "serde_json::Value")]
    pub before: Option<serde_json::Value>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "serde_json::Value")]
    pub after: Option<serde_json::Value>,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CardKind {
    Proposal,
    Approval,
    Question,
    Handoff,
    Takeover,
    Key,
    Decay,
    /// Finished work that waits for the person who accepts it.
    Review,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Card {
    pub id: Id,
    pub rev: Rev,
    pub kind: CardKind,
    pub subject: Ref,
    pub requester: Id,
    pub recipient: Id,
    pub summary: String,
    pub changes: Vec<Change>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Target")]
    pub target: Option<Target>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Time")]
    pub expires_at: Option<Time>,
    /// How many open issues wait behind the one of this card. Only `inbox.list` counts them.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "u32")]
    pub waiting: Option<u32>,
    pub url: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Proof {
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub note: String,
    pub source_ref: Ref,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_text::<_, 4000>"
    )]
    #[schemars(with = "String")]
    #[schemars(length(max = 4000))]
    pub quote: Option<String>,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Firma,
    Produkt,
    Beratung,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Sales,
    Produkt,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    OnTrack,
    AtRisk,
    OffTrack,
    Unknown,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub id: Id,
    pub rev: Rev,
    #[schemars(length(min = 1, max = 180))]
    pub name: String,
    pub slug: String,
    pub tier: Tier,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Side")]
    pub side: Option<Side>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub goal: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub lead_id: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Date")]
    pub start_date: Option<Date>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Date")]
    pub target_date: Option<Date>,
    pub health: Health,
    pub archived: bool,
    /// The day the sweep put it aside, as long as nobody brought it back or archived it themselves.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Date")]
    pub quiet: Option<Date>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Milestone {
    pub id: Id,
    pub rev: Rev,
    pub project: Id,
    #[schemars(length(min = 1, max = 180))]
    pub name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Date")]
    pub due_on: Option<Date>,
    /// Only set on an archived record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub archived: Option<bool>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Cycle {
    pub id: Id,
    pub rev: Rev,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub project: Option<Id>,
    #[schemars(length(min = 1, max = 180))]
    pub name: String,
    pub start: Date,
    pub end: Date,
    /// Only set on an archived record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub archived: Option<bool>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Label {
    pub id: Id,
    pub rev: Rev,
    #[schemars(length(min = 1, max = 180))]
    pub name: String,
    pub color: String,
    /// Only set on an archived record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub archived: Option<bool>,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    List,
    Board,
    Table,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct View {
    pub id: Id,
    pub rev: Rev,
    #[schemars(length(min = 1, max = 180))]
    pub name: String,
    pub filter: Filter,
    pub layout: Layout,
    pub visibility: Scope,
    pub owner: Id,
    /// Only set on an archived record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub archived: Option<bool>,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Lead,
    Talking,
    Offer,
    Won,
    Lost,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
/// A person or a company that a project talks to.
pub struct Contact {
    pub id: Id,
    pub rev: Rev,
    pub project: Id,
    pub name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub company: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub email: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub phone: Option<String>,
    pub stage: Stage,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub owner: Option<Id>,
    /// The issue that is the next step. Its due date is the date of the step.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub next: Option<Id>,
    pub scope: Scope,
    pub creator: Id,
    pub archived: bool,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    Note,
    Meeting,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
/// One entry in the timeline of a contact. `[[Z-12]]` and `[[page-name]]` in the text are links.
pub struct ContactNote {
    pub id: Id,
    pub rev: Rev,
    pub contact: Id,
    pub kind: NoteKind,
    pub at: Time,
    pub text: String,
    pub attendees: Vec<String>,
    pub author: Id,
    pub archived: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContactDetail {
    pub contact: Contact,
    /// Newest first. A plain list holds only the last one.
    pub notes: List<ContactNote>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectDetail {
    pub id: Id,
    pub rev: Rev,
    #[schemars(length(min = 1, max = 180))]
    pub name: String,
    pub slug: String,
    pub tier: Tier,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Side")]
    pub side: Option<Side>,
    pub health: Health,
    pub archived: bool,
    /// Since when the server put it aside, because nothing happened in it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Date")]
    pub quiet: Option<Date>,
    pub milestones: Vec<Milestone>,
    pub cycles: Vec<Cycle>,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Triage,
    Backlog,
    Todo,
    InProgress,
    InReview,
    Done,
    Canceled,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Urgent,
    High,
    Medium,
    Low,
    None,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub project: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub assignee: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "ActorKind")]
    pub assignee_kind: Option<ActorKind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub include_drafts: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub parent: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Vec<Id>")]
    pub labels: Option<Vec<Id>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Vec<Status>")]
    pub status: Option<Vec<Status>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Vec<Priority>")]
    pub priority: Option<Vec<Priority>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub milestone: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub cycle: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Scope")]
    pub scope: Option<Scope>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Side")]
    pub side: Option<Side>,
    /// Only what somebody could start now, or only the rest.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub ready: Option<bool>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Stand {
    #[schemars(length(max = 300))]
    #[serde(deserialize_with = "text::<_, 300>")]
    pub goal: String,
    #[schemars(length(max = 300))]
    #[serde(deserialize_with = "text::<_, 300>")]
    pub done: String,
    #[schemars(length(max = 300))]
    #[serde(deserialize_with = "text::<_, 300>")]
    pub next: String,
    #[schemars(length(max = 300))]
    #[serde(deserialize_with = "text::<_, 300>")]
    pub r#where: String,
    #[schemars(length(max = 300))]
    #[serde(deserialize_with = "text::<_, 300>")]
    pub open: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Fields {
    #[schemars(length(min = 1, max = 180))]
    #[serde(deserialize_with = "text::<_, 180>")]
    pub title: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_text::<_, 4000>"
    )]
    #[schemars(with = "String")]
    #[schemars(length(max = 4000))]
    pub body: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub project: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Side")]
    pub side: Option<Side>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Priority")]
    pub priority: Option<Priority>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub assignee: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub parent: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Vec<Id>")]
    pub labels: Option<Vec<Id>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub milestone: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub cycle: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Scope")]
    pub scope: Option<Scope>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Stand")]
    pub stand: Option<Stand>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Date")]
    pub due_on: Option<Date>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Date")]
    pub planned_on: Option<Date>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_text::<_, 180>"
    )]
    #[schemars(length(min = 1, max = 180))]
    #[schemars(with = "String")]
    pub title: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "clearable_text::<_, 4000>"
    )]
    #[schemars(with = "Option<String>")]
    #[schemars(length(max = 4000))]
    pub body: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Option<Id>")]
    pub project: Option<Option<Id>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Option<Side>")]
    pub side: Option<Option<Side>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Priority")]
    pub priority: Option<Priority>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Option<Id>")]
    pub assignee: Option<Option<Id>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Option<Id>")]
    pub parent: Option<Option<Id>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Option<Vec<Id>>")]
    pub labels: Option<Option<Vec<Id>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Option<Id>")]
    pub milestone: Option<Option<Id>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Option<Id>")]
    pub cycle: Option<Option<Id>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Scope")]
    pub scope: Option<Scope>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Option<Stand>")]
    pub stand: Option<Option<Stand>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Option<Date>")]
    pub due_on: Option<Option<Date>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Option<Date>")]
    pub planned_on: Option<Option<Date>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub renew_backlog: Option<bool>,
    /// Move right behind this issue.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub after: Option<Id>,
    /// True moves before all others.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub first: Option<bool>,
    /// People only. True archives, false restores.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub archived: Option<bool>,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Draft,
    Commit,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Issue {
    pub id: Id,
    pub rev: Rev,
    #[schemars(length(min = 1, max = 180))]
    pub title: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub body: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub project: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Side")]
    pub side: Option<Side>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Priority")]
    pub priority: Option<Priority>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub assignee: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub parent: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Vec<Id>")]
    pub labels: Option<Vec<Id>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub milestone: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub cycle: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Scope")]
    pub scope: Option<Scope>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Stand")]
    pub stand: Option<Stand>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Date")]
    pub due_on: Option<Date>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Date")]
    pub planned_on: Option<Date>,
    pub number: u32,
    pub status: Status,
    pub creator: Id,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Time")]
    pub expires_at: Option<Time>,
    // An open issue blocks this one. No description in the schema: `issue.update` is near its limit.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub blocked: Option<bool>,
    // Somebody could start this now.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub ready: Option<bool>,
    pub updated_at: Time,
    // Its place in the line of all issues. A draft has none yet.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "f64")]
    pub position: Option<f64>,
    /// Only set on an archived record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub archived: Option<bool>,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    Blocks,
    Relates,
    Duplicate,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    pub from: Id,
    pub to: Id,
    pub relation: Relation,
    pub removed: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Comment {
    pub id: Id,
    pub rev: Rev,
    pub issue: Id,
    pub author: Id,
    pub body: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Proof")]
    pub evidence: Option<Proof>,
    pub at: Time,
}
/// Whose word a proof is.
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum VouchedBy {
    /// GitHub reported the linked pull request as merged.
    PullRequest,
    /// A person moved the issue to where it is.
    Person,
    /// An agent did, whatever it cites.
    Agent,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Vouched {
    pub by: VouchedBy,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub who: Option<Id>,
    pub note: String,
    pub source_ref: Ref,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub quote: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cites: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueDetail {
    pub id: Id,
    pub rev: Rev,
    #[schemars(length(min = 1, max = 180))]
    pub title: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub body: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub project: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Side")]
    pub side: Option<Side>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Priority")]
    pub priority: Option<Priority>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub assignee: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub parent: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Vec<Id>")]
    pub labels: Option<Vec<Id>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub milestone: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub cycle: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Scope")]
    pub scope: Option<Scope>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Stand")]
    pub stand: Option<Stand>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Date")]
    pub due_on: Option<Date>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Date")]
    pub planned_on: Option<Date>,
    pub number: u32,
    pub status: Status,
    pub creator: Id,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Time")]
    pub expires_at: Option<Time>,
    /// An open issue blocks this one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub blocked: Option<bool>,
    /// Somebody could start this now.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub ready: Option<bool>,
    pub updated_at: Time,
    // Its place in the line of all issues.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "f64")]
    pub position: Option<f64>,
    pub relations: Vec<Edge>,
    pub comments: List<Comment>,
    pub children: Vec<Id>,
    pub prs: Vec<PrLink>,
    /// What the issue was handed in, finished or canceled on.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Vouched")]
    pub proof: Option<Vouched>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PrTarget {
    pub connector: Id,
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub repo_id: String,
    pub number: u32,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PrLinkState {
    Open,
    Closed,
    Merged,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PrLink {
    pub repo_id: String,
    pub number: u32,
    pub url: String,
    pub state: PrLinkState,
    pub head_sha: String,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ProposalState {
    Pending,
    Accepted,
    Rejected,
    Expired,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Review {
    Approve,
    Reject,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ProposalKind {
    Draft,
    Suggestion,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ProposalOp {
    #[serde(rename = "issue.create")]
    IssueCreate,
    #[serde(rename = "issue.update")]
    IssueUpdate,
    #[serde(rename = "page.save")]
    PageSave,
    #[serde(rename = "issue.transition")]
    IssueTransition,
    #[serde(rename = "project.save")]
    ProjectSave,
    #[serde(rename = "label.save")]
    LabelSave,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub id: Id,
    pub rev: Rev,
    pub kind: ProposalKind,
    pub state: ProposalState,
    pub author: Id,
    pub reviewer: Id,
    pub op: ProposalOp,
    pub input: Box<TypedInput>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Proof")]
    pub evidence: Option<Proof>,
    pub expires_at: Time,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum IssueOrProposal {
    Issue { value: Box<Issue> },
    Proposal { value: Proposal },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum PageOrProposal {
    Page { value: Page },
    Proposal { value: Proposal },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Resolution {
    pub proposal: Proposal,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "VersionedRef")]
    pub applied: Option<VersionedRef>,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Knowledge,
    Procedure,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub id: Id,
    pub rev: Rev,
    pub slug: String,
    #[schemars(length(min = 1, max = 180))]
    pub title: String,
    pub markdown: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub project: Option<Id>,
    pub purpose: Purpose,
    pub scope: Scope,
    pub author: Id,
    pub updated_at: Time,
    pub links: Vec<Ref>,
    pub backlinks: Vec<Ref>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageVersion {
    pub page: Id,
    pub rev: Rev,
    #[schemars(length(min = 1, max = 180))]
    pub title: String,
    pub slug: String,
    pub markdown: String,
    pub author: Id,
    pub at: Time,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Proof")]
    pub evidence: Option<Proof>,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum FactKind {
    Fact,
    Decision,
    Correction,
    Learning,
    Note,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Fact {
    pub id: Id,
    pub rev: Rev,
    pub page: Id,
    pub kind: FactKind,
    pub text: String,
    pub source_ref: Ref,
    pub author: Id,
    pub valid_from: Time,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Time")]
    pub valid_until: Option<Time>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub superseded_by: Option<Id>,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    In,
    Out,
    Both,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphEdge {
    pub id: Id,
    pub rev: Rev,
    pub from: Ref,
    pub to: Ref,
    pub predicate: String,
    pub source_ref: Ref,
    pub removed: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Vector {
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub model: String,
    #[schemars(length(min = 1, max = 4096))]
    pub values: Vec<f64>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmbeddingReceipt {
    pub source: VersionedRef,
    pub model: String,
    pub dimensions: u32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Bundle {
    pub through: Seq,
    pub as_of: Time,
    pub files: Vec<File>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct File {
    pub path: String,
    pub markdown: String,
    pub sha256: String,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Form {
    Text,
    Credential,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum RequestState {
    Pending,
    Open,
    PendingRelease,
    Released,
    Fallback,
    Answered,
    Delivered,
    Approved,
    Rejected,
    Expired,
    Withdrawn,
    Revoked,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum RequestKind {
    Ask,
    Handoff,
    Takeover,
    Approval,
    Key,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Request {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub key_batch_id: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Time")]
    pub snoozed_until: Option<Time>,
    pub id: Id,
    pub rev: Rev,
    pub kind: RequestKind,
    pub state: RequestState,
    pub from: Id,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub to: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub issue: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Time")]
    pub deadline: Option<Time>,
    pub body: RequestBody,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Card")]
    pub card: Option<Card>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Outcome")]
    pub outcome: Option<Outcome>,
    pub url: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum RequestBody {
    Ask {
        question: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "Vec<String>")]
        options: Option<Vec<String>>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "String")]
        recommended: Option<String>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "String")]
        fallback: Option<String>,
    },
    Handoff {
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "Id")]
        target: Option<Id>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "String")]
        capability: Option<String>,
        domain: String,
        need: String,
        reason: String,
        success: String,
        form: Form,
    },
    Takeover {
        parent: Id,
        instruction: String,
        r#where: String,
    },
    Approval {
        changes: Vec<Change>,
    },
    Key {
        batch_id: Id,
    },
    Restricted {
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "String")]
        capability: Option<String>,
    },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    ReleaseWithKey {
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "Minutes")]
        minutes: Option<Minutes>,
    },
    #[serde(deserialize_with = "empty_reply")]
    ReleaseWithoutKey,
    Snooze {
        until: Time,
    },
    Progress {
        #[serde(deserialize_with = "text::<_, 4000>")]
        #[schemars(length(max = 4000))]
        text: String,
    },
    Answer {
        #[serde(deserialize_with = "text::<_, 4000>")]
        #[schemars(length(max = 4000))]
        text: String,
    },
    Approve {},
    Reject {},
}
// Internally tagged unit variants otherwise silently discard extra fields.
fn empty_reply<'de, D: serde::Deserializer<'de>>(d: D) -> Result<(), D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Empty {}
    Empty::deserialize(d).map(|_| ())
}
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Delivery {
    Text {
        #[serde(deserialize_with = "text::<_, 4000>")]
        #[schemars(length(max = 4000))]
        text: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "KeyRef")]
        key_ref: Option<KeyRef>,
    },
    Credential {
        value: Secret,
    },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Outcome {
    pub id: Id,
    pub state: RequestState,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub text: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "KeyRef")]
    pub key_ref: Option<KeyRef>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Proof")]
    pub evidence: Option<Proof>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "VersionedRef")]
    pub one_use: Option<VersionedRef>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub unavailable: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Batch")]
    pub batch: Option<Batch>,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SignalKind {
    Handoff,
    Progress,
    Answer,
    Approval,
    Lease,
    Outcome,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Signal {
    pub seq: Seq,
    pub ordinal: u32,
    pub event_id: Id,
    pub kind: SignalKind,
    pub subject: Ref,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub text: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Outcome")]
    pub outcome: Option<Outcome>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WaitPage {
    pub items: Vec<Signal>,
    pub cursor: Seq,
    pub more: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Outcome")]
    pub current: Option<Outcome>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub receipt: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Ack {
    pub session_id: Id,
    pub through: Seq,
}
#[derive(
    Debug, Clone, PartialEq, PartialOrd, Ord, Eq, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct KeyRef {
    pub r#ref: KeyName,
    pub version: Rev,
}
#[derive(Debug, Clone, PartialEq, Copy, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub actor: Id,
    pub connection: Id,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Destination {
    pub actor: Id,
    pub connection: Id,
    pub device_label: String,
    pub enabled: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyMeta {
    pub key_ref: KeyRef,
    pub updated_at: Time,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Collection {
    pub id: Id,
    pub rev: Rev,
    pub slug: String,
    pub purpose: String,
    pub owner: Id,
    pub visible_to: Vec<Id>,
    pub writers: Vec<Id>,
    pub approvers: Vec<Id>,
    pub keys: Vec<KeyMeta>,
    pub leases: Vec<Lease>,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum BatchState {
    Pending,
    Approved,
    Rejected,
    Expired,
    Revoked,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    pub id: Id,
    pub rev: Rev,
    pub state: BatchState,
    pub refs: Vec<KeyRef>,
    pub target: Target,
    pub minutes: Minutes,
    pub reason: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub issue: Option<Id>,
    pub expires_at: Time,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Card")]
    pub card: Option<Card>,
    pub leases: Vec<Lease>,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LeaseState {
    Active,
    Expired,
    Revoked,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Lease {
    pub id: Id,
    pub rev: Rev,
    pub batch_id: Id,
    pub root_id: Id,
    pub target: Target,
    pub refs: Vec<KeyRef>,
    pub state: LeaseState,
    pub expires_at: Time,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Time")]
    pub used_at: Option<Time>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PublicKey {
    pub id: Id,
    pub rev: Rev,
    pub actor: Id,
    pub public_key: String,
    pub fingerprint: String,
    pub verified: bool,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Github,
    Slack,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Connector {
    pub id: Id,
    pub rev: Rev,
    pub provider: Provider,
    pub config: Config,
    pub enabled: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Config {
    Github {
        #[serde(deserialize_with = "text::<_, 4000>")]
        #[schemars(length(max = 4000))]
        installation_id: String,
        #[serde(deserialize_with = "text::<_, 4000>")]
        #[schemars(length(max = 4000))]
        repo_id: String,
        project: Id,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "Status")]
        on_open: Option<Status>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "Status")]
        on_merge: Option<Status>,
    },
    Slack {
        #[serde(deserialize_with = "text::<_, 4000>")]
        #[schemars(length(max = 4000))]
        team_id: String,
        #[serde(deserialize_with = "text::<_, 4000>")]
        #[schemars(length(max = 4000))]
        channel_id: String,
        project: Id,
        events: Vec<String>,
    },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VersionedRef {
    pub r#ref: Ref,
    pub rev: Rev,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SyncPage {
    pub mode: SyncMode,
    /// Absent on servers predating restore-aware offline writes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Seq")]
    pub restores: Option<Seq>,
    pub epoch: Seq,
    pub through: Seq,
    pub high_water: Seq,
    pub more: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Vec<ReplicaRow>")]
    pub objects: Option<Vec<ReplicaRow>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Vec<Frame>")]
    pub frames: Option<Vec<Frame>>,
}
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplicaRow {
    pub kind: String,
    pub id: Id,
    pub rev: Rev,
    pub data: PublicDto,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRow {
    kind: String,
    id: Id,
    rev: Rev,
    data: serde_json::Value,
}
impl<'de> Deserialize<'de> for ReplicaRow {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let row = WireRow::deserialize(d)?;
        let data = decode_replica_data(&row.kind, row.data)
            .map_err(|_| serde::de::Error::custom("invalid replica data"))?;
        Ok(Self {
            kind: row.kind,
            id: row.id,
            rev: row.rev,
            data,
        })
    }
}

// A client that now knows a previously skipped kind needs a fresh snapshot.
// Derive its checkpoint marker and the server's strict decoder together.
macro_rules! replica_kinds {
    ($($kind:literal => $variant:ident),+ $(,)?) => {
        pub const REPLICA_KINDS: &str = concat!($($kind, " ",)+);

        pub fn decode_replica_data(kind: &str, data: serde_json::Value) -> Result<PublicDto, ErrorCode> {
            match kind {
                $($kind => serde_json::from_value(data)
                    .map(PublicDto::$variant)
                    .map_err(|_| ErrorCode::Unavailable),)+
                _ => Err(ErrorCode::Unavailable),
            }
        }
    };
}

replica_kinds! {
    "actor" => ActorDetail,
    "agent_session" => AgentSession,
    "label" => Label,
    "project" => Project,
    "milestone" => Milestone,
    "cycle" => Cycle,
    "saved_view" => View,
    "issue" => Issue,
    "issue_relation" => Edge,
    "comment" => Comment,
    "pr_link" => PrLink,
    "contact" => Contact,
    "contact_note" => ContactNote,
    "proposal" => Proposal,
    "request" => Request,
    "page" => Page,
    "fact" => Fact,
    "memory_edge" => GraphEdge,
    "key_collection" => Collection,
    "connector" => Connector,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub seq: Seq,
    pub event_ids: Vec<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Vec<String>")]
    pub origin_keys: Option<Vec<String>>,
    pub changes: Vec<Delta>,
    pub signals: Vec<Signal>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Delta {
    Upsert { row: ReplicaRow },
    Remove { kind: String, id: Id, rev: Rev },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Hint {
    pub through: Seq,
    pub epoch: Seq,
}
#[derive(
    Debug, Clone, PartialEq, Copy, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SyncMode {
    Snapshot,
    Delta,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
    pub next_step: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "u32")]
    pub retry_after_ms: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Rev")]
    pub current_rev: Option<Rev>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct List<T> {
    pub items: Vec<T>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
    pub total_count: u32,
}
// What every frozen input has in common. The operation that the proposal names describes the rest,
// so the schema lists this shape once instead of each input in full.
#[derive(JsonSchema)]
#[allow(dead_code)]
struct Frozen {
    id: Id,
    expected: Rev,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TypedInput {
    IssueCreate(IssueCreateInput),
    IssueUpdate(IssueUpdateInput),
    #[schemars(with = "Frozen")]
    PageSave(PageSaveInput),
    #[schemars(skip)]
    IssueTransition(IssueTransitionInput),
    #[schemars(skip)]
    ProjectSave(ProjectSaveInput),
    #[schemars(skip)]
    LabelSave(LabelSaveInput),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PublicDto {
    ActorDetail(Box<ActorDetail>),
    Actor(Box<Actor>),
    AgentSession(Box<AgentSession>),
    Event(Box<Event>),
    Card(Box<Card>),
    ProjectDetail(Box<ProjectDetail>),
    Project(Box<Project>),
    Milestone(Box<Milestone>),
    Cycle(Box<Cycle>),
    Label(Box<Label>),
    View(Box<View>),
    IssueDetail(Box<IssueDetail>),
    Issue(Box<Issue>),
    Edge(Box<Edge>),
    Comment(Box<Comment>),
    Proposal(Box<Proposal>),
    Page(Box<Page>),
    PageVersion(Box<PageVersion>),
    Fact(Box<Fact>),
    GraphEdge(Box<GraphEdge>),
    Request(Box<Request>),
    Collection(Box<Collection>),
    KeyMeta(Box<KeyMeta>),
    Batch(Box<Batch>),
    Lease(Box<Lease>),
    PublicKey(Box<PublicKey>),
    Connector(Box<Connector>),
    PrLink(Box<PrLink>),
    Contact(Box<Contact>),
    ContactNote(Box<ContactNote>),
}
#[derive(Serialize, Deserialize, JsonSchema, Debug, Clone, PartialEq)]
#[serde(untagged, deny_unknown_fields)]
pub enum ApiReply<T> {
    Success {
        data: T,
        seq: Seq,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Id")]
        event_id: Option<Id>,
    },
    Error {
        error: ApiError,
    },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PrimeInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Seq")]
    pub since: Option<Seq>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub project: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub session_id: Option<Id>,
}
pub type PrimeOutput = Brief;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpsInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_text::<_, 180>"
    )]
    #[schemars(length(min = 1, max = 180))]
    #[schemars(with = "String")]
    pub name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Kind")]
    pub kind: Option<Kind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
}
pub type OpsOutput = List<OpSpec>;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchInput {
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub query: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub project: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Vec<EntityKind>")]
    pub kinds: Option<Vec<EntityKind>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Time")]
    pub as_of: Option<Time>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Vector")]
    pub vector: Option<Vector>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
}
pub type SearchOutput = List<Hit>;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DirectoryInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub actor: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
}
pub type DirectoryOutput = List<ActorDetail>;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionBeatInput {
    pub session_id: Id,
    pub state: Presence,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub issue: Option<Id>,
    pub listener: bool,
}
pub type SessionBeatOutput = AgentSession;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InboxListInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub resolved: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
}
pub type InboxListOutput = List<Card>;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventListInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Ref")]
    pub subject: Option<Ref>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
}
pub type EventListOutput = List<Event>;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventUndoInput {
    pub event_id: Id,
}
pub type EventUndoOutput = Event;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectListInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub id: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub archived: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
}
pub type ProjectListOutput = List<ProjectDetail>;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectSaveInput {
    pub id: Id,
    pub expected: Rev,
    #[schemars(length(min = 1, max = 180))]
    #[serde(deserialize_with = "text::<_, 180>")]
    pub name: String,
    #[serde(deserialize_with = "text::<_, 180>")]
    #[schemars(length(max = 180))]
    pub slug: String,
    pub tier: Tier,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Side")]
    pub side: Option<Side>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub goal: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub lead_id: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Date")]
    pub start_date: Option<Date>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Date")]
    pub target_date: Option<Date>,
    pub health: Health,
    pub archived: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Proof")]
    pub evidence: Option<Proof>,
}
pub type ProjectSaveOutput = Project;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MilestoneSaveInput {
    pub id: Id,
    pub expected: Rev,
    pub project: Id,
    #[schemars(length(min = 1, max = 180))]
    #[serde(deserialize_with = "text::<_, 180>")]
    pub name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Date")]
    pub due_on: Option<Date>,
    /// True puts it away, false brings it back. People only.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub archived: Option<bool>,
}
pub type MilestoneSaveOutput = Milestone;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CycleSaveInput {
    pub id: Id,
    pub expected: Rev,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub project: Option<Id>,
    #[schemars(length(min = 1, max = 180))]
    #[serde(deserialize_with = "text::<_, 180>")]
    pub name: String,
    pub start: Date,
    pub end: Date,
    /// True puts it away, false brings it back. People only.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub archived: Option<bool>,
}
pub type CycleSaveOutput = Cycle;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LabelSaveInput {
    pub id: Id,
    pub expected: Rev,
    #[schemars(length(min = 1, max = 180))]
    #[serde(deserialize_with = "text::<_, 180>")]
    pub name: String,
    #[serde(deserialize_with = "text::<_, 180>")]
    #[schemars(length(max = 180))]
    pub color: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Proof")]
    pub evidence: Option<Proof>,
    /// True puts it away, false brings it back. People only.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub archived: Option<bool>,
}
pub type LabelSaveOutput = Label;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ViewSaveInput {
    pub id: Id,
    pub expected: Rev,
    #[schemars(length(min = 1, max = 180))]
    #[serde(deserialize_with = "text::<_, 180>")]
    pub name: String,
    pub filter: Filter,
    pub layout: Layout,
    pub visibility: Scope,
    /// True puts it away, false brings it back. People only.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub archived: Option<bool>,
}
pub type ViewSaveOutput = View;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContactListInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub project: Option<Id>,
    /// One contact with its whole timeline. `limit` and `cursor` then page the notes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub id: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Stage")]
    pub stage: Option<Stage>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub archived: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "u32", range(min = 1, max = 100))]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
}
pub type ContactListOutput = List<ContactDetail>;
/// A field that is left out stays as it is. Null clears it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContactSaveInput {
    pub id: Id,
    pub expected: Rev,
    /// A new contact needs a project and a name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub project: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_text::<_, 180>"
    )]
    #[schemars(with = "String", length(min = 1, max = 180))]
    pub name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "clearable_text::<_, 160>"
    )]
    #[schemars(with = "Option<String>", length(max = 160))]
    pub company: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "clearable_text::<_, 254>"
    )]
    #[schemars(with = "Option<String>", length(max = 254))]
    pub email: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "clearable_text::<_, 60>"
    )]
    #[schemars(with = "Option<String>", length(max = 60))]
    pub phone: Option<Option<String>>,
    /// A new contact is a lead that everybody sees.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Stage")]
    pub stage: Option<Stage>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Option<Id>")]
    pub owner: Option<Option<Id>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Option<Id>")]
    pub next: Option<Option<Id>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Scope")]
    pub scope: Option<Scope>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub archived: Option<bool>,
}
pub type ContactSaveOutput = Contact;
/// A field that is left out stays as it is. Null clears it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteSaveInput {
    pub id: Id,
    pub expected: Rev,
    /// A new note needs a contact and a text.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub contact: Option<Id>,
    /// A new note is a plain one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "NoteKind")]
    pub kind: Option<NoteKind>,
    /// When it happened. A new note without it happened now.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Time")]
    pub at: Option<Time>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_text::<_, 20000>"
    )]
    #[schemars(with = "String", length(min = 1, max = 20000))]
    pub text: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Option<Vec<String>>", length(max = 50))]
    pub attendees: Option<Option<Vec<String>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub archived: Option<bool>,
}
pub type NoteSaveOutput = ContactNote;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueListInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Filter")]
    pub filter: Option<Filter>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub view: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
    /// True lists what was archived, and only that.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub archived: Option<bool>,
}
pub type IssueListOutput = List<Issue>;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueGetInput {
    pub r#ref: Ref,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
}
pub type IssueGetOutput = IssueDetail;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueCreateInput {
    pub id: Id,
    pub fields: Fields,
    pub mode: Mode,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Proof")]
    pub evidence: Option<Proof>,
}
pub type IssueCreateOutput = IssueOrProposal;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueUpdateInput {
    pub id: Id,
    pub expected: Rev,
    pub patch: Patch,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Proof")]
    pub evidence: Option<Proof>,
}
pub type IssueUpdateOutput = IssueOrProposal;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueTransitionInput {
    pub id: Id,
    pub expected: Rev,
    pub status: Status,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Proof")]
    pub evidence: Option<Proof>,
}
pub type IssueTransitionOutput = Issue;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueRelateInput {
    pub id: Id,
    pub expected: Rev,
    pub to: Id,
    pub relation: Relation,
    pub remove: bool,
}
pub type IssueRelateOutput = Edge;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueCommentInput {
    pub id: Id,
    pub issue: Id,
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub body: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Proof")]
    pub evidence: Option<Proof>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "PrTarget")]
    pub link_pr: Option<PrTarget>,
}
pub type IssueCommentOutput = Comment;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProposalListInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Ref")]
    pub subject: Option<Ref>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "ProposalState")]
    pub state: Option<ProposalState>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
}
pub type ProposalListOutput = List<Proposal>;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProposalResolveInput {
    pub id: Id,
    pub expected: Rev,
    pub decision: Review,
}
pub type ProposalResolveOutput = Resolution;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageGetInput {
    pub r#ref: Ref,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Rev")]
    pub version: Option<Rev>,
}
pub type PageGetOutput = Page;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageSaveInput {
    pub id: Id,
    pub expected: Rev,
    #[serde(deserialize_with = "text::<_, 180>")]
    #[schemars(length(max = 180))]
    pub slug: String,
    #[schemars(length(min = 1, max = 180))]
    #[serde(deserialize_with = "text::<_, 180>")]
    pub title: String,
    pub markdown: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub project: Option<Id>,
    pub purpose: Purpose,
    pub scope: Scope,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Proof")]
    pub evidence: Option<Proof>,
}
pub type PageSaveOutput = PageOrProposal;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageHistoryInput {
    pub page: Id,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
}
pub type PageHistoryOutput = List<PageVersion>;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FactListInput {
    pub page: Id,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Time")]
    pub as_of: Option<Time>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub history: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
}
pub type FactListOutput = List<Fact>;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FactRecordInput {
    pub id: Id,
    pub page: Id,
    pub kind: FactKind,
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub text: String,
    pub source_ref: Ref,
    pub valid_from: Time,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Time")]
    pub valid_until: Option<Time>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "VersionedRef")]
    pub supersedes: Option<VersionedRef>,
}
pub type FactRecordOutput = Fact;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphGetInput {
    pub r#ref: Ref,
    pub direction: Direction,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
}
pub type GraphGetOutput = List<GraphEdge>;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphLinkInput {
    pub from: Ref,
    pub to: Ref,
    #[serde(deserialize_with = "text::<_, 180>")]
    #[schemars(length(max = 180))]
    pub predicate: String,
    pub source_ref: Ref,
    pub remove: bool,
    pub expected: Rev,
}
pub type GraphLinkOutput = GraphEdge;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryEmbedInput {
    pub source: VersionedRef,
    pub vector: Vector,
}
pub type MemoryEmbedOutput = EmbeddingReceipt;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SkillExportInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub project: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Vec<Id>")]
    pub pages: Option<Vec<Id>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Time")]
    pub as_of: Option<Time>,
}
pub type SkillExportOutput = Bundle;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RequestListInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub id: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "RequestState")]
    pub state: Option<RequestState>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "bool")]
    pub available: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
}
pub type RequestListOutput = List<Request>;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RequestAskInput {
    pub id: Id,
    pub to: Id,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub issue: Option<Id>,
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub question: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Vec<String>")]
    pub options: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_text::<_, 4000>"
    )]
    #[schemars(with = "String")]
    #[schemars(length(max = 4000))]
    pub recommended: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_text::<_, 4000>"
    )]
    #[schemars(with = "String")]
    #[schemars(length(max = 4000))]
    pub fallback: Option<String>,
    pub deadline: Time,
}
pub type RequestAskOutput = Request;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HandoffKeyBatch {
    #[schemars(length(min = 1, max = 100))]
    pub refs: Vec<KeyRef>,
    pub minutes: Minutes,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RequestHandoffInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "HandoffKeyBatch")]
    pub key_batch: Option<HandoffKeyBatch>,
    pub id: Id,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub issue: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub target: Option<Id>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_text::<_, 180>"
    )]
    #[schemars(with = "String")]
    #[schemars(length(max = 180))]
    pub capability: Option<String>,
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub domain: String,
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub need: String,
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub reason: String,
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub success: String,
    pub form: Form,
    pub deadline: Time,
}
pub type RequestHandoffOutput = Request;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RequestClaimInput {
    pub id: Id,
    pub expected: Rev,
}
pub type RequestClaimOutput = Request;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RequestAnswerInput {
    pub id: Id,
    pub expected: Rev,
    pub reply: Reply,
}
pub type RequestAnswerOutput = Request;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RequestTakeoverInput {
    pub id: Id,
    pub parent: Id,
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub instruction: String,
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub r#where: String,
}
pub type RequestTakeoverOutput = Request;
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RequestDeliverInput {
    pub id: Id,
    pub expected: Rev,
    pub result: Delivery,
    pub evidence: Proof,
}
pub type RequestDeliverOutput = Outcome;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RequestStopInput {
    pub id: Id,
    pub expected: Rev,
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub reason: String,
}
pub type RequestStopOutput = Request;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RequestWaitInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub id: Option<Id>,
    pub since: Seq,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "u32")]
    pub seconds: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub session_id: Option<Id>,
}
pub type RequestWaitOutput = WaitPage;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RequestAckInput {
    pub session_id: Id,
    pub through: Seq,
    pub receipt: String,
}
pub type RequestAckOutput = Ack;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyListInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_text::<_, 180>"
    )]
    #[schemars(with = "String")]
    #[schemars(length(max = 180))]
    pub collection: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_text::<_, 4000>"
    )]
    #[schemars(with = "String")]
    #[schemars(length(max = 4000))]
    pub query: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
}
pub type KeyListOutput = List<Collection>;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyGetInput {
    pub r#ref: KeyName,
}
pub type KeyGetOutput = KeyMeta;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyCollectionInput {
    pub id: Id,
    pub expected: Rev,
    #[serde(deserialize_with = "text::<_, 180>")]
    #[schemars(length(max = 180))]
    pub slug: String,
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub purpose: String,
    pub visible_to: Vec<Id>,
    pub writers: Vec<Id>,
    pub approvers: Vec<Id>,
}
pub type KeyCollectionOutput = Collection;
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeySetInput {
    pub r#ref: KeyName,
    pub expected: Rev,
    pub value: Secret,
}
pub type KeySetOutput = KeyRef;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyRequestInput {
    #[schemars(length(min = 1, max = 100))]
    pub refs: Vec<KeyRef>,
    pub target: Target,
    pub minutes: Minutes,
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub reason: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Id")]
    pub issue: Option<Id>,
}
pub type KeyRequestOutput = Batch;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyGrantInput {
    pub id: Id,
    pub expected: Rev,
    pub decision: Review,
    pub target: Target,
    pub minutes: Minutes,
}
pub type KeyGrantOutput = Batch;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyExtendInput {
    pub id: Id,
    pub expected: Rev,
    pub target: Target,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Minutes")]
    pub minutes: Option<Minutes>,
}
pub type KeyExtendOutput = Lease;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyRevokeInput {
    pub id: Id,
    pub expected: Rev,
}
pub type KeyRevokeOutput = Lease;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyRedeemInput {
    pub refs: Vec<KeyRef>,
    pub leases: Vec<Id>,
}
pub type KeyRedeemOutput = SecretMap;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeySshInput {
    pub id: Id,
    pub expected: Rev,
    pub actor: Id,
    #[serde(deserialize_with = "text::<_, 4000>")]
    #[schemars(length(max = 4000))]
    pub public_key: String,
    pub verified: bool,
}
pub type KeySshOutput = PublicKey;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyReceiveInput {
    pub id: Id,
    pub expected: Rev,
}
pub type KeyReceiveOutput = Secret;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectorListInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Provider")]
    pub provider: Option<Provider>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(range(min = 1, max = 100))]
    #[schemars(with = "u32")]
    pub limit: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "String")]
    pub cursor: Option<String>,
}
pub type ConnectorListOutput = List<Connector>;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectorSaveInput {
    pub id: Id,
    pub expected: Rev,
    pub provider: Provider,
    pub config: Config,
    pub enabled: bool,
}
pub type ConnectorSaveOutput = Connector;
