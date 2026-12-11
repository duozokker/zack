use crate::i18n::messages;
use crate::api::{asse::*, ApiError, Outcome, Result, Status, Task, Undo};
use chrono::{TimeDelta, Utc};
use serde_json::Value;

#[derive(Clone)]
struct MockAsset {
    id: String,
    kind: String,
    title: String,
    summary: String,
    notes: String,
    tags: Vec<String>,
    status: Option<String>,
    value: u8,
    effort: u8,
    confidence: u8,
    project: Option<String>,
    relationship: Option<String>,
    use_for: Option<String>,
    last_contact: Option<String>,
    expected_effect: Option<String>,
    archived_at: Option<String>,
    agent_written: bool,
}

impl MockAsset {
    fn to_row(&self) -> Asset {
        Asset {
            id: self.id.clone(),
            title: self.title.clone(),
            kind: self.kind.clone(),
            status: self.status.clone(),
            summary: self.summary.clone(),
            tags: self.tags.clone(),
            value: self.value,
            effort: self.effort,
            confidence: self.confidence,
            project: self.project.clone(),
            agent_written: self.agent_written,
            use_for: self.use_for.clone(),
            last_contact: self.last_contact.clone(),
            expected_effect: self.expected_effect.clone(),
        }
    }
}

#[derive(Clone)]
struct AsseSnapshot {
    assets: Vec<MockAsset>,
    metrics: Vec<AssetMetric>,
    links: Vec<PortfolioLink>,
    wins: Vec<Win>,
    routines: Vec<Routine>,
    runs: Vec<(String, RoutineRun)>,
}

pub(super) struct AsseMock {
    assets: Vec<MockAsset>,
    metrics: Vec<AssetMetric>,
    links: Vec<PortfolioLink>,
    wins: Vec<Win>,
    routines: Vec<Routine>,
    runs: Vec<(String, RoutineRun)>,
    ideas: Vec<(String, String)>,
    undo: Vec<AsseSnapshot>,
    next_id: u32,
}

fn day(offset: i64) -> String {
    (Utc::now() + TimeDelta::days(offset))
        .format("%Y-%m-%d")
        .to_string()
}

