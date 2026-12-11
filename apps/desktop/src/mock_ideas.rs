use crate::i18n::{Lang, messages};
use super::*;
use crate::api::ideas::*;

#[derive(Clone, Debug)]
pub struct IdeasMock {
    pub details: Vec<IdeaDetail>,
    pub playbooks: Vec<PlaybookItem>,
    pub next_num: u32,
    pub next_id: u32,
    pub undo: Vec<IdeasSnapshot>,
}

#[derive(Clone, Debug)]
pub struct IdeasSnapshot {
    details: Vec<IdeaDetail>,
    playbooks: Vec<PlaybookItem>,
}

impl IdeasMock {
    pub fn seed() -> Self {
        let now = Utc::now();
        let iso = |days_ago: i64| (now - TimeDelta::days(days_ago)).to_rfc3339();
        let date = |offset: i64| (now + TimeDelta::days(offset)).format("%Y-%m-%d").to_string();

        let playbooks = vec![
            PlaybookItem {
                id: "pb-1".into(),
                slug: "grundausstattung".into(),
                name: messages::server_playbooks_grundausstattung_name_in(Lang::De).into(),
                when_to_use: messages::server_playbooks_grundausstattung_when_to_use_in(Lang::De).into(),
                hypothesis_template: messages::server_playbooks_grundausstattung_hypothesis_template_in(Lang::De).into(),
                metric: messages::server_playbooks_grundausstattung_metric_in(Lang::De).into(),
                default_threshold: messages::server_playbooks_grundausstattung_default_threshold_in(Lang::De).into(),
                typical_duration_days: 3,
                duration_label: messages::server_playbooks_grundausstattung_duration_label_in(Lang::De).into(),
                steps: vec![
                    PlaybookStep {
                        title: messages::server_playbooks_grundausstattung_step1_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_grundausstattung_step1_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 0,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_grundausstattung_step2_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_grundausstattung_step2_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 1,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_grundausstattung_step3_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_grundausstattung_step3_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 1,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_grundausstattung_step4_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_grundausstattung_step4_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 1,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_grundausstattung_step5_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_grundausstattung_step5_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 2,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_grundausstattung_step6_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_grundausstattung_step6_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 2,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_grundausstattung_step7_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_grundausstattung_step7_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 2,
                    },
                ],
                notice: None,
                built_in: true,
                archived_at: None,
            },
            PlaybookItem {
                id: "pb-2".into(),
                slug: "markt-wettbewerbscheck".into(),
                name: messages::server_playbooks_markt_wettbewerbscheck_name_in(Lang::De).into(),
                when_to_use: messages::server_playbooks_markt_wettbewerbscheck_when_to_use_in(Lang::De).into(),
                hypothesis_template: messages::server_playbooks_markt_wettbewerbscheck_hypothesis_template_in(Lang::De).into(),
                metric: messages::server_playbooks_markt_wettbewerbscheck_metric_in(Lang::De).into(),
                default_threshold: messages::server_playbooks_markt_wettbewerbscheck_default_threshold_in(Lang::De).into(),
                typical_duration_days: 1,
                duration_label: messages::server_playbooks_markt_wettbewerbscheck_duration_label_in(Lang::De).into(),
                steps: vec![
                    PlaybookStep {
                        title: messages::server_playbooks_markt_wettbewerbscheck_step1_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_markt_wettbewerbscheck_step1_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 0,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_markt_wettbewerbscheck_step2_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_markt_wettbewerbscheck_step2_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 0,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_markt_wettbewerbscheck_step3_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_markt_wettbewerbscheck_step3_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 0,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_markt_wettbewerbscheck_step4_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_markt_wettbewerbscheck_step4_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 1,
                    },
                ],
                notice: None,
                built_in: true,
                archived_at: None,
            },
            PlaybookItem {
                id: "pb-3".into(),
                slug: "bekannte-fragen".into(),
                name: messages::server_playbooks_bekannte_fragen_name_in(Lang::De).into(),
                when_to_use: messages::server_playbooks_bekannte_fragen_when_to_use_in(Lang::De).into(),
                hypothesis_template: messages::server_playbooks_bekannte_fragen_hypothesis_template_in(Lang::De).into(),
                metric: messages::server_playbooks_bekannte_fragen_metric_in(Lang::De).into(),
                default_threshold: messages::server_playbooks_bekannte_fragen_default_threshold_in(Lang::De).into(),
                typical_duration_days: 7,
                duration_label: messages::server_playbooks_bekannte_fragen_duration_label_in(Lang::De).into(),
                steps: vec![
                    PlaybookStep {
                        title: messages::server_playbooks_bekannte_fragen_step1_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_bekannte_fragen_step1_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 0,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_bekannte_fragen_step2_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_bekannte_fragen_step2_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 0,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_bekannte_fragen_step3_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_bekannte_fragen_step3_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 5,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_bekannte_fragen_step4_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_bekannte_fragen_step4_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 7,
                    },
                ],
                notice: None,
                built_in: true,
                archived_at: None,
            },
            PlaybookItem {
                id: "pb-4".into(),
                slug: "landingpage-test".into(),
                name: messages::server_playbooks_landingpage_test_name_in(Lang::De).into(),
                when_to_use: messages::server_playbooks_landingpage_test_when_to_use_in(Lang::De).into(),
                hypothesis_template: messages::server_playbooks_landingpage_test_hypothesis_template_in(Lang::De).into(),
                metric: messages::server_playbooks_landingpage_test_metric_in(Lang::De).into(),
                default_threshold: messages::server_playbooks_landingpage_test_default_threshold_in(Lang::De).into(),
                typical_duration_days: 10,
                duration_label: messages::server_playbooks_landingpage_test_duration_label_in(Lang::De).into(),
                steps: vec![
                    PlaybookStep {
                        title: messages::server_playbooks_landingpage_test_step1_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_landingpage_test_step1_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 0,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_landingpage_test_step2_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_landingpage_test_step2_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 2,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_landingpage_test_step3_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_landingpage_test_step3_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 7,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_landingpage_test_step4_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_landingpage_test_step4_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 9,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_landingpage_test_step5_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_landingpage_test_step5_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 10,
                    },
                ],
                notice: None,
                built_in: true,
                archived_at: None,
            },
            PlaybookItem {
                id: "pb-5".into(),
                slug: "anzeigen-preistest".into(),
                name: messages::server_playbooks_anzeigen_preistest_name_in(Lang::De).into(),
                when_to_use: messages::server_playbooks_anzeigen_preistest_when_to_use_in(Lang::De).into(),
                hypothesis_template: messages::server_playbooks_anzeigen_preistest_hypothesis_template_in(Lang::De).into(),
                metric: messages::server_playbooks_anzeigen_preistest_metric_in(Lang::De).into(),
                default_threshold: messages::server_playbooks_anzeigen_preistest_default_threshold_in(Lang::De).into(),
                typical_duration_days: 10,
                duration_label: messages::server_playbooks_anzeigen_preistest_duration_label_in(Lang::De).into(),
                steps: vec![
                    PlaybookStep {
                        title: messages::server_playbooks_anzeigen_preistest_step1_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_anzeigen_preistest_step1_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 0,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_anzeigen_preistest_step2_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_anzeigen_preistest_step2_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 2,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_anzeigen_preistest_step3_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_anzeigen_preistest_step3_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 3,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_anzeigen_preistest_step4_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_anzeigen_preistest_step4_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 10,
                    },
                ],
                notice: None,
                built_in: true,
                archived_at: None,
            },
            PlaybookItem {
                id: "pb-6".into(),
                slug: "email-outreach".into(),
                name: messages::server_playbooks_email_outreach_name_in(Lang::De).into(),
                when_to_use: messages::server_playbooks_email_outreach_when_to_use_in(Lang::De).into(),
                hypothesis_template: messages::server_playbooks_email_outreach_hypothesis_template_in(Lang::De).into(),
                metric: messages::server_playbooks_email_outreach_metric_in(Lang::De).into(),
                default_threshold: messages::server_playbooks_email_outreach_default_threshold_in(Lang::De).into(),
                typical_duration_days: 12,
                duration_label: messages::server_playbooks_email_outreach_duration_label_in(Lang::De).into(),
                steps: vec![
                    PlaybookStep {
                        title: messages::server_playbooks_email_outreach_step1_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_email_outreach_step1_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 0,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_email_outreach_step2_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_email_outreach_step2_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 1,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_email_outreach_step3_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_email_outreach_step3_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 2,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_email_outreach_step4_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_email_outreach_step4_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 8,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_email_outreach_step5_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_email_outreach_step5_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 12,
                    },
                ],
                notice: Some(messages::server_playbooks_email_outreach_notice_in(Lang::De).into()),
                built_in: true,
                archived_at: None,
            },
            PlaybookItem {
                id: "pb-7".into(),
                slug: "cold-calling-b2b".into(),
                name: messages::server_playbooks_cold_calling_b2b_name_in(Lang::De).into(),
                when_to_use: messages::server_playbooks_cold_calling_b2b_when_to_use_in(Lang::De).into(),
                hypothesis_template: messages::server_playbooks_cold_calling_b2b_hypothesis_template_in(Lang::De).into(),
                metric: messages::server_playbooks_cold_calling_b2b_metric_in(Lang::De).into(),
                default_threshold: messages::server_playbooks_cold_calling_b2b_default_threshold_in(Lang::De).into(),
                typical_duration_days: 4,
                duration_label: messages::server_playbooks_cold_calling_b2b_duration_label_in(Lang::De).into(),
                steps: vec![
                    PlaybookStep {
                        title: messages::server_playbooks_cold_calling_b2b_step1_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_cold_calling_b2b_step1_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 0,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_cold_calling_b2b_step2_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_cold_calling_b2b_step2_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 0,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_cold_calling_b2b_step3_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_cold_calling_b2b_step3_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 3,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_cold_calling_b2b_step4_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_cold_calling_b2b_step4_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 4,
                    },
                ],
                notice: Some(messages::server_playbooks_cold_calling_b2b_notice_in(Lang::De).into()),
                built_in: true,
                archived_at: None,
            },
            PlaybookItem {
                id: "pb-8".into(),
                slug: "prototyp-48h".into(),
                name: messages::server_playbooks_prototyp48h_name_in(Lang::De).into(),
                when_to_use: messages::server_playbooks_prototyp48h_when_to_use_in(Lang::De).into(),
                hypothesis_template: messages::server_playbooks_prototyp48h_hypothesis_template_in(Lang::De).into(),
                metric: messages::server_playbooks_prototyp48h_metric_in(Lang::De).into(),
                default_threshold: messages::server_playbooks_prototyp48h_default_threshold_in(Lang::De).into(),
                typical_duration_days: 5,
                duration_label: messages::server_playbooks_prototyp48h_duration_label_in(Lang::De).into(),
                steps: vec![
                    PlaybookStep {
                        title: messages::server_playbooks_prototyp48h_step1_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_prototyp48h_step1_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 0,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_prototyp48h_step2_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_prototyp48h_step2_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 2,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_prototyp48h_step3_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_prototyp48h_step3_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 4,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_prototyp48h_step4_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_prototyp48h_step4_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 5,
                    },
                ],
                notice: None,
                built_in: true,
                archived_at: None,
            },
            PlaybookItem {
                id: "pb-9".into(),
                slug: "vorverkauf-pilot".into(),
                name: messages::server_playbooks_vorverkauf_pilot_name_in(Lang::De).into(),
                when_to_use: messages::server_playbooks_vorverkauf_pilot_when_to_use_in(Lang::De).into(),
                hypothesis_template: messages::server_playbooks_vorverkauf_pilot_hypothesis_template_in(Lang::De).into(),
                metric: messages::server_playbooks_vorverkauf_pilot_metric_in(Lang::De).into(),
                default_threshold: messages::server_playbooks_vorverkauf_pilot_default_threshold_in(Lang::De).into(),
                typical_duration_days: 21,
                duration_label: messages::server_playbooks_vorverkauf_pilot_duration_label_in(Lang::De).into(),
                steps: vec![
                    PlaybookStep {
                        title: messages::server_playbooks_vorverkauf_pilot_step1_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_vorverkauf_pilot_step1_body_in(Lang::De).into()),
                        weight: "easy".into(),
                        default_assignee: "agent".into(),
                        day_offset: 0,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_vorverkauf_pilot_step2_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_vorverkauf_pilot_step2_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 5,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_vorverkauf_pilot_step3_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_vorverkauf_pilot_step3_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 12,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_vorverkauf_pilot_step4_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_vorverkauf_pilot_step4_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 19,
                    },
                    PlaybookStep {
                        title: messages::server_playbooks_vorverkauf_pilot_step5_title_in(Lang::De).into(),
                        body: Some(messages::server_playbooks_vorverkauf_pilot_step5_body_in(Lang::De).into()),
                        weight: "hard".into(),
                        default_assignee: "owner".into(),
                        day_offset: 21,
                    },
                ],
                notice: None,
                built_in: true,
                archived_at: None,
            },
        ];

