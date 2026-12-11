use std::borrow::Cow;

use crate::i18n::{Lang, messages};
use super::PlaybookItem;

type Translation = fn(Lang) -> &'static str;

struct TemplateText {
    name: Translation,
    when_to_use: Translation,
    hypothesis_template: Translation,
    metric: Translation,
    default_threshold: Translation,
    duration_label: Translation,
    notice: Option<Translation>,
    steps: &'static [(Translation, Translation)],
}

fn template_text(slug: &str) -> Option<TemplateText> {
    Some(match slug {
        "grundausstattung" => TemplateText {
            name: messages::server_playbooks_grundausstattung_name_in,
            when_to_use: messages::server_playbooks_grundausstattung_when_to_use_in,
            hypothesis_template: messages::server_playbooks_grundausstattung_hypothesis_template_in,
            metric: messages::server_playbooks_grundausstattung_metric_in,
            default_threshold: messages::server_playbooks_grundausstattung_default_threshold_in,
            duration_label: messages::server_playbooks_grundausstattung_duration_label_in,
            notice: None,
            steps: &[
                (
                    messages::server_playbooks_grundausstattung_step1_title_in,
                    messages::server_playbooks_grundausstattung_step1_body_in,
                ),
                (
                    messages::server_playbooks_grundausstattung_step2_title_in,
                    messages::server_playbooks_grundausstattung_step2_body_in,
                ),
                (
                    messages::server_playbooks_grundausstattung_step3_title_in,
                    messages::server_playbooks_grundausstattung_step3_body_in,
                ),
                (
                    messages::server_playbooks_grundausstattung_step4_title_in,
                    messages::server_playbooks_grundausstattung_step4_body_in,
                ),
                (
                    messages::server_playbooks_grundausstattung_step5_title_in,
                    messages::server_playbooks_grundausstattung_step5_body_in,
                ),
                (
                    messages::server_playbooks_grundausstattung_step6_title_in,
                    messages::server_playbooks_grundausstattung_step6_body_in,
                ),
                (
                    messages::server_playbooks_grundausstattung_step7_title_in,
                    messages::server_playbooks_grundausstattung_step7_body_in,
                ),
            ],
        },
        "markt-wettbewerbscheck" => TemplateText {
            name: messages::server_playbooks_markt_wettbewerbscheck_name_in,
            when_to_use: messages::server_playbooks_markt_wettbewerbscheck_when_to_use_in,
            hypothesis_template: messages::server_playbooks_markt_wettbewerbscheck_hypothesis_template_in,
            metric: messages::server_playbooks_markt_wettbewerbscheck_metric_in,
            default_threshold: messages::server_playbooks_markt_wettbewerbscheck_default_threshold_in,
            duration_label: messages::server_playbooks_markt_wettbewerbscheck_duration_label_in,
            notice: None,
            steps: &[
                (
                    messages::server_playbooks_markt_wettbewerbscheck_step1_title_in,
                    messages::server_playbooks_markt_wettbewerbscheck_step1_body_in,
                ),
                (
                    messages::server_playbooks_markt_wettbewerbscheck_step2_title_in,
                    messages::server_playbooks_markt_wettbewerbscheck_step2_body_in,
                ),
                (
                    messages::server_playbooks_markt_wettbewerbscheck_step3_title_in,
                    messages::server_playbooks_markt_wettbewerbscheck_step3_body_in,
                ),
                (
                    messages::server_playbooks_markt_wettbewerbscheck_step4_title_in,
                    messages::server_playbooks_markt_wettbewerbscheck_step4_body_in,
                ),
            ],
        },
        "bekannte-fragen" => TemplateText {
            name: messages::server_playbooks_bekannte_fragen_name_in,
            when_to_use: messages::server_playbooks_bekannte_fragen_when_to_use_in,
            hypothesis_template: messages::server_playbooks_bekannte_fragen_hypothesis_template_in,
            metric: messages::server_playbooks_bekannte_fragen_metric_in,
            default_threshold: messages::server_playbooks_bekannte_fragen_default_threshold_in,
            duration_label: messages::server_playbooks_bekannte_fragen_duration_label_in,
            notice: None,
            steps: &[
                (
                    messages::server_playbooks_bekannte_fragen_step1_title_in,
                    messages::server_playbooks_bekannte_fragen_step1_body_in,
                ),
                (
                    messages::server_playbooks_bekannte_fragen_step2_title_in,
                    messages::server_playbooks_bekannte_fragen_step2_body_in,
                ),
                (
                    messages::server_playbooks_bekannte_fragen_step3_title_in,
                    messages::server_playbooks_bekannte_fragen_step3_body_in,
                ),
                (
                    messages::server_playbooks_bekannte_fragen_step4_title_in,
                    messages::server_playbooks_bekannte_fragen_step4_body_in,
                ),
            ],
        },
        "landingpage-test" => TemplateText {
            name: messages::server_playbooks_landingpage_test_name_in,
            when_to_use: messages::server_playbooks_landingpage_test_when_to_use_in,
            hypothesis_template: messages::server_playbooks_landingpage_test_hypothesis_template_in,
            metric: messages::server_playbooks_landingpage_test_metric_in,
            default_threshold: messages::server_playbooks_landingpage_test_default_threshold_in,
            duration_label: messages::server_playbooks_landingpage_test_duration_label_in,
            notice: None,
            steps: &[
                (
                    messages::server_playbooks_landingpage_test_step1_title_in,
                    messages::server_playbooks_landingpage_test_step1_body_in,
                ),
                (
                    messages::server_playbooks_landingpage_test_step2_title_in,
                    messages::server_playbooks_landingpage_test_step2_body_in,
                ),
                (
                    messages::server_playbooks_landingpage_test_step3_title_in,
                    messages::server_playbooks_landingpage_test_step3_body_in,
                ),
                (
                    messages::server_playbooks_landingpage_test_step4_title_in,
                    messages::server_playbooks_landingpage_test_step4_body_in,
                ),
                (
                    messages::server_playbooks_landingpage_test_step5_title_in,
                    messages::server_playbooks_landingpage_test_step5_body_in,
                ),
            ],
        },
        "anzeigen-preistest" => TemplateText {
            name: messages::server_playbooks_anzeigen_preistest_name_in,
            when_to_use: messages::server_playbooks_anzeigen_preistest_when_to_use_in,
            hypothesis_template: messages::server_playbooks_anzeigen_preistest_hypothesis_template_in,
            metric: messages::server_playbooks_anzeigen_preistest_metric_in,
            default_threshold: messages::server_playbooks_anzeigen_preistest_default_threshold_in,
            duration_label: messages::server_playbooks_anzeigen_preistest_duration_label_in,
            notice: None,
            steps: &[
                (
                    messages::server_playbooks_anzeigen_preistest_step1_title_in,
                    messages::server_playbooks_anzeigen_preistest_step1_body_in,
                ),
                (
                    messages::server_playbooks_anzeigen_preistest_step2_title_in,
                    messages::server_playbooks_anzeigen_preistest_step2_body_in,
                ),
                (
                    messages::server_playbooks_anzeigen_preistest_step3_title_in,
                    messages::server_playbooks_anzeigen_preistest_step3_body_in,
                ),
                (
                    messages::server_playbooks_anzeigen_preistest_step4_title_in,
                    messages::server_playbooks_anzeigen_preistest_step4_body_in,
                ),
            ],
        },
        "email-outreach" => TemplateText {
            name: messages::server_playbooks_email_outreach_name_in,
            when_to_use: messages::server_playbooks_email_outreach_when_to_use_in,
            hypothesis_template: messages::server_playbooks_email_outreach_hypothesis_template_in,
            metric: messages::server_playbooks_email_outreach_metric_in,
            default_threshold: messages::server_playbooks_email_outreach_default_threshold_in,
            duration_label: messages::server_playbooks_email_outreach_duration_label_in,
            notice: Some(messages::server_playbooks_email_outreach_notice_in),
            steps: &[
                (
                    messages::server_playbooks_email_outreach_step1_title_in,
                    messages::server_playbooks_email_outreach_step1_body_in,
                ),
                (
                    messages::server_playbooks_email_outreach_step2_title_in,
                    messages::server_playbooks_email_outreach_step2_body_in,
                ),
                (
                    messages::server_playbooks_email_outreach_step3_title_in,
                    messages::server_playbooks_email_outreach_step3_body_in,
                ),
                (
                    messages::server_playbooks_email_outreach_step4_title_in,
                    messages::server_playbooks_email_outreach_step4_body_in,
                ),
                (
                    messages::server_playbooks_email_outreach_step5_title_in,
                    messages::server_playbooks_email_outreach_step5_body_in,
                ),
            ],
        },
        "cold-calling-b2b" => TemplateText {
            name: messages::server_playbooks_cold_calling_b2b_name_in,
            when_to_use: messages::server_playbooks_cold_calling_b2b_when_to_use_in,
            hypothesis_template: messages::server_playbooks_cold_calling_b2b_hypothesis_template_in,
            metric: messages::server_playbooks_cold_calling_b2b_metric_in,
            default_threshold: messages::server_playbooks_cold_calling_b2b_default_threshold_in,
            duration_label: messages::server_playbooks_cold_calling_b2b_duration_label_in,
            notice: Some(messages::server_playbooks_cold_calling_b2b_notice_in),
            steps: &[
                (
                    messages::server_playbooks_cold_calling_b2b_step1_title_in,
                    messages::server_playbooks_cold_calling_b2b_step1_body_in,
                ),
                (
                    messages::server_playbooks_cold_calling_b2b_step2_title_in,
                    messages::server_playbooks_cold_calling_b2b_step2_body_in,
                ),
                (
                    messages::server_playbooks_cold_calling_b2b_step3_title_in,
                    messages::server_playbooks_cold_calling_b2b_step3_body_in,
                ),
                (
                    messages::server_playbooks_cold_calling_b2b_step4_title_in,
                    messages::server_playbooks_cold_calling_b2b_step4_body_in,
                ),
            ],
        },
        "prototyp-48h" => TemplateText {
            name: messages::server_playbooks_prototyp48h_name_in,
            when_to_use: messages::server_playbooks_prototyp48h_when_to_use_in,
            hypothesis_template: messages::server_playbooks_prototyp48h_hypothesis_template_in,
            metric: messages::server_playbooks_prototyp48h_metric_in,
            default_threshold: messages::server_playbooks_prototyp48h_default_threshold_in,
            duration_label: messages::server_playbooks_prototyp48h_duration_label_in,
            notice: None,
            steps: &[
                (
                    messages::server_playbooks_prototyp48h_step1_title_in,
                    messages::server_playbooks_prototyp48h_step1_body_in,
                ),
                (
                    messages::server_playbooks_prototyp48h_step2_title_in,
                    messages::server_playbooks_prototyp48h_step2_body_in,
                ),
                (
                    messages::server_playbooks_prototyp48h_step3_title_in,
                    messages::server_playbooks_prototyp48h_step3_body_in,
                ),
                (
                    messages::server_playbooks_prototyp48h_step4_title_in,
                    messages::server_playbooks_prototyp48h_step4_body_in,
                ),
            ],
        },
        "vorverkauf-pilot" => TemplateText {
            name: messages::server_playbooks_vorverkauf_pilot_name_in,
            when_to_use: messages::server_playbooks_vorverkauf_pilot_when_to_use_in,
            hypothesis_template: messages::server_playbooks_vorverkauf_pilot_hypothesis_template_in,
            metric: messages::server_playbooks_vorverkauf_pilot_metric_in,
            default_threshold: messages::server_playbooks_vorverkauf_pilot_default_threshold_in,
            duration_label: messages::server_playbooks_vorverkauf_pilot_duration_label_in,
            notice: None,
            steps: &[
                (
                    messages::server_playbooks_vorverkauf_pilot_step1_title_in,
                    messages::server_playbooks_vorverkauf_pilot_step1_body_in,
                ),
                (
                    messages::server_playbooks_vorverkauf_pilot_step2_title_in,
                    messages::server_playbooks_vorverkauf_pilot_step2_body_in,
                ),
                (
                    messages::server_playbooks_vorverkauf_pilot_step3_title_in,
                    messages::server_playbooks_vorverkauf_pilot_step3_body_in,
                ),
                (
                    messages::server_playbooks_vorverkauf_pilot_step4_title_in,
                    messages::server_playbooks_vorverkauf_pilot_step4_body_in,
                ),
                (
                    messages::server_playbooks_vorverkauf_pilot_step5_title_in,
                    messages::server_playbooks_vorverkauf_pilot_step5_body_in,
                ),
            ],
        },
        _ => return None,
    })
}

