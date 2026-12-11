#[path = "mock_agents.rs"]
mod agents;
#[path = "mock_history.rs"]
mod history;
#[path = "mock_projects.rs"]
mod projects;
#[path = "mock_graph.rs"]
mod graph;
#[path = "mock_ideas.rs"]
mod ideas;
#[path = "mock_asse.rs"]
mod asse;
#[path = "mock_time.rs"]
pub mod time;
#[path = "mock_inbox.rs"]
pub mod inbox;
#[path = "mock_cards.rs"]
pub mod stamp;
#[path = "mock_keys.rs"]
pub mod keys;
#[path = "mock_meetings.rs"]
pub mod meetings;
#[path = "mock_handoffs.rs"]
pub mod handoffs;

pub const MOCK_VERSION: &str = "1.4.0";

use crate::i18n::messages;
use crate::{api::*, state::inbox_status};
use chrono::{TimeDelta, Utc};
use serde_json::json;
use std::collections::HashMap;

pub struct Mock {
    pub(crate) data: Snapshot,
    comments: HashMap<String, Vec<Comment>>,
    /// The wiki's seed documents (slug, title, Markdown), also searched by the palette.
    docs: Vec<(String, String, String)>,
    history: Vec<HistoryEvent>,
    undo: Vec<(Snapshot, HashMap<String, Vec<Comment>>)>,
    next: u32,
    agent_tokens: Vec<(Option<String>, crate::api::agents::Token)>,
    agents: agents::MockAgents,
    timeline: Vec<crate::api::projects::TimelineEntry>,
    links: Vec<Link>,
    sources: Vec<crate::transcripts::Source>,
    runs: Vec<crate::task_detail::Run>,
    pub ideas: ideas::IdeasMock,
    asse: asse::AsseMock,
    pub time: time::MockTime,
    pub keys: keys::MockKeys,
    pub meetings: meetings::MockMeetings,
    pub handoffs: handoffs::MockHandoffs,
}

impl Mock {
    /// Tests only: the seed data, to put a card where the next snapshot keeps it.
    #[cfg(test)]
    pub fn data_mut(&mut self) -> &mut Snapshot {
        &mut self.data
    }

    /// The documents the demo wiki starts with: (slug, title, Markdown).
    pub fn wiki_seed(&self) -> Vec<(String, String, String)> {
        self.docs.clone()
    }

    pub fn clear_asse(&mut self) {
        self.asse.clear_all();
    }

    /// The Asse screens' persona: Toni Hartwig (@toni) with the agent @claude-toni, the
    /// invented people the other desktop screens use too.
    pub fn as_toni(&mut self) {
        let me = self.data.me.id.clone();
        for actor in &mut self.data.actors {
            if actor.id == me {
                actor.handle = "toni".into();
                actor.name = "Toni Hartwig".into(); // i18n-ignore: fictional names
            } else if actor.kind == "agent" && actor.owner_id.as_deref() == Some(me.as_str()) {
                actor.handle = "claude-toni".into();
                actor.name = "Claude (Toni)".into(); // i18n-ignore: fictional names
            }
        }
        self.data.me.handle = "toni".into();
        self.data.me.name = "Toni Hartwig".into(); // i18n-ignore: fictional names
    }

