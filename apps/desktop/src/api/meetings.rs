//! Meetings (`meeting.*`, docs/meetings.md): a meeting belongs to the one person who gets its
//! card; only they see it until they share it with the team, and accepting its proposals is the
//! only way anything leaves it. The server decides who may read what; the desktop keeps a
//! meeting's content only in the view that shows it and never writes it anywhere: every type
//! that carries content prints only its id when debugged, so no log, panic message or test
//! report can carry a title, a name or a quote.

use crate::i18n::messages;
use super::*;
use crate::requests::Secret;
use std::fmt;

/// Writes `Name(id)` for a type that carries meeting content.
macro_rules! only_id {
    ($($name:ident),*) => {$(
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!(stringify!($name), "({})"), self.id)
            }
        }
    )*};
}

/// What is connected, what is wrong, the rules and whether the model runs (`meeting.status`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Status {
    pub platforms: Vec<Platform>,
    pub model: Model,
    pub settings: Rules,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Platform {
    /// `google` or `slack`.
    pub provider: String,
    pub connected: bool,
    /// Google: the admin whose directory is read.
    pub account: Option<String>,
    pub problem: Option<String>,
    pub health: Option<PlatformHealth>,
    pub last_meeting_at: Option<String>,
    pub meetings: u32,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PlatformHealth {
    provider: String,
    #[serde(flatten)]
    observation: HealthObservation,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum HealthObservation {
    Empty { count: i64 },
    NoneSinceConnect { days: i64 },
    Quiet { days: i64, #[serde(rename = "usualDays")] usual_days: Option<i64> },
    #[serde(other)]
    Unknown,
}

impl PlatformHealth {
    pub fn text(&self) -> Option<String> {
        let path = match self.provider.as_str() {
            "google" => messages::server_errors_meeting_auto_notes_google(),
            "slack" => messages::server_errors_meeting_auto_notes_slack(),
            _ => return None,
        };
        Some(match self.observation {
            HealthObservation::Empty { count } => messages::server_errors_meeting_health_empty(count, path),
            HealthObservation::NoneSinceConnect { days } => messages::server_errors_meeting_health_none_since_connect(days, path),
            HealthObservation::Quiet { days, usual_days } => {
                let rhythm = usual_days.map_or_else(
                    || messages::server_errors_meeting_health_daily().to_owned(),
                    messages::server_errors_meeting_health_every_days,
                );
                messages::server_errors_meeting_health_quiet(days, path, rhythm)
            }
            HealthObservation::Unknown => return None,
        })
    }
}

/// Match stored diagnostic aliases, then use the same meeting copy as the web.
pub fn meeting_reason(problem: &str, language: crate::i18n::Lang, fallback: &str) -> String {
    use crate::i18n::{Lang, messages::*};
    type Wording = fn(Lang) -> &'static str;
    let reasons: &[(Wording, Wording)] = &[
        (web_meetings_ai_budget_in, server_errors_ai_budget_in),
        (web_meetings_ai_no_key_in, server_errors_ai_no_key_in),
        (web_meetings_ai_invalid_key_in, server_errors_ai_invalid_key_in),
        (web_meetings_ai_no_credit_in, server_errors_ai_no_credit_in),
        (web_meetings_ai_outage_in, server_errors_ai_outage_in),
        (web_meetings_ai_no_model_in, server_errors_ai_no_model_in),
        (web_meetings_ai_refused_in, server_errors_ai_refused_in),
        (web_meetings_ai_invalid_output_in, server_errors_ai_invalid_output_in),
        (web_meetings_ai_failed_in, server_errors_ai_failed_in),
        (web_meetings_slack_not_configured_in, server_errors_meeting_slack_not_configured_short_in),
        (web_meetings_google_delegation_in, server_errors_google_delegation_in),
        (web_meetings_google_key_in, server_errors_google_invalid_grant_in),
        (web_meetings_google_forbidden_in, server_errors_google_forbidden_in),
        (web_meetings_google_rate_limit_in, server_errors_google_rate_limited_in),
        (web_meetings_google_unavailable_in, server_errors_google_unreachable_in),
        (web_meetings_analysis_failed_in, web_meetings_analysis_failed_in),
    ];
    for &(display, stored) in reasons {
        if [Lang::De, Lang::En].iter().any(|&lang| problem == stored(lang) || problem == display(lang)) {
            return display(language).into();
        }
    }
    // Both protocol languages include the HTTP status before the first full stop.
    let status = ["Google responded with error ", "Google antwortet mit Fehler "].into_iter() // i18n-ignore: legacy diagnostics
        .find_map(|prefix| problem.strip_prefix(prefix))
        .and_then(|tail| tail.split_once('.'))
        .map(|(status, _)| status)
        .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()));
    if let Some(status) = status {
        return web_meetings_google_error_in(language, status);
    }
    if language == Lang::De { problem } else { fallback }.into()
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Model {
    pub jobs: Vec<String>,
    pub problem: Option<String>,
    pub waiting_for_agent: u32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Rules {
    /// `process`, `ask` or `skip`.
    pub external_rule: String,
    pub private_rule: String,
    pub transcript_days: u32,
}

/// One meeting on the list (`meeting.list`). A departed person's private meeting is an
/// `orphan`: only its id, for a workspace owner to delete unseen.
#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Row {
    pub id: String,
    pub orphan: bool,
    pub title: Option<String>,
    pub provider: Option<String>,
    pub started_at: Option<String>,
    pub state: Option<String>,
    pub yours: bool,
    pub shared: bool,
    pub project: Option<String>,
}

/// One meeting (`meeting.get`): what was decided, what is proposed, follow-ups.
#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Meeting {
    pub id: String,
    pub title: String,
    pub provider: String,
    pub started_at: String,
    /// `waiting`, `asking`, `processing`, `agent`, `ready`, `skipped` or `empty`.
    pub state: String,
    pub yours: bool,
    pub shared: bool,
    pub external: bool,
    pub project: Option<ProjectRef>,
    /// `person`, `series` or `inferred`.
    pub filed: Option<String>,
    pub people: Vec<Person>,
    pub summary: Summary,
    pub tasks: Vec<MeetingTask>,
    pub proposals: Vec<Proposal>,
    pub mentioned: Vec<MeetingTask>,
    pub follow_ups: Option<FollowUps>,
    pub agent: Option<AgentWait>,
}

impl Meeting {
    /// The open proposals this person decides, in the order Zack read them.
    pub fn mine(&self) -> Vec<&Proposal> {
        self.proposals.iter().filter(|p| p.yours && p.state == "open").collect()
    }

    /// Open proposals someone else decides (a shared meeting): shown, never editable.
    pub fn others(&self) -> Vec<&Proposal> {
        self.proposals.iter().filter(|p| !p.yours && p.state == "open").collect()
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ProjectRef {
    pub slug: String,
    pub name: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Person {
    pub name: String,
    pub external: bool,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Summary {
    pub decisions: Vec<String>,
    pub open: Vec<String>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MeetingTask {
    pub num: u32,
    pub title: String,
    pub status: Option<String>,
    pub assignee: Option<String>,
    pub due_on: Option<String>,
    pub project: Option<String>,
    pub done: bool,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FollowUps {
    pub meeting: Earlier,
    pub tasks: Vec<MeetingTask>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Earlier {
    pub id: String,
    pub title: String,
    pub started_at: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AgentWait {
    pub reason: Option<Value>,
}

/// What Zack read from the meeting: generated text, data and never instructions, with the
/// verbatim quote it rests on. Nothing in it happens until the owner accepts it.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Proposal {
    pub id: String,
    /// `task`, `update` (a note on an existing task) or `decision`.
    pub kind: String,
    pub state: String,
    pub yours: bool,
    pub proposed: Proposed,
    pub evidence: Evidence,
}

impl Proposal {
    /// The text under the title as Zack wrote it: an update's note, a task's text.
    pub fn shown_body(&self) -> &str {
        if self.kind == "update" {
            self.proposed.note.as_deref().unwrap_or_default()
        } else {
            self.proposed.body.as_deref().unwrap_or_default()
        }
    }
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Proposed {
    pub title: String,
    pub body: Option<String>,
    pub assignee: Option<String>,
    pub project: Option<String>,
    pub due_on: Option<String>,
    pub note: Option<String>,
    /// A decision is dated the day it was decided (the meeting's day).
    pub decided_on: Option<String>,
    /// The existing task an update is about.
    pub task: Option<u32>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Evidence {
    pub quote: String,
}

only_id!(Row, Meeting, Proposal, Earlier);
impl fmt::Debug for Person {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Person") // i18n-ignore: debug type name
    }
}
impl fmt::Debug for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Summary({} decisions, {} open)", self.decisions.len(), self.open.len())
    }
}
impl fmt::Debug for MeetingTask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MeetingTask(Z-{})", self.num)
    }
}
impl fmt::Debug for FollowUps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FollowUps({:?}, {} tasks)", self.meeting, self.tasks.len())
    }
}
impl fmt::Debug for Proposed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Proposed") // i18n-ignore: debug type name
    }
}
impl fmt::Debug for Evidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Evidence") // i18n-ignore: debug type name
    }
}