        let details = vec![
            IdeaDetail {
                id: "idea-1".into(),
                num: 1,
                title: messages::desktop_mock_ideas_ceramics_title().into(),
                summary: Some(messages::desktop_mock_ideas_ceramics_summary().into()),
                stage: "validierung".into(),
                draft: false,
                brief_for_whom: Some(messages::desktop_mock_ideas_ceramics_audience().into()),
                brief_problem: Some(messages::desktop_mock_ideas_ceramics_problem().into()),
                brief_today: Some(messages::desktop_mock_ideas_ceramics_current().into()),
                brief_solution: Some(messages::desktop_mock_ideas_ceramics_solution().into()),
                brief_why_now: Some(messages::desktop_mock_ideas_ceramics_why().into()),
                notes_md: Some(messages::desktop_mock_ideas_ceramics_notes().into()),
                source_quote: None,
                url: Some("zack://ideen/I-1".into()),
                owner: Some("toni".into()),
                creator: Some("toni".into()),
                creator_kind: Some("human".into()),
                project: Some(IdeaProjectRef { id: "tonregal".into(), slug: "tonregal".into(), name: "Tonregal".into(), tier: Some("produkt".into()) }), // i18n-ignore: fictional name
                tags: vec!["keramik".into(), "glasur".into()],
                created_at: iso(14),
                updated_at: iso(1),
                assumptions: vec![
                    Assumption {
                        id: "ass-1".into(),
                        idea_id: "idea-1".into(),
                        statement: messages::desktop_mock_ideas_ceramics_contribution().into(),
                        kind: "wollen".into(),
                        importance: "hoch".into(),
                        uncertainty: "hoch".into(),
                        state: "wird_geprueft".into(),
                        is_riskiest: true,
                        creator: Some("toni".into()),
                        creator_kind: Some("human".into()),
                    },
                    Assumption {
                        id: "ass-2".into(),
                        idea_id: "idea-1".into(),
                        statement: messages::desktop_mock_ideas_ceramics_accuracy().into(),
                        kind: "bauen".into(),
                        importance: "hoch".into(),
                        uncertainty: "niedrig".into(),
                        state: "offen".into(),
                        is_riskiest: false,
                        creator: Some("jonas".into()),
                        creator_kind: Some("human".into()),
                    },
                    Assumption {
                        id: "ass-3".into(),
                        idea_id: "idea-1".into(),
                        statement: messages::desktop_mock_ideas_ceramics_pain().into(),
                        kind: "wollen".into(),
                        importance: "hoch".into(),
                        uncertainty: "niedrig".into(),
                        state: "bestaetigt".into(),
                        is_riskiest: false,
                        creator: Some("toni".into()),
                        creator_kind: Some("human".into()),
                    },
                ],
                experiments: vec![
                    IdeaExperiment {
                        id: "exp-1".into(),
                        idea_id: "idea-1".into(),
                        playbook_slug: Some("landingpage-test".into()),
                        title: messages::desktop_mock_ideas_landing_name().into(),
                        hypothesis: messages::desktop_mock_ideas_ceramics_landing_hypothesis().into(),
                        metric: messages::desktop_mock_ideas_ceramics_metric().into(),
                        threshold: messages::desktop_mock_ideas_ceramics_threshold().into(),
                        initial_threshold: Some(messages::desktop_mock_ideas_ceramics_threshold().into()),
                        state: "laeuft".into(),
                        started_at: Some(iso(6)),
                        due_on: Some(date(6)),
                        owner: Some("toni".into()),
                        creator: Some("toni".into()),
                        creator_kind: Some("human".into()),
                        assumption_ids: vec!["ass-1".into()],
                        tasks_total: 3,
                        tasks_done: 2,
                        is_overdue: false,
                        tasks: vec![
                            IdeaTask { id: "t-exp-1".into(), num: 48, title: messages::desktop_mock_ideas_ceramics_publish().into(), status: Status::Done, weight: Some("easy".into()), due_on: None, assignee: Some("claude-toni".into()), assignee_kind: Some("agent".into()), experiment_id: Some("exp-1".into()) },
                            IdeaTask { id: "t-exp-2".into(), num: 51, title: messages::desktop_mock_ideas_ceramics_newsletter().into(), status: Status::Done, weight: Some("hard".into()), due_on: None, assignee: Some("toni".into()), assignee_kind: Some("human".into()), experiment_id: Some("exp-1".into()) },
                            IdeaTask { id: "t-exp-3".into(), num: 55, title: messages::desktop_mock_ideas_ceramics_follow_up().into(), status: Status::Doing, weight: Some("hard".into()), due_on: Some(date(6)), assignee: Some("toni".into()), assignee_kind: Some("human".into()), experiment_id: Some("exp-1".into()) },
                        ],
                        ..Default::default()
                    },
                ],
                evidence: vec![
                    EvidenceItem {
                        id: "ev-1".into(),
                        idea_id: "idea-1".into(),
                        experiment_id: Some("exp-1".into()),
                        assumption_id: Some("ass-1".into()),
                        kind: "zusage".into(),
                        text: messages::desktop_mock_ideas_ceramics_commitment().into(),
                        value: Some(messages::desktop_mock_ideas_ceramics_samples().into()),
                        link: Some("https://zack.farnquadrat.example/notizen/glasurproben".into()),
                        occurred_on: Some(date(-2)),
                        source_label: Some(messages::desktop_mock_ideas_ceramics_network().into()),
                        verdict: "stuetzt".into(),
                        strength: "einsatz".into(),
                        creator: Some("toni".into()),
                        creator_kind: Some("human".into()),
                        assumption_statement: Some(messages::desktop_mock_ideas_ceramics_contribution().into()),
                        experiment_title: Some(messages::desktop_mock_ideas_landing_name().into()),
                    },
                    EvidenceItem {
                        id: "ev-2".into(),
                        idea_id: "idea-1".into(),
                        experiment_id: Some("exp-1".into()),
                        assumption_id: Some("ass-3".into()),
                        kind: "gespraech".into(),
                        text: messages::desktop_mock_ideas_ceramics_positive().into(),
                        value: None,
                        link: None,
                        occurred_on: Some(date(-5)),
                        source_label: Some(messages::desktop_mock_ideas_ceramics_call().into()),
                        verdict: "stuetzt".into(),
                        strength: "meinung".into(),
                        creator: Some("claude-toni".into()),
                        creator_kind: Some("agent".into()),
                        assumption_statement: Some(messages::desktop_mock_ideas_ceramics_pain().into()),
                        experiment_title: Some(messages::desktop_mock_ideas_landing_name().into()),
                    },
                ],
                evidence_summary: EvidenceCounts { total: 2, einsatz: 1, meinung: 1, supports: 2, contradicts: 0, ..Default::default() },
                votes: IdeaVotes { count: 4, my_vote: true, voters: vec!["toni".into(), "jonas".into(), "mara".into(), "lea".into()] },
                ratings: IdeaRatings {
                    count: 3,
                    averages: RatingAverages { wert: Some(4.7), aufwand: Some(2.3), sicherheit: Some(4.0) },
                    my_rating: Some(RatingValues { wert: 5, aufwand: 2, sicherheit: 4 }),
                },
                tasks: vec![
                    IdeaTask { id: "t-exp-1".into(), num: 48, title: messages::desktop_mock_ideas_ceramics_publish().into(), status: Status::Done, weight: Some("easy".into()), due_on: None, assignee: Some("claude-toni".into()), assignee_kind: Some("agent".into()), experiment_id: Some("exp-1".into()) },
                    IdeaTask { id: "t-exp-2".into(), num: 51, title: messages::desktop_mock_ideas_ceramics_newsletter().into(), status: Status::Done, weight: Some("hard".into()), due_on: None, assignee: Some("toni".into()), assignee_kind: Some("human".into()), experiment_id: Some("exp-1".into()) },
                    IdeaTask { id: "t-exp-3".into(), num: 55, title: messages::desktop_mock_ideas_ceramics_follow_up().into(), status: Status::Doing, weight: Some("hard".into()), due_on: Some(date(6)), assignee: Some("toni".into()), assignee_kind: Some("human".into()), experiment_id: Some("exp-1".into()) },
                ],
                comments: vec![
                    IdeaComment {
                        id: "ic-1".into(),
                        kind: "comment".into(),
                        body: messages::desktop_mock_ideas_ceramics_noise().into(),
                        patch: None,
                        created_at: iso(2),
                        resolved_at: None,
                        author: Some("jonas".into()),
                        author_kind: Some("human".into()),
                    },
                    IdeaComment {
                        id: "ic-2".into(),
                        kind: "suggestion".into(),
                        body: messages::desktop_mock_ideas_ceramics_summary_suggestion().into(),
                        patch: Some(json!({ "summary": messages::desktop_mock_ideas_ceramics_updated_summary() })),
                        created_at: iso(1),
                        resolved_at: None,
                        author: Some("claude-toni".into()),
                        author_kind: Some("agent".into()),
                    },
                ],
                suggested_next_step: SuggestedNextStep {
                    label: messages::desktop_mock_ideas_review_experiment().into(),
                    reason: messages::desktop_mock_ideas_ceramics_next().into(),
                    playbook: None,
                },
                prototype_warning: false,
                ..Default::default()
            },
            IdeaDetail {
                id: "idea-2".into(),
                num: 2,
                title: messages::desktop_mock_ideas_choir_title().into(),
                summary: Some(messages::desktop_mock_ideas_choir_summary().into()),
                stage: "validierung".into(),
                draft: false,
                url: Some("zack://ideen/I-2".into()),
                owner: Some("lea".into()),
                creator: Some("lea".into()),
                creator_kind: Some("human".into()),
                tags: vec!["chor".into(), "noten".into()],
                created_at: iso(11),
                updated_at: iso(2),
                assumptions: vec![
                    Assumption {
                        id: "ass-21".into(),
                        idea_id: "idea-2".into(),
                        statement: messages::desktop_mock_ideas_choir_hypothesis().into(),
                        kind: "wollen".into(),
                        importance: "hoch".into(),
                        uncertainty: "hoch".into(),
                        state: "wird_geprueft".into(),
                        is_riskiest: true,
                        creator: Some("lea".into()),
                        creator_kind: Some("human".into()),
                    },
                ],
                experiments: vec![
                    IdeaExperiment {
                        id: "exp-2".into(),
                        idea_id: "idea-2".into(),
                        playbook_slug: Some("bekannte-fragen".into()),
                        title: messages::desktop_mock_ideas_network_name().into(),
                        hypothesis: messages::desktop_mock_ideas_choir_experiment_hypothesis().into(),
                        metric: messages::desktop_mock_ideas_choir_metric().into(),
                        threshold: messages::desktop_mock_ideas_choir_threshold().into(),
                        initial_threshold: Some(messages::desktop_mock_ideas_choir_prior_threshold().into()),
                        threshold_changed_at: Some(iso(3)),
                        threshold_change_reason: Some(messages::desktop_mock_ideas_choir_raise_threshold().into()),
                        state: "laeuft".into(),
                        started_at: Some(iso(9)),
                        due_on: Some(date(-5)),
                        owner: Some("lea".into()),
                        creator: Some("lea".into()),
                        creator_kind: Some("human".into()),
                        assumption_ids: vec!["ass-21".into()],
                        tasks_total: 3,
                        tasks_done: 1,
                        is_overdue: true,
                        tasks: vec![],
                        ..Default::default()
                    },
                ],
                evidence: vec![
                    EvidenceItem {
                        id: "ev-21".into(),
                        idea_id: "idea-2".into(),
                        experiment_id: Some("exp-2".into()),
                        assumption_id: Some("ass-21".into()),
                        kind: "gespraech".into(),
                        text: messages::desktop_mock_ideas_choir_samples().into(),
                        value: Some(messages::desktop_mock_ideas_choir_sample_count().into()),
                        occurred_on: Some(date(-3)),
                        source_label: Some(messages::desktop_mock_ideas_choir_company().into()),
                        verdict: "stuetzt".into(),
                        strength: "einsatz".into(),
                        creator: Some("lea".into()),
                        creator_kind: Some("human".into()),
                        ..Default::default()
                    },
                ],
                evidence_summary: EvidenceCounts { total: 1, einsatz: 1, meinung: 0, supports: 1, contradicts: 0, ..Default::default() },
                votes: IdeaVotes { count: 3, my_vote: false, voters: vec!["lea".into(), "jonas".into(), "mara".into()] },
                ratings: IdeaRatings {
                    count: 2,
                    averages: RatingAverages { wert: Some(4.0), aufwand: Some(3.5), sicherheit: Some(3.0) },
                    my_rating: Some(RatingValues { wert: 4, aufwand: 4, sicherheit: 3 }),
                },
                suggested_next_step: SuggestedNextStep {
                    label: messages::desktop_mock_ideas_review_experiment().into(),
                    reason: messages::desktop_mock_ideas_choir_review().into(),
                    playbook: None,
                },
                prototype_warning: false,
                ..Default::default()
            },
            IdeaDetail {
                id: "idea-3".into(),
                num: 3,
                title: messages::desktop_mock_ideas_loom_title().into(),
                summary: Some(messages::desktop_mock_ideas_loom_summary().into()),
                stage: "auswahl".into(),
                draft: false,
                url: Some("zack://ideen/I-3".into()),
                owner: Some("jonas".into()),
                creator: Some("jonas".into()),
                creator_kind: Some("human".into()),
                tags: vec!["weben".into(), "muster".into()],
                created_at: iso(8),
                updated_at: iso(2),
                assumptions: vec![
                    Assumption {
                        id: "ass-31".into(),
                        idea_id: "idea-3".into(),
                        statement: messages::desktop_mock_ideas_loom_hypothesis().into(),
                        kind: "zahlen".into(),
                        importance: "hoch".into(),
                        uncertainty: "hoch".into(),
                        state: "offen".into(),
                        is_riskiest: true,
                        creator: Some("jonas".into()),
                        creator_kind: Some("human".into()),
                    },
                ],
                evidence_summary: EvidenceCounts::default(),
                votes: IdeaVotes { count: 3, my_vote: true, voters: vec!["toni".into(), "jonas".into(), "mara".into()] },
                ratings: IdeaRatings {
                    count: 2,
                    averages: RatingAverages { wert: Some(4.5), aufwand: Some(2.0), sicherheit: Some(4.0) },
                    my_rating: Some(RatingValues { wert: 5, aufwand: 2, sicherheit: 4 }),
                },
                suggested_next_step: SuggestedNextStep {
                    label: messages::server_playbooks_bekannte_fragen_name_in(Lang::De).into(),
                    reason: messages::desktop_mock_ideas_loom_next().into(),
                    playbook: Some("bekannte-fragen".into()),
                },
                prototype_warning: true,
                ..Default::default()
            },
            IdeaDetail {
                id: "idea-4".into(),
                num: 4,
                title: messages::desktop_mock_ideas_kite_title().into(),
                summary: Some(messages::desktop_mock_ideas_kite_summary().into()),
                stage: "funke".into(),
                draft: false,
                url: Some("zack://ideen/I-4".into()),
                owner: Some("mara".into()),
                creator: Some("claude-toni".into()),
                creator_kind: Some("agent".into()),
                source_quote: Some(messages::desktop_mock_ideas_kite_quote().into()),
                tags: vec!["drachen".into(), "wind".into()],
                created_at: iso(3),
                updated_at: iso(1),
                votes: IdeaVotes { count: 2, my_vote: false, voters: vec!["mara".into(), "toni".into()] },
                ratings: IdeaRatings {
                    count: 1,
                    averages: RatingAverages { wert: Some(3.0), aufwand: Some(3.0), sicherheit: Some(2.0) },
                    my_rating: None,
                },
                suggested_next_step: SuggestedNextStep {
                    label: messages::server_playbooks_markt_wettbewerbscheck_name_in(Lang::De).into(),
                    reason: messages::desktop_mock_ideas_kite_next().into(),
                    playbook: Some("markt-wettbewerbscheck".into()),
                },
                prototype_warning: true,
                ..Default::default()
            },
            IdeaDetail {
                id: "idea-5".into(),
                num: 5,
                title: messages::desktop_mock_ideas_puppet_title().into(),
                summary: Some(messages::desktop_mock_ideas_puppet_summary().into()),
                stage: "funke".into(),
                draft: false,
                url: Some("zack://ideen/I-5".into()),
                owner: None,
                creator: Some("toni".into()),
                creator_kind: Some("human".into()),
                tags: vec!["schattenbuehne".into()],
                created_at: iso(1),
                updated_at: iso(1),
                votes: IdeaVotes { count: 1, my_vote: false, voters: vec!["jonas".into()] },
                ratings: IdeaRatings::default(),
                suggested_next_step: SuggestedNextStep {
                    label: messages::server_playbooks_markt_wettbewerbscheck_name_in(Lang::De).into(),
                    reason: messages::desktop_mock_ideas_puppet_next().into(),
                    playbook: Some("markt-wettbewerbscheck".into()),
                },
                prototype_warning: true,
                ..Default::default()
            },
            IdeaDetail {
                id: "idea-6".into(),
                num: 6,
                title: messages::desktop_mock_ideas_relay_title().into(),
                summary: Some(messages::desktop_mock_ideas_relay_summary().into()),
                stage: "bauen".into(),
                draft: false,
                url: Some("zack://ideen/I-6".into()),
                owner: Some("toni".into()),
                creator: Some("toni".into()),
                creator_kind: Some("human".into()),
                decided_by_handle: Some("toni".into()),
                project: Some(IdeaProjectRef { id: "firma".into(), slug: "firma".into(), name: messages::labels_tier_company().into(), tier: Some("firma".into()) }),
                decision_reason: Some("anderes".into()),
                decision_learning: Some(messages::desktop_mock_ideas_relay_decision().into()),
                decided_at: Some(iso(10)),
                created_at: iso(35),
                updated_at: iso(10),
                experiments: vec![
                    IdeaExperiment {
                        id: "exp-6".into(),
                        idea_id: "idea-6".into(),
                        playbook_slug: Some("vorverkauf-pilot".into()),
                        title: messages::desktop_mock_ideas_presales_name().into(),
                        hypothesis: messages::desktop_mock_ideas_relay_hypothesis().into(),
                        metric: messages::desktop_mock_ideas_relay_metric().into(),
                        threshold: messages::desktop_mock_ideas_relay_threshold().into(),
                        initial_threshold: Some(messages::desktop_mock_ideas_relay_threshold().into()),
                        state: "beendet".into(),
                        started_at: Some(iso(28)),
                        due_on: Some(iso(12)),
                        concluded_at: Some(iso(11)),
                        result: Some(messages::desktop_mock_ideas_relay_result().into()),
                        outcome: Some("bestanden".into()),
                        learning: Some(messages::desktop_mock_ideas_relay_learning().into()),
                        owner: Some("toni".into()),
                        tasks_total: 2,
                        tasks_done: 2,
                        ..Default::default()
                    },
                ],
                evidence: vec![
                    EvidenceItem {
                        id: "ev-61".into(),
                        idea_id: "idea-6".into(),
                        experiment_id: Some("exp-6".into()),
                        kind: "zusage".into(),
                        text: messages::desktop_mock_ideas_relay_proof().into(),
                        value: Some(messages::desktop_mock_ideas_relay_count().into()),
                        occurred_on: Some(date(-11)),
                        verdict: "stuetzt".into(),
                        strength: "einsatz".into(),
                        creator: Some("toni".into()),
                        creator_kind: Some("human".into()),
                        ..Default::default()
                    },
                ],
                evidence_summary: EvidenceCounts { total: 1, einsatz: 1, meinung: 0, supports: 1, contradicts: 0, ..Default::default() },
                votes: IdeaVotes { count: 4, my_vote: true, voters: vec!["toni".into(), "jonas".into(), "mara".into(), "lea".into()] },
                ratings: IdeaRatings {
                    count: 3,
                    averages: RatingAverages { wert: Some(4.8), aufwand: Some(2.5), sicherheit: Some(4.7) },
                    my_rating: Some(RatingValues { wert: 5, aufwand: 3, sicherheit: 5 }),
                },
                ..Default::default()
            },
            IdeaDetail {
                id: "idea-7".into(),
                num: 7,
                title: messages::desktop_mock_ideas_trail_title().into(),
                summary: Some(messages::desktop_mock_ideas_trail_summary().into()),
                stage: "geparkt".into(),
                draft: false,
                url: Some("zack://ideen/I-7".into()),
                owner: Some("mara".into()),
                creator: Some("mara".into()),
                creator_kind: Some("human".into()),
                decided_by_handle: Some("mara".into()),
                decision_reason: Some("technisch_nicht_machbar".into()),
                decision_failed_assumption: Some(messages::desktop_mock_ideas_trail_obstacle().into()),
                decision_learning: Some(messages::desktop_mock_ideas_trail_learning().into()),
                revisit_trigger: Some(messages::desktop_mock_ideas_trail_trigger().into()),
                revisit_on: Some(date(45)),
                decided_at: Some(iso(18)),
                created_at: iso(40),
                updated_at: iso(18),
                votes: IdeaVotes { count: 2, my_vote: false, voters: vec!["mara".into(), "lea".into()] },
                ratings: IdeaRatings {
                    count: 2,
                    averages: RatingAverages { wert: Some(3.0), aufwand: Some(4.0), sicherheit: Some(2.5) },
                    my_rating: None,
                },
                ..Default::default()
            },
            IdeaDetail {
                id: "idea-8".into(),
                num: 8,
                title: messages::desktop_mock_ideas_bell_title().into(),
                summary: Some(messages::desktop_mock_ideas_bell_summary().into()),
                stage: "verworfen".into(),
                draft: false,
                url: Some("zack://ideen/I-8".into()),
                owner: Some("jonas".into()),
                creator: Some("jonas".into()),
                creator_kind: Some("human".into()),
                decided_by_handle: Some("jonas".into()),
                decision_reason: Some("kein_akutes_problem".into()),
                decision_failed_assumption: Some(messages::desktop_mock_ideas_bell_decision().into()),
                decision_learning: Some(messages::desktop_mock_ideas_bell_learning().into()),
                decided_at: Some(iso(20)),
                created_at: iso(48),
                updated_at: iso(20),
                experiments: vec![
                    IdeaExperiment {
                        id: "exp-8".into(),
                        idea_id: "idea-8".into(),
                        playbook_slug: Some("prototyp-48h".into()),
                        title: messages::desktop_mock_ideas_rack_test_name().into(),
                        hypothesis: messages::desktop_mock_ideas_bell_hypothesis().into(),
                        metric: messages::desktop_mock_ideas_bell_metric().into(),
                        threshold: messages::desktop_mock_ideas_bell_threshold().into(),
                        initial_threshold: Some(messages::desktop_mock_ideas_bell_threshold().into()),
                        state: "beendet".into(),
                        started_at: Some(iso(32)),
                        due_on: Some(iso(21)),
                        concluded_at: Some(iso(20)),
                        result: Some(messages::desktop_mock_ideas_bell_result().into()),
                        outcome: Some("durchgefallen".into()),
                        learning: Some(messages::desktop_mock_ideas_bell_verdict().into()),
                        owner: Some("jonas".into()),
                        tasks_total: 3,
                        tasks_done: 3,
                        ..Default::default()
                    },
                ],
                evidence: vec![
                    EvidenceItem {
                        id: "ev-81".into(),
                        idea_id: "idea-8".into(),
                        experiment_id: Some("exp-8".into()),
                        kind: "zahl".into(),
                        text: messages::desktop_mock_ideas_bell_evidence().into(),
                        value: Some(messages::desktop_mock_ideas_bell_time().into()),
                        occurred_on: Some(date(-20)),
                        verdict: "widerspricht".into(),
                        strength: "einsatz".into(),
                        creator: Some("jonas".into()),
                        creator_kind: Some("human".into()),
                        ..Default::default()
                    },
                ],
                evidence_summary: EvidenceCounts { total: 1, einsatz: 1, meinung: 0, supports: 0, contradicts: 1, ..Default::default() },
                votes: IdeaVotes { count: 1, my_vote: false, voters: vec!["jonas".into()] },
                ratings: IdeaRatings {
                    count: 2,
                    averages: RatingAverages { wert: Some(2.0), aufwand: Some(4.0), sicherheit: Some(4.5) },
                    my_rating: None,
                },
                ..Default::default()
            },
        ];