    pub fn new() -> Self {
        let person = |handle: &str, name: &str, kind: &str| Actor {
            id: handle.into(),
            handle: handle.into(),
            name: name.into(),
            kind: kind.into(),
            disabled_at: None,
            color: None,
            role: if handle == "toni" { "owner".into() } else { "member".into() },
            owner_id: (kind == "agent").then(|| "toni".into()),
            signed_in: true,
            hourly_rate_cents: None,
            cost_rate_cents: None,
            daily_capacity_minutes: None,
            ..Actor::default()
        };
        let mut me = person("toni", "Toni Hartwig", "human"); // i18n-ignore: fictional names
        me.workspace_language = Some("de".into());
        let actors = vec![
            me.clone(),
            person("jonas", "Jonas Weber", "human"), // i18n-ignore: fictional names
            person("mara", "Mara Lindqvist", "human"), // i18n-ignore: fictional names
            person("lea", "Lea Sommer", "human"), // i18n-ignore: fictional names
            person("claude-toni", "Claude (Toni)", "agent"), // i18n-ignore: fictional names
        ];
        let project = |slug: &str, name: &str, tier: &str, parent: Option<&str>| Project {
            id: slug.into(),
            slug: slug.into(),
            name: name.into(),
            tier: Some(tier.into()),
            parent_id: parent.map(Into::into),
            color: None,
            status_text: (slug == "farnquadrat").then(|| messages::desktop_mock_asse_pilot_status().into()),
            status_at: (slug == "farnquadrat").then(|| Utc::now().to_rfc3339()),
            status_by: (slug == "farnquadrat").then(|| "toni".into()),
            focus: (tier == "produkt").then(|| "produkt".into()),
            ..Project::default()
        };
        let mut projects = vec![
            project("firma", messages::labels_tier_company(), "firma", None),
            project("farnquadrat", "Farnquadrat", "produkt", None), // i18n-ignore: fictional names
            project("glutbogen", "Glutbogen", "produkt", None), // i18n-ignore: fictional names
            project("tonregal", "Tonregal", "produkt", None), // i18n-ignore: fictional names
            project("flockentakt", "Töpferei Flockentakt", "beratung", None), // i18n-ignore: fictional names
            project("flockentakt-brennplan", messages::desktop_mock_base_kiln_schedule(), "beratung", Some("flockentakt")),
        ];
        for (index, project) in projects.iter_mut().enumerate() {
            project.sort = index as i32 * 10;
        }
        let kind_of = |handle: &str| {
            actors
                .iter()
                .find(|actor| actor.id == handle)
                .map(|actor| actor.kind.clone())
        };
        let task = |num: u32, title: &str, body: &str, status, creator: &str, assignee: Option<&str>, project: &str| Task {
            id: num.to_string(),
            num,
            title: title.into(),
            body: Some(body.into()),
            preview: Some(body.chars().take(140).collect()),
            updated_at: Some((Utc::now() - TimeDelta::hours(i64::from(num % 7).pow(2) + 1)).to_rfc3339()),
            creator_kind: kind_of(creator),
            creator_id: Some(creator.into()),
            creator: Some(creator.into()),
            assignee_kind: assignee.and_then(kind_of),
            assignee_id: assignee.map(Into::into),
            assignee: assignee.map(Into::into),
            project_id: Some(project.into()),
            project: Some(project.into()),
            status,
            weight: Some("easy".into()),
            ..Task::default()
        };
        let mine = Some("toni");
        let mut urgent = task(
            48,
            messages::desktop_mock_base_pilot_access(),
            messages::desktop_mock_base_pilot_access_body(),
            Status::Doing,
            "mara",
            mine,
            "farnquadrat",
        );
        urgent.priority = Priority::High;
        urgent.side = Some("produkt".into());
        urgent.weight = Some("hard".into());
        urgent.due_on = Some((Utc::now() + TimeDelta::days(1)).format("%Y-%m-%d").to_string());
        urgent.tags = Some(vec!["pilot".into()]);
        urgent.links = Some(vec![Link { from: 48, to: 51, kind: "relates".into() }]);
        urgent.routine = Some(crate::api::asse::TaskRoutineRef {
            id: "r-2".into(),
            title: messages::desktop_mock_base_newsletter_replies().into(),
            asset_id: Some("11111111-1111-4111-8111-000000000009".into()),
        });
        let mut ordinary = task(
            51,
            messages::desktop_mock_base_handover(),
            messages::desktop_mock_base_handover_body(),
            Status::Todo,
            "toni",
            mine,
            "flockentakt",
        );
        // The runner's last try on Z-51 ended unclear: a person checks before the next one.
        ordinary.uncertain_run_id = Some("mock-run-51".into());
        let draft = task(
            53,
            messages::desktop_mock_base_pilot_feedback(),
            messages::desktop_mock_base_pilot_feedback_body(),
            Status::Draft,
            "claude-toni",
            mine,
            "tonregal",
        );
        let mut backlog = task(
            37,
            messages::desktop_mock_base_clean_projects(),
            messages::desktop_mock_base_clean_projects_body(),
            Status::Backlog,
            "toni",
            mine,
            "glutbogen",
        );
        backlog.expires_at = Some(Utc::now() + TimeDelta::hours(16));
        let mut backlog_two = task(
            42,
            messages::desktop_mock_base_demo_template(),
            messages::desktop_mock_base_demo_template_body(),
            Status::Backlog,
            "jonas",
            mine,
            "firma",
        );
        backlog_two.expires_at = Some(Utc::now() + TimeDelta::days(4));
        backlog_two.options = Some(vec![messages::desktop_mock_base_monday_option().into(), messages::desktop_mock_base_friday_option().into()]);
        let assigned = task(
            55,
            messages::desktop_mock_base_proof_proposal(),
            messages::desktop_mock_base_proof_proposal_body(),
            Status::Todo,
            "jonas",
            mine,
            "flockentakt",
        );
        let mut answer = task(
            58,
            messages::desktop_mock_base_pilot_date(),
            messages::desktop_mock_base_pilot_date_body(),
            Status::Todo,
            "mara",
            mine,
            "farnquadrat",
        );
        answer.side = Some("sales".into());
        answer.options = Some(vec![messages::desktop_mock_base_tuesday_option().into(), messages::desktop_mock_base_thursday_option().into()]);

        let mut team = vec![
            task(39, messages::desktop_mock_base_privacy(), messages::desktop_mock_base_privacy_body(), Status::Doing, "mara", Some("mara"), "flockentakt-brennplan"),
            task(44, messages::desktop_mock_base_price_list(), messages::desktop_mock_base_price_list_body(), Status::Todo, "jonas", Some("jonas"), "firma"),
            task(46, messages::desktop_mock_base_csv_import(), messages::desktop_mock_base_csv_import_body(), Status::Doing, "lea", Some("lea"), "glutbogen"),
            task(47, messages::desktop_mock_base_test_templates(), messages::desktop_mock_base_test_templates_body(), Status::Doing, "toni", Some("claude-toni"), "tonregal"),
            task(49, messages::desktop_mock_base_onboarding_video(), messages::desktop_mock_base_onboarding_video_body(), Status::Review, "lea", Some("lea"), "farnquadrat"),
        ];
        team[0].priority = Priority::High;
        team[1].due_on = Some((Utc::now() + TimeDelta::days(3)).format("%Y-%m-%d").to_string());
        team[2].due_on = Some((Utc::now() + TimeDelta::days(5)).format("%Y-%m-%d").to_string());
        team[2].blocker = Some(messages::desktop_mock_base_waiting_file().into());
        team[3].weight = Some("big".into());
        let mut free = vec![
            task(57, messages::desktop_mock_base_logo_variants(), messages::desktop_mock_base_logo_variants_body(), Status::Todo, "jonas", None, "firma"),
            task(59, messages::desktop_mock_base_password_reset(), messages::desktop_mock_base_password_reset_body(), Status::Backlog, "lea", None, "farnquadrat"),
        ];
        free[1].weight = Some("hard".into());
        free[1].expires_at = Some(Utc::now() + TimeDelta::days(10));
        let done = vec![
            task(41, messages::desktop_mock_base_invoices_sent(), "", Status::Done, "toni", mine, "firma"),
            task(43, messages::desktop_mock_base_appointment_confirmed(), "", Status::Done, "mara", mine, "farnquadrat"),
        ];

        let card = |task: &Task, kind, from: &str| InboxItem {
            id: format!("inbox-{}", task.num),
            kind,
            task: Some(task.clone()),
            comment_id: None,
            from: Some(from.into()),
            from_kind: kind_of(from),
            comment: None,
            patch: None,
            created_at: None,
            also: Vec::new(),
            title: None,
            time_week_id: None,
            week: None,
            week_actor: None,
            time_entry_id: None,
            request: None,
            ..Default::default()
        };
        let suggestion = serde_json::json!({
            "title": messages::desktop_mock_base_pilot_access_today(),
            "base": { "title": urgent.title },
        });
        let mut suggest = card(&urgent, InboxKind::Suggestion, "claude-toni");
        suggest.id = "inbox-48-suggestion".into();
        suggest.comment_id = Some("c-3".into());
        suggest.patch = Some(suggestion.clone());
        let inbox = vec![
            card(&assigned, InboxKind::Assigned, "jonas"),
            card(&draft, InboxKind::Draft, "claude-toni"),
            card(&backlog, InboxKind::Expiry, "toni"),
            card(&answer, InboxKind::Answer, "mara"),
            suggest,
        ];
        // One task with three unread items, as the server leaves them for an assigned backlog
        // task that asks a question: it is one card, and each action clears only its own items.
        let mut inbox = inbox;
        for (suffix, kind) in [("", InboxKind::Expiry), ("-answer", InboxKind::Answer), ("-assigned", InboxKind::Assigned)] {
            let mut item = card(&backlog_two, kind, "jonas");
            item.id = format!("inbox-42{suffix}");
            inbox.push(item);
        }
        let comment = |id: &str, author: &str, body: &str| Comment {
            id: Some(id.into()),
            kind: Some("comment".into()),
            author_id: Some(author.into()),
            author: Some(author.into()),
            actor_kind: kind_of(author),
            body: body.into(),
            patch: None,
            created_at: Some((Utc::now() - TimeDelta::hours(3)).to_rfc3339()),
            resolved_at: None,
        };
        let mut proposal = comment("c-3", "claude-toni", messages::desktop_mock_base_sharpen_title());
        proposal.kind = Some("suggestion".into());
        proposal.patch = Some(suggestion);
        let comments = HashMap::from([(
            "48".into(),
            vec![
                comment("c-1", "mara", messages::desktop_mock_base_test_accounts()),
                comment("c-2", "claude-toni", messages::desktop_mock_base_approval_checklist()),
                proposal,
            ],
        )]);
        let mut tasks = vec![urgent, ordinary, draft, backlog, backlog_two, assigned, answer];
        tasks.extend(team);
        tasks.extend(free);
        let doc = |slug: &str, title: &str, body: &str| (slug.to_string(), title.to_string(), body.to_string());
        let docs = vec![
            doc("onboarding", "Onboarding", messages::desktop_mock_base_onboarding()), // i18n-ignore: fictional names
            doc(
                "release-prozess",
                messages::desktop_mock_base_release_process(),
                messages::desktop_mock_base_release_notes(),
            ),
        ];
        let event = |id: &str, minutes: i64, actor: &str, op: &str, after: serde_json::Value| HistoryEvent {
            id: id.into(),
            at: (Utc::now() - TimeDelta::minutes(minutes)).to_rfc3339(),
            actor: Some(actor.into()),
            actor_kind: kind_of(actor),
            op: op.into(),
            entity: "task".into(),
            before: if id == "h-2" { json!({"num":43,"status":"doing"}) } else { serde_json::Value::Null },
            after,
            actor_id: Some(actor.into()),
            via: Some("ui".into()),
            reverts_id: None,
            ..HistoryEvent::default()
        };
        let history = vec![
            event("h-1", 4, "claude-toni", "task.create", json!({ "num": 53, "title": messages::desktop_mock_base_pilot_feedback(), "status": "draft" })),
            event("h-2", 18, "mara", "task.status", json!({ "num": 43, "title": messages::desktop_mock_base_appointment_confirmed(), "status": "done" })),
            event("h-3", 52, "lea", "task.block", json!({ "num": 46, "title": messages::desktop_mock_base_csv_import() })),
            event("h-4", 95, "jonas", "task.assign", json!({ "num": 55, "title": messages::desktop_mock_base_proof_proposal(), "assigneeId": "toni" })),
            event("h-5", 170, "toni", "task.claim", json!({ "num": 47, "title": messages::desktop_mock_base_test_templates() })),
        ];
        let mut data = Snapshot {
            area_review: None,
            areas: serde_json::from_str(include_str!("views/mock-areas.json")).expect("mock areas"),
            me,
            actors,
            projects,
            tasks,
            done,
            inbox,
            waiting_left: 0,
            linked: None,
        };
        let time = time::MockTime::seed(&mut data);
        let keys = keys::MockKeys::seed(&data.me);
        let mut agents = agents::MockAgents::seed();
        if let Some(count) = std::env::var("ZACK_MOCK_AGENT_CONNECTIONS")
            .ok().and_then(|value| value.parse::<usize>().ok())
        {
            agents.set_connection_count(&mut data, count.min(20));
        }
        Self {
            keys,
            meetings: meetings::MockMeetings::default(),
            handoffs: handoffs::MockHandoffs::default(),
            data,
            comments,
            docs,
            history,
            undo: Vec::new(),
            next: 60,
            agent_tokens: agents::seed_tokens(),
            agents,
            timeline: projects::seed_timeline(),
            links: graph::seed_links(),
            runs: vec![crate::task_detail::Run {
                id: "mock-run-48".into(), task: 48, title: messages::desktop_mock_base_check_pilot().into(),
                handle: "claude-toni".into(), executor: "t3".into(), active: true,
                state: "running".into(), started_at: Utc::now().to_rfc3339(),
                machine: Some("testbox".into()), has_output: true,
                ..Default::default()
            }, crate::task_detail::Run {
                id: "mock-run-51".into(), task: 51, title: messages::desktop_mock_base_handover().into(),
                handle: "claude-toni".into(), executor: "claude".into(), active: false,
                state: "lost".into(), started_at: (Utc::now() - TimeDelta::hours(3)).to_rfc3339(),
                machine: Some("testbox".into()), has_output: true,
                ..Default::default()
            }, crate::task_detail::Run {
                id: "mock-run-47".into(), task: 47, title: messages::desktop_mock_base_test_templates().into(),
                handle: "claude-toni".into(), executor: "claude".into(), active: false,
                state: "needs_input".into(), started_at: (Utc::now() - TimeDelta::minutes(20)).to_rfc3339(),
                machine: Some("testbox".into()), has_output: true, awaiting_answer: true,
                final_message: Some(messages::desktop_mock_base_choose_template().into()),
                ..Default::default()
            }],
            sources: vec![crate::transcripts::Source {
                id: "mock-transcript".into(),
                kind: "transcript".into(),
                title: messages::desktop_mock_base_desktop_meeting().into(),
                status: "ready".into(),
                occurred_at: Utc::now().to_rfc3339(),
                drafts: crate::transcripts::Drafts { pending: 1, total: 3 },
                ..Default::default()
            }],
            ideas: ideas::IdeasMock::seed(),
            asse: asse::AsseMock::new(),
            time,
        }
    }