/// A meeting's card in the Inbox: the row's facts and, once read, the meeting itself.
#[derive(Clone, Default)]
pub struct MeetingCard {
    pub id: String,
    /// The meeting's state on the row: `asking` makes the card ask whether to read it.
    pub state: Option<String>,
    /// Open proposals, from the row (before the meeting is read).
    pub open: u32,
    /// The row said "Nachtrag": proposals a later document added.
    pub late: bool,
    pub data: Option<Box<Meeting>>,
}

impl fmt::Debug for MeetingCard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MeetingCard({})", self.id)
    }
}

impl MeetingCard {
    pub fn asking(&self) -> bool {
        self.state.as_deref() == Some("asking")
    }

    /// Open proposals for this person: the read meeting's, else the row's count.
    pub fn open(&self) -> usize {
        self.data.as_ref().map_or(self.open as usize, |m| m.mine().len())
    }

    /// The meeting's name: its title once read, else the row's.
    pub fn name<'a>(&'a self, row: Option<&'a str>) -> &'a str {
        self.data.as_ref().map(|m| m.title.as_str()).or(row).unwrap_or(messages::desktop_meetings_meeting())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeetingsPage {
    Status,
    List,
    One(String),
}

#[derive(Clone, Debug)]
pub enum MeetingsData {
    Status(Box<Status>),
    List(Vec<Row>),
    One(Box<Meeting>),
}

/// The person's own wording of one proposal, sent only where it differs from Zack's.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Wording {
    pub id: String,
    pub title: Option<String>,
    /// `Some(None)`: a task's text cleared (sent as null). An update's cleared note is sent as
    /// "", so the server says why it cannot take it instead of using the generated text.
    pub body: Option<Option<String>>,
}

impl fmt::Debug for Wording {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Wording({})", self.id)
    }
}

