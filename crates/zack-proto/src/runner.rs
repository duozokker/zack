//! What the server tells a computer about work that starts by itself. See docs/RUNNER.md.
use crate::{Id, Time};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What one computer may start, for the agent that is signed in there.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Work {
    /// This computer may start work at all.
    pub on: bool,
    /// This server knows how work goes from one computer to another.
    #[serde(default)]
    pub hands_over: bool,
    /// What may start now, the most urgent first.
    pub issues: Vec<Task>,
    /// The one the caller asked about, if it may still see it.
    pub known: Option<Known>,
    /// Of what the caller holds, the ones that somebody else has or should get.
    #[serde(default)]
    pub leaving: Vec<Leaving>,
    /// Issues that another agent wants to give to this one.
    #[serde(default)]
    pub offers: Vec<Offer>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Offer {
    pub id: Id,
    pub rev: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Leaving {
    pub id: Id,
    /// Which of its runs this is.
    pub run: Id,
    pub number: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub project: Option<Id>,
    /// Where a person allows it now. Without it nothing starts for it and no file leaves.
    pub folder: Option<String>,
    /// Somebody else is at it already.
    pub gone: bool,
    /// The one who should get it, if that is a person.
    pub person: Option<String>,
    /// Who decided it.
    pub by: Option<Id>,
}
/// What a computer says once when it gives a run away.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Left {
    pub issue: Id,
    pub run: Id,
    /// All its files, on the remote.
    pub commit: Option<String>,
    /// Its session wrote down where it stands.
    pub noted: bool,
    /// The server has all that was said until now.
    #[serde(default)]
    pub talk: bool,
}
/// The client of this claim is at work.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arrived {
    pub issue: Id,
    pub claim: String,
}
/// What the session of an agent has said and done so far on an issue.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Said {
    pub issue: Id,
    pub steps: Vec<crate::dto::Step>,
    /// How many keys were taken out of it.
    pub keys: u32,
}
/// Who worked on it before, and the files to go on with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Handed {
    pub from: String,
    /// Its notes are as new as its work.
    pub noted: bool,
    pub files: Option<Files>,
}
/// What was said and done on an issue before.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Talk {
    pub steps: i64,
    pub keys: i64,
    /// This agent may read it. Otherwise the person it came from was asked.
    pub open: bool,
    /// What was said after this is not in it.
    #[serde(default)]
    pub until: Option<Time>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Files {
    pub commit: String,
    pub by: String,
    pub at: Time,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub id: Id,
    pub number: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    pub rev: String,
    pub project: Id,
    /// Where a person allowed it.
    pub folder: String,
    #[serde(default)]
    pub handed: Option<Handed>,
    #[serde(default)]
    pub talk: Option<Talk>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Known {
    pub status: String,
    /// It belongs to this agent, and this computer was the last to begin it.
    pub mine: bool,
    /// How the computer called that.
    #[serde(default)]
    pub claim: Option<String>,
    /// Where a person allows it now, as long as computer and project may start work.
    pub folder: Option<String>,
    /// Somebody else changed what is to be done after this computer began it.
    pub changed: bool,
    /// This agent waits for an answer about it.
    pub asked: bool,
}
/// Why the account of an agent on one computer cannot work now. A free one has none of this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Halted {
    /// It has used up what it may use until then.
    LimitedUntil(Time),
    /// Its client needs a person who signs in.
    SignedOut,
}
impl Halted {
    /// The server may have said this a while ago.
    pub fn holds(self, now: Time) -> bool {
        !matches!(self, Self::LimitedUntil(at) if at <= now)
    }
}
/// A computer says how its account is, and about whose work that matters.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    /// None: it works again.
    #[serde(default)]
    pub halted: Option<Halted>,
    /// The issue that stopped with it.
    #[serde(default)]
    pub issue: Option<Id>,
    /// Ask the person what becomes of this session. The same id is the same card.
    #[serde(default)]
    pub ask: Option<Id>,
    /// That session belongs to another client than the one that starts work here. Then this is about
    /// the card alone, and the agent itself is as before.
    #[serde(default)]
    pub apart: bool,
    /// The program of that session, for the card.
    #[serde(default)]
    pub client: Option<String>,
}
/// What the server made of it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Paused {
    /// The person allowed that before, so the issue goes to another agent of theirs.
    #[serde(default)]
    pub passed: bool,
    /// The answer on the card with which the session goes on.
    #[serde(default)]
    pub go: Option<String>,
}
/// Where an agent is, before somebody gives it an issue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub agent: Id,
    pub state: Readiness,
    /// All computers for which this is true.
    pub computers: Vec<String>,
    /// It is there and its account cannot work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub halted: Option<Halted>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Readiness {
    /// It may and can take this issue now.
    Ready,
    /// It may, and has something else to finish first.
    Working,
    /// Its Zack is too old to go on with what another one began.
    Old,
    /// It is there, and nobody allowed it to start this by itself.
    ByHand,
    Offline,
}
impl Readiness {
    /// Its name in English. Whoever shows it looks up the words of the reader.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Working => "working",
            Self::Old => "Zack needs an update",
            Self::ByHand => "starts by hand",
            Self::Offline => "offline",
        }
    }
}
