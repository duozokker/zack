//! What the page Access shows: who may use what, and until when.
//!
//! The server collects it in `zack_server::access`, where every kind of thing adds its own. Whoever
//! draws it, the browser, the app or its map, goes by this and knows no kind of its own.
use crate::{Id, Level, PassKind, Time};
use serde::{Deserialize, Serialize};

/// A newer server may add fields. An app that is one version behind still has to read this.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Access {
    pub things: Vec<Thing>,
}
/// What kinds of things there are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Machine,
    Screen,
    Service,
    Shelf,
    Visit,
    /// The keys of one grant. It has one way, with its own ID.
    Key,
}
impl From<PassKind> for What {
    fn from(kind: PassKind) -> Self {
        match kind {
            PassKind::Machine => Self::Machine,
            PassKind::Screen => Self::Screen,
            PassKind::Service => Self::Service,
            PassKind::Shelf => Self::Shelf,
            PassKind::Visit => Self::Visit,
        }
    }
}
/// Something that somebody may use: a computer, a service, a folder, the screen of a visitor, keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thing {
    pub kind: What,
    pub id: Id,
    /// Keys stand here with their collections, "deploy/TOKEN, store/TOKEN".
    pub name: String,
    /// One line that says what it is.
    pub about: String,
    /// The computer it is, by the name that its agents have for it. Keys can be used on this one only.
    pub at: Option<String>,
    /// The keys among them that go to their service through Zack, and that nobody there sees.
    #[serde(default)]
    pub sealed: Vec<String>,
    pub state: Stands,
    /// Where on this server more can be decided about it.
    pub page: Option<String>,
    /// It can go as a whole. That is another question than who may use it.
    pub removable: bool,
    /// Who may use it. Nobody, when this is empty.
    pub ways: Vec<Way>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stands {
    On,
    Off,
    /// It lets nobody in.
    Closed,
    /// Somebody ended it here, and it has not said yet that it did so.
    Closing,
    Leaving,
    /// Somebody has to sign in there again first.
    SignIn,
    /// Nobody has come through yet, like a link that nobody opened.
    Waiting,
    /// Whoever reads this knows the name and nothing else. They may ask for it at most.
    Named,
}
/// That somebody may use a thing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Way {
    /// The pass. A way that is the thing itself has the ID of the thing.
    pub id: Id,
    pub to: Receiver,
    pub level: Level,
    /// Only this part of the thing.
    pub part: Option<String>,
    pub since: Time,
    /// `None` is until somebody ends it.
    pub until: Option<Time>,
    /// It ends with this issue, `Z-12`.
    pub issue: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue_key: Option<String>,
    pub used: Option<Time>,
    /// Whether whoever reads this may end it.
    pub ends: bool,
    /// Somebody ended it, and the computer has not said yet that it did so.
    #[serde(default)]
    pub ending: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Receiver {
    Everyone,
    Owners,
    Admins,
    Members,
    Person {
        id: Id,
        name: String,
        /// Every agent of theirs as well.
        agents: bool,
        /// Whoever reads this.
        me: bool,
    },
    /// All agents of whoever reads this, without that person.
    Agents,
    Agent {
        id: Id,
        name: String,
        of: String,
    },
}
/// One press. It only ever takes away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct End {
    pub kind: What,
    pub thing: Id,
    /// This way, or the whole thing.
    pub way: Option<Id>,
}

/// Whether the agent itself gets to see the keys of a grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reads {
    All,
    /// The rest goes to its service through Zack.
    Some,
    Nothing,
}