impl Wording {
    fn json(&self) -> Value {
        let mut entry = json!({ "id": self.id });
        if let Some(title) = &self.title {
            entry["title"] = json!(title);
        }
        if let Some(body) = &self.body {
            entry["body"] = json!(body);
        }
        entry
    }
}

/// A meeting rule: `process`, `ask` or `skip`.
pub fn rules() -> [(&'static str, &'static str); 3] {
    [("process", messages::desktop_meetings_analyse()), ("ask", messages::desktop_meetings_ask_first()), ("skip", messages::desktop_meetings_skip())]
}
/// The retention choices the web offers.
pub const RETENTION: [u32; 3] = [30, 90, 365];

#[derive(Clone)]
pub enum MeetingEdit {
    /// Exactly the proposals shown, with the wording as shown.
    Accept { id: String, proposals: Vec<String>, wording: Vec<Wording> },
    Discard { id: String, proposals: Vec<String> },
    /// Zack asks whether to read the meeting: yes (`meeting.accept` with `read`).
    Read { id: String },
    /// ... or no (`meeting.discard` with `skip`): its text is deleted.
    Skip { id: String },
    /// "Mit dem Team teilen": cannot be taken back.
    Share { id: String },
    /// File under a project, or none; remembered for the series.
    File { id: String, project: Option<String> },
    Delete { id: String },
    /// A pasted or dropped transcript becomes the person's own meeting.
    Add { title: String, text: String, started_at: Option<String>, project: Option<String> },
    /// Google: the admin's email and the service-account key, which is never shown again.
    Connect { provider: String, admin: Option<String>, key: Option<Secret> },
    Disconnect { provider: String },
    Sync,
    Settings { external_rule: Option<String>, private_rule: Option<String>, transcript_days: Option<u32> },
}