        let mut details = details;
        for detail in &mut details {
            if !detail.evidence.is_empty() {
                Self::recompute_evidence(detail);
            }
        }
        Self {
            details,
            playbooks,
            next_num: 9,
            next_id: 100,
            undo: Vec::new(),
        }
    }

    fn snapshot(&self) -> IdeasSnapshot {
        IdeasSnapshot {
            details: self.details.clone(),
            playbooks: self.playbooks.clone(),
        }
    }

    fn push_undo(&mut self) {
        self.undo.push(self.snapshot());
    }

    fn list_item(d: &IdeaDetail) -> IdeaListItem {
        let riskiest = d
            .assumptions
            .iter()
            .find(|a| a.is_riskiest)
            .map(|a| RiskiestSummary {
                id: a.id.clone(),
                statement: a.statement.clone(),
                kind: a.kind.clone(),
            });
        let running = d.experiments.iter().filter(|e| e.state == "laeuft").count();
        let overdue = d
            .experiments
            .iter()
            .filter(|e| e.state == "laeuft" && e.is_overdue)
            .count();
        IdeaListItem {
            id: d.id.clone(),
            num: d.num,
            title: d.title.clone(),
            summary: d.summary.clone(),
            stage: d.stage.clone(),
            draft: d.draft,
            owner: d.owner.clone(),
            owner_name: d.owner.clone(),
            creator: d.creator.clone(),
            creator_kind: d.creator_kind.clone(),
            project: d.project.as_ref().map(|p| p.slug.clone()),
            project_name: d.project.as_ref().map(|p| p.name.clone()),
            tags: d.tags.clone(),
            decision_reason: d.decision_reason.clone(),
            decision_learning: d.decision_learning.clone(),
            revisit_trigger: d.revisit_trigger.clone(),
            revisit_on: d.revisit_on.clone(),
            decided_at: d.decided_at.clone(),
            archived_at: d.archived_at.clone(),
            created_at: d.created_at.clone(),
            updated_at: d.updated_at.clone(),
            votes: d.votes.count,
            my_vote: d.votes.my_vote,
            avg_wert: d.ratings.averages.wert,
            avg_aufwand: d.ratings.averages.aufwand,
            avg_sicherheit: d.ratings.averages.sicherheit,
            ratings_count: d.ratings.count,
            my_rating: d.ratings.my_rating.clone(),
            evidence: d.evidence_summary.clone(),
            running_experiments: running,
            overdue_experiments: overdue,
            riskiest_assumption: riskiest,
        }
    }

    fn experiments(&self) -> Vec<ExperimentItem> {
        let today = chrono::Local::now().date_naive();
        let mut out = Vec::new();
        for d in &self.details {
            for e in &d.experiments {
                let days_left = e.due_on.as_deref().and_then(|s| {
                    chrono::NaiveDate::parse_from_str(s.get(..10).unwrap_or(s), "%Y-%m-%d")
                        .ok()
                        .map(|due| (due - today).num_days())
                });
                let is_overdue = e.state == "laeuft" && days_left.is_some_and(|days| days < 0);
                out.push(ExperimentItem {
                    id: e.id.clone(),
                    idea_id: d.id.clone(),
                    idea_num: d.num,
                    idea_title: d.title.clone(),
                    idea_stage: d.stage.clone(),
                    playbook_slug: e.playbook_slug.clone(),
                    title: e.title.clone(),
                    hypothesis: e.hypothesis.clone(),
                    metric: e.metric.clone(),
                    threshold: e.threshold.clone(),
                    initial_threshold: e.initial_threshold.clone(),
                    threshold_changed_at: e.threshold_changed_at.clone(),
                    threshold_change_reason: e.threshold_change_reason.clone(),
                    state: e.state.clone(),
                    started_at: e.started_at.clone(),
                    due_on: e.due_on.clone(),
                    concluded_at: e.concluded_at.clone(),
                    result: e.result.clone(),
                    outcome: e.outcome.clone(),
                    learning: e.learning.clone(),
                    owner: e.owner.clone(),
                    creator: e.creator.clone(),
                    creator_kind: e.creator_kind.clone(),
                    created_at: e.started_at.clone().unwrap_or_else(|| d.created_at.clone()),
                    tasks_total: e.tasks_total,
                    tasks_done: e.tasks_done,
                    days_left,
                    is_overdue,
                });
            }
        }
        out.sort_by_key(|e| match e.state.as_str() {
            "laeuft" => 0,
            "entwurf" => 1,
            _ => 2,
        });
        out
    }

    fn rerank_assumptions(idea: &mut IdeaDetail) {
        let best_id = idea
            .assumptions
            .iter()
            .filter(|a| a.state == "offen" || a.state == "wird_geprueft")
            .max_by_key(|a| {
                (
                    if a.importance == "hoch" { 2 } else { 1 },
                    if a.uncertainty == "hoch" { 2 } else { 1 },
                )
            })
            .map(|a| a.id.clone());
        for a in &mut idea.assumptions {
            a.is_riskiest = best_id.as_deref() == Some(a.id.as_str());
        }
        let has_demand_proof = idea.evidence.iter().any(|ev| {
            ev.verdict == "stuetzt"
                && ev.assumption_id.as_deref().is_some_and(|aid| {
                    idea.assumptions
                        .iter()
                        .any(|a| a.id == aid && a.kind == "wollen")
                })
        });
        let riskiest_is_build = idea
            .assumptions
            .iter()
            .find(|a| a.is_riskiest)
            .is_some_and(|a| a.kind == "bauen");
        idea.prototype_warning = !has_demand_proof && !riskiest_is_build;
    }

    fn recompute_evidence(idea: &mut IdeaDetail) {
        idea.evidence_summary = EvidenceCounts {
            total: idea.evidence.len(),
            einsatz: idea.evidence.iter().filter(|e| e.strength == "einsatz").count(),
            meinung: idea.evidence.iter().filter(|e| e.strength == "meinung").count(),
            supports: idea.evidence.iter().filter(|e| e.verdict == "stuetzt").count(),
            contradicts: idea.evidence.iter().filter(|e| e.verdict == "widerspricht").count(),
            einsatz_supports: idea.evidence.iter().filter(|e| e.strength == "einsatz" && e.verdict == "stuetzt").count(),
            einsatz_contradicts: idea.evidence.iter().filter(|e| e.strength == "einsatz" && e.verdict == "widerspricht").count(),
        };
    }

    fn find_idea_num(payload: &serde_json::Value, key: &str) -> Option<u32> {
        payload.get(key).and_then(|v| {
            v.as_u64().map(|n| n as u32).or_else(|| {
                v.as_str()
                    .and_then(|s| s.trim_start_matches(['I', 'i']).trim_start_matches('-').parse().ok())
            })
        })
    }

    pub fn search(&self, query: &str) -> Vec<IdeaHit> {
        let q = query.trim().to_lowercase();
        self.details
            .iter()
            .filter(|i| i.archived_at.is_none() && !i.draft)
            .filter(|i| {
                i.title.to_lowercase().contains(&q)
                    || format!("i-{}", i.num) == q
                    || i.num.to_string() == q
            })
            .take(8)
            .map(|i| IdeaHit {
                num: i.num,
                title: i.title.clone(),
                stage: i.stage.clone(),
            })
            .collect()
    }
}

