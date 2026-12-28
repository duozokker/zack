//! The normalized workspace the views read. Both the demo data and the live replica become a [`Db`].
use crate::theme::Bead;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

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
    /// Who wrote it down: a person or an agent.
    pub creator: String,
    /// Last change as shown, "2d", and in unix seconds.
    pub up: String,
    pub changed: i64,
    pub labels: Vec<String>,
    pub side: Side,
    /// The issue has a side of its own. A project cannot stop being a product as long as one has.
    pub sided: bool,
    pub pr: Option<(u32, PrState)>,
    pub subs: Vec<String>,
    pub blocks: Vec<String>,
    /// `id` of the issue this one says again. Empty means none.
    pub duplicate: String,
    pub due: Option<Due>,
    /// The day somebody means to work on it.
    pub planned: Option<Due>,
    /// `id` of the milestone and of the cycle, `id` of the issue above. Empty means none.
    pub milestone: String,
    pub cycle: String,
    pub parent: String,
    /// Only you and your agents see it.
    pub private: bool,
    /// An unconfirmed draft of an agent goes away on this day.
    pub expires: Option<Due>,
    /// Order set by hand inside one priority.
    pub position: f64,
    pub desc: String,
    pub stand: Option<Stand>,
    pub draft: bool,
    /// A question was closed or a key declined, so the work cannot go on.
    pub unmet: bool,
    pub act: Vec<Activity>,
    pub remote: Option<Remote>,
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
            creator: String::new(),
            up: String::new(),
            changed: 0,
            labels: vec![],
            side: Side::Product,
            sided: false,
            pr: None,
            subs: vec![],
            blocks: vec![],
            duplicate: String::new(),
            due: None,
            planned: None,
            milestone: String::new(),
            cycle: String::new(),
            parent: String::new(),
            private: false,
            expires: None,
            position: 0.0,
            desc: String::new(),
            stand: None,
            draft: false,
            unmet: false,
            act: vec![],
            remote: None,
        }
    }
    pub fn canceled(&self) -> bool {
        self.stored == Stored::Canceled
    }
    /// What stands where the number goes.
    pub fn number(&self) -> &str {
        if self.draft { "Draft" } else { &self.id }
    }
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
    pub id: String,
    pub name: String,
    pub date: String,
    pub day: i32,
    pub remote: Option<Remote>,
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
    /// Zero means no target date.
    pub to: i32,
    /// Milestones with a day, in order.
    pub ms: Vec<Milestone>,
    /// Milestones without a day yet.
    pub undated: Vec<Milestone>,
    /// Wire word: `firma`, `produkt` or `beratung`.
    pub tier: String,
    pub side: Option<Side>,
    /// First day, empty when nobody set one.
    pub start: String,
    pub archived: bool,
    /// Stepped aside by itself, because nothing happened in it.
    pub quiet: bool,
    /// The day it did, "Dec 12". Empty for any other project.
    pub quiet_since: String,
    pub remote: Option<Remote>,
}
impl Project {
    pub fn new(id: &str, name: &str, bead: Bead) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            bead,
            health: Health::Unknown,
            lead: String::new(),
            target: String::new(),
            goal: String::new(),
            product: false,
            from: 0,
            to: 0,
            ms: vec![],
            undated: vec![],
            tier: "firma".into(),
            side: None,
            start: String::new(),
            archived: false,
            quiet: false,
            quiet_since: String::new(),
            remote: None,
        }
    }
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
}

#[derive(Clone, Debug, PartialEq)]
pub struct Opt {
    pub label: String,
    pub note: String,
    pub on: bool,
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
    pub keys: Vec<KeyAsk>,
    pub minutes: Option<u16>,
    pub remote: Option<Remote>,
    /// Exact connection or actor a key grant is bound to.
    pub target: Option<serde_json::Value>,
}