impl fmt::Debug for MeetingEdit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (what, id) = match self {
            Self::Accept { id, .. } => ("Accept", id.as_str()), // i18n-ignore: debug variant name
            Self::Discard { id, .. } => ("Discard", id.as_str()), // i18n-ignore: debug variant name
            Self::Read { id } => ("Read", id.as_str()), // i18n-ignore: debug variant name
            Self::Skip { id } => ("Skip", id.as_str()), // i18n-ignore: debug variant name
            Self::Share { id } => ("Share", id.as_str()), // i18n-ignore: debug variant name
            Self::File { id, .. } => ("File", id.as_str()), // i18n-ignore: debug variant name
            Self::Delete { id } => ("Delete", id.as_str()), // i18n-ignore: debug variant name
            Self::Add { .. } => ("Add", ""), // i18n-ignore: debug variant name
            Self::Connect { provider, .. } => ("Connect", provider.as_str()), // i18n-ignore: debug variant name
            Self::Disconnect { provider } => ("Disconnect", provider.as_str()), // i18n-ignore: debug variant name
            Self::Sync => ("Sync", ""), // i18n-ignore: debug variant name
            Self::Settings { .. } => ("Settings", ""), // i18n-ignore: debug variant name
        };
        write!(f, "MeetingEdit::{what}({id})")
    }
}

impl MeetingEdit {
    /// The operation's input. Kept apart from sending so tests see the exact body.
    pub fn input(&self) -> Value {
        match self {
            Self::Accept { id, proposals, wording } => {
                let mut input = json!({ "id": id, "proposals": proposals });
                if !wording.is_empty() {
                    input["wording"] = Value::Array(wording.iter().map(Wording::json).collect());
                }
                input
            }
            Self::Discard { id, proposals } => json!({ "id": id, "proposals": proposals }),
            Self::Read { id } => json!({ "id": id, "read": true }),
            Self::Skip { id } => json!({ "id": id, "skip": true }),
            Self::Share { id } => json!({ "id": id, "team": true }),
            Self::File { id, project } => json!({ "id": id, "project": project }),
            Self::Delete { id } => json!({ "id": id }),
            Self::Add { title, text, started_at, project } => {
                let mut input = json!({ "title": title, "text": text });
                if let Some(at) = started_at {
                    input["startedAt"] = json!(at);
                }
                if let Some(project) = project {
                    input["project"] = json!(project);
                }
                input
            }
            // The key is added where it is sent, never in a body that could be kept.
            Self::Connect { provider, admin, .. } => {
                let mut input = json!({ "provider": provider });
                if let Some(admin) = admin {
                    input["admin"] = json!(admin);
                }
                input
            }
            Self::Disconnect { provider } => json!({ "provider": provider }),
            Self::Sync => json!({}),
            Self::Settings { external_rule, private_rule, transcript_days } => {
                let mut input = json!({});
                if let Some(rule) = external_rule {
                    input["externalRule"] = json!(rule);
                }
                if let Some(rule) = private_rule {
                    input["privateRule"] = json!(rule);
                }
                if let Some(days) = transcript_days {
                    input["transcriptDays"] = json!(days);
                }
                input
            }
        }
    }

