//! The demo's meetings: invented people, projects and words. Seeded empty; the meeting scenes
//! fill it (`stage`) after the invented team is in place, with one meeting whose proposals wait,
//! one Zack asks about (an external guest), one waiting for the model, one a colleague shared
//! and, for the workspace owner, a departed person's meeting that only shows that it exists.

use crate::i18n::messages;
use super::Mock;
use crate::api::meetings::*;
use crate::api::{ApiError, InboxItem, InboxKind, Outcome, Result, Status as TaskStatus, Task};
use chrono::{Local, TimeDelta, Utc};
use serde_json::json;

#[derive(Default)]
pub struct MockMeetings {
    pub status: Status,
    pub meetings: Vec<Meeting>,
    /// Ids of departed people's private meetings (listed for the owner, never readable).
    pub orphans: Vec<String>,
}

fn at(days: i64, hour: u32) -> String {
    let day = Local::now().date_naive() - TimeDelta::days(days);
    day.and_hms_opt(hour, 0, 0)
        .and_then(|t| t.and_local_timezone(Local).single())
        .map_or_else(|| Utc::now().to_rfc3339(), |t| t.with_timezone(&Utc).to_rfc3339())
}

fn proposal(id: &str, kind: &str, value: serde_json::Value, quote: &str) -> Proposal {
    Proposal {
        id: id.into(),
        kind: kind.into(),
        state: "open".into(),
        yours: true,
        proposed: serde_json::from_value(value).unwrap_or_default(),
        evidence: Evidence { quote: quote.into() },
    }
}

fn person(name: &str) -> Person {
    Person { name: name.into(), external: false }
}

fn task(num: u32, title: &str, assignee: Option<&str>, status: &str) -> MeetingTask {
    MeetingTask {
        num,
        title: title.into(),
        status: Some(status.into()),
        assignee: assignee.map(Into::into),
        done: status == "done",
        ..MeetingTask::default()
    }
}

