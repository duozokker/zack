//! The normalized workspace the views read. Both the demo data and the live replica become a [`Db`].
use crate::theme::Bead;
use chrono::NaiveDate;
use std::collections::{HashMap, HashSet};
pub use std::sync::Arc;
use zack_proto::card::{Base, Card, Offer};

/// The six states a person sees. Derived, never stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum St {
    Needs,
    Working,
    Blocked,
    Todo,
    Backlog,
    Done,
}
impl St {
    pub const ORDER: [St; 6] = [
        St::Needs,
        St::Working,
        St::Blocked,
        St::Todo,
        St::Backlog,
        St::Done,
    ];
    pub fn name(self) -> &'static str {
        match self {
            St::Needs => "Needs you",
            St::Working => "Working",
            St::Blocked => "Blocked",
            St::Todo => "Todo",
            St::Backlog => "Backlog",
            St::Done => "Done",
        }
    }
    /// The stored status a direct change writes. Needs you and Blocked follow from questions and relations.
    pub fn writes(self) -> Option<Stored> {
        match self {
            St::Working => Some(Stored::InProgress),
            St::Todo => Some(Stored::Todo),
            St::Backlog => Some(Stored::Backlog),
            St::Done => Some(Stored::Done),
            St::Needs | St::Blocked => None,
        }
    }
}

/// The seven statuses of `docs/API_CONTRACT.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stored {
    Triage,
    Backlog,
    Todo,
    InProgress,
    InReview,
    Done,
    Canceled,
}
impl Stored {
    pub fn wire(self) -> &'static str {
        match self {
            Stored::Triage => "triage",
            Stored::Backlog => "backlog",
            Stored::Todo => "todo",
            Stored::InProgress => "in_progress",
            Stored::InReview => "in_review",
            Stored::Done => "done",
            Stored::Canceled => "canceled",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        use Stored::*;
        [Triage, Backlog, Todo, InProgress, InReview, Done, Canceled]
            .into_iter()
            .find(|x| x.wire() == s)
    }
    /// The state without questions or relations.
    pub fn plain(self) -> St {
        match self {
            Stored::Done | Stored::Canceled => St::Done,
            Stored::InProgress | Stored::InReview => St::Working,
            Stored::Todo => St::Todo,
            Stored::Triage | Stored::Backlog => St::Backlog,
        }
    }
}

pub const PRIORITY: [&str; 5] = ["No priority", "Low", "Medium", "High", "Urgent"];
pub const PRIORITY_WIRE: [&str; 5] = ["none", "low", "medium", "high", "urgent"];