impl AsseMock {
    pub(super) fn new() -> Self {
        let assets = vec![
            MockAsset {
                id: "11111111-1111-4111-8111-000000000001".into(),
                kind: "produkt".into(),
                title: "Glasurfächer".into(), // i18n-ignore: fictional names
                summary: messages::desktop_mock_asse_inbox_summary().into(),
                notes: messages::desktop_mock_asse_next_step().into(),
                tags: vec!["pilot".into(), "keramik".into()],
                status: Some("aktiv".into()),
                value: 5,
                effort: 3,
                confidence: 5,
                project: Some("tonregal".into()),
                relationship: None,
                use_for: None,
                last_contact: None,
                expected_effect: None,
                archived_at: None,
                agent_written: false,
            },
            MockAsset {
                id: "11111111-1111-4111-8111-000000000002".into(),
                kind: "produkt".into(),
                title: "Taktfächer".into(), // i18n-ignore: fictional names
                summary: messages::desktop_mock_asse_score_summary().into(),
                notes: messages::desktop_mock_asse_score_notes().into(),
                tags: vec!["baustein".into()],
                status: Some("läuft von selbst".into()), // i18n-ignore: status wire values
                value: 4,
                effort: 2,
                confidence: 5,
                project: None,
                relationship: None,
                use_for: None,
                last_contact: None,
                expected_effect: None,
                archived_at: None,
                agent_written: false,
            },
            MockAsset {
                id: "11111111-1111-4111-8111-000000000003".into(),
                kind: "produkt".into(),
                title: "Terminfenster".into(), // i18n-ignore: fictional names
                summary: messages::desktop_mock_asse_booking_summary().into(),
                notes: messages::desktop_mock_asse_booking_notes().into(),
                tags: vec![],
                status: Some("geparkt".into()),
                value: 3,
                effort: 4,
                confidence: 3,
                project: None,
                relationship: None,
                use_for: None,
                last_contact: None,
                expected_effect: None,
                archived_at: None,
                agent_written: false,
            },
            MockAsset {
                id: "11111111-1111-4111-8111-000000000004".into(),
                kind: "produkt".into(),
                title: "Listensteg".into(), // i18n-ignore: fictional names
                summary: messages::desktop_mock_asse_import_summary().into(),
                notes: String::new(),
                tags: vec![],
                status: Some("eingestellt".into()),
                value: 2,
                effort: 4,
                confidence: 4,
                project: None,
                relationship: None,
                use_for: None,
                last_contact: None,
                expected_effect: None,
                archived_at: None,
                agent_written: false,
            },
            MockAsset {
                id: "11111111-1111-4111-8111-000000000005".into(),
                kind: "kontakt".into(),
                title: "Marla Eibensteg".into(), // i18n-ignore: fictional names
                summary: messages::desktop_mock_asse_lead_summary().into(),
                notes: String::new(),
                tags: vec!["netzwerk".into()],
                status: None,
                value: 5,
                effort: 2,
                confidence: 5,
                project: None,
                relationship: Some(messages::desktop_mock_asse_lead_relationship().into()),
                use_for: Some(messages::desktop_mock_asse_lead_access().into()),
                last_contact: Some(day(-1)),
                expected_effect: None,
                archived_at: None,
                agent_written: false,
            },
            MockAsset {
                id: "11111111-1111-4111-8111-000000000006".into(),
                kind: "kontakt".into(),
                title: "Jorin Kiesbogen".into(), // i18n-ignore: fictional names
                summary: messages::desktop_mock_asse_editor_summary().into(),
                notes: String::new(),
                tags: vec![],
                status: None,
                value: 5,
                effort: 2,
                confidence: 4,
                project: None,
                relationship: Some(messages::desktop_mock_asse_editor_relationship().into()),
                use_for: Some(messages::desktop_mock_asse_editor_reach().into()),
                last_contact: Some(day(-3)),
                expected_effect: None,
                archived_at: None,
                agent_written: false,
            },
            MockAsset {
                id: "11111111-1111-4111-8111-000000000007".into(),
                kind: "kontakt".into(),
                title: "Nele Talriss".into(), // i18n-ignore: fictional names
                summary: messages::desktop_mock_asse_onboard_summary().into(),
                notes: String::new(),
                tags: vec![],
                status: None,
                value: 4,
                effort: 1,
                confidence: 4,
                project: None,
                relationship: None,
                use_for: Some(messages::desktop_mock_asse_onboard_use().into()),
                last_contact: Some(day(-9)),
                expected_effect: None,
                archived_at: None,
                agent_written: false,
            },
            MockAsset {
                id: "11111111-1111-4111-8111-000000000008".into(),
                kind: "hebel".into(),
                title: messages::desktop_mock_asse_workflow_example().into(),
                summary: messages::desktop_mock_asse_workflow_summary().into(),
                notes: messages::desktop_mock_asse_template().into(),
                tags: vec!["vertrieb".into()],
                status: Some("automatisiert".into()),
                value: 5,
                effort: 1,
                confidence: 4,
                project: None,
                relationship: None,
                use_for: None,
                last_contact: None,
                expected_effect: Some(messages::desktop_mock_asse_workflow_effect().into()),
                archived_at: None,
                agent_written: false,
            },
            MockAsset {
                id: "11111111-1111-4111-8111-000000000009".into(),
                kind: "hebel".into(),
                title: messages::desktop_mock_asse_partner_email().into(),
                summary: messages::desktop_mock_asse_partner_summary().into(),
                notes: String::new(),
                tags: vec!["netzwerk".into()],
                status: Some("läuft".into()), // i18n-ignore: status wire values
                value: 5,
                effort: 2,
                confidence: 4,
                project: None,
                relationship: None,
                use_for: None,
                last_contact: None,
                expected_effect: Some(messages::desktop_mock_asse_partner_effect().into()),
                archived_at: None,
                agent_written: false,
            },
            MockAsset {
                id: "11111111-1111-4111-8111-000000000010".into(),
                kind: "hebel".into(),
                title: messages::desktop_mock_asse_pilot_office_hours().into(),
                summary: messages::desktop_mock_asse_pilot_summary().into(),
                notes: String::new(),
                tags: vec![],
                status: Some("idee".into()),
                value: 3,
                effort: 3,
                confidence: 3,
                project: None,
                relationship: None,
                use_for: None,
                last_contact: None,
                expected_effect: Some(messages::desktop_mock_asse_pilot_effect().into()),
                archived_at: None,
                agent_written: false,
            },
        ];

        let mut metrics = Vec::new();
        for (idx, (asset_id, label, vals)) in [
            ("11111111-1111-4111-8111-000000000001", messages::desktop_mock_asse_studios_with_sets(), vec![17.0, 13.0, 9.0, 6.0]),
            ("11111111-1111-4111-8111-000000000002", messages::desktop_mock_asse_marked_passages(), vec![73.0, 61.0, 47.0, 32.0]),
            ("11111111-1111-4111-8111-000000000003", messages::desktop_mock_asse_testing_teams(), vec![6.0, 4.0, 3.0]),
        ]
        .into_iter()
        .enumerate()
        {
            for (step, val) in vals.into_iter().enumerate() {
                metrics.push(AssetMetric {
                    id: format!("m-{idx}-{step}"),
                    asset_id: asset_id.into(),
                    label: label.into(),
                    value: val,
                    at: day(-(step as i64) * 7),
                    agent_written: false,
                });
            }
        }

        let links = vec![
            PortfolioLink {
                id: "l-1".into(),
                from: "asset:11111111-1111-4111-8111-000000000005".into(),
                to: "asset:11111111-1111-4111-8111-000000000001".into(),
                label: messages::desktop_mock_asse_opens_doors().into(),
                note: messages::desktop_mock_asse_kiln_introductions().into(),
                agent_written: false,
            },
            PortfolioLink {
                id: "l-2".into(),
                from: "asset:11111111-1111-4111-8111-000000000005".into(),
                to: "asset:11111111-1111-4111-8111-000000000008".into(),
                label: messages::desktop_mock_asse_supplies_examples().into(),
                note: String::new(),
                agent_written: false,
            },
            PortfolioLink {
                id: "l-3".into(),
                from: "asset:11111111-1111-4111-8111-000000000006".into(),
                to: "asset:11111111-1111-4111-8111-000000000009".into(),
                label: messages::desktop_mock_asse_shares_network().into(),
                note: String::new(),
                agent_written: false,
            },
            PortfolioLink {
                id: "l-4".into(),
                from: "asset:11111111-1111-4111-8111-000000000009".into(),
                to: "asset:11111111-1111-4111-8111-000000000002".into(),
                label: messages::desktop_mock_asse_introduces().into(),
                note: String::new(),
                agent_written: false,
            },
            PortfolioLink {
                id: "l-5".into(),
                from: "asset:11111111-1111-4111-8111-000000000008".into(),
                to: "asset:11111111-1111-4111-8111-000000000001".into(),
                label: messages::desktop_mock_asse_shows_workflow().into(),
                note: String::new(),
                agent_written: false,
            },
            PortfolioLink {
                id: "l-6".into(),
                from: "asset:11111111-1111-4111-8111-000000000007".into(),
                to: "asset:11111111-1111-4111-8111-000000000003".into(),
                label: messages::desktop_mock_asse_tested().into(),
                note: String::new(),
                agent_written: false,
            },
            PortfolioLink {
                id: "l-7".into(),
                from: "asset:11111111-1111-4111-8111-000000000001".into(),
                to: "project:tonregal".into(),
                label: messages::desktop_mock_asse_belongs_to().into(),
                note: String::new(),
                agent_written: false,
            },
            PortfolioLink {
                id: "l-8".into(),
                from: "asset:11111111-1111-4111-8111-000000000002".into(),
                to: "idea:22222222-2222-4222-8222-000000000001".into(),
                label: messages::desktop_mock_asse_supports_idea().into(),
                note: String::new(),
                agent_written: false,
            },
        ];

        let wins = vec![
            Win {
                id: "w-1".into(),
                sentence: messages::desktop_mock_asse_studio_quote().into(),
                kind: "lob".into(),
                at: day(-1),
                contact_id: Some("11111111-1111-4111-8111-000000000005".into()),
                contact: Some("Marla Eibensteg".into()), // i18n-ignore: fictional names
                of: Some("asset:11111111-1111-4111-8111-000000000001".into()),
                pinned: true,
                agent_written: false,
                evidence: Some(messages::desktop_mock_asse_pilot_interview().into()),
                source_id: None,
            },
            Win {
                id: "w-2".into(),
                sentence: messages::desktop_mock_asse_paying_win().into(),
                kind: "zahlender-kunde".into(),
                at: day(-2),
                contact_id: None,
                contact: None,
                of: Some("asset:11111111-1111-4111-8111-000000000001".into()),
                pinned: false,
                agent_written: false,
                evidence: None,
                source_id: None,
            },
            Win {
                id: "w-3".into(),
                sentence: messages::desktop_mock_asse_newsletter_win().into(),
                kind: "meilenstein".into(),
                at: day(-4),
                contact_id: Some("11111111-1111-4111-8111-000000000006".into()),
                contact: Some("Jorin Kiesbogen".into()), // i18n-ignore: fictional names
                of: Some("asset:11111111-1111-4111-8111-000000000009".into()),
                pinned: false,
                agent_written: false,
                evidence: None,
                source_id: None,
            },
            Win {
                id: "w-4".into(),
                sentence: messages::desktop_mock_asse_score_win().into(),
                kind: "zahl".into(),
                at: day(-6),
                contact_id: None,
                contact: None,
                of: Some("asset:11111111-1111-4111-8111-000000000002".into()),
                pinned: false,
                agent_written: true,
                evidence: None,
                source_id: None,
            },
            Win {
                id: "w-5".into(),
                sentence: messages::desktop_mock_asse_booking_win().into(),
                kind: "launch".into(),
                at: day(-30),
                contact_id: None,
                contact: None,
                of: Some("asset:11111111-1111-4111-8111-000000000003".into()),
                pinned: true,
                agent_written: false,
                evidence: None,
                source_id: None,
            },
            Win {
                id: "w-6".into(),
                sentence: messages::desktop_mock_asse_pilot_renewal().into(),
                kind: "abschluss".into(),
                at: day(-12),
                contact_id: Some("11111111-1111-4111-8111-000000000005".into()),
                contact: Some("Marla Eibensteg".into()), // i18n-ignore: fictional names
                of: Some("asset:11111111-1111-4111-8111-000000000001".into()),
                pinned: false,
                agent_written: false,
                evidence: None,
                source_id: None,
            },
        ];

        let run1 = RoutineRun {
            id: "rr-1".into(),
            at: format!("{}T09:15:00Z", day(-1)),
            scheduled_on: Some(day(-1)),
            skipped: None,
            task: Some(43),
            task_status: Some(Status::Done),
            evidence: Some(messages::desktop_mock_asse_note_evidence().into()),
        };
        let run2 = RoutineRun {
            id: "rr-2".into(),
            at: format!("{}T09:15:00Z", day(-2)),
            scheduled_on: Some(day(-2)),
            skipped: Some("previous-open".into()),
            task: None,
            task_status: None,
            evidence: None,
        };
        let run3 = RoutineRun {
            id: "rr-3".into(),
            at: format!("{}T10:00:00Z", day(-3)),
            scheduled_on: Some(day(-3)),
            skipped: None,
            task: Some(48),
            task_status: Some(Status::Doing),
            evidence: Some(messages::desktop_mock_asse_reply_evidence().into()),
        };

        let routines = vec![
            Routine {
                id: "r-1".into(),
                title: messages::desktop_mock_asse_prepare_example().into(),
                body: messages::desktop_mock_asse_prepare_example_body().into(),
                time: "09:15".into(),
                weekdays: vec![1, 2, 3, 4, 5],
                every_weeks: 1,
                paused_at: None,
                asset_id: Some("11111111-1111-4111-8111-000000000008".into()),
                weight: "easy".into(),
                agent_written: false,
                assignee: "claude-toni".into(),
                assignee_kind: "agent".into(),
                project: "tonregal".into(),
                total: 2,
                completed: 1,
                since: Some(format!("{}T09:15:00Z", day(-10))),
                recent: vec![run1.clone(), run2.clone()],
            },
            Routine {
                id: "r-2".into(),
                title: messages::desktop_mock_asse_collect_replies().into(),
                body: messages::desktop_mock_asse_collect_replies_body().into(),
                time: "10:00".into(),
                weekdays: vec![3],
                every_weeks: 1,
                paused_at: None,
                asset_id: Some("11111111-1111-4111-8111-000000000009".into()),
                weight: "easy".into(),
                agent_written: false,
                assignee: "toni".into(),
                assignee_kind: "human".into(),
                project: "tonregal".into(),
                total: 1,
                completed: 0,
                since: Some(format!("{}T10:00:00Z", day(-3))),
                recent: vec![run3.clone()],
            },
        ];

        Self {
            assets,
            metrics,
            links,
            wins,
            routines,
            runs: vec![
                ("r-1".into(), run1),
                ("r-1".into(), run2),
                ("r-2".into(), run3),
            ],
            ideas: vec![(
                "idea:22222222-2222-4222-8222-000000000001".into(),
                messages::desktop_mock_asse_shared_glaze_index().into(),
            )],
            undo: Vec::new(),
            next_id: 100,
        }
    }