impl MockMeetings {
    pub fn stage(owner: bool) -> Self {
        let yesterday = at(1, 10);
        let decided = yesterday[..10].to_string();
        let friday = {
            let today = Local::now().date_naive();
            let ahead = (4 - i64::from(chrono::Datelike::weekday(&today).num_days_from_monday())).rem_euclid(7);
            (today + TimeDelta::days(if ahead == 0 { 7 } else { ahead })).to_string()
        };
        let weekly = Meeting {
            id: "m-weekly".into(),
            title: "Weekly Lichtpunkt".into(), // i18n-ignore: fictional names
            provider: "google".into(),
            started_at: yesterday,
            state: "ready".into(),
            yours: true,
            project: Some(ProjectRef { slug: "lichtpunkt".into(), name: "Lichtpunkt".into() }), // i18n-ignore: fictional names
            filed: Some("series".into()),
            people: vec![person("Toni Hartwig"), person("Mara Lindqvist"), person("Jonas Weber")], // i18n-ignore: fictional names
            summary: Summary {
                decisions: vec![messages::desktop_mock_meetings_pilot_starts().into()],
                open: vec![messages::desktop_mock_meetings_equipment().into()],
            },
            tasks: vec![task(83, messages::desktop_mock_meetings_contact_kiln_crews(), Some("jonas"), "todo")],
            proposals: vec![
                proposal(
                    "p-messplan",
                    "task",
                    json!({ "title": messages::desktop_mock_meetings_measurement_plan(), "body": messages::desktop_mock_meetings_measurement_plan_body(),
                        "assignee": "mara", "project": "lichtpunkt", "dueOn": friday }),
                    messages::desktop_mock_meetings_measurement_plan_quote(),
                ),
                proposal(
                    "p-raster",
                    "update",
                    json!({ "title": messages::desktop_mock_meetings_rebuild_homepage(), "note": messages::desktop_mock_meetings_grid_decision(), "task": 71 }),
                    messages::desktop_mock_meetings_grid_quote(),
                ),
                proposal(
                    "p-start",
                    "decision",
                    json!({ "title": messages::desktop_mock_meetings_pilot_starts(), "project": "lichtpunkt", "decidedOn": decided }),
                    messages::desktop_mock_meetings_pilot_quote(),
                ),
            ],
            follow_ups: Some(FollowUps {
                meeting: Earlier { id: "m-weekly-alt".into(), title: "Weekly Lichtpunkt".into(), started_at: at(8, 10) }, // i18n-ignore: fictional names
                tasks: vec![task(68, messages::desktop_mock_meetings_ask_supplier(), Some("jonas"), "done"), task(69, messages::desktop_mock_meetings_review_agreement(), Some("mara"), "todo")],
            }),
            ..Meeting::default()
        };
        let guest = Meeting {
            id: "m-hafenblick".into(),
            title: messages::desktop_mock_meetings_hafenblick_meeting().into(),
            provider: "google".into(),
            started_at: at(0, 9),
            state: "asking".into(),
            yours: true,
            external: true,
            people: vec![person("Toni Hartwig"), Person { name: "Kim Haas".into(), external: true }], // i18n-ignore: fictional names
            ..Meeting::default()
        };
        let waiting = Meeting {
            id: "m-nachlese".into(),
            title: messages::desktop_mock_meetings_workshop_review().into(),
            provider: "upload".into(),
            started_at: at(3, 15),
            state: "agent".into(),
            yours: true,
            people: vec![person("Toni Hartwig")], // i18n-ignore: fictional names
            agent: Some(AgentWait { reason: Some(json!(messages::desktop_mock_meetings_ai_unavailable())) }),
            ..Meeting::default()
        };
        let mut shared = Meeting {
            id: "m-werkstatt".into(),
            title: messages::desktop_mock_meetings_quarter_planning().into(),
            provider: "slack".into(),
            started_at: at(5, 14),
            state: "ready".into(),
            shared: true,
            project: Some(ProjectRef { slug: "werkstatt".into(), name: messages::desktop_mock_meetings_workshop().into() }),
            filed: Some("person".into()),
            people: vec![person("Mara Lindqvist"), person("Toni Hartwig"), person("Lea Sommer")], // i18n-ignore: fictional names
            summary: Summary { decisions: vec![messages::desktop_mock_meetings_inventory_decision().into()], open: Vec::new() },
            proposals: vec![proposal(
                "p-inventur",
                "task",
                json!({ "title": messages::desktop_mock_meetings_prepare_inventory(), "assignee": "lea", "project": "werkstatt" }),
                messages::desktop_mock_meetings_inventory_quote(),
            )],
            ..Meeting::default()
        };
        for p in &mut shared.proposals {
            p.yours = false;
        }
        Self {
            status: Status {
                platforms: vec![
                    Platform {
                        provider: "google".into(),
                        connected: true,
                        account: Some("admin@example.test".into()),
                        last_meeting_at: Some(at(0, 9)),
                        meetings: 14,
                        ..Platform::default()
                    },
                    Platform { provider: "slack".into(), ..Platform::default() },
                ],
                model: Model { jobs: vec!["meeting.extract".into()], problem: None, waiting_for_agent: 1 },
                settings: Rules { external_rule: "ask".into(), private_rule: "skip".into(), transcript_days: 90 },
            },
            meetings: vec![guest, weekly, waiting, shared],
            orphans: if owner { vec!["m-verwaist".into()] } else { Vec::new() },
        }
    }

    fn find(&mut self, id: &str) -> Result<&mut Meeting> {
        self.meetings.iter_mut().find(|m| m.id == id).ok_or_else(|| ApiError::local(messages::desktop_mock_meetings_missing_meeting()))
    }