pub(super) fn in_language(playbook: &PlaybookItem, language: Lang) -> Cow<'_, PlaybookItem> {
    if !playbook.built_in {
        return Cow::Borrowed(playbook);
    }
    let Some(text) = template_text(&playbook.slug) else {
        return Cow::Borrowed(playbook);
    };
    let mut resolved = playbook.clone();
    resolve(&mut resolved.name, text.name, language);
    resolve(&mut resolved.when_to_use, text.when_to_use, language);
    resolve(&mut resolved.hypothesis_template, text.hypothesis_template, language);
    resolve(&mut resolved.metric, text.metric, language);
    resolve(&mut resolved.default_threshold, text.default_threshold, language);
    resolve(&mut resolved.duration_label, text.duration_label, language);
    if let (Some(notice), Some(translation)) = (&mut resolved.notice, text.notice) {
        resolve(notice, translation, language);
    }
    for step in &mut resolved.steps {
        if let Some((title, _)) = text.steps.iter().find(|(title, _)| matches_copy(&step.title, *title)) {
            step.title = title(language).into();
        }
        if let Some(value) = &mut step.body
            && let Some((_, body)) = text.steps.iter().find(|(_, body)| matches_copy(value, *body))
        {
            *value = body(language).into();
        }
    }
    Cow::Owned(resolved)
}