    pub(super) fn clear_all(&mut self) {
        self.assets.clear();
        self.metrics.clear();
        self.links.clear();
        self.wins.clear();
        self.routines.clear();
        self.runs.clear();
        self.ideas.clear();
    }

    fn snapshot(&self) -> AsseSnapshot {
        AsseSnapshot {
            assets: self.assets.clone(),
            metrics: self.metrics.clone(),
            links: self.links.clone(),
            wins: self.wins.clone(),
            routines: self.routines.clone(),
            runs: self.runs.clone(),
        }
    }

    fn push_undo(&mut self) {
        let snap = self.snapshot();
        self.undo.push(snap);
    }

    pub(super) fn pop_undo(&mut self) {
        if let Some(snap) = self.undo.pop() {
            self.assets = snap.assets;
            self.metrics = snap.metrics;
            self.links = snap.links;
            self.wins = snap.wins;
            self.routines = snap.routines;
            self.runs = snap.runs;
        }
    }

    fn next_uuid(&mut self) -> String {
        self.next_id += 1;
        format!("11111111-1111-4111-8111-{:012}", self.next_id)
    }

    pub(super) fn search(&self, query: &str) -> (Vec<AssetHit>, Vec<WinHit>) {
        let needle = query.to_lowercase();
        let assets = self
            .assets
            .iter()
            .filter(|a| {
                a.archived_at.is_none()
                    && (a.title.to_lowercase().contains(&needle)
                        || a.summary.to_lowercase().contains(&needle)
                        || a.notes.to_lowercase().contains(&needle))
            })
            .take(5)
            .map(|a| AssetHit {
                id: a.id.clone(),
                _kind: Some(a.kind.clone()),
                title: a.title.clone(),
            })
            .collect();
        let wins = self
            .wins
            .iter()
            .filter(|w| {
                w.sentence.to_lowercase().contains(&needle)
                    || w.contact
                        .as_deref()
                        .is_some_and(|c| c.to_lowercase().contains(&needle))
            })
            .take(5)
            .map(|w| WinHit {
                id: w.id.clone(),
                title: w.sentence.clone(),
                _kind: Some(w.kind.clone()),
            })
            .collect();
        (assets, wins)
    }