    fn task_mut(&mut self, task: &Task) -> Option<&mut Task> {
        self.data.tasks.iter_mut().find(|t| t.id == task.id)
    }

    fn set_status(&mut self, task: &Task, status: Status) {
        if status == Status::Done {
            if let Some(index) = self.data.tasks.iter().position(|t| t.id == task.id) {
                let mut done = self.data.tasks.remove(index);
                done.status = Status::Done;
                self.data.done.push(done);
            }
            return;
        }
        if let Some(index) = self.data.done.iter().position(|t| t.id == task.id) {
            let reopened = self.data.done.remove(index);
            self.data.tasks.push(reopened);
        }
        if let Some(task) = self.task_mut(task) {
            task.status = status;
            task.trashed_at = (status == Status::Trash).then(|| Utc::now().to_rfc3339());
            task.expires_at = (status == Status::Backlog && task.due_on.is_none())
                .then(|| Utc::now() + TimeDelta::days(7));
        }
    }

    fn assign(&mut self, task: &Task, handle: Option<String>) -> Result<()> {
        let actor = match &handle {
            Some(handle) => Some(
                self.data
                    .actors
                    .iter()
                    .find(|a| &a.handle == handle)
                    .cloned()
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_base_no_person()))?,
            ),
            None => None,
        };
        if let Some(task) = self.task_mut(task) {
            if actor.as_ref().is_some_and(Actor::agent) && let Some(reason) = task.agent_refusal() {
                return Err(ApiError::local(reason));
            }
            // As the server: a Todo that loses its holder loses its day.
            if actor.is_none() && task.status == Status::Todo {
                task.planned_on = None;
            }
            task.assignee_id = actor.as_ref().map(|a| a.id.clone());
            task.assignee = actor.as_ref().map(|a| a.handle.clone());
            task.assignee_kind = actor.map(|a| a.kind);
        }
        Ok(())
    }

    fn drop_cards(&mut self, task: &Task) {
        self.data
            .inbox
            .retain(|item| item.task.as_ref().is_none_or(|t| t.id != task.id));
    }
}