/// Server identity of a live object. Demo objects have none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Remote {
    pub id: String,
    pub rev: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Who {
    pub id: String,
    pub name: String,
    pub human: bool,
    /// The person an agent works for. Empty for people.
    pub boss: String,
    pub short: String,
    /// Removed. Old work keeps the name, new work cannot go there.
    pub gone: bool,
    pub remote: Option<Remote>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stand {
    pub by: String,
    pub at: String,
    pub done: String,
    pub next: String,
    pub needs: String,
    pub at_place: String,
    pub goal: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Status(Stored),
    Priority(u8),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Activity {
    pub who: String,
    pub text: String,
    pub at: String,
    pub say: bool,
    pub undo: Option<Change>,
    pub undone: bool,
    pub event: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrState {
    Draft,
    Open,
    Merged,
}
impl PrState {
    pub fn name(self) -> &'static str {
        match self {
            PrState::Draft => "draft",
            PrState::Open => "open",
            PrState::Merged => "merged",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Side {
    Sales,
    #[default]
    Product,
}

/// A due date as it is shown, with its day on the timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct Due {
    pub label: String,
    pub day: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub id: String,
    pub title: String,
    pub stored: Stored,
    /// Filled by [`Db::derive`].
    pub st: St,
    pub project: String,
    pub prio: u8,
    pub who: String,
    pub up: String,
    pub labels: Vec<String>,
    pub side: Side,
    pub pr: Option<(u32, PrState)>,
    pub subs: Vec<String>,
    pub blocks: Vec<String>,
    pub due: Option<Due>,
    pub desc: String,
    pub stand: Option<Stand>,
    pub draft: bool,
    /// A question was closed or a key declined, so the work cannot go on.
    pub unmet: bool,
    pub act: Vec<Activity>,
    pub remote: Option<Remote>,
    /// Of a draft: the ID the issue has once somebody approves it.
    pub becomes: String,
}
impl Issue {
    pub fn new(id: &str, title: &str, stored: Stored) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            stored,
            st: stored.plain(),
            project: String::new(),
            prio: 0,
            who: String::new(),
            up: String::new(),
            labels: vec![],
            side: Side::Product,
            pr: None,
            subs: vec![],
            blocks: vec![],
            due: None,
            desc: String::new(),
            stand: None,
            draft: false,
            unmet: false,
            act: vec![],
            remote: None,
            becomes: String::new(),
        }
    }
    pub fn canceled(&self) -> bool {
        self.stored == Stored::Canceled
    }
    /// The server has not given it a number yet, so it goes by its lasting ID.
    fn unnumbered(&self) -> bool {
        let known = self.remote.as_ref().filter(|r| !r.id.is_empty());
        !self.id.starts_with("Z-") && known.is_some_and(|r| self.id.ends_with(&r.id))
    }
    /// What stands where the number goes. Only for people: two new issues are both "New".
    pub fn number(&self) -> &str {
        match self.draft {
            true => "Draft",
            false if self.unnumbered() => "New",
            false => &self.id,
        }
    }
    /// How a sentence names it.
    pub fn called(&self) -> String {
        if !self.unnumbered() {
            return self.number().into();
        }
        let mut title: String = self.title.chars().take(60).collect();
        if title.len() < self.title.len() {
            title.push('…');
        }
        format!("“{title}”")
    }
    /// What it is called for good, on every device. A number comes later, and a draft becomes an
    /// issue. The sample knows only its own IDs.
    pub fn lasting(&self) -> &str {
        match &self.remote {
            _ if self.draft && !self.becomes.is_empty() => &self.becomes,
            r => lasting(r.as_ref(), &self.id),
        }
    }
    fn is(&self, id: &str) -> bool {
        self.id == id
            || is(self.remote.as_ref(), id)
            || self.draft && !id.is_empty() && self.becomes == id
    }
}
fn lasting<'a>(remote: Option<&'a Remote>, id: &'a str) -> &'a str {
    remote.map_or(id, |r| &r.id)
}
fn is(remote: Option<&Remote>, id: &str) -> bool {
    remote.is_some_and(|r| r.id == id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    On,
    Risk,
    Off,
    Unknown,
}
impl Health {
    pub const SET: [Health; 3] = [Health::On, Health::Risk, Health::Off];
    pub fn name(self) -> &'static str {
        match self {
            Health::On => "On track",
            Health::Risk => "At risk",
            Health::Off => "Off track",
            Health::Unknown => "No update",
        }
    }
    pub fn wire(self) -> &'static str {
        match self {
            Health::On => "on_track",
            Health::Risk => "at_risk",
            Health::Off => "off_track",
            Health::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Milestone {
    pub name: String,
    pub date: String,
    pub day: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub bead: Bead,
    pub health: Health,
    pub lead: String,
    pub target: String,
    pub goal: String,
    pub product: bool,
    pub from: i32,
    pub to: Option<i32>,
    pub ms: Vec<Milestone>,
    pub remote: Option<Remote>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentState {
    Working,
    Waiting,
    HandingOff,
    Idle,
}
impl AgentState {
    pub fn name(self) -> &'static str {
        match self {
            AgentState::Working => "Working",
            AgentState::Waiting => "Waiting",
            AgentState::HandingOff => "Handing off",
            AgentState::Idle => "Idle",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub id: String,
    pub state: AgentState,
    pub on: String,
    pub machine: String,
    pub wake: String,
    pub access: String,
    /// Actor and connection a key can be granted to.
    pub target: Option<serde_json::Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskKind {
    Handoff,
    Single,
    Keys,
    Multi,
    /// A change that somebody suggests. It is approved or rejected, never answered in words.
    Proposal,
    /// Something to know that cannot be answered here.
    Notice,
}
/// What pressing an option does. The label is only what it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    /// Answers with this option. What that means depends on the kind of the question.
    Answer,
    Approve,
    Reject,
    /// Shows a change in full. Only then it can be approved.
    ShowAll,
    /// Shows it on the server's own page, which knows fields that this version does not.
    Open,
}

/// A suggested change, how much of it is on screen, and what may be done about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggested {
    pub card: Card,
    pub full: bool,
    /// Its page on the server.
    pub page: String,
}
/// How much text the full view draws.
const ROOM: usize = 200_000;
impl Suggested {
    pub fn new(card: Card, page: String) -> Self {
        Self {
            card,
            full: false,
            page,
        }
    }
    pub fn offer(&self) -> Offer {
        self.card.offer(self.full, ROOM)
    }
    pub fn options(&self) -> Vec<Opt> {
        let yes = match self.offer() {
            Offer::Approve => Opt::new("Approve", Does::Approve),
            Offer::ShowAll => Opt::new("Show all", Does::ShowAll),
            Offer::Never(_) => return self.unread(),
        };
        vec![yes, Opt::new("Reject", Does::Reject)]
    }
    /// What is left where the card cannot show the change.
    pub fn unread(&self) -> Vec<Opt> {
        let mut left = vec![Opt::new("Reject", Does::Reject)];
        if self.card.base == Base::Same {
            left.push(Opt::browser());
        }
        left
    }
}

/// What stands behind a finished or canceled issue, and whose word it is, as the server judges it.
#[derive(Clone, Debug, PartialEq)]
pub struct Proof {
    pub note: String,
    pub quote: String,
    pub by: String,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Opt {
    pub label: String,
    pub note: String,
    pub on: bool,
    pub does: Does,
}
impl Opt {
    fn new(label: &str, does: Does) -> Self {
        Self {
            label: label.into(),
            note: String::new(),
            on: false,
            does,
        }
    }
    pub fn browser() -> Self {
        Self::new("Open in the browser", Does::Open)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeyAsk {
    pub name: String,
    pub right: String,
    pub on: bool,
}

/// One open question to you.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub id: String,
    pub issue: String,
    pub kind: AskKind,
    pub from: String,
    /// The agent a handoff goes to. Who decides is `asked`.
    pub to: String,
    pub asked: String,
    pub at: String,
    pub q: String,
    pub cx: String,
    pub key: String,
    pub collection: String,
    pub opts: Vec<Opt>,
    /// Only for a suggestion.
    pub suggested: Option<Suggested>,
    pub keys: Vec<KeyAsk>,
    pub minutes: Option<u16>,
    pub remote: Option<Remote>,
    /// Exact connection or actor a key grant is bound to.
    pub target: Option<serde_json::Value>,
}

/// What a past entry offers: nothing, because a decision is final, or the Vault for a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Receipt {
    None,
    Key,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Quiet {
    pub id: String,
    pub issue: String,
    pub from: String,
    pub at: String,
    pub q: String,
    pub text: String,
    /// What became of the answer in the session that waited for it.
    pub went: String,
    /// What a person can paste into that session, so that it reads exactly this answer.
    pub line: String,
    pub receipt: Receipt,
    /// When it was answered here. The server has no such card yet, or never will.
    pub made: Option<std::time::Instant>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lease {
    pub id: String,
    pub key: String,
    pub who: String,
    pub machine: String,
    pub min: i64,
    /// Every agent on the machine may use it.
    pub all: bool,
    pub remote: Option<Remote>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Collection {
    pub name: String,
    pub keys: Vec<(String, String)>,
    pub last: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    pub st: Option<St>,
    pub project: Option<String>,
    /// `Some(true)` is agents, `Some(false)` is people.
    pub agent: Option<bool>,
    pub label: Option<String>,
    pub draft: bool,
    pub high: bool,
}
impl Filter {
    pub fn is_empty(&self) -> bool {
        *self == Filter::default()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SavedView {
    pub board: bool,
    pub name: String,
    pub filter: Filter,
    pub caption: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fact {
    pub date: String,
    pub text: String,
    pub source: String,
    pub superseded: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub id: String,
    pub name: String,
    pub parent: Option<String>,
    pub editor: String,
    /// The exact Markdown. What nobody edits is saved back byte for byte.
    pub md: String,
    pub facts: Vec<Fact>,
    pub back: Vec<String>,
    pub remote: Option<Remote>,
}

impl Page {
    /// Names this page for good. Its address, `id`, changes when it moves, and another page can have
    /// the same one later. Pages of the demo have nothing but their address.
    pub fn key(&self) -> &str {
        self.remote.as_ref().map_or(&self.id, |r| &r.id)
    }
}

/// How far a contact is. The words are also the columns of the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stage {
    Lead,
    Talking,
    Offer,
    Won,
    Lost,
}
impl Stage {
    pub const ALL: [Stage; 5] = [
        Stage::Lead,
        Stage::Talking,
        Stage::Offer,
        Stage::Won,
        Stage::Lost,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Stage::Lead => "Lead",
            Stage::Talking => "Talking",
            Stage::Offer => "Offer",
            Stage::Won => "Won",
            Stage::Lost => "Lost",
        }
    }
    pub fn wire(self) -> &'static str {
        match self {
            Stage::Lead => "lead",
            Stage::Talking => "talking",
            Stage::Offer => "offer",
            Stage::Won => "won",
            Stage::Lost => "lost",
        }
    }
}

/// One entry in the timeline of a contact.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: String,
    pub rev: String,
    pub meeting: bool,
    pub at: String,
    pub text: String,
    pub with: Vec<String>,
    pub who: String,
}

/// Somebody a project talks to. The next step is an ordinary issue.
#[derive(Clone, Debug, PartialEq)]
pub struct Contact {
    pub id: String,
    pub project: String,
    pub name: String,
    pub company: String,
    pub email: String,
    pub phone: String,
    pub stage: Stage,
    pub owner: String,
    /// Who added it.
    pub creator: String,
    pub next: String,
    pub private: bool,
    /// Newest first.
    pub notes: Vec<Note>,
    /// Since the newest note, "3d".
    pub up: String,
    pub remote: Option<Remote>,
}

/// Every day is counted from `start`, the first of the month before this one.
#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    pub start: NaiveDate,
    pub today: i32,
}
impl Timeline {
    pub fn date(&self, day: i32) -> NaiveDate {
        self.start + chrono::Duration::days(day.into())
    }
}

/// The part of the roadmap that is in view, in days.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub from: f32,
    pub days: f32,
}
impl Span {
    /// Five months.
    pub const OPENS: Self = Self {
        from: 0.0,
        days: 151.0,
    };
    /// From one week to eight quarters. What stands at `at`, a share of the width, stays there.
    pub fn zoom(self, by: f32, at: f32) -> Self {
        let days = (self.days / by.max(0.1)).clamp(7.0, 731.0);
        let from = self.from + (self.days - days) * at;
        Self { from, days }
    }
    pub fn pan(self, days: f32) -> Self {
        let from = self.from + days;
        Self { from, ..self }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cycle {
    pub name: String,
    pub dates: String,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Db {
    /// You.
    pub me: String,
    pub who: Vec<Who>,
    pub projects: Vec<Project>,
    pub agents: Vec<Agent>,
    /// The window, its undo steps and the sync worker hold the same issue, page or contact until
    /// somebody writes to it.
    pub issues: Vec<Arc<Issue>>,
    pub inbox: Vec<Ask>,
    pub snoozed: Vec<Ask>,
    pub quiet: Vec<Quiet>,
    pub vault: Vec<Collection>,
    pub leases: Vec<Lease>,
    pub views: Vec<SavedView>,
    pub label_ids: HashMap<String, String>,
    pub pages: Vec<Arc<Page>>,
    pub contacts: Vec<Arc<Contact>>,
    pub timeline: Timeline,
    pub cycle: Option<Cycle>,
    pub earlier: Vec<Cycle>,
    /// Issues of the running cycle.
    pub in_cycle: HashSet<String>,
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
/// Sort key of a "Dec 27" date.
pub fn date_key(s: &str) -> (usize, u32) {
    let mut p = s.split_whitespace();
    let m = p
        .next()
        .and_then(|m| MONTHS.iter().position(|x| *x == m))
        .unwrap_or(0);
    (m, p.next().and_then(|d| d.parse().ok()).unwrap_or(0))
}

impl Db {
    pub fn empty() -> Self {
        Self {
            me: String::new(),
            who: vec![],
            projects: vec![],
            agents: vec![],
            issues: vec![],
            inbox: vec![],
            snoozed: vec![],
            quiet: vec![],
            vault: vec![],
            leases: vec![],
            views: vec![],
            label_ids: HashMap::new(),
            pages: vec![],
            contacts: vec![],
            timeline: Timeline {
                start: NaiveDate::default(),
                today: 0,
            },
            cycle: None,
            earlier: vec![],
            in_cycle: HashSet::new(),
        }
    }
    /// By its ID here or by the lasting one. Whatever outlives this picture of the workspace, such as
    /// a dialog, a menu or a draft on the disk, holds the lasting one: see [`Issue::lasting`].
    pub fn issue(&self, id: &str) -> Option<&Issue> {
        self.issues.iter().map(|i| &**i).find(|i| i.is(id))
    }
    pub fn issue_mut(&mut self, id: &str) -> Option<&mut Issue> {
        let mut all = self.issues.iter_mut();
        all.find(|i| i.is(id)).map(Arc::make_mut)
    }
    /// How a sentence names an issue.
    pub fn called(&self, id: &str) -> String {
        self.issue(id).map_or_else(|| id.into(), Issue::called)
    }
    pub fn project(&self, id: &str) -> Option<&Project> {
        let mut all = self.projects.iter();
        all.find(|p| p.id == id || is(p.remote.as_ref(), id))
    }
    /// The lasting IDs of an issue, a project and a person. One that is unknown stays as it is.
    pub fn lasting_issue(&self, id: &str) -> String {
        self.issue(id).map_or(id, Issue::lasting).into()
    }
    pub fn lasting_project(&self, id: &str) -> String {
        let p = self.project(id);
        p.map_or(id, |p| lasting(p.remote.as_ref(), &p.id)).into()
    }
    pub fn lasting_person(&self, id: &str) -> String {
        let w = self.person(id);
        w.map_or(id, |w| lasting(w.remote.as_ref(), &w.id)).into()
    }
    /// Whether it is you or an agent of yours.
    pub fn is_mine(&self, id: &str) -> bool {
        let boss = self.person(id).filter(|w| !w.human).map(|w| &*w.boss);
        !self.me.is_empty() && boss.unwrap_or(id) == self.me
    }
    /// Whether you look after a contact: its owner does, and without one whoever added it.
    pub fn keeps(&self, c: &Contact) -> bool {
        let who = if c.owner.is_empty() {
            &c.creator
        } else {
            &c.owner
        };
        self.is_mine(who)
    }
    pub fn agent(&self, id: &str) -> Option<&Agent> {
        self.agents.iter().find(|a| a.id == id)
    }
    pub fn agent_mut(&mut self, id: &str) -> Option<&mut Agent> {
        self.agents.iter_mut().find(|a| a.id == id)
    }
    pub fn person(&self, id: &str) -> Option<&Who> {
        let mut all = self.who.iter();
        all.find(|w| w.id == id || is(w.remote.as_ref(), id))
    }
    pub fn name<'a>(&'a self, id: &'a str) -> &'a str {
        self.person(id).map_or(id, |w| &w.name)
    }
    pub fn is_human(&self, id: &str) -> bool {
        self.person(id).is_some_and(|w| w.human)
    }
    pub fn page(&self, id: &str) -> Option<&Page> {
        self.pages.iter().map(|p| &**p).find(|p| p.id == id)
    }
    /// By what never changes about a page, see [`Page::key`].
    pub fn page_by(&self, key: &str) -> Option<&Page> {
        self.pages.iter().map(|p| &**p).find(|p| p.key() == key)
    }
    pub fn page_mut(&mut self, id: &str) -> Option<&mut Page> {
        let mut all = self.pages.iter_mut();
        all.find(|p| p.id == id).map(Arc::make_mut)
    }
    pub fn contact(&self, id: &str) -> Option<&Contact> {
        self.contacts.iter().map(|c| &**c).find(|c| c.id == id)
    }
    pub fn contact_mut(&mut self, id: &str) -> Option<&mut Contact> {
        let mut all = self.contacts.iter_mut();
        all.find(|c| c.id == id).map(Arc::make_mut)
    }
    /// The step that is still ahead. A finished one is history.
    pub fn next_step(&self, c: &Contact) -> Option<&Issue> {
        self.issue(&c.next).filter(|i| i.st != St::Done)
    }
    /// Open issues that block this one.
    pub fn blockers(&self, id: &str) -> Vec<&Issue> {
        self.issues
            .iter()
            .map(|b| &**b)
            .filter(|b| b.st != St::Done && b.blocks.iter().any(|x| x == id))
            .collect()
    }
    /// Done and total issues of a project, drafts not counted.
    pub fn progress(&self, project: &str) -> (usize, usize) {
        let mut p = (0, 0);
        for i in self
            .issues
            .iter()
            .filter(|i| i.project == project && !i.draft)
        {
            p.1 += 1;
            p.0 += usize::from(i.st == St::Done);
        }
        p
    }
    pub fn waiting(&self) -> impl Iterator<Item = &Agent> {
        self.agents
            .iter()
            .filter(|a| a.state == AgentState::Waiting)
    }
    pub fn working(&self) -> impl Iterator<Item = &Agent> {
        self.agents
            .iter()
            .filter(|a| a.state == AgentState::Working)
    }
    pub fn labels(&self) -> Vec<String> {
        let mut l: Vec<String> = self.issues.iter().flat_map(|i| i.labels.clone()).collect();
        l.sort();
        l.dedup();
        l
    }
    pub fn matches(&self, i: &Issue, f: &Filter) -> bool {
        f.st.is_none_or(|s| s == i.st)
            && f.project.as_ref().is_none_or(|p| *p == i.project)
            && f.agent.is_none_or(|a| a != self.is_human(&i.who))
            && f.label.as_ref().is_none_or(|l| i.labels.contains(l))
            && (!f.draft || i.draft)
            && (!f.high || i.prio >= 3)
    }

    /// Shown state from stored status, open questions and relations. First match wins, see
    /// DESIGN_SYSTEM §7. Runs after every change; linear in issues and edges.
    pub fn derive(&mut self) {
        let asked: HashSet<&str> = self
            .inbox
            .iter()
            .chain(&self.snoozed)
            .map(|a| a.issue.as_str())
            .filter(|s| !s.is_empty())
            .collect();
        let open = self.issues.iter().filter(|i| i.stored.plain() != St::Done);
        let blocked: HashSet<String> = open.flat_map(|i| i.blocks.iter().cloned()).collect();
        for i in &mut self.issues {
            let plain = i.stored.plain();
            let st = if plain == St::Done || i.draft {
                plain
            } else if asked.contains(i.id.as_str())
                || (i.stored == Stored::InReview && i.who == self.me)
            {
                St::Needs
            } else if i.unmet || blocked.contains(i.id.as_str()) {
                St::Blocked
            } else {
                plain
            };
            // Writing makes a row of its own, so only where something changes.
            if i.st != st {
                Arc::make_mut(i).st = st;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(list: Vec<Issue>) -> Db {
        let mut d = Db::empty();
        d.me = "leo".into();
        d.issues = list.into_iter().map(Arc::new).collect();
        d
    }

    #[test]
    fn derives_six_states_from_seven_statuses() {
        use Stored::*;
        for (stored, st) in [
            (Triage, St::Backlog),
            (Backlog, St::Backlog),
            (Todo, St::Todo),
            (InProgress, St::Working),
            (InReview, St::Working),
            (Done, St::Done),
            (Canceled, St::Done),
        ] {
            let mut d = db(vec![Issue::new("Z-1", "x", stored)]);
            d.derive();
            assert_eq!(d.issues[0].st, st, "{stored:?}");
        }
    }

    #[test]
    fn review_needs_the_reviewer() {
        let mut d = db(vec![Issue::new("Z-1", "x", Stored::InReview)]);
        Arc::make_mut(&mut d.issues[0]).who = "leo".into();
        d.derive();
        assert_eq!(d.issues[0].st, St::Needs);
    }

    #[test]
    fn a_blocker_stops_blocking_once_it_is_done() {
        let mut a = Issue::new("Z-1", "a", Stored::InProgress);
        a.blocks = vec!["Z-2".into()];
        let mut d = db(vec![a, Issue::new("Z-2", "b", Stored::Todo)]);
        d.derive();
        assert_eq!(d.issues[1].st, St::Blocked);
        Arc::make_mut(&mut d.issues[0]).stored = Stored::Done;
        d.derive();
        assert_eq!(d.issues[1].st, St::Todo);
    }
}
