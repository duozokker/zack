//! The normalized workspace the views read. Both the demo data and the live replica become a [`Db`].
use crate::state::lists::By;
use crate::table::{Marks, Past, Row, Table};
use crate::theme::Bead;
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use std::collections::{HashMap, HashSet};
pub use std::sync::Arc;
pub use zack_proto::Soon;
use zack_proto::card::{Base, Card, Offer};
use zack_proto::pick::Pick;
use zack_proto::runner::Halted;
use zack_proto::{LockState, phrase};

mod crm;
mod customer;
pub use crm::*;

/// The six states a person sees. Derived, never stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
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
            St::Needs => t!("model.needs_you"),
            St::Working => t!("model.working"),
            St::Blocked => t!("model.blocked"),
            St::Todo => t!("model.todo"),
            St::Backlog => t!("model.backlog"),
            St::Done => t!("model.done"),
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
    fn status(self) -> zack_proto::Status {
        use zack_proto::Status::*;
        match self {
            Stored::Triage => Triage,
            Stored::Backlog => Backlog,
            Stored::Todo => Todo,
            Stored::InProgress => InProgress,
            Stored::InReview => InReview,
            Stored::Done => Done,
            Stored::Canceled => Canceled,
        }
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
    /// The tool an agent was last at work in, as the server says. Empty where nobody said.
    pub client: String,
    /// Runs the workspace, so everybody's time and what it is worth is here.
    pub admin: bool,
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
    Closed,
    Draft,
    Open,
    Merged,
}
impl PrState {
    pub fn name(self) -> &'static str {
        match self {
            PrState::Closed => t!("github.closed_lower"),
            PrState::Draft => t!("model.draft_2"),
            PrState::Open => t!("model.open"),
            PrState::Merged => t!("model.merged"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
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
    /// Who wrote it down: a person or an agent. Empty until the server said it.
    pub creator: String,
    pub up: String,
    pub labels: Vec<String>,
    pub side: Side,
    /// It has a side of its own. A project cannot stop being a product as long as one has.
    pub sided: bool,
    pub pr: Option<(u32, PrState)>,
    pub pulls: Vec<zack_proto::PrLink>,
    pub subs: Vec<String>,
    pub blocks: Vec<String>,
    /// The issue this one says again. Empty means none.
    pub duplicate: String,
    /// Issues that belong together with this one, said on either side.
    pub relates: Vec<String>,
    pub due: Option<Due>,
    /// The day somebody means to start.
    pub planned: Option<Due>,
    /// `id` of the milestone and of the cycle, `id` of the issue above. Empty means none.
    pub milestone: String,
    pub cycle: String,
    pub parent: String,
    /// The day an unconfirmed backlog issue is canceled.
    pub expires: Option<Due>,
    pub desc: String,
    pub stand: Option<Stand>,
    pub draft: bool,
    /// A question was closed or a key declined, so the work cannot go on.
    pub unmet: bool,
    /// The server says an open issue blocks this. It also counts those we may not see.
    pub held: bool,
    pub act: Vec<Activity>,
    pub remote: Option<Remote>,
    /// Of a draft: the ID the issue has once somebody approves it.
    pub becomes: String,
    /// Only its owner and their agents see it.
    pub private: bool,
    /// Its place in the order set by hand. 0 means nobody moved it, see [`Issue::seat`].
    pub position: f64,
    /// Of a backlog issue: when it is archived unless somebody keeps it.
    pub ends: Option<NaiveDate>,
    /// The customers it is about, and what kind of work with them it is.
    pub about: Vec<RecordId>,
    pub task: Option<TaskKind>,
    /// `14:30` on the day it is due, or empty.
    pub due_time: String,
}
impl Issue {
    /// Takes a field away that belongs to the project it leaves.
    pub fn leave(&mut self, field: &str) {
        match field {
            "milestone" => self.milestone.clear(),
            "cycle" => self.cycle.clear(),
            "parent" => self.parent.clear(),
            "side" => (self.sided, self.side) = (false, Side::Product),
            _ => {}
        }
    }
    /// Sorts by the last change, newest first. The server says a time, the sample says "2h".
    pub fn quiet(&self) -> (u32, std::cmp::Reverse<&str>) {
        let up = self.up.trim();
        let unit = match up.chars().last() {
            Some('m') => 1,
            Some('h') => 60,
            Some('d') => 1440,
            Some('w') => 10080,
            _ => 0,
        };
        let n = up.trim_end_matches(|c: char| !c.is_ascii_digit()).parse();
        let age = n.unwrap_or(0) * unit;
        (age, std::cmp::Reverse(if age > 0 { "" } else { up }))
    }
    /// Where it stands in the order set by hand. Until somebody moves it, its number counts, so a new
    /// issue comes last.
    pub fn seat(&self) -> f64 {
        let number = || self.id.strip_prefix("Z-")?.parse().ok();
        match self.position {
            0.0 => number().unwrap_or(1e12),
            at => at,
        }
    }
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
            labels: vec![],
            side: Side::Product,
            sided: false,
            pr: None,
            pulls: vec![],
            subs: vec![],
            blocks: vec![],
            duplicate: String::new(),
            relates: vec![],
            due: None,
            planned: None,
            milestone: String::new(),
            cycle: String::new(),
            parent: String::new(),
            expires: None,
            desc: String::new(),
            stand: None,
            draft: false,
            unmet: false,
            held: false,
            act: vec![],
            remote: None,
            becomes: String::new(),
            private: false,
            position: 0.0,
            ends: None,
            about: vec![],
            task: None,
            due_time: String::new(),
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
            true => t!("model.draft"),
            false if self.unnumbered() => t!("model.new"),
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
    /// What a message calls one that was made just now: by its number where that is certain, and
    /// otherwise by what `kind` of thing it is.
    pub fn new_name(&self, kind: &str) -> String {
        match self.unnumbered() {
            true => kind.into(),
            false => self.number().into(),
        }
    }
    /// What it is called for good, on every device. A number comes later, and a draft becomes an
    /// issue. The sample knows only its own IDs.
    pub fn lasting(&self) -> &str {
        match &self.remote {
            _ if self.draft && !self.becomes.is_empty() => &self.becomes,
            r => lasting(r.as_ref(), &self.id),
        }
    }
    pub(crate) fn is(&self, id: &str) -> bool {
        self.id == id
            || is(self.remote.as_ref(), id)
            || self.draft && !id.is_empty() && self.becomes == id
    }
}
pub(crate) fn lasting<'a>(remote: Option<&'a Remote>, id: &'a str) -> &'a str {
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
            Health::On => t!("model.on_track"),
            Health::Risk => t!("model.at_risk"),
            Health::Off => t!("model.off_track"),
            Health::Unknown => t!("model.no_update"),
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
    pub to: Option<i32>,
    /// Milestones with a day, in order.
    pub ms: Vec<Milestone>,
    /// Milestones without a day yet.
    pub undated: Vec<Milestone>,
    /// As the server calls it: `firma`, `produkt` or `beratung`. [`tier`] has the word for it.
    pub tier: String,
    /// Somebody said when it starts. `from` is today otherwise.
    pub started: bool,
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
            to: None,
            ms: vec![],
            undated: vec![],
            tier: "firma".into(),
            started: false,
            remote: None,
        }
    }
    pub fn milestones(&self) -> impl Iterator<Item = &Milestone> {
        self.ms.iter().chain(&self.undated)
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub id: String,
    pub name: String,
    pub remote: Option<Remote>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentState {
    Working,
    Waiting,
    HandingOff,
    Idle,
    /// The server does not answer, so nobody here can say.
    Unknown,
}
impl AgentState {
    pub fn name(self) -> &'static str {
        match self {
            AgentState::Working => t!("model.working"),
            AgentState::Waiting => t!("model.waiting"),
            AgentState::HandingOff => t!("model.handing_off"),
            AgentState::Idle => t!("model.idle"),
            AgentState::Unknown => t!("model.no_answer"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub id: String,
    pub state: AgentState,
    /// Its account cannot work now. Read it with `account`, because a limit ends by itself.
    pub halted: Option<Halted>,
    pub on: String,
    pub machine: String,
    pub wake: String,
    pub access: String,
    /// Actor and connection a key can be granted to.
    pub target: Option<serde_json::Value>,
    /// The one of its sessions that this row stands for, to say something to it. None before the first.
    pub session: Option<String>,
    /// The last word of it. The computer under it sends signs of its own.
    pub heard: Option<chrono::DateTime<chrono::Utc>>,
    /// The thread of T3 Code it works in, for its own person.
    pub t3: Option<zack_proto::T3>,
    /// The newest thing it did or wrote on the issue it is on.
    pub moved: Option<chrono::DateTime<chrono::Utc>>,
    /// The last sign of its session. None where no session is known.
    pub seen: Option<chrono::DateTime<chrono::Utc>>,
}
/// So long the last sign of a session counts. The server goes by the same time.
pub const SIGN: chrono::TimeDelta = chrono::TimeDelta::seconds(90);
impl Agent {
    /// Its sign-in on that computer. None in the sample.
    pub fn connection(&self) -> Option<&str> {
        self.target.as_ref()?["connection"].as_str()
    }
    /// What the question before the end of this one goes by.
    pub fn ends(&self) -> String {
        format!("a:{}", self.connection().unwrap_or(&self.id))
    }
    /// "Limited until 14:20" or "Signed out", as long as that is so.
    pub fn account(&self, db: &Db) -> Option<String> {
        let halted = self.halted.filter(|h| h.holds(db.now()))?;
        Some(match halted {
            Halted::LimitedUntil(at) => t!("resume.limited_until", at = crate::sync::moment(at)),
            Halted::SignedOut => t!("resume.signed_out").into(),
        })
    }
    /// Why nothing happens there: its account, or "Quiet for 6 min" instead of "Working". That it is
    /// stuck would be a guess.
    pub fn quiet(&self, db: &Db) -> Option<String> {
        if let Some(account) = self.account(db) {
            return Some(account);
        }
        db.clock.0?;
        let min = (db.now() - self.heard?).num_minutes();
        let time = match min {
            ..5 => return None,
            5..60 => t!("model.min", min = min),
            _ => format!("{} h", min / 60),
        };
        (self.state == AgentState::Working).then(|| t!("model.quiet_for", time = time))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AskKind {
    Handoff,
    Single,
    Keys,
    Multi,
    /// Finished work to accept or send back.
    Review,
    /// A change that somebody suggests. It is approved or rejected, never answered in words.
    Proposal,
    /// Something to know that cannot be answered here.
    Notice,
    /// A comment names this person. It is read and put away, or answered on its issue.
    Mention,
    /// An issue that leaves the backlog soon: keep it or let it go.
    Backlog,
    /// Somebody tells whoever looks after this server about Zack. It can be answered, and nobody waits.
    Report(zack_proto::FeedbackKind),
    /// What became of a report of one's own.
    Reported,
}
impl AskKind {
    /// It only tells, so nothing is decided on its card.
    pub fn tells(self) -> bool {
        self.about_zack() || matches!(self, Self::Notice | Self::Mention)
    }
    /// It takes no words of one's own.
    pub fn mute(self) -> bool {
        use AskKind::*;
        matches!(self, Proposal | Notice | Mention | Backlog | Reported)
    }
    /// It is about Zack and not about the work.
    pub fn about_zack(self) -> bool {
        matches!(self, Self::Report(_) | Self::Reported)
    }
}
/// The kind of a project in words.
pub fn tier(k: &str) -> &str {
    match k {
        "firma" => t!("model.company"),
        "produkt" => t!("model.product"),
        "beratung" => t!("model.consulting"),
        k => k,
    }
}
/// What pressing an option does. The label is only what it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    /// Answers with this option. What that means depends on the kind of the question.
    Answer,
    Approve,
    Reject,
    /// Shows a change in full, or only what differs again.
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
            Offer::Approve => Opt::new(t!("actions.approve"), Does::Approve),
            Offer::ShowAll => Opt::new(t!("model.show_all"), Does::ShowAll),
            Offer::Never(_) => return self.unread(),
        };
        let mut all = vec![yes, Opt::new(t!("model.reject"), Does::Reject)];
        if all[0].does == Does::Approve && self.card.differs() {
            let whole = if self.full {
                t!("first-morning.show_only_what_changes")
            } else {
                t!("first-morning.show_the_whole_text")
            };
            all.push(Opt::new(whole, Does::ShowAll));
        }
        all
    }
    /// What is left where the card cannot show the change.
    pub fn unread(&self) -> Vec<Opt> {
        let mut left = vec![Opt::new(t!("model.reject"), Does::Reject)];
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
    /// What is sent, where the label says it in the language of this person.
    pub sends: Option<String>,
    pub note: String,
    pub on: bool,
    pub does: Does,
}
impl Opt {
    pub fn new(label: &str, does: Does) -> Self {
        Self {
            label: label.into(),
            sends: None,
            note: String::new(),
            on: false,
            does,
        }
    }
    pub fn answer(&self) -> &str {
        self.sends.as_ref().unwrap_or(&self.label)
    }
    pub fn browser() -> Self {
        Self::new(t!("model.open_in_the_browser"), Does::Open)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeyAsk {
    /// With its collection, since two keys can have the same name.
    pub name: String,
    /// Whether the agent receives it.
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
    /// How many of them, for a question with several answers.
    pub pick: Pick,
    /// Only for a suggestion.
    pub suggested: Option<Suggested>,
    /// What hangs on it, from whoever asks and from whoever answers.
    pub files: Vec<Hung>,
    pub keys: Vec<KeyAsk>,
    /// Facts of finished work: name, value, and whose word it is or where it leads.
    pub facts: Vec<(&'static str, String, String)>,
    pub minutes: Option<u16>,
    pub remote: Option<Remote>,
    /// Exact connection or actor a key grant is bound to.
    pub target: Option<serde_json::Value>,
}

impl Ask {
    /// Whether somebody stands still until this is answered.
    pub fn blocks(&self) -> bool {
        !self.kind.about_zack()
            && !matches!(
                self.kind,
                AskKind::Proposal | AskKind::Notice | AskKind::Backlog
            )
    }
}

/// A file on a question. The bytes are on the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hung {
    pub id: zack_proto::Id,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub by: String,
}
impl Hung {
    /// Whether the card shows it as it is. Everything else has a name to press.
    pub fn picture(&self) -> bool {
        const LARGE: u64 = 12 * 1024 * 1024;
        let kinds = ["image/png", "image/jpeg", "image/gif", "image/webp"];
        kinds.contains(&&*self.mime) && self.size <= LARGE
    }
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lease {
    pub id: String,
    pub key: String,
    pub who: String,
    pub machine: String,
    pub min: i64,
    /// The collection its keys are from.
    pub from: String,
    /// Its keys with their collections, "payments/TOKEN". Empty where `from` says it for all of them.
    pub refs: Vec<String>,
    /// The issue it was given for. Empty where nobody said, or where you may not know.
    pub issue: String,
    /// When it ends. Without one `min` is all there is to go by.
    pub until: Option<chrono::DateTime<chrono::Utc>>,
    /// The last time a key of it was read or used.
    pub used: Option<chrono::DateTime<chrono::Utc>>,
    /// The minutes it was given for, where the answer that gave it is known here.
    pub given: Option<i64>,
    pub remote: Option<Remote>,
}
impl Lease {
    /// Whole minutes left.
    pub fn left(&self, now: chrono::DateTime<chrono::Utc>) -> i64 {
        self.until
            .map_or(self.min, |t| (t - now).num_minutes().max(0))
    }
    pub fn open(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        self.until.map_or(self.min > 0, |t| t > now)
    }
    /// When it has a minute less, or ends.
    pub fn next(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Option<chrono::DateTime<chrono::Utc>> {
        let until = self.until.filter(|t| *t > now)?;
        Some(until - chrono::TimeDelta::minutes(self.left(now)))
    }
    /// Each key, after the name of the collection it is from. One that you do not see is left out.
    pub fn keys<'a>(&'a self, db: &'a Db) -> Vec<(&'a str, &'a str)> {
        if self.refs.is_empty() {
            return self.key.split(", ").map(|k| (&*self.from, k)).collect();
        }
        let refs = self.refs.iter().filter_map(|r| r.split_once('/'));
        refs.filter_map(|(slug, key)| Some((&*db.vault.iter().find(|c| c.is(slug))?.name, key)))
            .collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Collection {
    pub name: String,
    pub keys: Vec<(String, String)>,
    pub last: String,
    /// People and agents its rules name.
    pub open_to: Vec<String>,
}
impl Collection {
    /// Whether an address with this in front means a key from here.
    pub fn is(&self, slug: &str) -> bool {
        self.name.eq_ignore_ascii_case(slug)
    }
}
/// Work that went from one agent to another and is being done there.
#[derive(Clone, Debug, PartialEq)]
pub struct Handed {
    pub id: String,
    pub issue: String,
    pub from: String,
    pub to: String,
    /// When the receiver took it up.
    pub at: Option<chrono::DateTime<chrono::Utc>>,
    /// The last sign of the session that has it.
    pub seen: Option<chrono::DateTime<chrono::Utc>>,
}

/// What a list shows. The parts combine: an issue has to fit all of them. Inside one part any of
/// the named values is enough, only labels have to be there together.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Filter {
    pub st: Vec<St>,
    pub project: Vec<String>,
    pub who: Vec<String>,
    /// `Some(true)` is agents, `Some(false)` is people.
    pub agent: Option<bool>,
    pub label: Vec<String>,
    pub prio: Vec<u8>,
    pub milestone: Option<String>,
    pub cycle: Option<String>,
    pub due: Option<Soon>,
    pub private: bool,
    pub draft: bool,
    /// What somebody could start now, or the rest. An agent can ask for this and the next two.
    pub ready: Option<bool>,
    pub side: Option<Side>,
    pub parent: Option<String>,
    /// Whether it has a customer, and whether it is one of these firms and people.
    #[serde(default)]
    pub customer: Option<bool>,
    #[serde(default)]
    pub customers: Vec<String>,
    /// These customers instead of issues, for a list or a view that shows customers.
    #[serde(default)]
    pub list: Option<zack_proto::Customers>,
}
impl Filter {
    pub const HIGH: [u8; 2] = [4, 3];
    /// What somebody works on or could start. The server knows it by the stored status.
    pub const ACTIVE: [St; 4] = [St::Needs, St::Working, St::Blocked, St::Todo];

    pub fn is_empty(&self) -> bool {
        let all = zack_proto::Customers::default();
        *self == Filter::default()
            || self.list.as_ref() == Some(&all) && *self == Filter::customers(all)
    }
    /// The server cannot ask for a state that follows from questions and relations, unless it is
    /// about all active work.
    pub fn lasts(&self) -> bool {
        Self::ACTIVE.iter().all(|s| self.st.contains(s))
            || self.st.iter().all(|s| s.writes().is_some())
    }
}

/// How a list looks: on this device for the lists everybody has, and for everybody in a saved view.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub board: bool,
    pub group: By,
    /// Divides once more: rows across a board, groups inside the groups of a list.
    pub lanes: By,
    pub sort: By,
    /// Columns that stay shut, by [`Db::word`].
    pub hidden: Vec<String>,
    /// Sub-issues stand under the issue they belong to.
    pub nest: bool,
}
impl Default for Shape {
    fn default() -> Self {
        Self {
            board: false,
            group: By::Status,
            lanes: By::None,
            sort: By::Priority,
            hidden: vec![],
            nest: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedView {
    pub id: String,
    pub name: String,
    /// Name of its picture, one of [`crate::icons::VIEW`].
    pub icon: String,
    /// Only for whoever saved it.
    pub private: bool,
    pub owner: String,
    pub filter: Filter,
    pub shape: Shape,
    pub kept: Option<KeptView>,
    pub remote: Option<Remote>,
}
/// A view the way the server has it, and what was read from it. An agent can save more than the
/// window shows, such as a table. That stays as long as nobody changes it here.
#[derive(Clone, Debug, PartialEq)]
pub struct KeptView {
    pub filter: serde_json::Value,
    pub layout: serde_json::Value,
    pub display: serde_json::Value,
    pub read: (Filter, Shape),
}

#[derive(Clone, Debug, PartialEq)]
pub enum FactLink {
    Page(String),
    Issue(String),
    Project(String),
    Customer(RecordId),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fact {
    pub date: String,
    pub text: String,
    pub source: String,
    pub link: Option<FactLink>,
    pub quote: Option<String>,
    pub byline: String,
    pub superseded: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub id: String,
    pub name: String,
    /// Only its owner and their agents see it.
    pub private: bool,
    pub parent: Option<String>,
    /// Key of the page that a "part of" link puts this one below. Only the import makes such links, and
    /// nothing in Zack takes one back.
    pub part_of: Option<String>,
    pub editor: String,
    /// The exact Markdown. What nobody edits is saved back byte for byte.
    pub md: String,
    pub facts: Vec<Fact>,
    pub review: Option<zack_proto::PageReview>,
    pub back: Vec<String>,
    pub remote: Option<Remote>,
    /// The project it belongs to.
    pub project: Option<String>,
}

impl Page {
    /// Names this page for good. Its address, `id`, changes when it moves, and another page can have
    /// the same one later. Pages of the demo have nothing but their address.
    pub fn key(&self) -> &str {
        self.remote.as_ref().map_or(&self.id, |r| &r.id)
    }
    /// One of the pages that every agent gets when it starts, shown in a view of its own.
    pub fn house(&self) -> bool {
        zack_proto::House::reserved(&self.id)
    }
    /// Stands below `page` or is linked from it.
    pub(crate) fn names(&self, page: &str) -> bool {
        let up = self.parent.iter().chain(&self.part_of);
        up.chain(&self.back).any(|x| x == page)
    }
}

/// What a title is sorted by: no matter how it is written, Ä stands with A and ß is ss, as in a
/// dictionary.
fn sorts_as(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    for c in title.trim().to_lowercase().chars() {
        match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => out.push('a'),
            'ç' | 'ć' | 'č' => out.push('c'),
            'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => out.push('e'),
            'ì'..='ï' | 'ī' | 'į' => out.push('i'),
            'ñ' | 'ń' | 'ň' => out.push('n'),
            'ò'..='ö' | 'ø' | 'ō' | 'ő' => out.push('o'),
            'ś' | 'š' | 'ş' => out.push('s'),
            'ù'..='ü' | 'ū' | 'ů' | 'ű' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'ź' | 'ž' | 'ż' => out.push('z'),
            'ł' => out.push('l'),
            'ß' => out.push_str("ss"),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            // An accent that is a character of its own.
            '\u{300}'..='\u{36f}' => {}
            c => out.push(c),
        }
    }
    out
}

/// One thing somebody said about a project in another place. Its words are theirs.
#[derive(Clone, Debug, PartialEq)]
pub struct Heard {
    pub id: String,
    pub source: zack_proto::SourceOf,
    pub kind: zack_proto::SourceKind,
    /// Since then, "3d".
    pub at: String,
    pub author: String,
    pub title: String,
    pub link: Option<String>,
}

/// Time somebody worked. Without an end it runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Work {
    pub id: String,
    pub rev: String,
    pub who: String,
    /// Who wrote it down.
    pub author: String,
    /// The own work of an agent, which is nobody's time.
    pub agent: bool,
    pub project: String,
    /// Empty too where you may not see the issue.
    pub issue: String,
    pub note: String,
    pub start: DateTime<Utc>,
    pub end: Option<DateTime<Utc>>,
    /// The date on which it began, where that person was.
    pub day: NaiveDate,
    /// How far ahead of UTC it was there, at the start and at the end.
    pub offset: Option<FixedOffset>,
    pub end_offset: Option<FixedOffset>,
    /// Started with the timer. Those of one person do not overlap.
    pub timer: bool,
    /// It ended because the next one began.
    pub cut: bool,
    pub billable: bool,
    /// Cents an hour and the currency, for admins. It keeps the price it got when it was saved.
    pub rate: Option<(u32, String)>,
    /// The day is closed: settled, or handed in and waiting for that.
    pub locked: bool,
    pub settled: bool,
    /// It ended after its day was closed, so it is in no sum of that week.
    pub late: bool,
    /// It came over from version 1.
    pub old: bool,
    /// Something of it is only on this computer so far.
    pub unsent: bool,
    /// Nobody knows when it began, because the clock was ahead. It waits here for an answer.
    pub asks: bool,
}
impl Work {
    pub fn runs(&self) -> bool {
        self.end.is_none()
    }
    /// Whole minutes, so far if it runs.
    pub fn minutes(&self, now: DateTime<Utc>) -> i64 {
        phrase::between(self.start, self.end.unwrap_or(now))
    }
}
/// Days that are closed, of one person or of everybody.
#[derive(Clone, Debug, PartialEq)]
pub struct Closed {
    pub id: String,
    /// Nobody: they are closed for everybody.
    pub who: Option<String>,
    pub from: Option<NaiveDate>,
    pub until: NaiveDate,
    pub state: LockState,
    /// Why the week came back.
    pub note: String,
}
impl Closed {
    /// Whether it says anything about this day of this person.
    pub fn about(&self, who: &str, day: NaiveDate) -> bool {
        self.who.as_ref().is_none_or(|w| w == who)
            && day <= self.until
            && self.from.is_none_or(|from| day >= from)
    }
    pub fn holds(&self) -> bool {
        self.state != LockState::Returned
    }
}
/// What the hours of a project are worth.
#[derive(Clone, Debug, PartialEq)]
pub struct Worth {
    /// The lasting ID of the project.
    pub id: String,
    pub rev: String,
    pub billable: bool,
    /// Cents an hour. This and the budget only admins have.
    pub rate: Option<u32>,
    pub currency: String,
    /// In minutes.
    pub budget: Option<u32>,
}
impl Default for Worth {
    fn default() -> Self {
        Self {
            id: String::new(),
            rev: "0".into(),
            billable: false,
            rate: None,
            currency: "EUR".into(),
            budget: None,
        }
    }
}

/// One archived issue, or a project with what went along.
#[derive(Clone, Debug, PartialEq)]
pub struct Archived {
    pub project: Option<Project>,
    pub issues: Vec<Arc<Issue>>,
    pub contacts: Vec<Arc<Contact>>,
}
impl Row for Archived {
    fn id(&self) -> &str {
        match &self.project {
            Some(p) => lasting(p.remote.as_ref(), &p.id),
            None => self.issues.first().map_or("", |i| i.lasting()),
        }
    }
}
impl Archived {
    pub fn name(&self) -> &str {
        match &self.project {
            Some(p) => &p.name,
            None => self.issues.first().map_or("", |i| &i.title),
        }
    }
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
    /// From five days to ten years. What stands at `at`, a share of the width, stays there.
    pub fn zoom(self, by: f32, at: f32) -> Self {
        let days = (self.days / by.max(0.001)).clamp(5.0, 3653.0);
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
    pub id: String,
    /// Empty means the whole workspace.
    pub project: String,
    /// First and last day on the timeline.
    pub from: i32,
    pub to: i32,
    pub remote: Option<Remote>,
    pub name: String,
    pub dates: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Db {
    /// You.
    pub me: String,
    pub who: Table<Who>,
    pub projects: Table<Project>,
    pub agents: Table<Agent>,
    /// The window, its undo steps and the sync worker hold the same issue, page or contact until
    /// somebody writes to it.
    pub issues: Table<Arc<Issue>>,
    pub inbox: Table<Ask>,
    pub snoozed: Table<Ask>,
    /// Open questions that somebody else decides. Nothing here can be answered, it only says on the
    /// issue who is waited for.
    pub elsewhere: Table<Ask>,
    pub quiet: Table<Quiet>,
    pub vault: Table<Collection>,
    pub leases: Table<Lease>,
    pub handed: Vec<Handed>,
    /// Whether `leases` is what the server says now. It is asked only while somebody looks.
    pub leases_read: bool,
    pub views: Table<SavedView>,
    /// Every label by name, also one that no issue carries.
    pub labels: Table<Label>,
    /// The same by name. Filled by [`Db::derive`].
    pub label_ids: HashMap<String, String>,
    pub pages: Table<Arc<Page>>,
    pub contacts: Table<Arc<Contact>>,
    pub companies: Table<Arc<Rec<Company>>>,
    pub deals: Table<Arc<Rec<Deal>>>,
    /// What happened with customers, as far as it was written in Zack.
    pub notes: Table<Arc<Note>>,
    /// Pipelines, own fields and views in their order, also those that are put away.
    pub pipelines: Table<Rec<Pipeline>>,
    pub fields: Table<Rec<Field>>,
    /// One row, or none before the server said it.
    pub crm_settings: Table<Rec<CrmSettings>>,
    /// The archived ones. Only the archive shows them.
    pub customers_away: Table<Away>,
    pub looked: Looked,
    /// The server knows companies and deals.
    pub crm: bool,
    pub days: DaysOf,
    pub work: Table<Arc<Work>>,
    pub worth: Table<Worth>,
    pub closed: Table<Closed>,
    pub archived: Table<Archived>,
    pub timeline: Timeline,
    /// Every cycle, oldest first.
    pub cycles: Table<Cycle>,
    /// The running one. Filled by [`Db::derive`], and so is `in_cycle`.
    pub cycle: Option<Cycle>,
    /// Issues of the running cycle.
    pub in_cycle: HashSet<String>,
    pub clock: Clock,
    /// Parts of Zack that the team has turned off.
    pub off: Vec<zack_proto::parts::Part>,
    /// The server lacks the parts that came with 1.0.0.
    pub older: bool,
    /// Additions the server named on the last pull.
    pub additions: String,
}
/// What the server's clock said, and when. The one of this computer may be wrong. It is no part of
/// what the workspace says, so two workspaces never differ in it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clock(pub Option<(chrono::DateTime<chrono::Utc>, std::time::Instant)>);
impl Clock {
    /// Until the server has said one, this computer's.
    pub fn now(&self) -> chrono::DateTime<chrono::Utc> {
        let said = self.0.and_then(|(then, since)| {
            Some(then + chrono::TimeDelta::from_std(since.elapsed()).ok()?)
        });
        said.unwrap_or_else(chrono::Utc::now)
    }
}
impl PartialEq for Clock {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

macro_rules! named {
    ($($row:ident by $id:ident),*) => {
        $(impl Row for $row {
            fn id(&self) -> &str {
                &self.$id
            }
        })*
    };
}
named!(
    Who by id, Project by id, Agent by id, Issue by id, Ask by id, Quiet by id, Collection by name,
    Lease by id, SavedView by id, Page by id, Note by id, Label by id, Cycle by id, Work by id, Worth by id, Closed by id
);
impl Row for Away {
    fn id(&self) -> &str {
        &self.at.id
    }
}
/// The same step for every table of two workspaces.
macro_rules! tables {
    ($a:expr, $b:expr, |$t:ident, $old:ident| $step:expr) => {
        tables!(@ $a, $b, $t, $old, $step, who projects agents issues inbox snoozed elsewhere quiet vault
            leases views pages contacts companies deals customers_away notes pipelines fields crm_settings work
            worth archived labels cycles)
    };
    (@ $a:expr, $b:expr, $t:ident, $old:ident, $step:expr, $($table:ident)*) => {
        $({
            let ($t, $old) = (&mut $a.$table, &mut $b.$table);
            $step;
        })*
    };
}
/// What undo needs of the workspace before a change.
#[derive(Clone, Debug)]
pub struct Before {
    /// The rows the change touched, as they were. In a workspace of their own, so what must never
    /// come back can be taken out of them like out of the real one.
    pub rows: Db,
    /// One for each table.
    marks: Vec<Marks>,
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
    /// The time by the server's clock, or by the one of this computer before the server said it.
    pub fn now(&self) -> chrono::DateTime<chrono::Utc> {
        self.clock.now()
    }
    pub fn empty() -> Self {
        Self {
            me: String::new(),
            who: vec![].into(),
            projects: vec![].into(),
            agents: vec![].into(),
            issues: vec![].into(),
            inbox: vec![].into(),
            snoozed: vec![].into(),
            elsewhere: vec![].into(),
            quiet: vec![].into(),
            vault: vec![].into(),
            leases: vec![].into(),
            handed: vec![],
            leases_read: true,
            views: vec![].into(),
            labels: vec![].into(),
            label_ids: HashMap::new(),
            pages: vec![].into(),
            contacts: vec![].into(),
            companies: vec![].into(),
            deals: vec![].into(),
            notes: vec![].into(),
            pipelines: vec![].into(),
            fields: vec![].into(),
            crm_settings: vec![].into(),
            customers_away: vec![].into(),
            looked: Looked::default(),
            crm: false,
            days: DaysOf::default(),
            work: vec![].into(),
            worth: vec![].into(),
            closed: vec![].into(),
            archived: vec![].into(),
            timeline: Timeline {
                start: NaiveDate::default(),
                today: 0,
            },
            cycles: vec![].into(),
            cycle: None,
            in_cycle: HashSet::new(),
            clock: Clock::default(),
            off: vec![],
            older: false,
            additions: String::new(),
        }
    }
    /// Change rows and keep how they were. The timeline comes from the server alone, so no change
    /// touches it.
    pub fn changed(&mut self, f: impl FnOnce(&mut Self)) -> Before {
        let (mut rows, mut marks) = (Self::empty(), vec![]);
        tables!(self, rows, |t, _old| t.watch());
        f(self);
        tables!(self, rows, |t, old| {
            let past = t.past();
            *old = past.rows.into();
            marks.push(past.marks);
        });
        self.derive();
        Before { rows, marks }
    }
    /// Take that change back, and nothing else.
    pub fn rewind(&mut self, before: Before) {
        let (mut rows, mut marks) = (before.rows, before.marks.into_iter());
        tables!(self, rows, |t, old| t.rewind(Past {
            marks: marks.next().unwrap_or_default(),
            rows: std::mem::take(&mut **old),
        }));
        self.derive();
    }
    /// A day as something is due on it.
    pub fn due(&self, d: NaiveDate) -> Due {
        Due {
            label: d.format("%b %-d").to_string(),
            day: (d - self.timeline.start).num_days() as i32,
        }
    }
    /// By its ID here or by the lasting one. Whatever outlives this picture of the workspace, such as
    /// a dialog, a menu or a draft on the disk, holds the lasting one: see [`Issue::lasting`].
    pub fn issue(&self, id: &str) -> Option<&Issue> {
        self.issues.iter().map(|i| &**i).find(|i| i.is(id))
    }
    /// The questions about an issue that this person can answer now: the first one and how many. What
    /// is put off, finished work and a change to approve are none.
    pub fn questions(&self, issue: &str) -> Option<(&str, usize)> {
        let one = |a: &&Ask| {
            !issue.is_empty()
                && a.issue == issue
                && matches!(a.kind, AskKind::Single | AskKind::Multi)
        };
        let mut all = self.inbox.iter().filter(one);
        Some((&all.next()?.id, 1 + all.count()))
    }
    /// Everybody else that a question about this issue waits for, each once.
    pub fn waits_for(&self, issue: &str) -> Vec<&str> {
        let mut all: Vec<&str> = vec![];
        let on = |a: &&Ask| !issue.is_empty() && a.issue == issue;
        for a in self.elsewhere.iter().filter(on) {
            if !a.asked.is_empty() && !all.contains(&&*a.asked) {
                all.push(&a.asked);
            }
        }
        all.into_iter().map(|id| self.name(id)).collect()
    }
    /// Who else reads an answer to this. The card shows these words, and only then the answer may
    /// become a comment.
    pub fn readers(&self, a: &Ask) -> Option<String> {
        let i = self.issue(&a.issue).filter(|i| !i.private)?;
        matches!(a.kind, AskKind::Single | AskKind::Multi | AskKind::Review)
            .then(|| t!("model.readers", issue = i.id))
    }
    /// Many of them at once, in the order of `ids`. One look at each issue, not one for each ID.
    pub fn many<'a>(&'a self, ids: &[String]) -> Vec<Option<&'a Issue>> {
        if let [id] = ids {
            return vec![self.issue(id)];
        }
        let mut out = vec![None; ids.len()];
        let at: HashMap<&str, usize> = (ids.iter().enumerate()).map(|(n, id)| (&**id, n)).collect();
        for i in self.issues.iter() {
            let lasting = i.remote.as_ref().map(|r| &*r.id);
            let names = [Some(&*i.id), lasting, i.draft.then_some(&*i.becomes)];
            if let Some(n) = names.into_iter().flatten().find_map(|id| at.get(id)) {
                out[*n] = Some(&**i);
            }
        }
        out
    }
    pub fn issue_mut(&mut self, id: &str) -> Option<&mut Issue> {
        self.issues.row(|i| i.is(id)).map(Arc::make_mut)
    }
    /// How a sentence names an issue.
    pub fn called(&self, id: &str) -> String {
        self.issue(id).map_or_else(|| id.into(), Issue::called)
    }
    pub fn project(&self, id: &str) -> Option<&Project> {
        let mut all = self.projects.iter();
        all.find(|p| p.id == id || is(p.remote.as_ref(), id))
    }
    /// A milestone and the project it belongs to.
    pub fn milestone(&self, id: &str) -> Option<(&Project, &Milestone)> {
        let mut all = self.projects.iter();
        all.find_map(|p| Some((p, p.milestones().find(|m| !id.is_empty() && m.id == id)?)))
    }
    pub fn archive_issues(&mut self, which: impl Fn(&Issue) -> bool) {
        let gone: Vec<_> = self.issues.iter().filter(|i| which(i)).cloned().collect();
        self.issues.retain(|i| !which(i));
        self.archived.extend(gone.into_iter().map(|i| Archived {
            project: None,
            issues: vec![i],
            contacts: vec![],
        }));
    }
    pub fn archive_project(&mut self, id: &str) {
        let Some(n) = self.projects.iter().position(|p| p.id == id) else {
            return;
        };
        let (issues, contacts) = (self.issues.iter(), self.contacts.iter());
        self.archived.push(Archived {
            project: Some(self.projects[n].clone()),
            issues: issues.filter(|i| i.project == id).cloned().collect(),
            contacts: contacts.filter(|c| c.project == id).cloned().collect(),
        });
        self.projects.remove(n);
        self.issues.retain(|i| i.project != id);
        self.contacts.retain(|c| c.project != id);
    }
    pub fn bring_back(&mut self, id: &str) {
        if let Some(n) = self.archived.iter().position(|a| a.id() == id) {
            let back = self.archived.remove(n);
            self.projects.extend(back.project);
            self.issues.extend(back.issues);
            self.contacts.extend(back.contacts);
        }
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
        self.agents.row(|a| a.id == id)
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
    /// Page versions name their writer by actor ID, never by handle.
    pub(crate) fn page_author(&self, id: &str) -> String {
        match self.who.iter().find(|w| is(w.remote.as_ref(), id)) {
            Some(w) if w.human => w.name.clone(),
            Some(w) => t!("widgets.agent", name = w.name),
            None => t!("wiki.someone").into(),
        }
    }
    pub fn page(&self, id: &str) -> Option<&Page> {
        self.pages.iter().map(|p| &**p).find(|p| p.id == id)
    }
    /// By what never changes about a page, see [`Page::key`].
    pub fn page_by(&self, key: &str) -> Option<&Page> {
        self.pages.iter().map(|p| &**p).find(|p| p.key() == key)
    }
    /// Whether `page` is somewhere below `top`.
    pub fn stands_below(&self, page: &str, top: &str) -> bool {
        let up = |id: &str| self.page(id)?.parent.clone();
        let mut above = up(page);
        for _ in 0..self.pages.len() {
            match above {
                Some(p) if p == top => return true,
                Some(p) => above = up(&p),
                None => return false,
            }
        }
        false
    }
    /// The parent of every page. A page stands below the one its address names, because moving a page
    /// here changes its address. Without such a page it stands below the one it is part of. A link that
    /// would close a loop does not count, and a parent that is not here leaves the page at the top.
    fn parents(&self) -> Vec<Option<String>> {
        let list = &self.pages;
        let (mut ids, mut keys) = (HashMap::new(), HashMap::new());
        for (n, p) in list.iter().enumerate() {
            ids.insert(&*p.id, n);
            keys.insert(p.key(), n);
        }
        // An address is longer than the one of its parent, so these make no loop.
        let named = |p: &Arc<Page>| ids.get(p.id.rsplit_once('/')?.0).copied();
        let mut above: Vec<Option<usize>> = list.iter().map(named).collect();
        let part = |n: usize| keys.get(list[n].part_of.as_deref()?).copied();
        let mut linked: Vec<usize> = (0..list.len()).filter(|n| above[*n].is_none()).collect();
        // Which link of a loop is left out must be the same in every window.
        linked.sort_by_key(|n| list[*n].key());
        for n in linked {
            let to = part(n);
            let mut up = to;
            while let Some(x) = up.filter(|x| *x != n) {
                up = above[x];
            }
            if up.is_none() {
                above[n] = to;
            }
        }
        let id = |n: usize| list[n].id.clone();
        above.into_iter().map(|n| n.map(id)).collect()
    }
    /// Put every page below its parent, then sort.
    pub fn place_pages(&mut self) {
        let parents = self.parents();
        for (p, up) in self.pages.iter_mut().zip(parents) {
            if p.parent != up {
                Arc::make_mut(p).parent = up;
            }
        }
        self.sort_pages();
    }
    /// Every page right behind its parent, those with the same parent by title.
    pub fn sort_pages(&mut self) {
        let mut list: Vec<(String, Arc<Page>)> = self
            .pages
            .iter()
            .map(|p| (sorts_as(&p.name), p.clone()))
            .collect();
        list.sort_by(|a, b| (&a.0, &a.1.id).cmp(&(&b.0, &b.1.id)));
        let ids: HashSet<&str> = list.iter().map(|p| &*p.1.id).collect();
        let mut below: HashMap<Option<&str>, Vec<&str>> = HashMap::new();
        for (_, p) in list.iter().rev() {
            let parent = p.parent.as_deref().filter(|q| ids.contains(q));
            below.entry(parent).or_default().push(&p.id);
        }
        let mut place: HashMap<String, usize> = HashMap::new();
        let mut next = below.remove(&None::<&str>).unwrap_or_default();
        while let Some(id) = next.pop() {
            place.insert(id.into(), place.len());
            next.extend(below.remove(&Some(id)).unwrap_or_default());
        }
        let at = |p: &Arc<Page>| place.get(&p.id).copied().unwrap_or(usize::MAX);
        if !self.pages.is_sorted_by_key(at) {
            self.pages.sort_by_key(at);
        }
    }
    pub fn page_mut(&mut self, id: &str) -> Option<&mut Page> {
        self.pages.row(|p| p.id == id).map(Arc::make_mut)
    }
    pub fn work_mut(&mut self, id: &str) -> Option<&mut Work> {
        self.work.row(|w| w.id == id).map(Arc::make_mut)
    }
    /// The timer of this person.
    pub fn running(&self, who: &str) -> Option<&Work> {
        let mut all = self.work.iter().map(|w| &**w);
        all.find(|w| w.runs() && !w.agent && w.who == who)
    }
    /// What the hours of a project are worth, by any of its IDs.
    pub fn worth(&self, project: &str) -> Worth {
        let id = self.lasting_project(project);
        let found = self.worth.iter().find(|w| w.id == id).cloned();
        found.unwrap_or_else(|| Worth {
            id,
            ..Worth::default()
        })
    }
    /// What an hour of this project costs now, as far as you may know.
    pub fn price(&self, project: &str) -> Option<(u32, String)> {
        let worth = self.worth(project);
        Some((worth.rate?, worth.currency))
    }
    /// Whether everybody's time is here.
    pub fn is_admin(&self) -> bool {
        self.person(&self.me).is_some_and(|w| w.admin)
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
    /// Done and all issues of a cycle, drafts not counted.
    pub fn cycle_progress(&self, cycle: &str) -> (usize, usize) {
        let all = self.issues.iter().filter(|i| i.cycle == cycle && !i.draft);
        all.fold((0, 0), |(done, all), i| {
            (done + usize::from(i.st == St::Done), all + 1)
        })
    }
    /// Cycles that are over, the last one first.
    pub fn earlier(&self) -> Vec<&Cycle> {
        let over = self.cycles.iter().filter(|c| c.to < self.timeline.today);
        let mut over: Vec<_> = over.collect();
        over.sort_by_key(|c| std::cmp::Reverse(c.to));
        over
    }
    /// Agents that wait for an answer of this person.
    pub fn waiting(&self) -> impl Iterator<Item = &Agent> {
        self.agents
            .iter()
            .filter(|a| a.state == AgentState::Waiting && self.waits_for_me(a))
    }
    /// What somebody waits for stands first, what can wait below it. The rest keeps its order.
    pub fn arrange(&mut self, people: bool) {
        let human = |id: &str| self.person(id).is_some_and(|w| w.human);
        let place = |a: &Ask| (!a.blocks(), people && !human(&a.from));
        if self.inbox.is_sorted_by_key(place) {
            return;
        }
        let mut inbox = self.inbox.to_vec();
        inbox.sort_by_cached_key(place);
        *self.inbox = inbox;
    }
    /// Only what is in the Inbox can be answered. The rest waits for somebody else, or for later.
    pub fn waits_for_me(&self, a: &Agent) -> bool {
        // What only tells holds nobody up.
        let mut mine = self.inbox.iter().filter(|q| !q.kind.tells());
        let other = self.elsewhere.iter().any(|q| q.from == a.id);
        mine.any(|q| q.from == a.id || (!other && !a.on.is_empty() && q.issue == a.on))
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
        let any = |of: &[String], id: &String| of.is_empty() || of.contains(id);
        let same = |of: &Option<String>, id: &String| of.as_ref().is_none_or(|x| x == id);
        (f.st.is_empty() || f.st.contains(&i.st))
            && (f.prio.is_empty() || f.prio.contains(&i.prio))
            && any(&f.project, &i.project)
            && any(&f.who, &i.who)
            && same(&f.milestone, &i.milestone)
            && same(&f.cycle, &i.cycle)
            && f.agent.is_none_or(|a| a != self.is_human(&i.who))
            && f.label.iter().all(|l| i.labels.contains(l))
            && f.due.is_none_or(|soon| self.is_due(i, soon))
            && (!f.draft || i.draft)
            && (!f.private || i.private)
            && f.side.is_none_or(|side| i.sided && i.side == side)
            && same(&f.parent, &i.parent)
            && f.ready.is_none_or(|yes| yes == self.ready(i))
            && f.customer
                .is_none_or(|yes| yes == self.customer_of(i).is_some())
            && (f.customers.is_empty() || self.is_about(i, &f.customers))
    }
    /// Somebody could start it now, as the server says it: nothing blocks it and no open issue
    /// stands below it.
    fn ready(&self, i: &Issue) -> bool {
        let blocked = i.held || i.st == St::Blocked && !i.unmet;
        let open = |id: &String| {
            let sub = self.issue(id);
            sub.is_some_and(|x| x.stored.plain() != St::Done)
        };
        i.stored == Stored::Todo && !i.draft && !blocked && !i.subs.iter().any(open)
    }
    /// Open work whose day is over, or comes in the next seven.
    fn is_due(&self, i: &Issue, soon: Soon) -> bool {
        let day = i.due.as_ref().filter(|_| i.st != St::Done);
        day.is_some_and(|d| {
            let left = d.day - self.timeline.today;
            matches!((left, soon), (..0, Soon::Overdue) | (0..7, Soon::Week))
        })
    }

    /// Whether an open issue has to be done before this one.
    pub fn blocked(&self, i: &Issue) -> bool {
        let open = |b: &&Arc<Issue>| b.stored.plain() != St::Done;
        i.held
            || self
                .issues
                .iter()
                .filter(open)
                .any(|b| b.blocks.contains(&i.id))
    }
    /// Whether the server lets a person put it there. The rule is the server's own.
    pub fn takes(&self, i: &Issue, to: Stored) -> bool {
        let (from, to) = (i.stored.status(), to.status());
        !i.draft && zack_proto::fsm::issue::takes(from, to, self.blocked(i))
    }

    /// Shown state from stored status, open questions and relations. First match wins, see
    /// DESIGN_SYSTEM §7. Runs after every change; linear in issues and edges.
    pub fn derive(&mut self) {
        self.label_ids = self
            .labels
            .iter()
            .map(|l| (l.name.clone(), l.id.clone()))
            .collect();
        let today = self.timeline.today;
        let away = |p: &str| {
            let mut gone = self.archived.iter().filter_map(|a| a.project.as_ref());
            gone.any(|a| a.id == p)
        };
        let runs = |c: &&Cycle| c.from <= today && today <= c.to && !away(&c.project);
        // The one of the whole workspace comes before the one of a project.
        let running = self.cycles.iter().filter(runs);
        self.cycle = running.min_by_key(|c| !c.project.is_empty()).cloned();
        self.in_cycle = match &self.cycle {
            Some(c) => {
                let all = self.issues.iter().filter(|i| i.cycle == c.id);
                all.map(|i| i.id.clone()).collect()
            }
            None => HashSet::new(),
        };
        let asked: HashSet<&str> = self
            .inbox
            .iter()
            .chain(&self.snoozed)
            // Nothing waits for somebody who is only mentioned.
            .filter(|a| a.kind != AskKind::Mention)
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
            } else if i.unmet || i.held || blocked.contains(i.id.as_str()) {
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
    fn undo_keeps_only_what_a_change_touched() {
        let list = (0..5000).map(|n| Issue::new(&format!("Z-{n}"), "One of many", Stored::Todo));
        let mut d = db(list.collect());
        d.derive();
        let was = d.clone();
        let before = d.changed(|d| {
            d.issue_mut("Z-42").unwrap().prio = 1;
            d.issues
                .insert(0, Issue::new("Z-new", "New", Stored::Todo).into());
        });
        assert_ne!(d, was);
        assert_eq!(before.rows.issues.len(), 1);
        d.rewind(before);
        assert_eq!(d, was);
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