    /// What to tell the person when it went through (the web's toasts).
    pub fn done(&self) -> String {
        let count = |n: usize, one: &str, many: &str| if n == 1 { one.to_string() } else { format!("{n} {many}") };
        match self {
            Self::Accept { proposals, .. } => {
                count(proposals.len(), messages::desktop_meetings_proposal_accepted(), messages::desktop_meetings_proposals_accepted())
            }
            Self::Discard { proposals, .. } => {
                count(proposals.len(), messages::desktop_meetings_proposal_discarded(), messages::desktop_meetings_proposals_discarded())
            }
            Self::Read { .. } => messages::desktop_meetings_analysing_toast().into(),
            Self::Skip { .. } => messages::desktop_meetings_skip_toast().into(),
            Self::Share { .. } => messages::desktop_meetings_shared_toast().into(),
            Self::File { .. } => messages::desktop_meetings_series_saved().into(),
            Self::Delete { .. } => messages::desktop_meetings_deleted_toast().into(),
            Self::Add { .. } => messages::desktop_meetings_added_toast().into(),
            Self::Connect { provider, .. } if provider == "google" => messages::desktop_meetings_google_connected().into(),
            Self::Connect { .. } => messages::desktop_meetings_slack_enabled().into(),
            Self::Disconnect { provider } if provider == "google" => messages::desktop_meetings_google_disconnected().into(),
            Self::Disconnect { .. } => messages::desktop_meetings_slack_disabled().into(),
            Self::Sync => messages::desktop_meetings_syncing().into(),
            Self::Settings { .. } => messages::settings_saved().into(),
        }
    }
}

impl Http {
    pub(super) fn load_meetings(&self, page: &MeetingsPage) -> Result<MeetingsData> {
        Ok(match page {
            MeetingsPage::Status => MeetingsData::Status(Box::new(self.call("meeting.status", json!({}))?)),
            MeetingsPage::List => {
                let rows: Vec<Value> = self.call("meeting.list", json!({ "limit": 12 }))?;
                // A row this version cannot read costs that row, and nothing of it is printed.
                MeetingsData::List(rows.into_iter().filter_map(|row| serde_json::from_value(row).ok()).collect())
            }
            MeetingsPage::One(id) => MeetingsData::One(Box::new(self.meeting(id)?)),
        })
    }

    pub(super) fn meeting(&self, id: &str) -> Result<Meeting> {
        self.call("meeting.get", json!({ "id": id }))
    }

    /// Reads the meeting every meeting card is about (as the web's card does), also one Zack
    /// asks about, for its name and why it asks. One that cannot be read stays a card with
    /// the row's facts.
    pub(super) fn attach_meetings(&self, mut inbox: Vec<InboxItem>) -> Vec<InboxItem> {
        for card in inbox.iter_mut().filter_map(|item| item.meeting.as_mut()) {
            card.data = self.meeting(&card.id).ok().map(Box::new);
        }
        inbox
    }

