#![allow(dead_code)]

use crate::i18n::messages;
use super::*;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeaHit {
    pub num: u32,
    pub title: String,
    #[serde(default)]
    pub stage: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RatingValues {
    pub wert: u8,
    pub aufwand: u8,
    pub sicherheit: u8,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RatingAverages {
    pub wert: Option<f32>,
    pub aufwand: Option<f32>,
    pub sicherheit: Option<f32>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceCounts {
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub einsatz: usize,
    #[serde(default)]
    pub meinung: usize,
    #[serde(default)]
    pub supports: usize,
    #[serde(default)]
    pub contradicts: usize,
    #[serde(default)]
    pub einsatz_supports: usize,
    #[serde(default)]
    pub einsatz_contradicts: usize,
}

/// What the evidence says, in words: one headline and the counts behind it, as the web's
/// `verdict` (`apps/web/src/ideas/model.ts`). Only Einsatz counts as proof; opinions are named
/// as opinions, and when the two disagree the headline says so.
pub fn verdict(summary: &EvidenceCounts) -> (&'static str, String) {
    let (einsatz, meinung) = (summary.einsatz, summary.meinung);
    let (supports, contradicts) = (summary.supports, summary.contradicts);
    let (real_for, real_against) = (summary.einsatz_supports, summary.einsatz_contradicts);
    if supports == 0 && contradicts == 0 && einsatz == 0 && meinung == 0 {
        return (
            messages::desktop_ideas_no_evidence(),
            messages::desktop_ideas_first_test().into(),
        );
    }
    let opinion_for = supports.saturating_sub(real_for);
    let opinion_against = contradicts.saturating_sub(real_against);
    let detail = messages::desktop_ideas_evidence_tally(real_against, opinion_against, real_for, opinion_for);
    let real = (real_for as i64 - real_against as i64).signum();
    let opinion = (opinion_for as i64 - opinion_against as i64).signum();
    let headline = if real > 0 && real_against > 0 {
        messages::desktop_ideas_commitment_mostly_for()
    } else if real < 0 && real_for > 0 {
        messages::desktop_ideas_commitment_mostly_against()
    } else if real > 0 {
        if opinion < 0 { messages::desktop_ideas_commitment_for_opinion_against() } else { messages::desktop_ideas_commitment_for() }
    } else if real < 0 {
        if opinion > 0 { messages::desktop_ideas_commitment_against_opinion_for() } else { messages::desktop_ideas_commitment_against() }
    } else if real_for > 0 {
        messages::desktop_ideas_commitment_even()
    } else if opinion > 0 {
        messages::desktop_ideas_opinion_for()
    } else if opinion < 0 {
        messages::desktop_ideas_opinion_against()
    } else if opinion_for > 0 {
        messages::desktop_ideas_undecided()
    } else {
        messages::desktop_ideas_no_verdict()
    };
    (headline, detail)
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RiskiestSummary {
    pub id: String,
    pub statement: String,
    pub kind: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeaListItem {
    pub id: String,
    pub num: u32,
    pub title: String,
    #[serde(default)]
    pub summary: Option<String>,
    pub stage: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub owner_name: Option<String>,
    #[serde(default)]
    pub creator: Option<String>,
    #[serde(default)]
    pub creator_kind: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub project_name: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub decision_reason: Option<String>,
    #[serde(default)]
    pub decision_learning: Option<String>,
    #[serde(default)]
    pub revisit_trigger: Option<String>,
    #[serde(default)]
    pub revisit_on: Option<String>,
    #[serde(default)]
    pub decided_at: Option<String>,
    #[serde(default)]
    pub archived_at: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub votes: usize,
    #[serde(default)]
    pub my_vote: bool,
    #[serde(default)]
    pub avg_wert: Option<f32>,
    #[serde(default)]
    pub avg_aufwand: Option<f32>,
    #[serde(default)]
    pub avg_sicherheit: Option<f32>,
    #[serde(default)]
    pub ratings_count: usize,
    #[serde(default)]
    pub my_rating: Option<RatingValues>,
    #[serde(default)]
    pub evidence: EvidenceCounts,
    #[serde(default)]
    pub running_experiments: usize,
    #[serde(default)]
    pub overdue_experiments: usize,
    #[serde(default)]
    pub riskiest_assumption: Option<RiskiestSummary>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeaProjectRef {
    pub id: String,
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub tier: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Assumption {
    pub id: String,
    #[serde(default)]
    pub idea_id: String,
    pub statement: String,
    pub kind: String,
    pub importance: String,
    pub uncertainty: String,
    pub state: String,
    #[serde(default)]
    pub is_riskiest: bool,
    #[serde(default)]
    pub creator: Option<String>,
    #[serde(default)]
    pub creator_kind: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeaTask {
    pub id: String,
    pub num: u32,
    pub title: String,
    pub status: Status,
    #[serde(default)]
    pub weight: Option<String>,
    #[serde(default)]
    pub due_on: Option<String>,
    #[serde(default)]
    pub assignee: Option<String>,
    #[serde(default)]
    pub assignee_kind: Option<String>,
    #[serde(default)]
    pub experiment_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeaExperiment {
    pub id: String,
    #[serde(default)]
    pub idea_id: String,
    #[serde(default)]
    pub playbook_slug: Option<String>,
    pub title: String,
    pub hypothesis: String,
    pub metric: String,
    pub threshold: String,
    #[serde(default)]
    pub initial_threshold: Option<String>,
    #[serde(default)]
    pub threshold_changed_at: Option<String>,
    #[serde(default)]
    pub threshold_change_reason: Option<String>,
    #[serde(default)]
    pub threshold_changed_by_handle: Option<String>,
    pub state: String,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub due_on: Option<String>,
    #[serde(default)]
    pub concluded_at: Option<String>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub learning: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub creator: Option<String>,
    #[serde(default)]
    pub creator_kind: Option<String>,
    #[serde(default)]
    pub assumption_ids: Vec<String>,
    #[serde(default)]
    pub tasks_total: usize,
    #[serde(default)]
    pub tasks_done: usize,
    #[serde(default)]
    pub is_overdue: bool,
    #[serde(default)]
    pub tasks: Vec<IdeaTask>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceItem {
    pub id: String,
    #[serde(default)]
    pub idea_id: String,
    #[serde(default)]
    pub experiment_id: Option<String>,
    #[serde(default)]
    pub assumption_id: Option<String>,
    pub kind: String,
    pub text: String,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub occurred_on: Option<String>,
    #[serde(default)]
    pub source_label: Option<String>,
    pub verdict: String,
    pub strength: String,
    #[serde(default)]
    pub creator: Option<String>,
    #[serde(default)]
    pub creator_kind: Option<String>,
    #[serde(default)]
    pub assumption_statement: Option<String>,
    #[serde(default)]
    pub experiment_title: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeaVotes {
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub my_vote: bool,
    #[serde(default)]
    pub voters: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeaRatings {
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub averages: RatingAverages,
    #[serde(default)]
    pub my_rating: Option<RatingValues>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeaComment {
    pub id: String,
    #[serde(default)]
    pub kind: String,
    pub body: String,
    #[serde(default)]
    pub patch: Option<Value>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub resolved_at: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub author_kind: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestedNextStep {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub playbook: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeaDetail {
    pub id: String,
    pub num: u32,
    pub title: String,
    #[serde(default)]
    pub summary: Option<String>,
    pub stage: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub brief_for_whom: Option<String>,
    #[serde(default)]
    pub brief_problem: Option<String>,
    #[serde(default)]
    pub brief_today: Option<String>,
    #[serde(default)]
    pub brief_solution: Option<String>,
    #[serde(default)]
    pub brief_why_now: Option<String>,
    #[serde(default)]
    pub notes_md: Option<String>,
    #[serde(default)]
    pub source_quote: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub creator: Option<String>,
    #[serde(default)]
    pub creator_kind: Option<String>,
    #[serde(default)]
    pub decided_by_handle: Option<String>,
    #[serde(default)]
    pub project: Option<IdeaProjectRef>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub decision_reason: Option<String>,
    #[serde(default)]
    pub decision_failed_assumption: Option<String>,
    #[serde(default)]
    pub decision_learning: Option<String>,
    #[serde(default)]
    pub revisit_trigger: Option<String>,
    #[serde(default)]
    pub revisit_on: Option<String>,
    #[serde(default)]
    pub decided_at: Option<String>,
    #[serde(default)]
    pub archived_at: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub assumptions: Vec<Assumption>,
    #[serde(default)]
    pub experiments: Vec<IdeaExperiment>,
    #[serde(default)]
    pub evidence: Vec<EvidenceItem>,
    #[serde(default)]
    pub evidence_summary: EvidenceCounts,
    #[serde(default)]
    pub votes: IdeaVotes,
    #[serde(default)]
    pub ratings: IdeaRatings,
    #[serde(default)]
    pub tasks: Vec<IdeaTask>,
    #[serde(default)]
    pub comments: Vec<IdeaComment>,
    #[serde(default)]
    pub suggested_next_step: SuggestedNextStep,
    #[serde(default)]
    pub prototype_warning: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExperimentItem {
    pub id: String,
    #[serde(default)]
    pub idea_id: String,
    pub idea_num: u32,
    pub idea_title: String,
    #[serde(default)]
    pub idea_stage: String,
    #[serde(default)]
    pub playbook_slug: Option<String>,
    pub title: String,
    pub hypothesis: String,
    pub metric: String,
    pub threshold: String,
    #[serde(default)]
    pub initial_threshold: Option<String>,
    #[serde(default)]
    pub threshold_changed_at: Option<String>,
    #[serde(default)]
    pub threshold_change_reason: Option<String>,
    pub state: String,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub due_on: Option<String>,
    #[serde(default)]
    pub concluded_at: Option<String>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub learning: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub creator: Option<String>,
    #[serde(default)]
    pub creator_kind: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub tasks_total: usize,
    #[serde(default)]
    pub tasks_done: usize,
    #[serde(default)]
    pub days_left: Option<i64>,
    #[serde(default)]
    pub is_overdue: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookStep {
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    pub weight: String,
    pub default_assignee: String,
    pub day_offset: u32,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookItem {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub when_to_use: String,
    pub hypothesis_template: String,
    pub metric: String,
    pub default_threshold: String,
    pub typical_duration_days: u32,
    pub duration_label: String,
    #[serde(default)]
    pub steps: Vec<PlaybookStep>,
    #[serde(default)]
    pub notice: Option<String>,
    #[serde(default)]
    pub built_in: bool,
    #[serde(default)]
    pub archived_at: Option<String>,
}

mod playbook_copy;

impl PlaybookItem {
    pub fn localized(&self, language: crate::i18n::Lang) -> std::borrow::Cow<'_, Self> {
        playbook_copy::in_language(self, language)
    }
}

pub fn recommendation_text(value: &str, language: crate::i18n::Lang) -> &str {
    playbook_copy::recommendation(value, language)
}

/// Idea-specific fields on an inbox card (`experiment_due`, `idea_revisit`, `idea_draft`, `idea_suggestion`).
#[derive(Clone, Debug, Default)]
pub struct InboxIdea {
    pub num: u32,
    pub title: String,
    pub body: Option<String>,
    pub quote: Option<String>,
    pub revisit_trigger: Option<String>,
    pub revisit_on: Option<String>,
    pub experiment_id: Option<String>,
    pub experiment_title: Option<String>,
    pub experiment_hypothesis: Option<String>,
    pub experiment_threshold: Option<String>,
    pub experiment_due_on: Option<String>,
    pub comment_id: Option<String>,
    pub comment: Option<String>,
    pub patch: Option<Value>,
}

#[derive(Clone, Debug, Default)]
pub struct IdeasBundle {
    pub active: Vec<IdeaListItem>,
    pub all: Vec<IdeaListItem>,
    pub experiments: Vec<ExperimentItem>,
    pub playbooks: Vec<PlaybookItem>,
}

#[derive(Clone, Debug)]
pub struct IdeaDetailBundle {
    pub detail: IdeaDetail,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdeasPage {
    Overview,
    Detail(u32),
    ProjectIdeas(String),
}

#[derive(Clone, Debug)]
pub enum IdeasLoaded {
    Overview(IdeasBundle),
    Detail(IdeaDetailBundle),
    ProjectIdeas(String, Vec<IdeaListItem>),
}

#[derive(Clone, Debug)]
pub struct IdeaEdit {
    pub op: &'static str,
    pub payload: Value,
    pub undoable: bool,
    pub caption: Option<String>,
}

impl IdeaEdit {
    pub fn new(op: &'static str, payload: Value, caption: Option<String>, undoable: bool) -> Self {
        Self { op, payload, undoable, caption }
    }
}

#[derive(Clone, Debug)]
pub enum IdeaOutcome {
    Created { num: u32 },
    PromotedProject { slug: String },
    PromotedTask { num: u32 },
    CopiedPlaybook { playbook: Box<PlaybookItem> },
}

impl Http {
    pub(super) fn load_ideas(&self, page: &IdeasPage) -> Result<IdeasLoaded> {
        match page {
            IdeasPage::Overview => {
                let active: Vec<IdeaListItem> = self.call("idea.list", json!({ "limit": 200 }))?;
                let all: Vec<IdeaListItem> = self
                    .call("idea.list", json!({ "archived": true, "limit": 200 }))
                    .unwrap_or_else(|_| active.clone());
                let experiments: Vec<ExperimentItem> = self
                    .call("experiment.list", json!({ "limit": 100 }))
                    .unwrap_or_default();
                let playbooks: Vec<PlaybookItem> = self
                    .call("playbook.list", json!({}))
                    .unwrap_or_default();
                Ok(IdeasLoaded::Overview(IdeasBundle {
                    active,
                    all,
                    experiments,
                    playbooks,
                }))
            }
            IdeasPage::Detail(num) => {
                let detail: IdeaDetail = self.call("idea.get", json!({ "id": num }))?;
                Ok(IdeasLoaded::Detail(IdeaDetailBundle { detail }))
            }
            IdeasPage::ProjectIdeas(slug) => {
                let items: Vec<IdeaListItem> =
                    self.call("idea.list", json!({ "project": slug, "limit": 50 }))?;
                Ok(IdeasLoaded::ProjectIdeas(slug.clone(), items))
            }
        }
    }

    pub(super) fn edit_idea(&self, edit: IdeaEdit) -> Result<Outcome> {
        // Every operation the Ideen screens write, spelled out so a typo fails here and the
        // parity check sees which ones the desktop sends.
        let op = match edit.op {
            "assumption.add" => "assumption.add",
            "assumption.remove" => "assumption.remove",
            "assumption.update" => "assumption.update",
            "evidence.add" => "evidence.add",
            "evidence.remove" => "evidence.remove",
            "evidence.update" => "evidence.update",
            "experiment.conclude" => "experiment.conclude",
            "experiment.create" => "experiment.create",
            "experiment.start" => "experiment.start",
            "experiment.update" => "experiment.update",
            "idea.approve" => "idea.approve",
            "idea.archive" => "idea.archive",
            "idea.comment.add" => "idea.comment.add",
            "idea.create" => "idea.create",
            "idea.decide" => "idea.decide",
            "idea.promote" => "idea.promote",
            "idea.rate" => "idea.rate",
            "idea.reject" => "idea.reject",
            "idea.reopen" => "idea.reopen",
            "idea.stage" => "idea.stage",
            "idea.suggestion.apply" => "idea.suggestion.apply",
            "idea.suggestion.dismiss" => "idea.suggestion.dismiss",
            "idea.unvote" => "idea.unvote",
            "idea.update" => "idea.update",
            "idea.vote" => "idea.vote",
            "playbook.archive" => "playbook.archive",
            "playbook.copy" => "playbook.copy",
            "playbook.create" => "playbook.create",
            "playbook.update" => "playbook.update",
            other => return Err(ApiError::local(messages::desktop_ideas_unknown_operation(other))),
        };
        let (data, mut events) = self.send::<Value>(op, edit.payload)?;
        events.reverse();
        let idea_outcome = match edit.op {
            "idea.create" => data
                .get("num")
                .and_then(|v| v.as_u64())
                .map(|n| IdeaOutcome::Created { num: n as u32 }),
            "idea.promote" => match data.get("to").and_then(|v| v.as_str()) {
                Some("project") => data
                    .get("project")
                    .and_then(|p| p.get("slug"))
                    .and_then(|s| s.as_str())
                    .map(|slug| IdeaOutcome::PromotedProject { slug: slug.to_owned() }),
                Some("task") => data
                    .get("task")
                    .and_then(|t| t.get("num"))
                    .and_then(|n| n.as_u64())
                    .map(|num| IdeaOutcome::PromotedTask { num: num as u32 }),
                _ => None,
            },
            "playbook.copy" => serde_json::from_value::<PlaybookItem>(data)
                .ok()
                .map(|playbook| IdeaOutcome::CopiedPlaybook {
                    playbook: Box::new(playbook),
                }),
            _ => None,
        };
        Ok(Outcome {
            undo: if edit.undoable { Undo::events(events) } else { None },
            idea: idea_outcome,
            ..Outcome::default()
        })
    }
}

pub fn stage_label(stage: &str) -> &'static str {
    match stage {
        "funke" => messages::desktop_ideas_spark(),
        "auswahl" => messages::desktop_ideas_selection(),
        "validierung" => messages::desktop_ideas_validation(),
        "bauen" => messages::desktop_ideas_build(),
        "geparkt" => messages::desktop_ideas_parked(),
        "verworfen" => messages::desktop_ideas_rejected(),
        _ => messages::desktop_ideas_spark(),
    }
}

pub fn decision_reasons() -> [(&'static str, &'static str); 8] {
    [
    ("kein_akutes_problem", messages::desktop_ideas_no_urgent_problem()),
    ("zahlt_keiner", messages::desktop_ideas_no_willingness_to_pay()),
    ("vertrieb_zu_schwer", messages::desktop_ideas_hard_to_sell()),
    ("technisch_nicht_machbar", messages::desktop_ideas_technically_infeasible()),
    ("rechtliche_huerde", messages::desktop_ideas_legal_barrier()),
    ("platzhirsch_zu_stark", messages::desktop_ideas_strong_incumbent()),
    ("passt_nicht_zu_uns", messages::desktop_ideas_not_for_us()),
    ("anderes", messages::desktop_ideas_other_reason()),
    ]
}

pub fn decision_reason_label(reason: &str) -> &'static str {
    decision_reasons()
        .iter()
        .find(|(k, _)| *k == reason)
        .map_or(messages::desktop_ideas_other_reason(), |(_, v)| *v)
}

pub fn assumption_kinds() -> [(&'static str, &'static str); 3] {
    [
    ("wollen", messages::desktop_ideas_do_they_want_it()),
    ("zahlen", messages::desktop_ideas_does_it_pay_off()),
    ("bauen", messages::desktop_ideas_can_we_build_it()),
    ]
}

pub fn assumption_kind_label(kind: &str) -> &'static str {
    assumption_kinds()
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or(messages::desktop_ideas_do_they_want_it(), |(_, v)| *v)
}

pub fn assumption_states() -> [(&'static str, &'static str); 4] {
    [
    ("offen", messages::desktop_ideas_open()),
    ("wird_geprueft", messages::desktop_ideas_in_review()),
    ("bestaetigt", messages::desktop_ideas_confirmed()),
    ("widerlegt", messages::desktop_ideas_disproved()),
    ]
}

pub fn assumption_state_label(state: &str) -> &'static str {
    assumption_states()
        .iter()
        .find(|(k, _)| *k == state)
        .map_or(messages::desktop_ideas_open(), |(_, v)| *v)
}

pub fn evidence_kinds() -> [(&'static str, &'static str); 6] {
    [
    ("gespraech", messages::desktop_ideas_conversation()),
    ("zahl", messages::desktop_ideas_figure()),
    ("zusage", messages::desktop_ideas_pledge()),
    ("wettbewerber", messages::desktop_ideas_competitor()),
    ("demo", messages::desktop_ideas_demo()),
    ("sonstiges", messages::desktop_ideas_other()),
    ]
}

pub fn evidence_kind_label(kind: &str) -> &'static str {
    evidence_kinds()
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or(messages::desktop_ideas_other(), |(_, v)| *v)
}

pub fn evidence_verdicts() -> [(&'static str, &'static str); 3] {
    [
    ("stuetzt", messages::desktop_ideas_supports()),
    ("widerspricht", messages::desktop_ideas_contradicts()),
    ("neutral", messages::desktop_ideas_neutral()),
    ]
}

pub fn evidence_verdict_label(verdict: &str) -> &'static str {
    evidence_verdicts()
        .iter()
        .find(|(k, _)| *k == verdict)
        .map_or(messages::desktop_ideas_neutral(), |(_, v)| *v)
}

pub fn evidence_strength_label(strength: &str) -> &'static str {
    match strength {
        "einsatz" => messages::desktop_ideas_commitment(),
        _ => messages::desktop_ideas_opinion(),
    }
}

pub fn outcome_label(outcome: &str) -> &'static str {
    match outcome {
        "bestanden" => messages::desktop_ideas_passed(),
        "durchgefallen" => messages::desktop_ideas_failed(),
        _ => messages::desktop_ideas_unclear(),
    }
}

pub fn playbook_assignee_label(assignee: &str) -> &'static str {
    match assignee {
        "owner" => messages::desktop_ideas_assignee(),
        "agent" => messages::labels_weight_easy_hint(),
        _ => messages::desktop_ideas_open(),
    }
}

pub fn format_short_date(iso: &str) -> String {
    let trimmed = iso.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let date = chrono::NaiveDate::parse_from_str(trimmed.get(..10).unwrap_or(trimmed), "%Y-%m-%d")
        .ok()
        .or_else(|| parse_time(trimmed).map(|dt| dt.with_timezone(&chrono::Local).date_naive()));
    let Some(date) = date else {
        return trimmed.to_owned();
    };
    let now_year = chrono::Local::now().date_naive().year();
    use chrono::Datelike;
    if date.year() == now_year {
        messages::desktop_dates_short_with_month(date.day(), crate::i18n::short_month(date.month()))
    } else {
        messages::desktop_dates_named_date(date.day(), crate::i18n::short_month(date.month()), date.year())
    }
}

/// Find existing ideas whose words overlap with what the user is typing (matches web `findSimilarIdeas`).
pub fn find_similar<'a>(draft_title: &str, ideas: &'a [IdeaListItem]) -> Vec<&'a IdeaListItem> {
    let lower = draft_title.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !(c.is_alphanumeric() || matches!(c, 'ä' | 'ö' | 'ü' | 'ß')))
        .filter(|w| w.chars().count() >= 3)
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(&IdeaListItem, f32)> = Vec::new();
    for item in ideas {
        let hay = format!(
            "{} {} {}",
            item.title,
            item.summary.as_deref().unwrap_or(""),
            item.tags.join(" ")
        )
        .to_lowercase();
        let hits = words.iter().filter(|w| hay.contains(**w)).count();
        if hits > 0 && (hits >= 2 || (words.len() == 1 && hits == 1 && words[0].chars().count() >= 4)) {
            scored.push((item, hits as f32 / words.len() as f32));
        }
    }
    scored.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.0.votes.cmp(&a.0.votes))
    });
    scored.into_iter().take(4).map(|(item, _)| item).collect()
}