    /// The person's cards: one per meeting that asks or still has proposals, with the
    /// meeting as `meeting.get` gives it.
    pub fn cards(&self) -> Vec<InboxItem> {
        self.meetings
            .iter()
            .filter(|m| m.yours && (m.state == "asking" || !m.mine().is_empty()))
            .map(|m| InboxItem {
                id: format!("row-{}", m.id),
                kind: InboxKind::Meeting,
                kind_name: "meeting".into(),
                title: Some(m.title.clone()),
                created_at: Some(m.started_at.clone()),
                meeting: Some(Box::new(MeetingCard {
                    id: m.id.clone(),
                    state: Some(m.state.clone()),
                    open: m.mine().len() as u32,
                    late: false,
                    data: Some(Box::new(m.clone())),
                })),
                ..InboxItem::default()
            })
            .collect()
    }
}

impl Mock {
    pub(super) fn load_meetings(&self, page: &MeetingsPage) -> Result<MeetingsData> {
        let meetings = &self.meetings;
        Ok(match page {
            MeetingsPage::Status => MeetingsData::Status(Box::new(meetings.status.clone())),
            MeetingsPage::List => MeetingsData::List(
                meetings
                    .meetings
                    .iter()
                    .map(|m| Row {
                        id: m.id.clone(),
                        orphan: false,
                        title: Some(m.title.clone()),
                        provider: Some(m.provider.clone()),
                        started_at: Some(m.started_at.clone()),
                        state: Some(m.state.clone()),
                        yours: m.yours,
                        shared: m.shared,
                        project: m.project.as_ref().map(|p| p.slug.clone()),
                    })
                    .chain(meetings.orphans.iter().map(|id| Row { id: id.clone(), orphan: true, ..Row::default() }))
                    .collect(),
            ),
            MeetingsPage::One(id) => MeetingsData::One(Box::new(
                meetings.meetings.iter().find(|m| &m.id == id).cloned().ok_or_else(|| ApiError::local(messages::desktop_mock_meetings_missing_meeting()))?,
            )),
        })
    }

    /// Refreshes the meeting cards in the inbox the way the server would: a meeting that is
    /// gone takes its card with it, the rest carry the meeting as it is now.
    pub(super) fn meeting_cards(&self, rows: &mut Vec<InboxItem>) {
        rows.retain(|row| row.kind != InboxKind::Meeting);
        rows.extend(self.meetings.cards());
    }