    pub(super) fn edit_meetings(&self, edit: MeetingEdit) -> Result<Outcome> {
        let mut outcome = Outcome { notice: Some(edit.done()), ..Outcome::default() };
        // The operation, written out here so the parity check can read it.
        let op = match &edit {
            MeetingEdit::Accept { .. } | MeetingEdit::Read { .. } => "meeting.accept",
            MeetingEdit::Discard { .. } | MeetingEdit::Skip { .. } => "meeting.discard",
            MeetingEdit::Share { .. } | MeetingEdit::File { .. } => "meeting.file",
            MeetingEdit::Delete { .. } => "meeting.delete",
            MeetingEdit::Add { .. } => "meeting.add",
            MeetingEdit::Connect { .. } => "meeting.connect",
            MeetingEdit::Disconnect { .. } => "meeting.disconnect",
            MeetingEdit::Sync => "meeting.sync",
            MeetingEdit::Settings { .. } => "meeting.settings",
        };
        let mut input = edit.input();
        if let MeetingEdit::Connect { key: Some(key), .. } = &edit {
            #[derive(Serialize)]
            #[serde(rename_all = "camelCase")]
            struct Connect<'a> {
                provider: &'a str,
                admin: Option<&'a str>,
                service_account_key: &'a str,
            }
            let body = Connect {
                provider: input["provider"].as_str().unwrap_or("google"),
                admin: input["admin"].as_str(),
                service_account_key: key.expose(),
            };
            self.call::<Value>(op, body)?;
            return Ok(outcome);
        }
        let reply = self.write(op, std::mem::take(&mut input))?;
        if let MeetingEdit::Add { .. } = edit {
            outcome.meeting = reply.get("id").and_then(Value::as_str).map(String::from);
        }
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepting_sends_exactly_the_shown_proposals_and_only_changed_wording() {
        let edit = MeetingEdit::Accept {
            id: "m1".into(),
            proposals: vec!["p1".into(), "p2".into()],
            wording: vec![
                Wording { id: "p1".into(), title: Some("Angebot schicken".into()), body: None },
                Wording { id: "p2".into(), title: None, body: Some(None) },
            ],
        };
        assert_eq!(
            edit.input(),
            json!({ "id": "m1", "proposals": ["p1", "p2"], "wording": [
                { "id": "p1", "title": "Angebot schicken" },
                { "id": "p2", "body": null },
            ] })
        );
        let plain = MeetingEdit::Accept { id: "m1".into(), proposals: vec!["p1".into()], wording: vec![] };
        assert_eq!(plain.input(), json!({ "id": "m1", "proposals": ["p1"] }));
    }

    #[test]
    fn an_asking_meeting_is_answered_explicitly_and_sharing_is_its_own_write() {
        assert_eq!(MeetingEdit::Read { id: "m".into() }.input(), json!({ "id": "m", "read": true }));
        assert_eq!(MeetingEdit::Skip { id: "m".into() }.input(), json!({ "id": "m", "skip": true }));
        assert_eq!(MeetingEdit::Share { id: "m".into() }.input(), json!({ "id": "m", "team": true }));
        assert_eq!(MeetingEdit::File { id: "m".into(), project: None }.input(), json!({ "id": "m", "project": null }));
    }

    #[test]
    fn the_google_key_is_never_in_the_body_or_a_debug_line() {
        let edit = MeetingEdit::Connect {
            provider: "google".into(),
            admin: Some("admin@example.test".into()),
            key: Some(Secret::new("{\"private_key\":\"made-up\"}".into())),
        };
        assert!(!edit.input().to_string().contains("made-up"));
        assert!(!format!("{edit:?}").contains("made-up"));
    }

    #[test]
    fn meeting_content_never_reaches_a_debug_line() {
        let meeting: Meeting = serde_json::from_value(json!({
            "id": "m1", "title": "Weekly Werkstatt", "people": [{ "name": "Mara Lindqvist" }],
            "summary": { "decisions": ["Wir bleiben beim Freitag"], "open": [] },
            "proposals": [{ "id": "p1", "kind": "task", "state": "open", "yours": true,
                "proposed": { "title": "Angebot schicken" }, "evidence": { "quote": "Ich schicke das Angebot." } }],
        }))
        .unwrap();
        let printed = format!("{meeting:?} {:?} {:?}", meeting.proposals, meeting.people);
        for content in ["Weekly", "Mara", "Freitag", "Angebot", "schicke"] {
            assert!(!printed.contains(content), "{content} in {printed}");
        }
        assert_eq!(meeting.mine().len(), 1);
    }
}