// Match the core resolver for seeded fields, including records seeded in English.
// Custom fields and all custom templates keep their stored text.
fn resolve(value: &mut String, translation: Translation, language: Lang) {
    if matches_copy(value, translation) {
        *value = translation(language).into();
    }
}

fn matches_copy(value: &str, translation: Translation) -> bool {
    value == translation(Lang::De) || value == translation(Lang::En)
}


pub(super) fn recommendation(value: &str, language: Lang) -> &str {
    const COPY: &[Translation] = &[
        messages::server_playbooks_grundausstattung_name_in,
        messages::server_playbooks_markt_wettbewerbscheck_name_in,
        messages::server_playbooks_bekannte_fragen_name_in,
        messages::server_playbooks_landingpage_test_name_in,
        messages::server_playbooks_anzeigen_preistest_name_in,
        messages::server_playbooks_email_outreach_name_in,
        messages::server_playbooks_cold_calling_b2b_name_in,
        messages::server_playbooks_prototyp48h_name_in,
        messages::server_playbooks_vorverkauf_pilot_name_in,
        messages::web_ideas_next_decide_in,
        messages::web_ideas_next_market_in,
        messages::web_ideas_next_pilot_or_decide_in,
        messages::web_ideas_next_running_in,
        messages::web_ideas_why_ads_in,
        messages::web_ideas_why_ask_in,
        messages::web_ideas_why_decide_in,
        messages::web_ideas_why_first_market_in,
        messages::web_ideas_why_landing_in,
        messages::web_ideas_why_market_in,
        messages::web_ideas_why_pilot_in,
        messages::web_ideas_why_prototype_in,
        messages::web_ideas_why_running_in,
    ];
    COPY.iter().find(|copy| matches_copy(value, **copy))
        .map_or(value, |copy| copy(language))
}