impl Api for Mock {
    fn snapshot(&mut self) -> Result<Snapshot> {
        let mut data = self.data.clone();
        data.tasks.retain(|task| !matches!(task.status, Status::Trash | Status::Done));
        data.done.retain(|task| self.data.mine(task));
        data.projects.retain(|project| project.archived_at.is_none() && project.dormant_at.is_none());
        for task in &mut data.tasks {
            task.body = None;
        }
        self.meeting_cards(&mut data.inbox);
        data.inbox = cards(stamp::stamp(&self.data, data.inbox));
        Ok(data)
    }

    fn task(&mut self, task: &Task) -> Result<Task> {
        self.data
            .tasks
            .iter()
            .chain(&self.data.done)
            .find(|t| t.id == task.id || t.num == task.num)
            .cloned()
            .ok_or_else(|| ApiError::local(messages::desktop_mock_base_no_task()))
    }

    fn comments(&mut self, task: &Task) -> Result<Vec<Comment>> {
        Ok(self.comments.get(&task.id).cloned().unwrap_or_default())
    }

    fn load(&mut self, page: &Page) -> Result<Loaded> {
        Ok(match page {
            Page::History(query) => Loaded::History(self.load_history(query)),
            Page::DateWords(_, text) => Loaded::DateWords(date_words(text)),
            Page::Search(query, language) => {
                let needle = query.to_lowercase();
                let hit = |text: &str| text.to_lowercase().contains(&needle);
                let (assets, wins) = self.asse.search(query);
                Loaded::Search(
                    query.clone(),
                    Hits {
                        tasks: self
                            .data
                            .tasks
                            .iter()
                            .filter(|t| hit(&t.title) || hit(&t.reference()))
                            .map(|t| TaskHit {
                                num: t.num,
                                title: t.title.clone(),
                                status: t.status,
                            })
                            .collect(),
                        projects: self
                            .data
                            .projects
                            .iter()
                            .filter(|p| hit(&p.name))
                            .map(|p| ProjectHit { slug: p.slug.clone(), name: p.name.clone() })
                            .collect(),
                        docs: self
                            .docs
                            .iter()
                            .filter(|(_, title, _)| hit(title))
                            .map(|(slug, title, _)| DocSummary { slug: slug.clone(), title: title.clone() })
                            .collect(),
                        ideas: self.ideas.search(query),
                        assets,
                        wins,
                        actors: self
                            .data
                            .actors
                            .iter()
                            .filter(|a| hit(&a.name) || hit(&a.handle) || needle.trim_start_matches('@') == a.handle)
                            .map(|a| ActorHit {
                                handle: a.handle.clone(),
                                name: a.name.clone(),
                                kind: a.kind.clone(),
                                open_count: Some(self.data.tasks.iter().filter(|t| t.assignee_id.as_deref() == Some(&a.id)).count() as u32),
                                open_tasks: self
                                    .data
                                    .tasks
                                    .iter()
                                    .filter(|t| t.assignee_id.as_deref() == Some(&a.id))
                                    .take(3)
                                    .map(|t| TaskHit { num: t.num, title: t.title.clone(), status: t.status })
                                    .collect(),
                            })
                            .collect(),
                        date: mock_date(query, *language),
                    },
                )
            }
            Page::Agents(page) => Loaded::Agents(self.load_agents(page)?),
            Page::Keys(page) => Loaded::Keys(self.load_keys(page)?),
            Page::Meetings(page) => Loaded::Meetings(self.load_meetings(page)?),
            Page::Requests(query) => Loaded::Requests(self.load_handoffs(query.outgoing), None),
            Page::Request(id) => Loaded::Requests(self.load_request(id), None),
            Page::HistoryIndex => Loaded::HistoryIndex(self.data.tasks.iter().chain(&self.data.done).cloned().collect()),
            Page::Timeline(slugs) => Loaded::Timeline(self.load_timeline(slugs)),
            Page::TimelineSource(_) => Loaded::TimelineSource(messages::desktop_mock_base_timeline_source().into()),
            Page::Graph(project) => Loaded::Graph(self.graph_links(project)),
            Page::ProjectTasks(slug) => Loaded::ProjectTasks(self.project_tasks(slug)),
            Page::ArchivedProjects => Loaded::ArchivedProjects(
                self.data.projects.iter().filter(|p| p.archived_at.is_some()).cloned().collect()
            ),
            Page::Sources(true) => Loaded::Sources(self.sources.iter().filter(|s| s.status == "processing").cloned().collect()),
            Page::Sources(false) => Loaded::Sources(self.sources.iter().rev().take(5).cloned().collect()),
            Page::Source(id, _) => Loaded::Source(self.sources.iter().find(|s| &s.id == id).cloned()
                .ok_or_else(|| ApiError::local(messages::desktop_mock_base_no_source()))?),
            Page::LinkSearch(_, query) => {
                let query = query.to_lowercase();
                Loaded::LinkHits(self.data.tasks.iter().chain(&self.data.done)
                    .filter(|t| t.title.to_lowercase().contains(&query) || t.reference().to_lowercase() == query || t.num.to_string() == query)
                    .take(8).map(|t| TaskHit { num: t.num, title: t.title.clone(), status: t.status }).collect())
            }
            Page::TaskHistory(num) => Loaded::TaskHistory(self.history.iter()
                .filter(|event| event.after["num"].as_u64() == Some(u64::from(*num)))
                .cloned().collect()),
            Page::Runs(task) => Loaded::Runs(self.runs.iter()
                .filter(|run| task.map_or(run.active, |num| run.task == num)).cloned().collect()),
            Page::Trash => Loaded::TaskList(self.data.tasks.iter().filter(|task| task.status == Status::Trash).cloned().collect()),
            Page::DoneTasks => Loaded::TaskList(self.data.done.clone()),
            Page::Ideas(page) => Loaded::Ideas(self.load_ideas(page)?),
            Page::Asse(page) => Loaded::Asse(self.asse.load(page, &self.data.projects, &self.data.tasks)?),
            Page::Time(page) => Loaded::Time(self.time.load(&self.data, page)?),
        })
    }