// The words, so that the browser and the app say the same.
impl Thing {
    /// What is true now, and what was only asked for.
    pub fn says(&self) -> &'static str {
        match (self.kind, self.state) {
            (What::Visit, Stands::On) => "Shows the screen now",
            (What::Visit, _) => "Waits for the customer",
            (What::Service | What::Shelf, Stands::On) => "Connected",
            (What::Key, _) => "Open",
            (_, Stands::On) => "On",
            (_, Stands::Off) => "Off",
            (_, Stands::Closed) => "Closed",
            (_, Stands::Closing) => "Closing",
            (_, Stands::Leaving) => "Being removed",
            (_, Stands::SignIn) => "Somebody has to sign in there again",
            (_, Stands::Waiting) => "Waits",
            (_, Stands::Named) => "",
        }
    }
    /// The name, where nobody here knows one as well.
    pub fn title(&self) -> &str {
        match self.name.as_str() {
            "" => "A customer",
            name => name,
        }
    }
    /// Whether a way still counts. A link that nobody opened is not open, and can be ended.
    pub fn open(&self, now: Time) -> impl Iterator<Item = &Way> {
        let left = move |way: &&Way| way.until.is_none_or(|at| at > now);
        self.ways.iter().filter(left)
    }
    pub fn reads(&self) -> Reads {
        match self.sealed.len() {
            0 => Reads::All,
            n if n < self.name.split(", ").count() => Reads::Some,
            _ => Reads::Nothing,
        }
    }
    /// What a way says that was ended and goes on until its computer hears of it.
    pub fn asked(&self) -> &'static str {
        match self.state {
            Stands::Closing => self.says(),
            _ => "Ending",
        }
    }
    /// It was there for this one use, which is over.
    pub fn over(&self, now: Time) -> bool {
        matches!(self.kind, What::Key | What::Visit) && self.open(now).next().is_none()
    }
    /// The way of all agents of its owner into a computer. It has no pass, so its ID comes from here.
    pub fn agents_way(computer: Id) -> Id {
        Id::from_u128(computer.as_u128() ^ 1)
    }
    /// How far somebody may go with it.
    pub fn may(&self, level: Level) -> &'static str {
        match (level, self.kind) {
            (Level::Ask, _) => "May ask",
            (Level::Look, _) => "May look",
            (Level::Work, What::Machine | What::Screen) => "May work there",
            (Level::Work, What::Key) => "May read it",
            (Level::Work, _) => "May change things",
        }
    }
}
impl Receiver {
    pub fn words(&self) -> String {
        match self {
            Self::Everyone => "Everyone here".into(),
            Self::Owners => "Owners".into(),
            Self::Admins => "Admins".into(),
            Self::Members => "Members".into(),
            Self::Person {
                me: true, agents, ..
            } => match agents {
                true => "You and your agents".into(),
                false => "You".into(),
            },
            Self::Person { name, agents, .. } => match agents {
                true => format!("{name} and their agents"),
                false => name.clone(),
            },
            Self::Agents => "Your agents".into(),
            Self::Agent { name, of, .. } => format!("{name}, agent of {of}"),
        }
    }
}
impl Access {
    /// Whether what this ends is open, and nobody ended it.
    pub fn holds(&self, end: &End) -> bool {
        let mut things = self.things.iter();
        let thing = things.find(|t| t.kind == end.kind && t.id == end.thing);
        thing.is_some_and(|t| match end.way {
            Some(way) => t.ways.iter().any(|w| w.id == way && !w.ending),
            None => t.state != Stands::Leaving,
        })
    }
    /// Takes away what the server has ended, until it says the rest itself.
    pub fn take(&mut self, end: &End) {
        let at = |t: &Thing| t.kind == end.kind && t.id == end.thing;
        let Some(n) = self.things.iter().position(at) else {
            return;
        };
        let thing = &mut self.things[n];
        match (end.way, end.kind) {
            (None, What::Machine) => {
                thing.state = Stands::Leaving;
                thing.removable = false;
                thing.ways.clear();
            }
            // The computer has to hear of it before it is over.
            (Some(way), What::Machine) if way == thing.id || way == Thing::agents_way(thing.id) => {
                if way == thing.id {
                    thing.state = Stands::Closing;
                }
                for w in thing.ways.iter_mut().filter(|w| w.id == way) {
                    (w.ending, w.ends) = (true, false);
                }
            }
            (None, _) | (_, What::Visit | What::Key) => drop(self.things.remove(n)),
            (Some(way), _) => thing.ways.retain(|w| w.id != way),
        }
    }
}