/// What a past entry offers: nothing, Undo, or the Vault because key changes have no undo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Receipt {
    None,
    Undo,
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
    pub receipt: Receipt,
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
    /// `id` of a person or agent, of a milestone, of a cycle.
    pub who: Option<String>,
    pub milestone: Option<String>,
    pub cycle: Option<String>,
    /// Only what others do not see.
    pub private: bool,
}
impl Filter {
    pub fn is_empty(&self) -> bool {
        *self == Filter::default()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub id: String,
    pub name: String,
    pub remote: Option<Remote>,
}

/// Names one state of the data, so what was computed from it can be kept until it changes. An undo
/// brings the old stamp back with the old data. Two workspaces with the same content are equal.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stamp(pub u64);
impl Stamp {
    fn next() -> Self {
        static LAST: AtomicU64 = AtomicU64::new(0);
        Self(LAST.fetch_add(1, Ordering::Relaxed) + 1)
    }
}
impl PartialEq for Stamp {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SavedView {
    pub id: String,
    pub private: bool,
    /// You made it, so you say who sees it.
    pub mine: bool,
    pub remote: Option<Remote>,
    pub board: bool,
    pub name: String,
    pub filter: Filter,
    pub caption: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    P(String),
    H(String),
    Ul(Vec<String>),
    Issues(Vec<String>),
    Mermaid(String),
}
impl Block {
    /// Editable Markdown source of the block.
    pub fn source(&self) -> String {
        match self {
            Block::P(s) | Block::H(s) | Block::Mermaid(s) => s.clone(),
            Block::Ul(l) | Block::Issues(l) => l.join("\n"),
        }
    }
    pub fn set_source(&mut self, s: &str) {
        match self {
            Block::P(x) => *x = s.trim_end().to_string(),
            Block::H(x) => *x = s.trim().to_string(),
            Block::Mermaid(x) => *x = s.to_string(),
            Block::Ul(l) | Block::Issues(l) => {
                *l = s
                    .lines()
                    .map(|x| x.trim().to_string())
                    .filter(|x| !x.is_empty())
                    .collect();
            }
        }
    }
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
    pub body: Vec<Block>,
    pub facts: Vec<Fact>,
    pub back: Vec<String>,
    pub remote: Option<Remote>,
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

/// The visible window of the roadmap, in days from its first month.
#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    pub months: Vec<(String, i32)>,
    pub span: i32,
    pub today: i32,
    pub today_label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cycle {
    pub id: String,
    /// Empty means the whole workspace.
    pub project: String,
    /// First and last day on the timeline.
    pub from: i32,
    pub to: i32,
    pub remote: Option<Remote>,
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
    pub issues: Vec<Issue>,
    pub inbox: Vec<Ask>,
    pub snoozed: Vec<Ask>,
    pub quiet: Vec<Quiet>,
    pub vault: Vec<Collection>,
    pub leases: Vec<Lease>,
    pub views: Vec<SavedView>,
    /// Every label by name, also one no issue carries.
    pub labels: Vec<Label>,
    pub label_ids: HashMap<String, String>,
    pub pages: Vec<Page>,
    pub contacts: Vec<Contact>,
    pub timeline: Timeline,
    /// Every cycle, oldest first.
    pub cycles: Vec<Cycle>,
    /// The running one.
    pub cycle: Option<Cycle>,
    pub earlier: Vec<Cycle>,
    /// Issues of the running cycle.
    pub in_cycle: HashSet<String>,
    /// New after every [`Db::derive`].
    pub stamp: Stamp,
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
            labels: vec![],
            label_ids: HashMap::new(),
            pages: vec![],
            contacts: vec![],
            timeline: Timeline {
                months: vec![],
                span: 151,
                today: 0,
                today_label: String::new(),
            },
            cycles: vec![],
            cycle: None,
            earlier: vec![],
            in_cycle: HashSet::new(),
            stamp: Stamp::default(),
        }
    }
    pub fn issue(&self, id: &str) -> Option<&Issue> {
        self.issues.iter().find(|i| i.id == id)
    }
    pub fn issue_mut(&mut self, id: &str) -> Option<&mut Issue> {
        self.issues.iter_mut().find(|i| i.id == id)
    }
    pub fn project(&self, id: &str) -> Option<&Project> {
        self.projects.iter().find(|p| p.id == id)
    }
    /// The projects people work in. An archived one stays in `projects`, so its issues keep a name.
    pub fn active(&self) -> impl DoubleEndedIterator<Item = &Project> {
        self.projects.iter().filter(|p| !p.archived)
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
        self.who.iter().find(|w| w.id == id)
    }
    pub fn name<'a>(&'a self, id: &'a str) -> &'a str {
        self.person(id).map_or(id, |w| &w.name)
    }
    pub fn is_human(&self, id: &str) -> bool {
        self.person(id).is_some_and(|w| w.human)
    }
    pub fn page(&self, id: &str) -> Option<&Page> {
        self.pages.iter().find(|p| p.id == id)
    }
    pub fn page_mut(&mut self, id: &str) -> Option<&mut Page> {
        self.pages.iter_mut().find(|p| p.id == id)
    }
    pub fn contact(&self, id: &str) -> Option<&Contact> {
        self.contacts.iter().find(|c| c.id == id)
    }
    pub fn contact_mut(&mut self, id: &str) -> Option<&mut Contact> {
        self.contacts.iter_mut().find(|c| c.id == id)
    }
    /// The step that is still ahead. A finished one is history.
    pub fn next_step(&self, c: &Contact) -> Option<&Issue> {
        self.issue(&c.next).filter(|i| i.st != St::Done)
    }
    /// Open issues that block this one.
    pub fn blockers(&self, id: &str) -> Vec<&Issue> {
        self.issues
            .iter()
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
    /// The names some issue carries.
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
            && f.who.as_ref().is_none_or(|w| *w == i.who)
            && f.milestone.as_ref().is_none_or(|m| *m == i.milestone)
            && f.cycle.as_ref().is_none_or(|c| *c == i.cycle)
            && (!f.private || i.private)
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
        let closed: HashMap<&str, bool> = self
            .issues
            .iter()
            .map(|i| (i.id.as_str(), i.stored.plain() == St::Done))
            .collect();
        let mut blocked: HashSet<&str> = HashSet::new();
        for i in self.issues.iter().filter(|i| !closed[i.id.as_str()]) {
            blocked.extend(i.blocks.iter().map(String::as_str));
        }
        let next: Vec<St> = self
            .issues
            .iter()
            .map(|i| {
                let plain = i.stored.plain();
                if plain == St::Done || i.draft {
                    plain
                } else if asked.contains(i.id.as_str())
                    || (i.stored == Stored::InReview && i.who == self.me)
                {
                    St::Needs
                } else if i.unmet || blocked.contains(i.id.as_str()) {
                    St::Blocked
                } else {
                    plain
                }
            })
            .collect();
        for (i, st) in self.issues.iter_mut().zip(next) {
            i.st = st;
        }
        self.stamp = Stamp::next();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(list: Vec<Issue>) -> Db {
        let mut d = Db::empty();
        d.me = "leo".into();
        d.issues = list;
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
        d.issues[0].who = "leo".into();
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
        d.issues[0].stored = Stored::Done;
        d.derive();
        assert_eq!(d.issues[1].st, St::Todo);
    }
}