    fn edit(&mut self, edit: Edit) -> Result<Outcome> {
        let unchanged = match &edit {
            Edit::Status(t, status, _) => t.status == *status,
            Edit::Update(t, Field::Side(side)) => t.side.as_deref() == Some(*side),
            Edit::Update(t, Field::Project(project)) => &t.project == project,
            Edit::Assign(t, value) => &t.assignee == value && (value.is_some() || t.planned_on.is_none()),
            _ => false,
        };
        if unchanged { return Ok(Outcome::default()); }
        let mut outcome = Outcome::default();
        let before = edit.undo_caption(self.data.me.agent()).is_some().then(|| (self.data.clone(), self.comments.clone()));
        match edit {
            Edit::Selection(jobs) => {
                let checkpoint = self.undo.len();
                let result = crate::api::selection_outcome(jobs, |one| self.edit(one));
                self.undo.truncate(checkpoint + 1);
                return Ok(result);
            }
            Edit::DismissAreaReview(_) => self.data.area_review = None,
            Edit::Area(id, _, enabled) => {
                let area = self.data.areas.iter_mut().find(|area| area.id == id)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_base_no_area()))?;
                area.enabled = enabled;
            }
            Edit::Create(input) => {
                let assignee = input.assignee.as_deref().unwrap_or(&self.data.me.handle);
                let assignee = if input.unassigned {
                    None
                } else {
                    Some(self.data.actors.iter().find(|actor| actor.handle == assignee).cloned()
                        .ok_or_else(|| ApiError::local(messages::desktop_mock_base_no_person()))?)
                };
                if input
                    .project
                    .as_ref()
                    .is_some_and(|p| !self.data.projects.iter().any(|project| project.slug == *p))
                {
                    return Err(ApiError::local(messages::desktop_mock_base_no_project()));
                }
                self.data.tasks.push(Task {
                    id: self.next.to_string(),
                    num: self.next,
                    title: input.title,
                    body: input.body,
                    assignee_id: assignee.as_ref().map(|actor| actor.id.clone()),
                    assignee: assignee.as_ref().map(|actor| actor.handle.clone()),
                    assignee_kind: assignee.as_ref().map(|actor| actor.kind.clone()),
                    creator_kind: Some(self.data.me.kind.clone()),
                    creator_id: Some(self.data.me.id.clone()),
                    creator: Some(self.data.me.handle.clone()),
                    project_id: input.project.clone(),
                    project: input.project,
                    priority: input.priority.unwrap_or_default(),
                    status: input.status,
                    weight: input.weight.or_else(|| Some("easy".into())),
                    side: input.side,
                    due_on: input.due_on,
                    options: input.options,
                    ..Task::default()
                });
                outcome.created = Some(self.next);
                self.next += 1;
            }
            Edit::Comment(task, body) => self.comments.entry(task.id).or_default().push(Comment {
                id: Some(format!("c-{}", self.next * 100)),
                kind: Some("comment".into()),
                author_id: Some(self.data.me.id.clone()),
                author: Some(self.data.me.handle.clone()),
                actor_kind: Some("human".into()),
                body,
                patch: None,
                created_at: Some(Utc::now().to_rfc3339()),
                resolved_at: None,
            }),
            Edit::Status(task, status, _) => {
                self.set_status(&task, task.status_after_change(status, self.data.me.agent()));
                if task.status == Status::Draft {
                    self.drop_cards(&task);
                }
            }
            Edit::Approve(task) => {
                let next = if task.status == Status::Review { Status::Done } else { Status::Todo };
                self.set_status(&task, next);
                self.drop_cards(&task);
            }
            Edit::Reject(task) => {
                let next = if task.status == Status::Review { Status::Todo } else { Status::Trash };
                self.set_status(&task, next);
                self.drop_cards(&task);
            }
            Edit::Claim(task) => {
                let me = self.data.me.handle.clone();
                self.assign(&task, Some(me))?;
                if let Some(task) = self.task_mut(&task) {
                    if task.status == Status::Backlog {
                        task.status = Status::Todo;
                    }
                }
            }
            Edit::Release(task) => {
                self.assign(&task, None)?;
                self.set_status(&task, Status::Todo);
                if let Some(task) = self.task_mut(&task) {
                    task.planned_on = None;
                }
            }
            Edit::Assign(task, handle) => self.assign(&task, handle)?,
            Edit::Block(task, text) => {
                if let Some(task) = self.task_mut(&task) {
                    task.blocker = Some(text);
                }
            }
            Edit::Unblock(task) => {
                if let Some(task) = self.task_mut(&task) {
                    task.blocker = None;
                }
            }
            Edit::Update(task, field) => {
                if matches!(field, Field::Side(_)) && !self.data.project(&task).is_some_and(|p| p.tier.as_deref() == Some("produkt")) {
                    return Err(ApiError::local(messages::errors_side_products_only()));
                }
                if let Some(task) = self.data.tasks.iter_mut().chain(&mut self.data.done).find(|t| t.id == task.id) {
                    match field {
                        Field::Priority(p) => task.priority = p,
                        Field::Weight(w) => task.weight = Some(w.into()),
                        Field::Due(d) => task.due_on = d,
                        Field::Side(side) => task.side = Some(side.into()),
                        Field::Project(p) => {
                            task.project_id.clone_from(&p);
                            task.project = p;
                        }
                    }
                }
            }
            Edit::Answer(task, answer) => {
                if let Some(task) = self.task_mut(&task) {
                    task.answer = Some(answer);
                }
                self.drop_cards(&task);
            }
            Edit::Suggestion(task, comment, apply) => {
                let patch = self
                    .comments
                    .get_mut(&task.id)
                    .and_then(|list| list.iter_mut().find(|c| c.id.as_deref() == Some(&comment)))
                    .map(|c| {
                        c.resolved_at = Some(Utc::now().to_rfc3339());
                        c.patch.clone()
                    });
                if apply {
                    if let (Some(Some(patch)), Some(task)) = (patch, self.task_mut(&task)) {
                        if let Some(title) = patch.get("title").and_then(|t| t.as_str()) {
                            task.title = title.into();
                        }
                    }
                }
                self.data
                    .inbox
                    .retain(|item| item.comment_id.as_deref() != Some(&comment));
            }
            Edit::Inbox(item, action) => {
                if let Some(idea) = item.idea.clone() {
                    match (&item.kind, &action) {
                        (InboxKind::IdeaRevisit, InboxAction::Accept) => {
                            let _ = self.edit_idea(crate::api::ideas::IdeaEdit::new(
                                "idea.reopen",
                                json!({ "id": idea.num }),
                                None,
                                true,
                            ));
                        }
                        (InboxKind::IdeaDraft, InboxAction::Accept) => {
                            let _ = self.edit_idea(crate::api::ideas::IdeaEdit::new(
                                "idea.approve",
                                json!({ "id": idea.num }),
                                None,
                                true,
                            ));
                        }
                        (InboxKind::IdeaDraft, InboxAction::Drop) => {
                            let _ = self.edit_idea(crate::api::ideas::IdeaEdit::new(
                                "idea.reject",
                                json!({ "id": idea.num }),
                                None,
                                true,
                            ));
                        }
                        (InboxKind::IdeaSuggestion, InboxAction::Accept | InboxAction::Drop) => {
                            if let Some(cid) = idea.comment_id {
                                let op = if action == InboxAction::Accept {
                                    "idea.suggestion.apply"
                                } else {
                                    "idea.suggestion.dismiss"
                                };
                                let _ = self.edit_idea(crate::api::ideas::IdeaEdit::new(
                                    op,
                                    json!({ "id": cid }),
                                    None,
                                    true,
                                ));
                            }
                        }
                        _ => {}
                    }
                    self.data.inbox.retain(|card| card.id != item.id);
                    return Ok(Outcome { undo: Some(Undo::Mock), ..Outcome::default() });
                }
                if let Some(task) = item.task.clone() {
                    match (&item.kind, &action) {
                        (_, InboxAction::Pass(handle)) => self.assign(&task, handle.clone())?,
                        (InboxKind::Assigned | InboxKind::Answer, InboxAction::Drop) => {
                            let creator = task.creator.clone();
                            self.assign(&task, creator)?;
                        }
                        (InboxKind::Assigned | InboxKind::Answer, InboxAction::Accept) => {
                            if task.status == Status::Backlog {
                                self.set_status(&task, Status::Todo);
                            }
                        }
                        (InboxKind::Expiry, InboxAction::Accept) => {
                            self.set_status(&task, Status::Backlog);
                        }
                        (_, InboxAction::Answer(index)) => {
                            let answer = task.options.as_ref().and_then(|o| o.get(*index)).cloned();
                            if let Some(row) = self.task_mut(&task) {
                                row.answer = answer;
                            }
                        }
                        (InboxKind::Suggestion, InboxAction::Accept | InboxAction::Drop) => {
                            if let Some(comment) = item.comment_id.clone() {
                                let apply = action == InboxAction::Accept;
                                return self
                                    .edit(Edit::Suggestion(task, comment, apply))
                                    .map(|_| Outcome::default());
                            }
                        }
                        (kind, action) => {
                            if let Some(status) = inbox_status(*kind, action) {
                                self.set_status(&task, status);
                            }
                        }
                    }
                }
                let settled = settled(&item, &action);
                self.data.inbox.retain(|card| !settled.contains(&card.id));
            }
            Edit::Undo(Undo::Mock) => {
                if let Some((snapshot, comments)) = self.undo.pop() {
                    self.data = snapshot;
                    self.comments = comments;
                }
            }
            Edit::Undo(Undo::Remote { .. }) => {
                return Err(ApiError::local(messages::desktop_mock_base_undo_unavailable()));
            }
            Edit::Agents(edit) => return self.edit_agents(edit),
            Edit::Keys(edit) => return self.edit_keys(edit),
            Edit::Meetings(edit) => return self.edit_meetings(edit),
            Edit::StopRequest { id, reason } => return self.stop_request(&id, reason.as_deref()),
            Edit::Language(language, workspace) => {
                if workspace {
                    self.data.me.workspace_language = language.map(str::to_owned);
                } else {
                    self.data.me.language = language.map(str::to_owned);
                }
            }
            Edit::Profile(edit) => {
                if edit.name.as_deref() == Some("") {
                    return Err(ApiError::local(messages::desktop_mock_base_empty_name()));
                }
                if let Some(handle) = edit.new_handle {
                    if self.data.actors.iter().any(|actor| actor.handle == handle) {
                        return Err(ApiError::local(messages::desktop_mock_base_existing_short_name()));
                    }
                    self.data.me.handle = handle;
                }
                if let Some(name) = edit.name {
                    self.data.me.name = name;
                }
                if let Some(actor) = self.data.actors.iter_mut().find(|actor| actor.id == self.data.me.id) {
                    *actor = self.data.me.clone();
                }
            }
            Edit::RevertHistory(id) => return self.revert_history(&id),
            Edit::Project(edit) => return self.edit_project(edit),
            Edit::AddTimeline(entry) => self.add_timeline(entry),
            Edit::RemoveTimeline(id) => return self.remove_timeline(&id),
            Edit::Undo(Undo::ProjectMock(undo)) => self.undo_project(undo),
            Edit::Graph(edit) => return self.edit_graph(edit),
            Edit::Undo(Undo::GraphMock(edit)) => { self.edit_graph(edit)?; }
            Edit::Undo(Undo::Wiki(_)) => return Err(ApiError::local(messages::desktop_mock_base_undo_unavailable())),
            Edit::Undo(Undo::IdeasMock) => {
                self.undo_ideas();
                return Ok(Outcome::default());
            }
            Edit::Idea(edit) => return self.edit_idea(edit),
            Edit::Undo(Undo::TimeMock) => {
                self.time.undo(&mut self.data)?;
                return Ok(Outcome::default());
            }
            Edit::Time(edit) => return self.time.edit(&mut self.data, edit),
            Edit::Ingest(payload) => {
                let id = format!("source-{}", self.sources.len());
                self.sources.push(crate::transcripts::Source {
                    id: id.clone(), kind: "transcript".into(), status: "ready".into(),
                    title: payload["title"].as_str().unwrap_or(messages::desktop_capture_transcript_in(self.data.me.workspace_lang())).into(),
                    text: payload["text"].as_str().map(str::to_string),
                    occurred_at: Utc::now().to_rfc3339(),
                    ..Default::default()
                });
                outcome.source_id = Some(id);
            }
            Edit::RetrySource(id) => {
                let source = self.sources.iter_mut().find(|s| s.id == id)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_base_no_source()))?;
                source.status = "ready".into();
                source.error = None;
                source.voice_failure = None;
                outcome.source_id = Some(id);
            }
            Edit::Voice(payload) => {
                let id = format!("memo-{}", self.next);
                let file = payload["fileId"].as_str().unwrap_or("mock-audio").to_string();
                let title = payload["title"].as_str().unwrap_or(messages::desktop_mock_base_voice_memo_in(self.data.me.workspace_lang())).to_string();
                self.sources.push(crate::transcripts::Source {
                    id: id.clone(), kind: "voice".into(), title: title.clone(), status: "untranscribed".into(),
                    occurred_at: Utc::now().to_rfc3339(), created_by: Some(self.data.me.id.clone()),
                    ..Default::default()
                });
                let receipt = self.edit(Edit::Create(NewTask {
                    title, status: Status::Todo,
                    body: payload["body"].as_str().map(str::to_string),
                    assignee: payload["assignee"].as_str().map(str::to_string),
                    project: payload["project"].as_str().map(str::to_string),
                    priority: serde_json::from_value(payload["priority"].clone()).ok(),
                    unassigned: payload.get("assignee").is_some_and(serde_json::Value::is_null),
                    weight: payload["weight"].as_str().map(str::to_string),
                    side: payload["side"].as_str().map(str::to_string),
                    due_on: payload["dueOn"].as_str().map(str::to_string),
                    options: serde_json::from_value(payload["options"].clone()).ok(),
                }))?;
                if let Some(task) = self.data.tasks.last_mut() {
                    task.source_id = Some(id);
                    task.voice_file_id = Some(file);
                }
                outcome = receipt;
            }
            Edit::Plan(task, on) => {
                if matches!(task.status, Status::Done | Status::Trash | Status::Draft | Status::Review) {
                    return Err(ApiError::local(messages::desktop_mock_base_cannot_plan()));
                }
                let me = self.data.me.clone();
                if let Some(task) = self.task_mut(&task) {
                    plan(task, on, Some(&me));
                }
            }
            Edit::Extend(task) => {
                if let Some(task) = self.task_mut(&task) {
                    let now = Utc::now();
                    let expiry = task.expires_at.unwrap_or(now).max(now);
                    task.expires_at = Some(expiry + TimeDelta::days(7));
                }
            }
            Edit::Restore(task, reason, status) => {
                self.set_status(&task, status);
                if !reason.is_empty() { self.edit(Edit::Comment(task, reason))?; }
            }
            Edit::Request(edit) => {
                if let crate::requests::Reply::Verdict("yes", _)
                    | crate::requests::Reply::Text(_)
                    | crate::requests::Reply::ActionDone
                    | crate::requests::Reply::Acknowledge = &edit.reply {
                    if let Some(task) = edit.item.task.as_ref().and_then(|t| self.task_mut(t)) {
                        task.updated_at = Some(Utc::now().to_rfc3339());
                    }
                }
                self.data.inbox.retain(|card| card.id != edit.item.id);
            }
            Edit::Clear(item, _) | Edit::RevertChange(item, _) => {
                let rows = item.row_ids();
                self.data.inbox.retain(|row| !rows.contains(&row.id));
            }
            Edit::Drafts { card, approve, rows } => {
                for task in Edit::draft_tasks(&card, &rows) {
                    self.set_status(&task, if approve { Status::Todo } else { Status::Trash });
                }
                // The mock keeps the server's rows; the snapshot groups what is left.
                self.data.inbox.retain(|row| !rows.contains(&row.id));
            }
            Edit::DigestLine { row, line } => {
                if let Some(digest) = self.data.inbox.iter_mut().find(|item| item.id == row).and_then(|item| item.digest.as_mut()) {
                    if let Some(found) = digest.lines.iter_mut().find(|l| l.id == line.id) {
                        found.resolved = true;
                        found.resolution = Some(line.settled_as().into());
                    }
                }
            }
            Edit::Records(items) => {
                for item in &items {
                    if let (InboxKind::Draft, Some(task)) = (item.kind, &item.task) {
                        self.set_status(task, Status::Todo);
                    }
                }
                let rows: Vec<String> = items.iter().flat_map(InboxItem::row_ids).collect();
                self.data.inbox.retain(|row| !rows.contains(&row.id));
            }
            Edit::Panel(write) => {
                use crate::task_detail::Write;
                match write {
                    Write::Stand(num, [goal, done, next, where_, open]) => {
                        let me = &self.data.me.id;
                        let task = self.data.tasks.iter_mut().chain(&mut self.data.done)
                            .find(|task| task.num == num).ok_or_else(|| ApiError::local(messages::desktop_mock_base_no_task()))?;
                        let taken_over_at = task.stand.as_ref().and_then(|stand| stand.taken_over_at.clone())
                            .or_else(|| {
                                (task.assignee_id.as_ref() == Some(me) && task.creator_id.as_ref() != Some(me))
                                    .then(|| Utc::now().to_rfc3339())
                            });
                        task.stand = Some(Stand { goal, done, next, where_, open, current: true, taken_over_at });
                    }
                    Write::Update(num, patch) => {
                        let task = self.data.tasks.iter_mut().chain(&mut self.data.done)
                            .find(|task| task.num == num).ok_or_else(|| ApiError::local(messages::desktop_mock_base_no_task()))?;
                        if let Some(title) = patch["title"].as_str() { task.title = title.into(); }
                        if let Some(body) = patch.get("body") { task.body = body.as_str().map(str::to_string); }
                        if let Some(due) = patch.get("dueOn") { task.due_on = due.as_str().map(str::to_string); }
                        if let Some(side) = patch.get("side") { task.side = side.as_str().map(str::to_string); }
                        if let Some(options) = patch.get("options") {
                            task.options = serde_json::from_value(options.clone()).ok();
                            task.answer = None;
                        }
                    }
                    Write::Link { task, other, kind, remove } => {
                        for num in [task, other] {
                            if let Some(record) = self.data.tasks.iter_mut().chain(&mut self.data.done)
                                .find(|record| record.num == num) {
                                let links = record.links.get_or_insert_with(Vec::new);
                                if remove {
                                    links.retain(|link| link.kind != kind || ![task, other].contains(&link.from) || ![task, other].contains(&link.to));
                                } else {
                                    links.push(Link { from: task, to: other, kind: kind.clone() });
                                }
                            }
                        }
                    }
                    Write::Assign { task, selection } => {
                        let agent = selection.as_ref().and_then(|s| s["agent"].as_str()).unwrap_or("claude-toni").to_owned();
                        let record = self.data.tasks.iter_mut().find(|t| t.num == task)
                            .ok_or_else(|| ApiError::local(messages::desktop_mock_base_no_task()))?;
                        record.run_preference = Some(crate::api::agents::RunPreference {
                            agent_id: agent.clone(),
                            worker_id: selection.as_ref().and_then(|s| s["workerId"].as_str()).map(Into::into),
                            harness: selection.as_ref().and_then(|s| s["harness"].as_str()).unwrap_or("claude").into(),
                            model: None,
                            effort: None,
                        });
                        record.assignee = Some(agent.clone());
                        record.assignee_id = Some(agent);
                    }
                    Write::Resume { id, .. } => {
                        if let Some(run) = self.runs.iter_mut().find(|run| run.id == id) {
                            run.awaiting_answer = false;
                            run.state = "running".into();
                        }
                    }
                    Write::Acknowledge { task, .. } => {
                        if let Some(record) = self.data.tasks.iter_mut().find(|t| t.num == task) {
                            record.uncertain_run_id = None;
                        }
                    }
                    Write::CancelRun(id) => {
                        if let Some(run) = self.runs.iter_mut().find(|run| run.id == id) {
                            run.cancel_requested_at = Some(Utc::now().to_rfc3339());
                        }
                    }
                    Write::Revert(id) => {
                        if self.history.iter().any(|event| event.id == id) {
                            self.history.insert(0, HistoryEvent {
                                id: format!("revert-{id}"), op: "history.revert".into(), reverts_id: Some(id),
                                at: Utc::now().to_rfc3339(), ..Default::default()
                            });
                        }
                    }
                }
            }
            Edit::Asse(edit) => return self.asse.edit(edit, &self.data.actors, &mut self.data.tasks, &mut self.next),
            Edit::Undo(Undo::AsseMock) => {
                self.asse.pop_undo();
                return Ok(Outcome::default());
            }
        }
        if let Some(before) = before {
            self.undo.push(before);
            outcome.undo = Some(Undo::Mock);
        }
        Ok(outcome)
    }
}