    pub(super) fn edit_meetings(&mut self, edit: MeetingEdit) -> Result<Outcome> {
        let mut outcome = Outcome { notice: Some(edit.done()), ..Outcome::default() };
        let mine = |m: &Meeting| {
            if m.yours { Ok(()) } else { Err(ApiError::local(messages::desktop_mock_meetings_owner_only())) }
        };
        match edit {
            MeetingEdit::Accept { id, proposals, wording } => {
                let next = self.next;
                let meeting = self.meetings.find(&id)?;
                mine(meeting)?;
                if proposals.iter().any(|p| !meeting.proposals.iter().any(|q| &q.id == p && q.state == "open")) {
                    return Err(ApiError::local(messages::desktop_mock_meetings_some_resolved()));
                }
                for own in &wording {
                    if own.title.as_deref() == Some("") {
                        return Err(ApiError::local(messages::desktop_mock_meetings_title_required()));
                    }
                }
                let mut created = Vec::new();
                for proposal in meeting.proposals.iter_mut().filter(|p| proposals.contains(&p.id)) {
                    proposal.state = "accepted".into();
                    let own = wording.iter().find(|w| w.id == proposal.id);
                    let title = own.and_then(|w| w.title.clone()).unwrap_or_else(|| proposal.proposed.title.clone());
                    match proposal.kind.as_str() {
                        "task" => {
                            let num = next + created.len() as u32;
                            meeting.tasks.push(task(num, &title, proposal.proposed.assignee.as_deref(), "todo"));
                            created.push(Task {
                                id: num.to_string(),
                                num,
                                title,
                                body: own.and_then(|w| w.body.clone()).unwrap_or_else(|| proposal.proposed.body.clone()),
                                status: TaskStatus::Todo,
                                project: proposal.proposed.project.clone(),
                                ..Task::default()
                            });
                        }
                        "decision" => meeting.summary.decisions.push(title),
                        _ => {}
                    }
                }
                self.next += created.len() as u32;
                self.data.tasks.extend(created);
            }
            MeetingEdit::Discard { id, proposals } => {
                let meeting = self.meetings.find(&id)?;
                mine(meeting)?;
                for proposal in meeting.proposals.iter_mut().filter(|p| proposals.contains(&p.id)) {
                    proposal.state = "discarded".into();
                }
            }
            MeetingEdit::Read { ref id } | MeetingEdit::Skip { ref id } => {
                let read = matches!(edit, MeetingEdit::Read { .. });
                let meeting = self.meetings.find(id)?;
                mine(meeting)?;
                // An explicit answer: a button from a card on a meeting that moved on is refused.
                if meeting.state != "asking" {
                    return Err(ApiError::local(messages::desktop_mock_meetings_not_waiting()));
                }
                meeting.state = if read { "processing" } else { "skipped" }.into();
            }
            MeetingEdit::Share { id } => {
                let meeting = self.meetings.find(&id)?;
                mine(meeting)?;
                meeting.shared = true;
            }
            MeetingEdit::File { id, project } => {
                let projects = self.data.projects.clone();
                let meeting = self.meetings.find(&id)?;
                mine(meeting)?;
                meeting.project = project.and_then(|slug| projects.iter().find(|p| p.slug == slug))
                    .map(|p| ProjectRef { slug: p.slug.clone(), name: p.name.clone() });
                meeting.filed = Some("person".into());
            }
            MeetingEdit::Delete { id } => {
                let orphan = self.meetings.orphans.iter().position(|o| *o == id);
                match orphan {
                    Some(index) => {
                        self.meetings.orphans.remove(index);
                    }
                    None => {
                        mine(self.meetings.find(&id)?)?;
                        self.meetings.meetings.retain(|m| m.id != id);
                    }
                }
            }
            MeetingEdit::Add { title, started_at, project, .. } => {
                let id = format!("m-neu-{}", self.meetings.meetings.len() + 1);
                let me = self.data.me.name.clone();
                self.meetings.meetings.insert(0, Meeting {
                    id: id.clone(),
                    title,
                    provider: "upload".into(),
                    started_at: started_at.unwrap_or_else(|| Utc::now().to_rfc3339()),
                    state: "processing".into(),
                    yours: true,
                    project: project.map(|slug| ProjectRef { name: slug.clone(), slug }),
                    people: vec![person(&me)],
                    ..Meeting::default()
                });
                outcome.meeting = Some(id);
            }
            MeetingEdit::Connect { provider, admin, key } => {
                let google = provider == "google";
                if google && (admin.as_deref().is_none_or(str::is_empty) || key.is_none()) {
                    return Err(ApiError::local(messages::desktop_mock_meetings_google_fields()));
                }
                if google && !key.as_ref().is_some_and(|k| k.expose().contains("service_account")) {
                    return Err(ApiError::local(messages::desktop_mock_meetings_invalid_service_file()));
                }
                if let Some(platform) = self.meetings.status.platforms.iter_mut().find(|p| p.provider == provider) {
                    platform.connected = true;
                    platform.account = admin;
                }
            }
            MeetingEdit::Disconnect { provider } => {
                if let Some(platform) = self.meetings.status.platforms.iter_mut().find(|p| p.provider == provider) {
                    platform.connected = false;
                    platform.account = None;
                }
            }
            MeetingEdit::Sync => {}
            MeetingEdit::Settings { external_rule, private_rule, transcript_days } => {
                let rules = &mut self.meetings.status.settings;
                if let Some(rule) = external_rule {
                    rules.external_rule = rule;
                }
                if let Some(rule) = private_rule {
                    rules.private_rule = rule;
                }
                if let Some(days) = transcript_days {
                    rules.transcript_days = days;
                }
            }
        }
        Ok(outcome)
    }
}