    fn map_data(&self, projects: &[crate::api::Project]) -> PortfolioMap {
        let mut nodes: Vec<MapNode> = self
            .assets
            .iter()
            .filter(|a| a.archived_at.is_none())
            .map(|a| MapNode {
                id: ref_for(&a.id),
                kind: a.kind.clone(),
                title: a.title.clone(),
                status: a.status.clone(),
                value: Some(a.value),
                effort: Some(a.effort),
                confidence: Some(a.confidence),
            })
            .collect();
        for project in projects {
            nodes.push(MapNode {
                id: format!("project:{}", project.slug),
                kind: "project".into(),
                title: project.name.clone(),
                status: None,
                value: None,
                effort: None,
                confidence: None,
            });
        }
        for (id, title) in &self.ideas {
            nodes.push(MapNode {
                id: id.clone(),
                kind: "idea".into(),
                title: title.clone(),
                status: None,
                value: None,
                effort: None,
                confidence: None,
            });
        }
        let edges = self
            .links
            .iter()
            .filter(|e| {
                nodes.iter().any(|n| n.id == e.from) && nodes.iter().any(|n| n.id == e.to)
            })
            .cloned()
            .collect();
        PortfolioMap { nodes, edges }
    }

    fn asset_metrics(&self, id: &str) -> Vec<AssetMetric> {
        let mut rows: Vec<_> = self
            .metrics
            .iter()
            .filter(|m| m.asset_id == id)
            .cloned()
            .collect();
        rows.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.id.cmp(&a.id)));
        rows
    }

    fn routines_for(&self, asset_id: Option<&str>, active_only: bool) -> Vec<Routine> {
        let mut list: Vec<Routine> = self
            .routines
            .iter()
            .filter(|r| {
                (!active_only || r.paused_at.is_none())
                    && asset_id.is_none_or(|id| r.asset_id.as_deref() == Some(id))
            })
            .cloned()
            .map(|mut r| {
                let mut runs: Vec<_> = self
                    .runs
                    .iter()
                    .filter(|(rid, _)| rid == &r.id)
                    .map(|(_, run)| run.clone())
                    .collect();
                runs.sort_by(|a, b| b.at.cmp(&a.at));
                r.total = runs.len();
                r.completed = runs
                    .iter()
                    .filter(|run| run.task_status == Some(Status::Done))
                    .count();
                r.since = runs.last().map(|run| run.at.clone());
                r.recent = runs.into_iter().take(4).collect();
                r
            })
            .collect();
        list.sort_by(|a, b| a.title.cmp(&b.title));
        list
    }

    pub(super) fn load(
        &self,
        page: &AssePage,
        projects: &[crate::api::Project],
        tasks: &[Task],
    ) -> Result<AsseLoaded> {
        Ok(match page {
            AssePage::Overview => {
                let mut products: Vec<ProductOverview> = self
                    .assets
                    .iter()
                    .filter(|a| a.archived_at.is_none() && a.kind == "produkt")
                    .map(|a| {
                        let numbers = self.asset_metrics(&a.id);
                        let latest = numbers.first().cloned();
                        let previous = latest.as_ref().and_then(|cur| {
                            numbers
                                .iter()
                                .find(|m| m.label == cur.label && m.id != cur.id)
                        });
                        let trend = latest
                            .as_ref()
                            .zip(previous)
                            .map(|(cur, prev)| cur.value - prev.value);
                        ProductOverview {
                            id: a.id.clone(),
                            title: a.title.clone(),
                            kind: a.kind.clone(),
                            status: a.status.clone(),
                            summary: a.summary.clone(),
                            tags: a.tags.clone(),
                            value: a.value,
                            effort: a.effort,
                            confidence: a.confidence,
                            project: a.project.clone(),
                            agent_written: a.agent_written,
                            latest,
                            trend,
                        }
                    })
                    .collect();
                products.sort_by(|a, b| a.title.cmp(&b.title));
                let mut contacts: Vec<Asset> = self
                    .assets
                    .iter()
                    .filter(|a| a.archived_at.is_none() && a.kind == "kontakt")
                    .map(MockAsset::to_row)
                    .collect();
                contacts.sort_by(|a, b| {
                    b.confidence
                        .cmp(&a.confidence)
                        .then_with(|| b.value.cmp(&a.value))
                });
                contacts.truncate(6);
                let mut latest_wins = self.wins.clone();
                latest_wins.sort_by(|a, b| b.at.cmp(&a.at));
                let pinned_wins: Vec<Win> = latest_wins
                    .iter()
                    .filter(|w| w.pinned)
                    .take(8)
                    .cloned()
                    .collect();
                latest_wins.truncate(8);
                AsseLoaded::Overview(AssetOverview {
                    products,
                    latest_wins,
                    pinned_wins,
                    routines: self.routines_for(None, true),
                    contacts,
                })
            }
            AssePage::Map => AsseLoaded::Map(self.map_data(projects)),
            AssePage::List { kind, status, query } => {
                let needle = query.as_deref().unwrap_or("").trim().to_lowercase();
                let mut list: Vec<Asset> = self
                    .assets
                    .iter()
                    .filter(|a| {
                        a.archived_at.is_none()
                            && a.kind == *kind
                            && status.as_ref().is_none_or(|st| a.status.as_ref() == Some(st))
                            && (needle.is_empty()
                                || a.title.to_lowercase().contains(&needle)
                                || a.summary.to_lowercase().contains(&needle)
                                || a.notes.to_lowercase().contains(&needle)
                                || a.use_for
                                    .as_deref()
                                    .is_some_and(|s| s.to_lowercase().contains(&needle))
                                || a.expected_effect
                                    .as_deref()
                                    .is_some_and(|s| s.to_lowercase().contains(&needle)))
                    })
                    .map(MockAsset::to_row)
                    .collect();
                list.sort_by(|a, b| a.title.cmp(&b.title));
                AsseLoaded::List(list)
            }
            AssePage::Detail(id) => {
                let asset = self
                    .assets
                    .iter()
                    .find(|a| a.id == *id)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_asse_no_asset()))?;
                let own_ref = ref_for(id);
                let links = self
                    .links
                    .iter()
                    .filter(|l| l.from == own_ref || l.to == own_ref)
                    .cloned()
                    .collect();
                let mut wins: Vec<Win> = self
                    .wins
                    .iter()
                    .filter(|w| {
                        w.of.as_deref() == Some(own_ref.as_str())
                            || (asset.kind == "kontakt" && w.contact_id.as_deref() == Some(id.as_str()))
                    })
                    .cloned()
                    .collect();
                wins.sort_by(|a, b| b.at.cmp(&a.at));
                let project = asset.project.as_ref().and_then(|slug| {
                    projects
                        .iter()
                        .find(|p| &p.slug == slug)
                        .map(|p| AssetProjectRef {
                            slug: p.slug.clone(),
                            name: p.name.clone(),
                        })
                });
                let open_tasks = project
                    .as_ref()
                    .map(|p| {
                        tasks
                            .iter()
                            .filter(|t| {
                                t.project.as_deref() == Some(p.slug.as_str())
                                    && !matches!(t.status, Status::Done | Status::Trash | Status::Draft)
                            })
                            .map(|t| AssetTaskRef {
                                num: t.num,
                                title: t.title.clone(),
                                status: t.status,
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                AsseLoaded::Detail(Box::new(AssetDetail {
                    id: asset.id.clone(),
                    kind: asset.kind.clone(),
                    title: asset.title.clone(),
                    summary: asset.summary.clone(),
                    notes: asset.notes.clone(),
                    tags: asset.tags.clone(),
                    status: asset.status.clone(),
                    value: asset.value,
                    effort: asset.effort,
                    confidence: asset.confidence,
                    relationship: asset.relationship.clone(),
                    use_for: asset.use_for.clone(),
                    last_contact: asset.last_contact.clone(),
                    expected_effect: asset.expected_effect.clone(),
                    archived_at: asset.archived_at.clone(),
                    agent_written: asset.agent_written,
                    links,
                    wins,
                    metrics: self.asset_metrics(id),
                    open_tasks,
                    routines: self.routines_for(Some(id), false),
                    project,
                }))
            }
            AssePage::Wins { kind, of } => {
                let mut list: Vec<Win> = self
                    .wins
                    .iter()
                    .filter(|w| {
                        kind.as_ref().is_none_or(|k| &w.kind == k)
                            && of.as_ref().is_none_or(|o| w.of.as_ref() == Some(o))
                    })
                    .cloned()
                    .collect();
                list.sort_by(|a, b| b.at.cmp(&a.at));
                AsseLoaded::Wins(list)
            }
            AssePage::Routines(asset_id) => {
                AsseLoaded::Routines(self.routines_for(asset_id.as_deref(), false))
            }
            AssePage::RoutineRuns(id) => {
                let mut runs: Vec<RoutineRun> = self
                    .runs
                    .iter()
                    .filter(|(rid, _)| rid == id)
                    .map(|(_, r)| r.clone())
                    .collect();
                runs.sort_by(|a, b| b.at.cmp(&a.at));
                AsseLoaded::RoutineRuns(runs)
            }
            AssePage::ProjectAssets(slug) => {
                let project_ref = format!("project:{slug}");
                let project_win = self
                    .wins
                    .iter()
                    .filter(|w| w.of.as_deref() == Some(project_ref.as_str()))
                    .max_by(|a, b| a.at.cmp(&b.at));
                let cards = self
                    .assets
                    .iter()
                    .filter(|a| a.archived_at.is_none() && a.project.as_deref() == Some(slug.as_str()))
                    .map(|a| {
                        let own = ref_for(&a.id);
                        let asset_win = self
                            .wins
                            .iter()
                            .filter(|w| w.of.as_deref() == Some(own.as_str()))
                            .max_by(|x, y| x.at.cmp(&y.at));
                        let newest_win = asset_win
                            .into_iter()
                            .chain(project_win)
                            .max_by(|x, y| x.at.cmp(&y.at))
                            .map(|w| w.sentence.clone());
                        ProjectAssetSummary {
                            id: a.id.clone(),
                            kind: a.kind.clone(),
                            status: a.status.clone(),
                            title: a.title.clone(),
                            latest_metric: self.asset_metrics(&a.id).into_iter().next(),
                            newest_win,
                        }
                    })
                    .collect();
                AsseLoaded::ProjectAssets(cards)
            }
        })
    }

    pub(super) fn edit(
        &mut self,
        edit: AsseEdit,
        actors: &[crate::api::Actor],
        tasks: &mut Vec<Task>,
        next_task_num: &mut u32,
    ) -> Result<Outcome> {
        self.push_undo();
        let mut outcome = Outcome {
            undo: Some(Undo::AsseMock),
            ..Outcome::default()
        };
        match edit {
            AsseEdit::CreateAsset { kind, title } => {
                let title = title.trim().to_string();
                if title.is_empty() {
                    self.undo.pop();
                    return Err(ApiError::local(messages::desktop_mock_asse_provide_name()));
                }
                let id = self.next_uuid();
                let status = states_for_kind(&kind).first().map(|s| (*s).to_string());
                self.assets.push(MockAsset {
                    id: id.clone(),
                    kind,
                    title,
                    summary: String::new(),
                    notes: String::new(),
                    tags: Vec::new(),
                    status,
                    value: 3,
                    effort: 3,
                    confidence: 3,
                    project: None,
                    relationship: None,
                    use_for: None,
                    last_contact: None,
                    expected_effect: None,
                    archived_at: None,
                    agent_written: false,
                });
                outcome.created_id = Some(id);
            }
            AsseEdit::UpdateAsset(payload) => {
                let id = payload["id"].as_str().unwrap_or_default();
                let Some(asset) = self.assets.iter_mut().find(|a| a.id == id) else {
                    self.undo.pop();
                    return Err(ApiError::local(messages::desktop_mock_asse_no_asset()));
                };
                if let Some(t) = payload.get("title").and_then(Value::as_str) {
                    if t.trim().is_empty() {
                        self.undo.pop();
                        return Err(ApiError::local(messages::desktop_mock_asse_empty_name()));
                    }
                    asset.title = t.trim().into();
                }
                if let Some(s) = payload.get("summary").and_then(Value::as_str) {
                    asset.summary = s.into();
                }
                if let Some(n) = payload.get("notes").and_then(Value::as_str) {
                    asset.notes = n.into();
                }
                if let Some(tags) = payload.get("tags").and_then(Value::as_array) {
                    asset.tags = tags
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                }
                if let Some(st) = payload.get("status").and_then(Value::as_str) {
                    asset.status = Some(st.into());
                }
                if let Some(p) = payload.get("project") {
                    asset.project = p.as_str().map(str::to_string);
                }
                if let Some(v) = payload.get("relationship") {
                    asset.relationship = v.as_str().map(str::to_string);
                }
                if let Some(v) = payload.get("useFor") {
                    asset.use_for = v.as_str().map(str::to_string);
                }
                if let Some(v) = payload.get("lastContact") {
                    asset.last_contact = v.as_str().map(str::to_string);
                }
                if let Some(v) = payload.get("expectedEffect") {
                    asset.expected_effect = v.as_str().map(str::to_string);
                }
                if let Some(v) = payload.get("value").and_then(Value::as_u64) {
                    asset.value = (v as u8).clamp(1, 5);
                }
                if let Some(v) = payload.get("effort").and_then(Value::as_u64) {
                    asset.effort = (v as u8).clamp(1, 5);
                }
                if let Some(v) = payload.get("confidence").and_then(Value::as_u64) {
                    asset.confidence = (v as u8).clamp(1, 5);
                }
            }
            AsseEdit::RateAsset { id, value, effort, confidence } => {
                let Some(asset) = self.assets.iter_mut().find(|a| a.id == id) else {
                    self.undo.pop();
                    return Err(ApiError::local(messages::desktop_mock_asse_no_asset()));
                };
                if let Some(v) = value {
                    asset.value = v.clamp(1, 5);
                }
                if let Some(e) = effort {
                    asset.effort = e.clamp(1, 5);
                }
                if let Some(c) = confidence {
                    asset.confidence = c.clamp(1, 5);
                }
            }
            AsseEdit::ArchiveAsset(id) => {
                let Some(asset) = self.assets.iter_mut().find(|a| a.id == id) else {
                    self.undo.pop();
                    return Err(ApiError::local(messages::desktop_mock_asse_no_asset()));
                };
                asset.archived_at = Some(Utc::now().to_rfc3339());
            }
            AsseEdit::AddMetric { id, label, value, at } => {
                if !self.assets.iter().any(|a| a.id == id && a.kind == "produkt") {
                    self.undo.pop();
                    return Err(ApiError::local(messages::desktop_mock_asse_metrics_need_product()));
                }
                let mid = self.next_uuid();
                self.metrics.push(AssetMetric {
                    id: mid,
                    asset_id: id,
                    label: label.trim().into(),
                    value,
                    at: at.filter(|s| !s.is_empty()).unwrap_or_else(|| day(0)),
                    agent_written: false,
                });
            }
            AsseEdit::AddLink { from, to, label, note } => {
                if from == to || from.is_empty() || to.is_empty() || label.trim().is_empty() {
                    self.undo.pop();
                    return Err(ApiError::local(messages::desktop_mock_asse_choose_link()));
                }
                let id = self.next_uuid();
                self.links.insert(
                    0,
                    PortfolioLink {
                        id,
                        from,
                        to,
                        label: label.trim().into(),
                        note: note.trim().into(),
                        agent_written: false,
                    },
                );
            }
            AsseEdit::RemoveLink(id) => {
                self.links.retain(|l| l.id != id);
            }
            AsseEdit::AddWin(payload) => {
                let sentence = payload["sentence"].as_str().unwrap_or("").trim().to_string();
                if sentence.is_empty() {
                    self.undo.pop();
                    return Err(ApiError::local(messages::desktop_mock_asse_write_win()));
                }
                let contact_id = payload.get("contactId").and_then(Value::as_str).map(str::to_string);
                let contact = contact_id.as_ref().and_then(|cid| {
                    self.assets
                        .iter()
                        .find(|a| &a.id == cid)
                        .map(|a| a.title.clone())
                });
                let id = self.next_uuid();
                self.wins.insert(
                    0,
                    Win {
                        id,
                        sentence,
                        kind: payload["kind"]
                            .as_str()
                            .unwrap_or("meilenstein")
                            .into(),
                        at: payload
                            .get("at")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(|| day(0)),
                        contact_id,
                        contact,
                        of: payload.get("of").and_then(Value::as_str).map(str::to_string),
                        pinned: payload.get("pinned").and_then(Value::as_bool).unwrap_or(false),
                        agent_written: false,
                        evidence: None,
                        source_id: None,
                    },
                );
            }
            AsseEdit::UpdateWin(payload) => {
                let id = payload["id"].as_str().unwrap_or_default();
                let contact_name = payload
                    .get("contactId")
                    .and_then(Value::as_str)
                    .and_then(|cid| self.assets.iter().find(|a| a.id == cid).map(|a| a.title.clone()));
                let Some(win) = self.wins.iter_mut().find(|w| w.id == id) else {
                    self.undo.pop();
                    return Err(ApiError::local(messages::desktop_mock_asse_no_win()));
                };
                if let Some(s) = payload.get("sentence").and_then(Value::as_str) {
                    win.sentence = s.trim().into();
                }
                if let Some(k) = payload.get("kind").and_then(Value::as_str) {
                    win.kind = k.into();
                }
                if let Some(a) = payload.get("at").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    win.at = a.into();
                }
                if let Some(p) = payload.get("pinned").and_then(Value::as_bool) {
                    win.pinned = p;
                }
                if let Some(of) = payload.get("of") {
                    win.of = of.as_str().map(str::to_string);
                }
                if let Some(cid) = payload.get("contactId") {
                    win.contact_id = cid.as_str().map(str::to_string);
                    win.contact = contact_name;
                }
            }
            AsseEdit::RemoveWin(id) => {
                self.wins.retain(|w| w.id != id);
            }
            AsseEdit::CreateRoutine(payload) => {
                let title = payload["title"].as_str().unwrap_or("").trim().to_string();
                let project = payload["project"].as_str().unwrap_or("").trim().to_string();
                if title.is_empty() || project.is_empty() {
                    self.undo.pop();
                    return Err(ApiError::local(messages::desktop_mock_asse_routine_requires_fields()));
                }
                let me = actors.iter().find(|a| a.role == "owner").map(|a| a.handle.clone()).unwrap_or_default();
                let assignee = payload["assignee"].as_str().map(str::to_string).unwrap_or(me);
                let assignee_kind = actors
                    .iter()
                    .find(|a| a.handle == assignee)
                    .map(|a| a.kind.clone())
                    .unwrap_or_else(|| "human".into());
                let weight = payload["weight"].as_str().unwrap_or("easy").to_string();
                if assignee_kind == "agent" && weight != "easy" {
                    self.undo.pop();
                    return Err(ApiError::local(messages::desktop_mock_asse_agent_routine_easy()));
                }
                let weekdays: Vec<u8> = payload
                    .get("weekdays")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_u64)
                            .map(|d| d as u8)
                            .collect()
                    })
                    .unwrap_or_else(|| vec![1, 2, 3, 4, 5, 6, 7]);
                let id = self.next_uuid();
                self.routines.push(Routine {
                    id,
                    title,
                    body: payload["body"].as_str().unwrap_or("").into(),
                    time: payload["time"].as_str().unwrap_or("09:00").into(),
                    weekdays,
                    every_weeks: payload["everyWeeks"].as_u64().unwrap_or(1) as u8,
                    paused_at: None,
                    asset_id: payload.get("assetId").and_then(Value::as_str).map(str::to_string),
                    weight,
                    agent_written: false,
                    assignee,
                    assignee_kind,
                    project,
                    total: 0,
                    completed: 0,
                    since: None,
                    recent: Vec::new(),
                });
            }
            AsseEdit::UpdateRoutine(payload) => {
                let id = payload["id"].as_str().unwrap_or_default();
                let Some(r) = self.routines.iter_mut().find(|r| r.id == id) else {
                    self.undo.pop();
                    return Err(ApiError::local(messages::desktop_mock_asse_no_routine()));
                };
                if let Some(t) = payload.get("title").and_then(Value::as_str) {
                    r.title = t.trim().into();
                }
                if let Some(b) = payload.get("body").and_then(Value::as_str) {
                    r.body = b.into();
                }
                if let Some(p) = payload.get("project").and_then(Value::as_str) {
                    r.project = p.into();
                }
                if let Some(a) = payload.get("assignee").and_then(Value::as_str) {
                    r.assignee = a.into();
                    r.assignee_kind = actors
                        .iter()
                        .find(|ac| ac.handle == a)
                        .map(|ac| ac.kind.clone())
                        .unwrap_or_else(|| "human".into());
                }
                if let Some(w) = payload.get("weight").and_then(Value::as_str) {
                    r.weight = w.into();
                }
                if r.assignee_kind == "agent" && r.weight != "easy" {
                    self.undo.pop();
                    return Err(ApiError::local(messages::desktop_mock_asse_agent_routine_easy()));
                }
                if let Some(t) = payload.get("time").and_then(Value::as_str) {
                    r.time = t.into();
                }
                if let Some(w) = payload.get("everyWeeks").and_then(Value::as_u64) {
                    r.every_weeks = w as u8;
                }
                if let Some(days) = payload.get("weekdays").and_then(Value::as_array) {
                    r.weekdays = days.iter().filter_map(Value::as_u64).map(|d| d as u8).collect();
                }
                if let Some(aid) = payload.get("assetId") {
                    r.asset_id = aid.as_str().map(str::to_string);
                }
            }
            AsseEdit::PauseRoutine(id) => {
                if let Some(r) = self.routines.iter_mut().find(|r| r.id == id) {
                    r.paused_at = Some(Utc::now().to_rfc3339());
                }
            }
            AsseEdit::ResumeRoutine(id) => {
                if let Some(r) = self.routines.iter_mut().find(|r| r.id == id) {
                    r.paused_at = None;
                }
            }
            AsseEdit::RunRoutine(id) => {
                let Some(routine) = self.routines.iter().find(|r| r.id == id).cloned() else {
                    self.undo.pop();
                    return Err(ApiError::local(messages::desktop_mock_asse_no_routine()));
                };
                let open_prev = self.runs.iter().any(|(rid, run)| {
                    rid == &id
                        && run.task.is_some_and(|num| {
                            tasks.iter().any(|t| {
                                t.num == num && !matches!(t.status, Status::Done | Status::Trash)
                            })
                        })
                });
                let run_id = self.next_uuid();
                if open_prev {
                    self.runs.insert(
                        0,
                        (
                            id,
                            RoutineRun {
                                id: run_id,
                                at: Utc::now().to_rfc3339(),
                                scheduled_on: None,
                                skipped: Some("previous-open".into()),
                                task: None,
                                task_status: None,
                                evidence: None,
                            },
                        ),
                    );
                } else {
                    let num = *next_task_num;
                    *next_task_num += 1;
                    let task = Task {
                        id: num.to_string(),
                        num,
                        title: routine.title.clone(),
                        body: (!routine.body.is_empty()).then(|| routine.body.clone()),
                        preview: (!routine.body.is_empty()).then(|| routine.body.chars().take(140).collect()),
                        status: if routine.agent_written { Status::Draft } else { Status::Todo },
                        assignee_id: Some(routine.assignee.clone()),
                        assignee: Some(routine.assignee.clone()),
                        assignee_kind: Some(routine.assignee_kind.clone()),
                        project_id: Some(routine.project.clone()),
                        project: Some(routine.project.clone()),
                        weight: Some(routine.weight.clone()),
                        routine: Some(TaskRoutineRef {
                            id: routine.id.clone(),
                            title: routine.title.clone(),
                            asset_id: routine.asset_id.clone(),
                        }),
                        ..Task::default()
                    };
                    tasks.push(task);
                    self.runs.insert(
                        0,
                        (
                            id,
                            RoutineRun {
                                id: run_id,
                                at: Utc::now().to_rfc3339(),
                                scheduled_on: None,
                                skipped: None,
                                task: Some(num),
                                task_status: Some(if routine.agent_written {
                                    Status::Draft
                                } else {
                                    Status::Todo
                                }),
                                evidence: None,
                            },
                        ),
                    );
                    outcome.created = Some(num);
                }
            }
            AsseEdit::RemoveRoutine(id) => {
                self.routines.retain(|r| r.id != id);
            }
        }
        Ok(outcome)
    }
}