/// The card's items an action settles: those the server clears with the operation, plus those
/// the app clears afterwards (`api::inbox_clears`). The rest stay for the task's next card.
fn settled(item: &InboxItem, action: &InboxAction) -> Vec<String> {
    use InboxKind::*;
    const ALL: &[InboxKind] = &[Assigned, Draft, Expiry, Answer, Approval, Suggestion, Mention];
    let backlog = item.task.as_ref().is_some_and(|task| task.status == Status::Backlog);
    let kinds: &[InboxKind] = match (item.kind, action) {
        (_, InboxAction::Answer(_)) => &[Answer, Assigned],
        (_, InboxAction::Pass(_)) => &[Assigned, Answer, Draft],
        (Assigned | Answer, InboxAction::Accept) if backlog => &[Assigned, Answer, Expiry],
        (Assigned | Answer, _) => &[Assigned, Answer],
        (Expiry | Draft, InboxAction::Drop) | (Approval, InboxAction::Accept) => ALL,
        (kind, _) => &[kind][..],
    };
    std::iter::once((&item.id, item.kind))
        .chain(item.also.iter().map(|(id, kind)| (id, *kind)))
        .filter(|(_, kind)| kinds.contains(kind))
        .map(|(id, _)| id.clone())
        .collect()
}

/// A few of `time.parse`'s words, enough for the palette's date entries in the mock.
fn mock_date(text: &str, language: crate::i18n::Lang) -> Option<DateParse> {
    use chrono::{Datelike, Duration, Local};
    let today = Local::now().date_naive();
    let day = |offset: i64| (today + Duration::days(offset)).format("%Y-%m-%d").to_string();
    let lower = text.trim().to_lowercase();
    let found = if let Some(raw) = ["übermorgen", "day after tomorrow"].into_iter().find(|raw| lower.contains(raw)) { // i18n-ignore: phrases recognised by the demo parser
        DateMatch { raw: raw.into(), label: messages::desktop_mock_base_day_after_tomorrow_in(language).into(), date: Some(day(2)), range: None }
    } else if let Some(raw) = ["in einer woche", "in a week"].into_iter().find(|raw| lower.contains(raw)) { // i18n-ignore: phrases recognised by the demo parser
        DateMatch { raw: raw.into(), label: messages::desktop_mock_base_in_aweek_in(language).into(), date: Some(day(7)), range: None }
    } else if let Some(raw) = ["letzte woche", "last week"].into_iter().find(|raw| lower.contains(raw)) { // i18n-ignore: phrases recognised by the demo parser
        let monday = -(i64::from(today.weekday().num_days_from_monday())) - 7;
        DateMatch {
            raw: raw.into(),
            label: messages::desktop_mock_base_last_week_in(language).into(),
            date: None,
            range: Some(DateRange { from: day(monday), to: day(monday + 6) }),
        }
    } else {
        return Some(DateParse { today: day(0), found: None });
    };
    Some(DateParse { today: day(0), found: Some(found) })
}