impl Mock {
    pub(super) fn load_ideas(&self, page: &IdeasPage) -> Result<IdeasLoaded> {
        match page {
            IdeasPage::Overview => {
                let active: Vec<IdeaListItem> = self
                    .ideas
                    .details
                    .iter()
                    .filter(|d| d.archived_at.is_none() && !d.draft)
                    .map(IdeasMock::list_item)
                    .collect();
                let all: Vec<IdeaListItem> = self
                    .ideas
                    .details
                    .iter()
                    .filter(|d| !d.draft)
                    .map(IdeasMock::list_item)
                    .collect();
                let playbooks: Vec<PlaybookItem> = self
                    .ideas
                    .playbooks
                    .iter()
                    .filter(|p| p.archived_at.is_none())
                    .cloned()
                    .collect();
                Ok(IdeasLoaded::Overview(IdeasBundle {
                    active,
                    all,
                    experiments: self.ideas.experiments(),
                    playbooks,
                }))
            }
            IdeasPage::Detail(num) => {
                let detail = self
                    .ideas
                    .details
                    .iter()
                    .find(|d| d.num == *num)
                    .cloned()
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_missing_idea()))?;
                Ok(IdeasLoaded::Detail(IdeaDetailBundle { detail }))
            }
            IdeasPage::ProjectIdeas(slug) => {
                let items = self
                    .ideas
                    .details
                    .iter()
                    .filter(|d| {
                        d.archived_at.is_none()
                            && d.project.as_ref().is_some_and(|p| p.slug == *slug)
                    })
                    .map(IdeasMock::list_item)
                    .collect();
                Ok(IdeasLoaded::ProjectIdeas(slug.clone(), items))
            }
        }
    }

    pub(super) fn undo_ideas(&mut self) {
        if let Some(prev) = self.ideas.undo.pop() {
            self.ideas.details = prev.details;
            self.ideas.playbooks = prev.playbooks;
        }
    }

    pub(super) fn edit_idea(&mut self, edit: IdeaEdit) -> Result<Outcome> {
        if edit.undoable {
            self.ideas.push_undo();
        }
        let me = self.data.me.handle.clone();
        let now = Utc::now().to_rfc3339();
        let mut idea_outcome = None;
        match edit.op {
            "idea.create" => {
                let title = edit.payload["title"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if title.is_empty() {
                    return Err(ApiError::local(messages::desktop_mock_ideas_title_required()));
                }
                let num = self.ideas.next_num;
                self.ideas.next_num += 1;
                let summary = edit.payload["summary"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                self.ideas.details.insert(
                    0,
                    IdeaDetail {
                        id: format!("idea-{num}"),
                        num,
                        title,
                        summary,
                        stage: "funke".into(),
                        url: Some(format!("zack://ideen/I-{num}")),
                        owner: Some(me.clone()),
                        creator: Some(me),
                        creator_kind: Some("human".into()),
                        created_at: now.clone(),
                        updated_at: now,
                        suggested_next_step: SuggestedNextStep {
                            label: messages::server_playbooks_markt_wettbewerbscheck_name_in(Lang::De).into(),
                            reason: messages::desktop_mock_ideas_start_with_market().into(),
                            playbook: Some("markt-wettbewerbscheck".into()),
                        },
                        prototype_warning: true,
                        ..Default::default()
                    },
                );
                idea_outcome = Some(IdeaOutcome::Created { num });
            }
            "idea.update" => {
                let num = IdeasMock::find_idea_num(&edit.payload, "id")
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                let proj_lookup = self.data.projects.clone();
                let idea = self
                    .ideas
                    .details
                    .iter_mut()
                    .find(|d| d.num == num)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                if let Some(v) = edit.payload.get("title").and_then(|v| v.as_str()) {
                    idea.title = v.trim().into();
                }
                if let Some(v) = edit.payload.get("summary") {
                    idea.summary = v.as_str().map(str::to_string);
                }
                if let Some(v) = edit.payload.get("briefForWhom") {
                    idea.brief_for_whom = v.as_str().map(str::to_string);
                }
                if let Some(v) = edit.payload.get("briefProblem") {
                    idea.brief_problem = v.as_str().map(str::to_string);
                }
                if let Some(v) = edit.payload.get("briefToday") {
                    idea.brief_today = v.as_str().map(str::to_string);
                }
                if let Some(v) = edit.payload.get("briefSolution") {
                    idea.brief_solution = v.as_str().map(str::to_string);
                }
                if let Some(v) = edit.payload.get("briefWhyNow") {
                    idea.brief_why_now = v.as_str().map(str::to_string);
                }
                if let Some(v) = edit.payload.get("notesMd") {
                    idea.notes_md = v.as_str().map(str::to_string);
                }
                if let Some(v) = edit.payload.get("owner") {
                    idea.owner = v.as_str().map(str::to_string);
                }
                if let Some(v) = edit.payload.get("project") {
                    idea.project = v.as_str().and_then(|slug| {
                        proj_lookup.iter().find(|p| p.slug == slug).map(|p| IdeaProjectRef {
                            id: p.id.clone(),
                            slug: p.slug.clone(),
                            name: p.name.clone(),
                            tier: p.tier.clone(),
                        })
                    });
                }
                idea.updated_at = now;
            }
            "idea.stage" => {
                let num = IdeasMock::find_idea_num(&edit.payload, "id")
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                let stage = edit.payload["stage"].as_str().unwrap_or("funke").to_string();
                let idea = self
                    .ideas
                    .details
                    .iter_mut()
                    .find(|d| d.num == num)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                idea.stage = stage;
                idea.updated_at = now;
            }
            "idea.decide" => {
                let num = IdeasMock::find_idea_num(&edit.payload, "id")
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                let idea = self
                    .ideas
                    .details
                    .iter_mut()
                    .find(|d| d.num == num)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                idea.stage = edit.payload["decision"].as_str().unwrap_or("geparkt").into();
                idea.decision_reason = edit.payload["reason"].as_str().map(str::to_string);
                idea.decision_failed_assumption =
                    edit.payload["failedAssumption"].as_str().map(str::to_string);
                idea.decision_learning = edit.payload["learning"].as_str().map(str::to_string);
                idea.revisit_trigger = edit.payload["revisitTrigger"].as_str().map(str::to_string);
                idea.revisit_on = edit.payload["revisitOn"].as_str().map(str::to_string);
                idea.decided_at = Some(now.clone());
                idea.decided_by_handle = Some(me);
                idea.updated_at = now;
            }
            "idea.reopen" => {
                let num = IdeasMock::find_idea_num(&edit.payload, "id")
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                let stage = edit.payload["stage"].as_str().unwrap_or("auswahl").to_string();
                let idea = self
                    .ideas
                    .details
                    .iter_mut()
                    .find(|d| d.num == num)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                idea.stage = stage;
                idea.decided_at = None;
                idea.updated_at = now;
            }
            "idea.archive" => {
                let num = IdeasMock::find_idea_num(&edit.payload, "id")
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                let idea = self
                    .ideas
                    .details
                    .iter_mut()
                    .find(|d| d.num == num)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                idea.archived_at = Some(now.clone());
                idea.updated_at = now;
            }
            "idea.approve" => {
                let num = IdeasMock::find_idea_num(&edit.payload, "id")
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                let idea = self
                    .ideas
                    .details
                    .iter_mut()
                    .find(|d| d.num == num)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                idea.draft = false;
                idea.updated_at = now;
            }
            "idea.reject" => {
                let num = IdeasMock::find_idea_num(&edit.payload, "id")
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                let idea = self
                    .ideas
                    .details
                    .iter_mut()
                    .find(|d| d.num == num)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                idea.archived_at = Some(now.clone());
                idea.updated_at = now;
            }
            "idea.vote" | "idea.unvote" => {
                let num = IdeasMock::find_idea_num(&edit.payload, "id")
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                let idea = self
                    .ideas
                    .details
                    .iter_mut()
                    .find(|d| d.num == num)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                if edit.op == "idea.vote" && !idea.votes.my_vote {
                    idea.votes.my_vote = true;
                    idea.votes.count += 1;
                    idea.votes.voters.push(me);
                } else if edit.op == "idea.unvote" && idea.votes.my_vote {
                    idea.votes.my_vote = false;
                    idea.votes.count = idea.votes.count.saturating_sub(1);
                    idea.votes.voters.retain(|v| v != &me);
                }
            }
            "idea.rate" => {
                let num = IdeasMock::find_idea_num(&edit.payload, "id")
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                let wert = edit.payload["wert"].as_u64().unwrap_or(3) as u8;
                let aufwand = edit.payload["aufwand"].as_u64().unwrap_or(3) as u8;
                let sicherheit = edit.payload["sicherheit"].as_u64().unwrap_or(3) as u8;
                let idea = self
                    .ideas
                    .details
                    .iter_mut()
                    .find(|d| d.num == num)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                if idea.ratings.my_rating.is_none() {
                    idea.ratings.count += 1;
                }
                idea.ratings.my_rating = Some(RatingValues { wert, aufwand, sicherheit });
                idea.ratings.averages = RatingAverages {
                    wert: Some(wert as f32),
                    aufwand: Some(aufwand as f32),
                    sicherheit: Some(sicherheit as f32),
                };
            }
            "idea.promote" => {
                let num = IdeasMock::find_idea_num(&edit.payload, "id")
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                let to = edit.payload["to"].as_str().unwrap_or("task");
                if to == "task" {
                    let title = self
                        .ideas
                        .details
                        .iter()
                        .find(|d| d.num == num)
                        .map(|d| d.title.clone())
                        .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                    let task_num = self.next;
                    self.next += 1;
                    let task_id = format!("task-idea-{task_num}");
                    self.data.tasks.push(Task {
                        id: task_id.clone(),
                        num: task_num,
                        title: title.clone(),
                        status: Status::Todo,
                        priority: Priority::Mid,
                        assignee_id: Some(self.data.me.id.clone()),
                        assignee: Some(self.data.me.handle.clone()),
                        idea: Some(num),
                        ..Task::default()
                    });
                    if let Some(idea) = self.ideas.details.iter_mut().find(|d| d.num == num) {
                        idea.tasks.push(IdeaTask {
                            id: task_id,
                            num: task_num,
                            title,
                            status: Status::Todo,
                            weight: Some("hard".into()),
                            due_on: None,
                            assignee: Some(me),
                            assignee_kind: Some("human".into()),
                            experiment_id: None,
                        });
                    }
                    idea_outcome = Some(IdeaOutcome::PromotedTask { num: task_num });
                } else {
                    let existing_slug = edit.payload["project"].as_str().map(str::to_string);
                    let slug = if let Some(slug) = existing_slug {
                        slug
                    } else {
                        let name = edit.payload["name"].as_str().unwrap_or(messages::desktop_mock_ideas_new_product()).to_string();
                        let slug = crate::views::agents::slugify(&name, |s| {
                            self.data.projects.iter().any(|p| p.slug == s)
                        });
                        self.data.projects.push(Project {
                            id: slug.clone(),
                            slug: slug.clone(),
                            name,
                            tier: Some(edit.payload["tier"].as_str().unwrap_or("produkt").into()),
                            ..Project::default()
                        });
                        slug
                    };
                    let proj = self.data.projects.iter().find(|p| p.slug == slug).cloned();
                    if let Some(idea) = self.ideas.details.iter_mut().find(|d| d.num == num) {
                        idea.stage = "bauen".into();
                        idea.decision_reason = edit.payload["reason"].as_str().map(str::to_string);
                        idea.decision_learning = edit.payload["learning"].as_str().map(str::to_string);
                        idea.decided_at = Some(now.clone());
                        idea.decided_by_handle = Some(me);
                        idea.project = proj.map(|p| IdeaProjectRef {
                            id: p.id,
                            slug: p.slug,
                            name: p.name,
                            tier: p.tier,
                        });
                    }
                    idea_outcome = Some(IdeaOutcome::PromotedProject { slug });
                }
            }
            "idea.comment.add" => {
                let num = IdeasMock::find_idea_num(&edit.payload, "id")
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                let text = edit.payload["text"].as_str().unwrap_or("").trim().to_string();
                let id = format!("ic-{}", self.ideas.next_id);
                self.ideas.next_id += 1;
                if let Some(idea) = self.ideas.details.iter_mut().find(|d| d.num == num) {
                    idea.comments.push(IdeaComment {
                        id,
                        kind: "comment".into(),
                        body: text,
                        patch: None,
                        created_at: now,
                        resolved_at: None,
                        author: Some(me),
                        author_kind: Some("human".into()),
                    });
                }
            }
            "idea.suggestion.apply" | "idea.suggestion.dismiss" => {
                let id = edit.payload["id"].as_str().unwrap_or("");
                let apply = edit.op == "idea.suggestion.apply";
                for idea in &mut self.ideas.details {
                    if let Some(comment) = idea.comments.iter_mut().find(|c| c.id == id) {
                        comment.resolved_at = Some(now.clone());
                        if apply {
                            if let Some(patch) = &comment.patch {
                                if let Some(t) = patch.get("title").and_then(|v| v.as_str()) {
                                    idea.title = t.into();
                                }
                                if let Some(s) = patch.get("summary").and_then(|v| v.as_str()) {
                                    idea.summary = Some(s.into());
                                }
                            }
                        }
                        break;
                    }
                }
            }
            "assumption.add" => {
                let num = IdeasMock::find_idea_num(&edit.payload, "idea")
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                let id = format!("ass-{}", self.ideas.next_id);
                self.ideas.next_id += 1;
                if let Some(idea) = self.ideas.details.iter_mut().find(|d| d.num == num) {
                    idea.assumptions.push(Assumption {
                        id,
                        idea_id: idea.id.clone(),
                        statement: edit.payload["statement"].as_str().unwrap_or("").trim().into(),
                        kind: edit.payload["kind"].as_str().unwrap_or("wollen").into(),
                        importance: edit.payload["importance"].as_str().unwrap_or("hoch").into(),
                        uncertainty: edit.payload["uncertainty"].as_str().unwrap_or("hoch").into(),
                        state: "offen".into(),
                        is_riskiest: false,
                        creator: Some(me),
                        creator_kind: Some("human".into()),
                    });
                    IdeasMock::rerank_assumptions(idea);
                }
            }
            "assumption.update" => {
                let id = edit.payload["id"].as_str().unwrap_or("");
                for idea in &mut self.ideas.details {
                    if let Some(a) = idea.assumptions.iter_mut().find(|a| a.id == id) {
                        if let Some(v) = edit.payload.get("statement").and_then(|v| v.as_str()) {
                            a.statement = v.trim().into();
                        }
                        if let Some(v) = edit.payload.get("kind").and_then(|v| v.as_str()) {
                            a.kind = v.into();
                        }
                        if let Some(v) = edit.payload.get("importance").and_then(|v| v.as_str()) {
                            a.importance = v.into();
                        }
                        if let Some(v) = edit.payload.get("uncertainty").and_then(|v| v.as_str()) {
                            a.uncertainty = v.into();
                        }
                        if let Some(v) = edit.payload.get("state").and_then(|v| v.as_str()) {
                            a.state = v.into();
                        }
                        IdeasMock::rerank_assumptions(idea);
                        break;
                    }
                }
            }
            "assumption.remove" => {
                let id = edit.payload["id"].as_str().unwrap_or("");
                for idea in &mut self.ideas.details {
                    let before = idea.assumptions.len();
                    idea.assumptions.retain(|a| a.id != id);
                    if idea.assumptions.len() != before {
                        IdeasMock::rerank_assumptions(idea);
                        break;
                    }
                }
            }
            "experiment.create" | "experiment.start" => {
                let is_start = edit.op == "experiment.start";
                if is_start {
                    if let Some(exp_id) = edit.payload.get("id").and_then(|v| v.as_str()) {
                        let override_warn =
                            edit.payload.get("overrideWarning").and_then(|v| v.as_bool()).unwrap_or(false);
                        let mut activated = false;
                        for idea in &mut self.ideas.details {
                            let proto_warn = idea.prototype_warning;
                            if let Some(exp) = idea.experiments.iter_mut().find(|e| e.id == exp_id) {
                                if exp.playbook_slug.as_deref() == Some("prototyp-48h")
                                    && proto_warn
                                    && !override_warn
                                {
                                    return Err(ApiError::local(
                                        messages::desktop_mock_ideas_test_demand_first(),
                                    ));
                                }
                                exp.state = "laeuft".into();
                                exp.started_at = Some(now.clone());
                                exp.initial_threshold = Some(exp.threshold.clone());
                                idea.stage = "validierung".into();
                                activated = true;
                                break;
                            }
                        }
                        if activated {
                            return Ok(Outcome {
                                undo: edit.undoable.then_some(Undo::IdeasMock),
                                ..Outcome::default()
                            });
                        }
                    }
                }
                let num = IdeasMock::find_idea_num(&edit.payload, if is_start { "id" } else { "idea" })
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                let slug = edit.payload.get("playbook").and_then(|v| v.as_str()).map(str::to_string);
                let pb = slug
                    .as_deref()
                    .and_then(|s| self.ideas.playbooks.iter().find(|p| p.slug == s))
                    .map(|pb| pb.localized(self.data.me.workspace_lang()).into_owned());
                let exp_id = format!("exp-{}", self.ideas.next_id);
                self.ideas.next_id += 1;
                let start_now = is_start || edit.payload["startNow"].as_bool().unwrap_or(false);
                let title = edit.payload["title"]
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| pb.as_ref().map(|p| p.name.clone()))
                    .unwrap_or_else(|| messages::server_playbooks_default_experiment_title_in(self.data.me.workspace_lang()).into());
                let hypothesis = edit.payload["hypothesis"]
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| pb.as_ref().map(|p| p.hypothesis_template.clone()))
                    .unwrap_or_default();
                let metric = edit.payload["metric"]
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| pb.as_ref().map(|p| p.metric.clone()))
                    .unwrap_or_default();
                let threshold = edit.payload["threshold"]
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| pb.as_ref().map(|p| p.default_threshold.clone()))
                    .unwrap_or_default();
                let due_on = edit.payload["dueOn"].as_str().map(str::to_string);
                let assumption_ids: Vec<String> = edit
                    .payload
                    .get("assumptions")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut tasks = Vec::new();
                if start_now {
                    if let Some(pb) = &pb {
                        for step in &pb.steps {
                            let tnum = self.next;
                            self.next += 1;
                            let tid = format!("task-exp-{tnum}");
                            tasks.push(IdeaTask {
                                id: tid,
                                num: tnum,
                                title: step.title.clone(),
                                status: Status::Todo,
                                weight: Some(step.weight.clone()),
                                due_on: due_on.clone(),
                                assignee: Some(me.clone()),
                                assignee_kind: Some("human".into()),
                                experiment_id: Some(exp_id.clone()),
                            });
                        }
                    }
                }
                if let Some(idea) = self.ideas.details.iter_mut().find(|d| d.num == num) {
                    if start_now && (idea.stage == "funke" || idea.stage == "auswahl") {
                        idea.stage = "validierung".into();
                    }
                    idea.tasks.extend(tasks.clone());
                    idea.experiments.insert(
                        0,
                        IdeaExperiment {
                            id: exp_id,
                            idea_id: idea.id.clone(),
                            playbook_slug: slug,
                            title,
                            hypothesis,
                            metric,
                            threshold: threshold.clone(),
                            initial_threshold: start_now.then_some(threshold),
                            assumption_ids,
                            state: if start_now { "laeuft" } else { "entwurf" }.into(),
                            started_at: start_now.then_some(now),
                            due_on,
                            owner: Some(me.clone()),
                            creator: Some(me),
                            creator_kind: Some("human".into()),
                            tasks_total: tasks.len(),
                            tasks_done: 0,
                            tasks,
                            ..Default::default()
                        },
                    );
                }
            }
            "experiment.update" => {
                let id = edit.payload["id"].as_str().unwrap_or("");
                for idea in &mut self.ideas.details {
                    if let Some(exp) = idea.experiments.iter_mut().find(|e| e.id == id) {
                        if let Some(v) = edit.payload.get("title").and_then(|v| v.as_str()) {
                            exp.title = v.into();
                        }
                        if let Some(v) = edit.payload.get("hypothesis").and_then(|v| v.as_str()) {
                            exp.hypothesis = v.into();
                        }
                        if let Some(v) = edit.payload.get("metric").and_then(|v| v.as_str()) {
                            exp.metric = v.into();
                        }
                        if let Some(v) = edit.payload.get("threshold").and_then(|v| v.as_str()) {
                            if exp.state == "laeuft" && v != exp.threshold {
                                exp.threshold_changed_at = Some(now.clone());
                                exp.threshold_change_reason = edit.payload
                                    .get("thresholdChangeReason")
                                    .and_then(|r| r.as_str())
                                    .map(str::to_string)
                                    .or_else(|| Some(messages::desktop_mock_ideas_threshold_changed().into()));
                            }
                            exp.threshold = v.into();
                        }
                        if let Some(v) = edit.payload.get("dueOn") {
                            exp.due_on = v.as_str().map(str::to_string);
                        }
                        if let Some(arr) = edit.payload.get("assumptions").and_then(|v| v.as_array()) {
                            exp.assumption_ids = arr
                                .iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect();
                        }
                        break;
                    }
                }
            }
            "experiment.conclude" => {
                let id = edit.payload["id"].as_str().unwrap_or("");
                for idea in &mut self.ideas.details {
                    if let Some(exp) = idea.experiments.iter_mut().find(|e| e.id == id) {
                        exp.state = "beendet".into();
                        exp.concluded_at = Some(now.clone());
                        exp.result = edit.payload["result"].as_str().map(str::to_string);
                        exp.outcome = edit.payload["outcome"].as_str().map(str::to_string);
                        exp.learning = edit.payload["learning"].as_str().map(str::to_string);
                        exp.is_overdue = false;
                        break;
                    }
                }
            }
            "evidence.add" => {
                let num = IdeasMock::find_idea_num(&edit.payload, "idea")
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_idea_not_found()))?;
                let id = format!("ev-{}", self.ideas.next_id);
                self.ideas.next_id += 1;
                if let Some(idea) = self.ideas.details.iter_mut().find(|d| d.num == num) {
                    let ass_id = edit.payload["assumption"].as_str().map(str::to_string);
                    let exp_id = edit.payload["experiment"].as_str().map(str::to_string);
                    let ass_stmt = ass_id.as_deref().and_then(|aid| {
                        idea.assumptions.iter().find(|a| a.id == aid).map(|a| a.statement.clone())
                    });
                    let exp_title = exp_id.as_deref().and_then(|eid| {
                        idea.experiments.iter().find(|e| e.id == eid).map(|e| e.title.clone())
                    });
                    idea.evidence.insert(
                        0,
                        EvidenceItem {
                            id,
                            idea_id: idea.id.clone(),
                            experiment_id: exp_id,
                            assumption_id: ass_id,
                            kind: edit.payload["kind"].as_str().unwrap_or("gespraech").into(),
                            text: edit.payload["text"].as_str().unwrap_or("").trim().into(),
                            value: edit.payload["value"].as_str().map(str::to_string),
                            link: edit.payload["link"].as_str().map(str::to_string),
                            occurred_on: Some(today()),
                            source_label: edit.payload["sourceLabel"].as_str().map(str::to_string),
                            verdict: edit.payload["verdict"].as_str().unwrap_or("stuetzt").into(),
                            strength: edit.payload["strength"].as_str().unwrap_or("einsatz").into(),
                            creator: Some(me),
                            creator_kind: Some("human".into()),
                            assumption_statement: ass_stmt,
                            experiment_title: exp_title,
                        },
                    );
                    IdeasMock::recompute_evidence(idea);
                    IdeasMock::rerank_assumptions(idea);
                }
            }
            "evidence.update" => {
                let id = edit.payload["id"].as_str().unwrap_or("");
                for idea in &mut self.ideas.details {
                    if let Some(ev) = idea.evidence.iter_mut().find(|e| e.id == id) {
                        if let Some(v) = edit.payload.get("text").and_then(|v| v.as_str()) {
                            ev.text = v.trim().into();
                        }
                        if let Some(v) = edit.payload.get("strength").and_then(|v| v.as_str()) {
                            ev.strength = v.into();
                        }
                        if let Some(v) = edit.payload.get("verdict").and_then(|v| v.as_str()) {
                            ev.verdict = v.into();
                        }
                        if let Some(v) = edit.payload.get("kind").and_then(|v| v.as_str()) {
                            ev.kind = v.into();
                        }
                        if let Some(v) = edit.payload.get("value") {
                            ev.value = v.as_str().map(str::to_string);
                        }
                        if let Some(v) = edit.payload.get("sourceLabel") {
                            ev.source_label = v.as_str().map(str::to_string);
                        }
                        if let Some(v) = edit.payload.get("link") {
                            ev.link = v.as_str().map(str::to_string);
                        }
                        IdeasMock::recompute_evidence(idea);
                        IdeasMock::rerank_assumptions(idea);
                        break;
                    }
                }
            }
            "evidence.remove" => {
                let id = edit.payload["id"].as_str().unwrap_or("");
                for idea in &mut self.ideas.details {
                    let before = idea.evidence.len();
                    idea.evidence.retain(|e| e.id != id);
                    if idea.evidence.len() != before {
                        IdeasMock::recompute_evidence(idea);
                        IdeasMock::rerank_assumptions(idea);
                        break;
                    }
                }
            }
            "playbook.create" => {
                let slug = edit.payload["slug"].as_str().unwrap_or("").trim().to_string();
                let name = edit.payload["name"].as_str().unwrap_or("").trim().to_string();
                if slug.is_empty() || name.is_empty() {
                    return Err(ApiError::local(messages::desktop_mock_ideas_template_fields_required()));
                }
                if self.ideas.playbooks.iter().any(|p| p.slug == slug) {
                    return Err(ApiError::local(messages::desktop_mock_ideas_duplicate_template_slug()));
                }
                let steps: Vec<PlaybookStep> =
                    serde_json::from_value(edit.payload["steps"].clone()).unwrap_or_default();
                let id = format!("pb-{}", self.ideas.next_id);
                self.ideas.next_id += 1;
                self.ideas.playbooks.push(PlaybookItem {
                    id,
                    slug,
                    name,
                    when_to_use: edit.payload["whenToUse"].as_str().unwrap_or("").into(),
                    hypothesis_template: edit.payload["hypothesisTemplate"].as_str().unwrap_or("").into(),
                    metric: edit.payload["metric"].as_str().unwrap_or("").into(),
                    default_threshold: edit.payload["defaultThreshold"].as_str().unwrap_or("").into(),
                    typical_duration_days: edit.payload["typicalDurationDays"].as_u64().unwrap_or(7) as u32,
                    duration_label: edit.payload["durationLabel"].as_str().unwrap_or(messages::desktop_mock_ideas_duration_week()).into(),
                    steps,
                    notice: edit.payload["notice"].as_str().map(str::to_string),
                    built_in: false,
                    archived_at: None,
                });
            }
            "playbook.update" => {
                let slug = edit.payload["slug"].as_str().unwrap_or("");
                let pb = self
                    .ideas
                    .playbooks
                    .iter_mut()
                    .find(|p| p.slug == slug)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_missing_template()))?;
                if let Some(v) = edit.payload.get("name").and_then(|v| v.as_str()) {
                    pb.name = v.into();
                }
                if let Some(v) = edit.payload.get("whenToUse").and_then(|v| v.as_str()) {
                    pb.when_to_use = v.into();
                }
                if let Some(v) = edit.payload.get("hypothesisTemplate").and_then(|v| v.as_str()) {
                    pb.hypothesis_template = v.into();
                }
                if let Some(v) = edit.payload.get("metric").and_then(|v| v.as_str()) {
                    pb.metric = v.into();
                }
                if let Some(v) = edit.payload.get("defaultThreshold").and_then(|v| v.as_str()) {
                    pb.default_threshold = v.into();
                }
                if let Some(v) = edit.payload.get("typicalDurationDays").and_then(|v| v.as_u64()) {
                    pb.typical_duration_days = v as u32;
                }
                if let Some(v) = edit.payload.get("durationLabel").and_then(|v| v.as_str()) {
                    pb.duration_label = v.into();
                }
                if let Some(v) = edit.payload.get("notice") {
                    pb.notice = v.as_str().map(str::to_string);
                }
                if let Some(v) = edit.payload.get("steps") {
                    if let Ok(steps) = serde_json::from_value(v.clone()) {
                        pb.steps = steps;
                    }
                }
            }
            "playbook.copy" => {
                let slug = edit.payload["slug"].as_str().unwrap_or("");
                let new_slug = edit.payload["newSlug"].as_str().unwrap_or("").to_string();
                let source = self
                    .ideas
                    .playbooks
                    .iter()
                    .find(|p| p.slug == slug)
                    .cloned()
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_missing_template()))?;
                let id = format!("pb-{}", self.ideas.next_id);
                self.ideas.next_id += 1;
                let mut copied = source.localized(self.data.me.workspace_lang()).into_owned();
                copied.id = id;
                copied.slug = new_slug.clone();
                copied.name = edit.payload["name"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| messages::server_playbooks_copy_name_in(self.data.me.workspace_lang(), &copied.name));
                copied.built_in = false;
                copied.archived_at = None;
                let copy_ret = copied.clone();
                self.ideas.playbooks.push(copied);
                idea_outcome = Some(IdeaOutcome::CopiedPlaybook {
                    playbook: Box::new(copy_ret),
                });
            }
            "playbook.archive" => {
                let slug = edit.payload["slug"].as_str().unwrap_or("");
                let pb = self
                    .ideas
                    .playbooks
                    .iter_mut()
                    .find(|p| p.slug == slug)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_ideas_missing_template()))?;
                pb.archived_at = Some(now);
            }
            _ => {}
        }
        Ok(Outcome {
            undo: edit.undoable.then_some(Undo::IdeasMock),
            idea: idea_outcome,
            ..Outcome::default()
        })
    }
}