/// Planning a task for a day puts it on the list (a running one keeps running); no day sends
/// it back to the backlog. The same on the server and in the optimistic view.
pub fn plan(task: &mut crate::api::Task, on: Option<String>, me: Option<&Actor>) {
    task.status = match (&on, task.status) {
        (Some(_), Status::Doing) => Status::Doing,
        (Some(_), _) => Status::Todo,
        (None, _) => Status::Backlog,
    };
    if on.is_some() {
        task.expires_at = None;
        if task.assignee_id.is_none() && task.assignee.is_none() && let Some(me) = me {
            task.assignee_id = Some(me.id.clone());
            task.assignee = Some(me.handle.clone());
            task.assignee_kind = Some(me.kind.clone());
        }
    }
    if on.is_none() { task.expires_at = task.due_on.is_none().then(|| Utc::now() + TimeDelta::days(7)); }
    task.planned_on = on;
}

/// The demo's reading of a few plain words; the server's `time.parse` knows many more.
fn date_words(text: &str) -> Option<crate::api::DateMatch> {
    use chrono::{Datelike, Days};
    let today = crate::views::today_date();
    let words = text.trim().to_lowercase();
    let words = words.trim_start_matches("am ").trim_start_matches("nächsten ").trim_start_matches("kommenden ").trim_start_matches("on ").trim_start_matches("next "); // i18n-ignore: phrases recognised by the demo parser
    const DAYS: [&str; 7] = ["montag", "dienstag", "mittwoch", "donnerstag", "freitag", "samstag", "sonntag"];
    const DAYS_EN: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
    let date = match words {
        "heute" | "today" => today,
        "morgen" | "tomorrow" => today + Days::new(1),
        "übermorgen" | "day after tomorrow" => today + Days::new(2), // i18n-ignore: phrases recognised by the demo parser
        "in einer woche" | "nächste woche" | "in a week" | "next week" => today + Days::new(7), // i18n-ignore: phrases recognised by the demo parser
        day => {
            let index = DAYS.iter().zip(DAYS_EN).position(|(de,en)| *de == day || en == day)? as u32;
            let ahead = (index + 7 - today.weekday().num_days_from_monday()) % 7;
            today + Days::new(u64::from(if ahead == 0 { 7 } else { ahead }))
        }
    };
    Some(crate::api::DateMatch {
        date: Some(date.to_string()),
        label: messages::desktop_mock_base_parsed_date(
            date.day(),
            date.month(),
            messages::desktop_mock_base_weekday(&format!("d{}", date.weekday().num_days_from_monday())),
        ),
        ..Default::default()
    })
}
