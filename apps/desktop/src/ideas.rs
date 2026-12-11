use crate::i18n::messages;
use crate::{
    DraftId, State, Submitted,
    api::{
        self, Edit, Loaded, Page,
        ideas::{
            EvidenceItem, IdeaDetail, IdeaDetailBundle, IdeaEdit, IdeaExperiment,
            IdeaListItem, IdeaOutcome, IdeasBundle, IdeasLoaded, IdeasPage, PlaybookItem,
            PlaybookStep, decision_reason_label, stage_label,
        },
    },
    state::Screen,
};
use rune::{Key, KeyEvent, TextEdit, Tx, WakeKey};
use serde_json::json;
use std::collections::HashMap;

pub const COPY_LINK_WAKE: WakeKey = WakeKey::new(42);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IdeaTab {
    #[default]
    Wand,
    Pipeline,
    Matrix,
    Experimente,
    Archiv,
    Vorlagen,
}

impl IdeaTab {
    /// The two tabs; the rest sit behind "Mehr Ansichten", as on the web (`shell/views.ts`).
    pub const TABS: [Self; 2] = [Self::Wand, Self::Archiv];
    pub const MORE: [Self; 4] = [Self::Pipeline, Self::Matrix, Self::Experimente, Self::Vorlagen];

    /// The name in the view switch: the page is called Ideen, its first view is the wall of them.
    pub fn switch_label(self) -> &'static str {
        if self == Self::Wand { messages::nav_ideas() } else { self.label() }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Wand => messages::desktop_ideas_wall(),
            Self::Pipeline => messages::desktop_ideas_pipeline(),
            Self::Matrix => messages::desktop_ideas_matrix(),
            Self::Experimente => messages::desktop_ideas_experiments(),
            Self::Archiv => messages::desktop_ideas_archive(),
            Self::Vorlagen => messages::desktop_ideas_templates(),
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Wand => "wand",
            Self::Pipeline => "pipeline",
            Self::Matrix => "matrix",
            Self::Experimente => "experimente",
            Self::Archiv => "archiv",
            Self::Vorlagen => "vorlagen",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Wand => messages::desktop_ideas_wall_hint(),
            Self::Pipeline => messages::desktop_ideas_pipeline_hint(),
            Self::Matrix => messages::desktop_ideas_matrix_hint(),
            Self::Experimente => messages::desktop_ideas_experiments_hint(),
            Self::Archiv => messages::desktop_ideas_archive_hint(),
            Self::Vorlagen => messages::desktop_ideas_templates_hint(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WandFilter {
    #[default]
    Aktiv,
    Funke,
    Auswahl,
    Validierung,
}

impl WandFilter {
    pub const ALL: [Self; 4] = [Self::Aktiv, Self::Funke, Self::Auswahl, Self::Validierung];
    pub fn label(self) -> &'static str {
        match self {
            Self::Aktiv => messages::desktop_ideas_active(),
            Self::Funke => messages::desktop_ideas_spark(),
            Self::Auswahl => messages::desktop_ideas_selection(),
            Self::Validierung => messages::desktop_ideas_validation(),
        }
    }
    pub fn matches(self, stage: &str) -> bool {
        match self {
            Self::Aktiv => matches!(stage, "funke" | "auswahl" | "validierung"),
            Self::Funke => stage == "funke",
            Self::Auswahl => stage == "auswahl",
            Self::Validierung => stage == "validierung",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WandSort {
    #[default]
    Newest,
    Votes,
    Wert,
}

impl WandSort {
    pub const ALL: [Self; 3] = [Self::Newest, Self::Votes, Self::Wert];
    pub fn label(self) -> &'static str {
        match self {
            Self::Newest => messages::desktop_ideas_newest(),
            Self::Votes => messages::desktop_ideas_most_votes(),
            Self::Wert => messages::desktop_ideas_highest_value(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipelineCol {
    Funke,
    Auswahl,
    Validierung,
    Entschieden,
}

impl PipelineCol {
    pub const ALL: [Self; 4] = [Self::Funke, Self::Auswahl, Self::Validierung, Self::Entschieden];
    pub fn label(self) -> &'static str {
        match self {
            Self::Funke => messages::desktop_ideas_spark(),
            Self::Auswahl => messages::desktop_ideas_selection(),
            Self::Validierung => messages::desktop_ideas_validation(),
            Self::Entschieden => messages::desktop_ideas_decided(),
        }
    }
    pub fn stage_str(self) -> &'static str {
        match self {
            Self::Funke => "funke",
            Self::Auswahl => "auswahl",
            Self::Validierung => "validierung",
            Self::Entschieden => "entschieden",
        }
    }
    pub fn of_stage(stage: &str) -> Self {
        match stage {
            "funke" => Self::Funke,
            "auswahl" => Self::Auswahl,
            "validierung" => Self::Validierung,
            _ => Self::Entschieden,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArchiveFilter {
    #[default]
    Alle,
    Meine,
    Entschieden,
    Geparkt,
    Verworfen,
}

impl ArchiveFilter {
    pub const ALL: [Self; 5] = [
        Self::Alle,
        Self::Meine,
        Self::Entschieden,
        Self::Geparkt,
        Self::Verworfen,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Alle => messages::nav_all(),
            Self::Meine => messages::desktop_ideas_mine(),
            Self::Entschieden => messages::desktop_ideas_decided(),
            Self::Geparkt => messages::desktop_ideas_parked(),
            Self::Verworfen => messages::desktop_ideas_rejected(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArchiveSort {
    Num,
    Stage,
    Votes,
    Wert,
    #[allow(dead_code)]
    Sicherheit,
    #[default]
    UpdatedAt,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AssumptionMode {
    #[default]
    List,
    Matrix,
}

#[derive(Clone, Debug)]
pub struct QuickIdeaDraft {
    pub id: DraftId,
    pub title: TextEdit,
    pub summary: TextEdit,
    pub error: Option<String>,
}

impl Default for QuickIdeaDraft {
    fn default() -> Self {
        Self {
            id: DraftId::default(),
            title: TextEdit::default(),
            summary: TextEdit::default(),
            error: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DecisionDraft {
    pub id: DraftId,
    pub num: u32,
    pub title: String,
    pub decision: &'static str,
    pub reason: &'static str,
    pub failed_assumption: TextEdit,
    pub learning: TextEdit,
    pub revisit_trigger: TextEdit,
    pub revisit_on: TextEdit,
    pub create_project: bool,
    pub existing_project: Option<String>,
    pub project_name: TextEdit,
    pub error: Option<String>,
}

impl DecisionDraft {
    pub fn new(num: u32, title: String, initial: &'static str) -> Self {
        let mut project_name = TextEdit::default();
        project_name.text = title.clone();
        Self {
            id: DraftId::default(),
            num,
            title,
            decision: initial,
            reason: if initial == "bauen" { "anderes" } else { "kein_akutes_problem" },
            failed_assumption: TextEdit::default(),
            learning: TextEdit::default(),
            revisit_trigger: TextEdit::default(),
            revisit_on: TextEdit::default(),
            create_project: true,
            existing_project: None,
            project_name,
            error: None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum ExpDialogMode {
    PickPlaybook,
    StartPlaybook(PlaybookItem),
    CreateDraft,
    EditExisting { id: String, running: bool, initial_threshold: String },
}

#[derive(Clone, Debug, Default)]
pub struct ExperimentChanges {
    pub hypothesis: bool,
    pub metric: bool,
    pub threshold: bool,
}

#[derive(Clone, Debug)]
pub struct StartExpDraft {
    baseline: [String; 5],
    pub id: DraftId,
    pub idea_num: u32,
    pub idea_title: String,
    pub mode: ExpDialogMode,
    pub changes: ExperimentChanges,
    pub title: TextEdit,
    pub hypothesis: TextEdit,
    pub metric: TextEdit,
    pub threshold: TextEdit,
    pub threshold_reason: TextEdit,
    pub due_on: TextEdit,
    pub assumption_ids: Vec<String>,
    pub override_warning: bool,
    pub prototype_warning: bool,
    pub error: Option<String>,
}

impl StartExpDraft {
    pub fn has_draft(&self) -> bool {
        let [title, hypothesis, metric, threshold, due] = self.baseline.each_ref().map(String::as_str);
        let title_open = matches!(self.mode, ExpDialogMode::CreateDraft | ExpDialogMode::EditExisting { .. });
        crate::draft_changed(title_open.then_some(self.title.text.as_str()), title)
            || crate::draft_changed(
                (!matches!(self.mode, ExpDialogMode::PickPlaybook)).then_some([
                    self.hypothesis.text.as_str(), self.metric.text.as_str(),
                    self.threshold.text.as_str(), self.due_on.text.as_str(),
                ]),
                [hypothesis, metric, threshold, due],
            )
            || crate::draft_changed(
                matches!(&self.mode, ExpDialogMode::EditExisting { running: true, initial_threshold, .. }
                    if self.threshold.text.trim() != initial_threshold).then_some(self.threshold_reason.text.as_str()),
                "",
            )
    }


    pub fn refresh_workspace_defaults(&mut self, language: crate::i18n::Lang) {
        let ExpDialogMode::StartPlaybook(playbook) = &mut self.mode else { return };
        let translated = playbook.localized(language).into_owned();
        if !self.changes.hypothesis {
            self.hypothesis.replace_text(&translated.hypothesis_template);
            self.baseline[1].clone_from(&self.hypothesis.text);
        }
        if !self.changes.metric {
            self.metric.replace_text(&translated.metric);
            self.baseline[2].clone_from(&self.metric.text);
        }
        if !self.changes.threshold {
            self.threshold.replace_text(&translated.default_threshold);
            self.baseline[3].clone_from(&self.threshold.text);
        }
        *playbook = translated;
    }

    fn playbook_payload(&self, playbook: &PlaybookItem, start_now: bool) -> serde_json::Value {
        let mut payload = json!({
            "playbook": playbook.slug,
            "assumptions": self.assumption_ids,
        });
        payload[if start_now { "id" } else { "idea" }] = json!(self.idea_num);
        for (edited, key, field) in [
            (self.changes.hypothesis, "hypothesis", &self.hypothesis),
            (self.changes.metric, "metric", &self.metric),
            (self.changes.threshold, "threshold", &self.threshold),
        ] {
            if edited {
                payload[key] = json!(field.text.trim());
            }
        }
        // Save the date preview even for a draft. The server assigns a due date only on start.
        if !self.due_on.text.trim().is_empty() {
            payload["dueOn"] = json!(self.due_on.text.trim());
        }
        if playbook.slug == "prototyp-48h" && self.prototype_warning && self.override_warning {
            payload["overrideWarning"] = json!(true);
        }
        payload
    }
}

#[derive(Clone, Debug)]
pub struct StartDraftConfirm {
    pub id: DraftId,
    pub exp_id: String,
    pub title: String,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ConcludeExpDraft {
    pub draft_id: DraftId,
    pub id: String,
    pub title: String,
    pub hypothesis: String,
    pub threshold: String,
    pub initial_threshold: Option<String>,
    pub result: TextEdit,
    pub outcome: &'static str,
    pub learning: TextEdit,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PlaybookStepDraft {
    pub(crate) baseline: [String; 2],
    pub title: TextEdit,
    pub preset_title: bool,
    pub weight: &'static str,
    pub default_assignee: &'static str,
    pub day_offset: TextEdit,
}

#[derive(Clone, Debug)]
pub struct PlaybookDraft {
    baseline: [String; 9],
    pub id: DraftId,
    pub preset_hypothesis: bool,
    pub preset_duration: bool,
    pub editing_slug: Option<String>,
    pub built_in: bool,
    pub name: TextEdit,
    pub slug: TextEdit,
    pub when_to_use: TextEdit,
    pub hypothesis_template: TextEdit,
    pub metric: TextEdit,
    pub default_threshold: TextEdit,
    pub typical_duration_days: TextEdit,
    pub duration_label: TextEdit,
    pub notice: TextEdit,
    pub steps: Vec<PlaybookStepDraft>,
    pub error: Option<String>,
}

impl PlaybookDraft {
    fn values(&self) -> [&str; 9] {
        [&self.name.text, &self.slug.text, &self.when_to_use.text, &self.hypothesis_template.text,
            &self.metric.text, &self.default_threshold.text, &self.typical_duration_days.text,
            &self.duration_label.text, &self.notice.text]
    }

    pub fn has_draft(&self) -> bool {
        crate::draft_changed(Some(self.values()), self.baseline.each_ref().map(String::as_str))
            || self.steps.iter().any(|step| crate::draft_changed(
                Some([step.title.text.as_str(), step.day_offset.text.as_str()]),
                step.baseline.each_ref().map(String::as_str),
            ))
    }


    pub fn typical_days(&self) -> u32 {
        self.typical_duration_days.text.trim().parse::<u32>().unwrap_or(7).clamp(1, 180)
    }

    pub fn default_duration_label(&self, language: crate::i18n::Lang) -> String {
        messages::server_playbooks_default_duration_days_in(language, i64::from(self.typical_days()))
    }

    pub fn refresh_workspace_defaults(&mut self, language: crate::i18n::Lang) {
        if self.preset_hypothesis {
            self.hypothesis_template.replace_text(messages::desktop_ideas_hypothesis_example_sentence_in(language));
            self.baseline[3].clone_from(&self.hypothesis_template.text);
        }
        if self.preset_duration {
            self.duration_label.replace_text(messages::desktop_ideas_seven_days_in(language));
            self.baseline[7].clone_from(&self.duration_label.text);
        }
        for step in self.steps.iter_mut().filter(|step| step.preset_title) {
            step.title.replace_text(messages::desktop_ideas_first_step_in(language));
            step.baseline[0].clone_from(&step.title.text);
        }
    }

    pub fn from_item(item: Option<&PlaybookItem>, language: crate::i18n::Lang) -> Self {
        let edit_of = |s: &str| {
            let mut t = TextEdit::default();
            t.text = s.to_owned();
            t
        };
        let steps = match item {
            Some(pb) => pb
                .steps
                .iter()
                .map(|s| PlaybookStepDraft {
                    baseline: [s.title.clone(), s.day_offset.to_string()],
                    title: edit_of(&s.title),
                    preset_title: false,
                    weight: match s.weight.as_str() {
                        "hard" => "hard",
                        "big" => "big",
                        _ => "easy",
                    },
                    default_assignee: match s.default_assignee.as_str() {
                        "owner" => "owner",
                        "nobody" => "nobody",
                        _ => "agent",
                    },
                    day_offset: edit_of(&s.day_offset.to_string()),
                })
                .collect(),
            None => vec![PlaybookStepDraft {
                baseline: [String::new(), "0".into()],
                title: edit_of(""),
                preset_title: true,
                weight: "easy",
                default_assignee: "agent",
                day_offset: edit_of("0"),
            }],
        };
        let mut draft = Self {
            id: DraftId::default(),
            baseline: Default::default(),
            editing_slug: item.map(|p| p.slug.clone()),
            preset_hypothesis: item.is_none(),
            preset_duration: item.is_none(),
            built_in: item.is_some_and(|p| p.built_in),
            name: edit_of(item.map_or("", |p| p.name.as_str())),
            slug: edit_of(item.map_or("", |p| p.slug.as_str())),
            when_to_use: edit_of(item.map_or("", |p| p.when_to_use.as_str())),
            hypothesis_template: edit_of(item.map_or("", |p| p.hypothesis_template.as_str())),
            metric: edit_of(item.map_or("", |p| p.metric.as_str())),
            default_threshold: edit_of(item.map_or("", |p| p.default_threshold.as_str())),
            typical_duration_days: edit_of(&item.map_or(7, |p| p.typical_duration_days).to_string()),
            duration_label: edit_of(item.map_or("", |p| p.duration_label.as_str())),
            notice: edit_of(item.and_then(|p| p.notice.as_deref()).unwrap_or("")),
            steps,
            error: None,
        };
        draft.refresh_workspace_defaults(language);
        draft.baseline = draft.values().map(str::to_owned);
        draft
    }
}

#[derive(Clone, Debug)]
pub struct AssumptionEditDraft {
    pub(crate) baseline: String,
    pub id: String,
    pub statement: TextEdit,
    pub kind: &'static str,
    pub importance: &'static str,
    pub uncertainty: &'static str,
    pub state: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct LoadedDetailText {
    title: String,
    summary: String,
    brief_for_whom: String,
    brief_problem: String,
    brief_today: String,
    brief_solution: String,
    brief_why_now: String,
    notes: String,
}

impl LoadedDetailText {
    fn from_detail(detail: &IdeaDetail) -> Self {
        Self {
            title: detail.title.clone(),
            summary: detail.summary.clone().unwrap_or_default(),
            brief_for_whom: detail.brief_for_whom.clone().unwrap_or_default(),
            brief_problem: detail.brief_problem.clone().unwrap_or_default(),
            brief_today: detail.brief_today.clone().unwrap_or_default(),
            brief_solution: detail.brief_solution.clone().unwrap_or_default(),
            brief_why_now: detail.brief_why_now.clone().unwrap_or_default(),
            notes: detail.notes_md.clone().unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DetailDraft {
    pub num: u32,
    loaded: LoadedDetailText,
    pub title: TextEdit,
    pub summary: TextEdit,
    pub brief_open: bool,
    pub brief_for_whom: TextEdit,
    pub brief_problem: TextEdit,
    pub brief_today: TextEdit,
    pub brief_solution: TextEdit,
    pub brief_why_now: TextEdit,
    pub notes: TextEdit,
    pub assumption_mode: AssumptionMode,
    pub assumption_selected: Option<String>,
    pub new_assumption: TextEdit,
    pub new_assumption_kind: &'static str,
    pub new_assumption_imp: &'static str,
    pub new_assumption_unc: &'static str,
    pub editing_assumption: Option<AssumptionEditDraft>,
    pub evidence_open: bool,
    evidence_baseline: [String; 4],
    pub editing_evidence_id: Option<String>,
    pub ev_strength: &'static str,
    pub ev_verdict: &'static str,
    pub ev_kind: &'static str,
    pub ev_text: TextEdit,
    pub ev_source: TextEdit,
    pub ev_value: TextEdit,
    pub ev_link: TextEdit,
    pub ev_assumption: Option<String>,
    pub ev_experiment: Option<String>,
    pub comment: TextEdit,
}

impl DetailDraft {
    pub fn from_detail(detail: &IdeaDetail) -> Self {
        let edit_of = |s: &str| {
            let mut t = TextEdit::default();
            t.text = s.to_owned();
            t
        };
        let brief_open = detail.brief_for_whom.is_some()
            || detail.brief_problem.is_some()
            || detail.brief_today.is_some()
            || detail.brief_solution.is_some()
            || detail.brief_why_now.is_some();
        let loaded = LoadedDetailText::from_detail(detail);
        Self {
            num: detail.num,
            title: edit_of(&loaded.title),
            summary: edit_of(&loaded.summary),
            brief_open,
            brief_for_whom: edit_of(&loaded.brief_for_whom),
            brief_problem: edit_of(&loaded.brief_problem),
            brief_today: edit_of(&loaded.brief_today),
            brief_solution: edit_of(&loaded.brief_solution),
            brief_why_now: edit_of(&loaded.brief_why_now),
            notes: edit_of(&loaded.notes),
            loaded,
            assumption_mode: AssumptionMode::List,
            assumption_selected: None,
            new_assumption: TextEdit::default(),
            new_assumption_kind: "wollen",
            new_assumption_imp: "hoch",
            new_assumption_unc: "hoch",
            editing_assumption: None,
            evidence_open: false,
            evidence_baseline: Default::default(),
            editing_evidence_id: None,
            ev_strength: "einsatz",
            ev_verdict: "stuetzt",
            ev_kind: "gespraech",
            ev_text: TextEdit::default(),
            ev_source: TextEdit::default(),
            ev_value: TextEdit::default(),
            ev_link: TextEdit::default(),
            ev_assumption: None,
            ev_experiment: None,
            comment: TextEdit::default(),
        }
    }

    fn has_draft(&self, folds: &std::collections::HashSet<String>) -> bool {
        use crate::draft_changed;
        let loaded = &self.loaded;
        let notes_open = folds.contains("idea-fold-notes");
        let assumptions_open = folds.contains("idea-fold-assumptions") && self.assumption_mode == AssumptionMode::List;
        draft_changed(Some([self.title.text.as_str(), &self.summary.text]), [&*loaded.title, &*loaded.summary])
            || draft_changed(self.brief_open.then_some([
                self.brief_for_whom.text.as_str(), &self.brief_problem.text, &self.brief_today.text,
                &self.brief_solution.text, &self.brief_why_now.text,
            ]), [&*loaded.brief_for_whom, &*loaded.brief_problem, &*loaded.brief_today,
                &*loaded.brief_solution, &*loaded.brief_why_now])
            || draft_changed(notes_open.then_some([self.notes.text.as_str(), &self.comment.text]), [&*loaded.notes, ""])
            || draft_changed(assumptions_open.then_some(self.new_assumption.text.as_str()), "")
            || (assumptions_open && self.editing_assumption.as_ref().is_some_and(|form|
                draft_changed(Some(form.statement.text.as_str()), form.baseline.as_str())))
            || draft_changed(
                (self.evidence_open && folds.contains("idea-fold-evidence")).then_some(self.evidence_values()),
                self.evidence_baseline.each_ref().map(String::as_str),
            )
    }

    fn evidence_values(&self) -> [&str; 4] {
        [&self.ev_text.text, &self.ev_source.text, &self.ev_value.text, &self.ev_link.text]
    }

    pub fn close_evidence(&mut self) {
        self.evidence_open = false;
        self.editing_evidence_id = None;
        self.ev_text.clear();
        self.ev_source.clear();
        self.ev_value.clear();
        self.ev_link.clear();
        self.evidence_baseline = Default::default();
    }

    pub fn sync_from(&mut self, detail: &IdeaDetail) {
        if self.num != detail.num {
            *self = Self::from_detail(detail);
            return;
        }
        let next = LoadedDetailText::from_detail(detail);
        let sync_field = |edit: &mut TextEdit, baseline: &mut String, incoming: String| {
            if edit.text == *baseline {
                edit.text = incoming.clone();
                *baseline = incoming;
            } else if edit.text == incoming {
                *baseline = incoming;
            }
        };
        sync_field(&mut self.title, &mut self.loaded.title, next.title);
        sync_field(&mut self.summary, &mut self.loaded.summary, next.summary);
        sync_field(&mut self.brief_for_whom, &mut self.loaded.brief_for_whom, next.brief_for_whom);
        sync_field(&mut self.brief_problem, &mut self.loaded.brief_problem, next.brief_problem);
        sync_field(&mut self.brief_today, &mut self.loaded.brief_today, next.brief_today);
        sync_field(&mut self.brief_solution, &mut self.loaded.brief_solution, next.brief_solution);
        sync_field(&mut self.brief_why_now, &mut self.loaded.brief_why_now, next.brief_why_now);
        sync_field(&mut self.notes, &mut self.loaded.notes, next.notes);
    }

    fn mark_field_saved(edit: &mut TextEdit, baseline: &mut String, raw_submitted: &str, saved: &str) {
        if edit.text == raw_submitted {
            edit.text = saved.to_owned();
        }
        *baseline = saved.to_owned();
    }

    pub fn mark_header_saved(
        &mut self,
        raw_title: &str,
        saved_title: &str,
        raw_summary: &str,
        saved_summary: &str,
    ) {
        Self::mark_field_saved(&mut self.title, &mut self.loaded.title, raw_title, saved_title);
        Self::mark_field_saved(&mut self.summary, &mut self.loaded.summary, raw_summary, saved_summary);
    }

    pub fn mark_brief_saved(&mut self, raw: &[String; 5], saved: &[String; 5]) {
        Self::mark_field_saved(&mut self.brief_for_whom, &mut self.loaded.brief_for_whom, &raw[0], &saved[0]);
        Self::mark_field_saved(&mut self.brief_problem, &mut self.loaded.brief_problem, &raw[1], &saved[1]);
        Self::mark_field_saved(&mut self.brief_today, &mut self.loaded.brief_today, &raw[2], &saved[2]);
        Self::mark_field_saved(&mut self.brief_solution, &mut self.loaded.brief_solution, &raw[3], &saved[3]);
        Self::mark_field_saved(&mut self.brief_why_now, &mut self.loaded.brief_why_now, &raw[4], &saved[4]);
    }

    pub fn mark_notes_saved(&mut self, raw_notes: &str, saved_notes: &str) {
        Self::mark_field_saved(&mut self.notes, &mut self.loaded.notes, raw_notes, saved_notes);
    }
}

#[derive(Clone, Debug)]
pub enum IdeaAction {
    WandCreate { title: String, summary: String },
    QuickCreate { draft: DraftId, open_after: bool, title: String, summary: String },
    Decision { draft: DraftId, num: u32 },
    StartExp { draft: DraftId },
    StartDraftExp { draft: DraftId },
    ConcludeExp { draft: DraftId },
    PlaybookSave { draft: DraftId },
    PlaybookCopy,
    PlaybookArchive { draft: DraftId },
    ArchiveIdea { draft: DraftId, num: u32 },
    SaveHeader { num: u32, raw_title: String, saved_title: String, raw_summary: String, saved_summary: String },
    SaveBrief { num: u32, raw: Box<[String; 5]>, saved: Box<[String; 5]> },
    SaveNotes { num: u32, raw_notes: String, saved_notes: String },
    AddAssumption { num: u32, text: String },
    SaveAssumption { num: u32, id: String, statement: String },
    AddEvidence { num: u32, editing_id: Option<String>, text: String, value: String, source: String, link: String },
    AddComment { num: u32, text: String },
    PromoteTask,
    Generic,
}

#[derive(Default)]
pub struct Ideas {
    pub tab: IdeaTab,
    /// The rare views shown next to the tabs ("Mehr Ansichten" open).
    pub more_open: bool,
    /// Folded parts the person opened (filters, the idea page's cards), by key.
    pub folds: std::collections::HashSet<String>,
    /// The idea page's "Anders entscheiden" choices are shown.
    pub decide_more: bool,
    pub open: Option<u32>,
    pub overview: Option<api::Result<IdeasBundle>>,
    pub detail: Option<(u32, api::Result<IdeaDetailBundle>)>,
    pub detail_draft: Option<DetailDraft>,
    pub project_ideas: HashMap<String, Vec<IdeaListItem>>,
    pub wand_title: TextEdit,
    pub wand_summary: TextEdit,
    pub wand_show_summary: bool,
    pub wand_filter: WandFilter,
    pub wand_sort: WandSort,
    pub pipeline_selected: Option<u32>,
    pub pipeline_drop: Option<PipelineCol>,
    pub matrix_include_decided: bool,
    pub matrix_selected: Option<u32>,
    pub matrix_hovered: Option<u32>,
    pub archive_filter: ArchiveFilter,
    pub archive_query: TextEdit,
    pub archive_sort: ArchiveSort,
    pub archive_asc: bool,
    /// The playbook whose actions (Kopieren, Bearbeiten) are unfolded.
    pub playbook_actions: Option<String>,
    pub quick: Option<QuickIdeaDraft>,
    pub decision: Option<DecisionDraft>,
    pub start_exp: Option<StartExpDraft>,
    pub start_draft_confirm: Option<StartDraftConfirm>,
    pub conclude_exp: Option<ConcludeExpDraft>,
    pub playbook_dialog: Option<PlaybookDraft>,
    pub archive_confirm: Option<(DraftId, u32, String)>,
    pub copied_until: Option<f64>,
    pub loads: IdeaLoads,
}

/// Seconds after which an unanswered idea read counts as lost (for example after a reconnect).
const LOAD_LOST_AFTER: f64 = 30.0;

/// Idea reads that are on their way to the server. A page asked for again while its read is
/// out is not sent twice: in the same frame the second ask is dropped (an edit's completion and
/// the snapshot after it both ask for a reload), in a later frame it is run once more when the
/// first read returns, so a write made in between is not missed.
#[derive(Debug, Default)]
pub struct IdeaLoads {
    out: Vec<(IdeasPage, f64, bool)>,
}

impl IdeaLoads {
    /// Whether to send a read for `page` now.
    pub fn request(&mut self, page: &IdeasPage, clock: f64) -> bool {
        match self.out.iter_mut().find(|(p, ..)| p == page) {
            Some(entry) if clock - entry.1 < LOAD_LOST_AFTER => {
                if clock > entry.1 {
                    entry.2 = true;
                }
                false
            }
            Some(entry) => {
                *entry = (page.clone(), clock, false);
                true
            }
            None => {
                self.out.push((page.clone(), clock, false));
                true
            }
        }
    }

    /// Records the answer for `page`; true when it was asked for again meanwhile.
    pub fn finished(&mut self, page: &IdeasPage) -> bool {
        match self.out.iter().position(|(p, ..)| p == page) {
            Some(index) => self.out.remove(index).2,
            None => false,
        }
    }
}

impl Ideas {
    pub fn has_dialog(&self) -> bool {
        self.quick.is_some()
            || self.decision.is_some()
            || self.start_exp.is_some()
            || self.start_draft_confirm.is_some()
            || self.conclude_exp.is_some()
            || self.playbook_dialog.is_some()
            || self.archive_confirm.is_some()
    }

    pub fn active_ideas(&self) -> &[IdeaListItem] {
        self.overview
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map_or(&[], |b| b.active.as_slice())
    }

    pub fn all_ideas(&self) -> &[IdeaListItem] {
        self.overview
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map_or(&[], |b| b.all.as_slice())
    }

    pub fn playbooks(&self) -> &[PlaybookItem] {
        self.overview
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map_or(&[], |b| b.playbooks.as_slice())
    }

    pub fn current_detail(&self) -> Option<&IdeaDetailBundle> {
        let num = self.open?;
        self.detail
            .as_ref()
            .filter(|(n, _)| *n == num)
            .and_then(|(_, r)| r.as_ref().ok())
    }

    pub fn pipeline_columns(&self) -> [Vec<&IdeaListItem>; 4] {
        let mut cols: [Vec<&IdeaListItem>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for item in self.active_ideas() {
            let idx = match PipelineCol::of_stage(&item.stage) {
                PipelineCol::Funke => 0,
                PipelineCol::Auswahl => 1,
                PipelineCol::Validierung => 2,
                PipelineCol::Entschieden => 3,
            };
            cols[idx].push(item);
        }
        cols
    }

    pub fn matrix_rated(&self) -> Vec<&IdeaListItem> {
        self.active_ideas()
            .iter()
            .filter(|i| {
                self.matrix_include_decided
                    || matches!(i.stage.as_str(), "funke" | "auswahl" | "validierung")
            })
            .filter(|i| i.avg_wert.is_some() && i.avg_aufwand.is_some())
            .collect()
    }

    pub fn matrix_unrated(&self) -> Vec<&IdeaListItem> {
        self.active_ideas()
            .iter()
            .filter(|i| {
                self.matrix_include_decided
                    || matches!(i.stage.as_str(), "funke" | "auswahl" | "validierung")
            })
            .filter(|i| i.avg_wert.is_none() || i.avg_aufwand.is_none())
            .collect()
    }

    pub fn archive_rows(&self, me_handle: &str) -> Vec<&IdeaListItem> {
        let q = self.archive_query.text.trim().to_lowercase();
        let mut rows: Vec<&IdeaListItem> = self
            .all_ideas()
            .iter()
            .filter(|item| {
                match self.archive_filter {
                    ArchiveFilter::Alle => true,
                    ArchiveFilter::Meine => item.owner.as_deref() == Some(me_handle),
                    ArchiveFilter::Entschieden => {
                        matches!(item.stage.as_str(), "bauen" | "geparkt" | "verworfen")
                    }
                    ArchiveFilter::Geparkt => item.stage == "geparkt",
                    ArchiveFilter::Verworfen => item.stage == "verworfen",
                }
            })
            .filter(|item| {
                if q.is_empty() {
                    return true;
                }
                let hay = format!(
                    "i-{} {} {} {} {} {} {}",
                    item.num,
                    item.title,
                    item.summary.as_deref().unwrap_or(""),
                    item.decision_reason.as_deref().map(decision_reason_label).unwrap_or(""),
                    item.decision_learning.as_deref().unwrap_or(""),
                    item.revisit_trigger.as_deref().unwrap_or(""),
                    item.tags.join(" "),
                )
                .to_lowercase();
                hay.contains(&q)
            })
            .collect();
        let asc = self.archive_asc;
        rows.sort_by(|a, b| {
            let ord = match self.archive_sort {
                ArchiveSort::Num => a.num.cmp(&b.num),
                ArchiveSort::Stage => a.stage.cmp(&b.stage),
                ArchiveSort::Votes => a.votes.cmp(&b.votes),
                ArchiveSort::Wert => a
                    .avg_wert
                    .unwrap_or(0.0)
                    .partial_cmp(&b.avg_wert.unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal),
                ArchiveSort::Sicherheit => a
                    .avg_sicherheit
                    .unwrap_or(0.0)
                    .partial_cmp(&b.avg_sicherheit.unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal),
                ArchiveSort::UpdatedAt => a.updated_at.cmp(&b.updated_at),
            };
            if asc { ord } else { ord.reverse() }
        });
        rows
    }
}

pub fn add_days_iso(days: u32) -> String {
    (chrono::Local::now().date_naive() + chrono::Days::new(u64::from(days)))
        .format("%Y-%m-%d")
        .to_string()
}

pub fn slugify_german(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in name.to_lowercase().chars() {
        let mapped = match ch {
            'ä' => Some("ae"),
            'ö' => Some("oe"),
            'ü' => Some("ue"),
            'ß' => Some("ss"),
            _ => None,
        };
        if let Some(s) = mapped {
            out.push_str(s);
            dash = false;
        } else if ch.is_ascii_alphanumeric() {
            out.push(ch);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    out.trim_matches('-').chars().take(60).collect()
}

impl State {
    /// The one switch for the whole Ideen area: the rail, the palette, the shortcuts (`G D`,
    /// `I`) and every deep link (`zack://ideen/…`, wiki `/ideen/…`, Inbox, task and project
    /// chips) ask only this. It is the workspace's "ideas" area (off unless turned on).
    pub fn ideas_on(&self) -> bool {
        self.area_on("ideas")
    }

    fn load_idea_page(&mut self, page: IdeasPage) {
        if self.mock.is_none()
            && self.worker.is_some()
            && !self.ideas.loads.request(&page, self.shell.clock)
        {
            return;
        }
        self.load(Page::Ideas(page));
    }

    pub fn load_ideas_overview(&mut self) {
        self.load_idea_page(IdeasPage::Overview);
    }

    pub fn load_idea_detail(&mut self, num: u32) {
        self.load_idea_page(IdeasPage::Detail(num));
    }

    pub fn load_project_ideas(&mut self, slug: &str) {
        self.load_idea_page(IdeasPage::ProjectIdeas(slug.to_owned()));
    }

    pub fn open_idea(&mut self, num: u32, tx: &mut Tx) {
        if !self.ideas_on() {
            return;
        }
        self.model.show(Screen::Ideen);
        self.close_overlays(tx);
        self.ideas.open = Some(num);
        self.ideas.decide_more = false;
        if self.ideas.overview.is_none() {
            self.load_ideas_overview();
        }
        self.load_idea_detail(num);
    }

    pub fn close_idea_detail(&mut self, tx: &mut Tx) {
        self.ideas.open = None;
        self.ideas.detail_draft = None;
        self.load_ideas_overview();
        tx.blur();
    }

    pub fn set_idea_tab(&mut self, tab: IdeaTab, tx: &mut Tx) {
        self.ideas.tab = tab;
        self.ideas.more_open = false;
        self.ideas.open = None;
        if self.ideas.overview.is_none() {
            self.load_ideas_overview();
        }
        tx.blur();
    }

    pub fn open_quick_idea(&mut self, tx: &mut Tx) {
        if self.onboarding() || self.model.data.is_none() || !self.ideas_on() {
            return;
        }
        if self.model.screen == Screen::Ideen
            && self.ideas.open.is_none()
            && self.ideas.tab == IdeaTab::Wand
            && !self.ideas.has_dialog()
        {
            tx.focus("wand-capture-title", true);
            return;
        }
        self.palette = None;
        self.picker = None;
        if self.ideas.overview.is_none() {
            self.load_ideas_overview();
        }
        self.ideas.quick = Some(QuickIdeaDraft::default());
        tx.focus("quick-idea-title", true);
    }

    pub fn idea_page_escape(&mut self, tx: &mut Tx) {
        if self.ideas.detail_draft.as_ref().is_some_and(|draft| draft.has_draft(&self.ideas.folds)) {
            tx.blur();
        } else if self.ideas.open.is_some() {
            self.close_idea_detail(tx);
        } else {
            tx.blur();
        }
    }

    pub fn close_idea_dialogs(&mut self, tx: &mut Tx) -> bool {
        // Reverse the rendered order within this group of dialogs.
        if self.ideas.archive_confirm.take().is_some()
            || self.ideas.playbook_dialog.take().is_some()
            || self.ideas.conclude_exp.take().is_some()
            || self.ideas.start_draft_confirm.take().is_some()
            || self.ideas.start_exp.take().is_some()
            || self.ideas.decision.take().is_some()
            || self.ideas.quick.take().is_some()
        {
            tx.blur();
            return true;
        }
        false
    }

    pub fn dismiss_idea_dialogs(&mut self) {
        self.ideas.quick = None;
        self.ideas.decision = None;
        self.ideas.start_exp = None;
        self.ideas.start_draft_confirm = None;
        self.ideas.conclude_exp = None;
        self.ideas.playbook_dialog = None;
        self.ideas.archive_confirm = None;
    }

    pub fn ideas_loaded(&mut self, page: IdeasPage, result: api::Result<Loaded>) {
        if self.ideas.loads.finished(&page) {
            self.load_idea_page(page.clone());
        }
        match (page, result) {
            (IdeasPage::Overview, Ok(Loaded::Ideas(IdeasLoaded::Overview(bundle)))) => {
                self.ideas.overview = Some(Ok(bundle));
            }
            (IdeasPage::Overview, Err(err)) => {
                if !matches!(self.ideas.overview, Some(Ok(_))) {
                    self.ideas.overview = Some(Err(err));
                }
            }
            (IdeasPage::Detail(num), Ok(Loaded::Ideas(IdeasLoaded::Detail(bundle)))) => {
                if self.ideas.open != Some(num) {
                    return;
                }
                if let Some(draft) = self.ideas.detail_draft.as_mut().filter(|d| d.num == num) {
                    draft.sync_from(&bundle.detail);
                } else {
                    self.ideas.detail_draft = Some(DetailDraft::from_detail(&bundle.detail));
                }
                self.ideas.detail = Some((num, Ok(bundle)));
            }
            (IdeasPage::Detail(num), Err(err)) => {
                if self.ideas.open != Some(num) {
                    return;
                }
                if !matches!(self.ideas.detail, Some((n, Ok(_))) if n == num) {
                    self.ideas.detail = Some((num, Err(err)));
                }
            }
            (
                IdeasPage::ProjectIdeas(slug),
                Ok(Loaded::Ideas(IdeasLoaded::ProjectIdeas(_, items))),
            ) => {
                self.ideas.project_ideas.insert(slug, items);
            }
            _ => {}
        }
    }

    pub fn poll_ideas(&mut self, clock: f64, _tx: &mut Tx) -> bool {
        let mut changed = false;
        if self.ideas.copied_until.is_some_and(|until| clock >= until) {
            self.ideas.copied_until = None;
            changed = true;
        }
        changed
    }

    pub fn submit_idea(
        &mut self,
        op: &'static str,
        payload: serde_json::Value,
        caption: Option<String>,
        undoable: bool,
        action: IdeaAction,
        tx: &mut Tx,
    ) {
        let edit = Edit::Idea(IdeaEdit::new(op, payload, caption, undoable));
        self.submit(edit, Submitted::Idea(action), tx);
    }

    pub fn idea_edited(
        &mut self,
        action: IdeaAction,
        outcome: Option<IdeaOutcome>,
        caption: Option<String>,
        has_undo: bool,
        tx: &mut Tx,
    ) {
        if !has_undo {
            if let Some(caption) = caption {
                self.notice(caption, false);
            }
        }
        match action {
            IdeaAction::WandCreate { title, summary } => {
                let title_same = self.ideas.wand_title.text == title;
                let summary_same = self.ideas.wand_summary.text == summary;
                if title_same {
                    self.ideas.wand_title.clear();
                }
                if summary_same {
                    self.ideas.wand_summary.clear();
                }
                if title_same && summary_same {
                    self.ideas.wand_show_summary = false;
                    if self.model.screen == Screen::Ideen
                        && self.ideas.open.is_none()
                        && self.ideas.tab == IdeaTab::Wand
                        && !self.ideas.has_dialog()
                    {
                        tx.focus("wand-capture-title", true);
                    }
                }
            }
            IdeaAction::QuickCreate { draft, open_after, title, summary } => {
                let same_dialog = self.ideas.quick.as_ref().is_some_and(|q| q.id == draft);
                if open_after {
                    if same_dialog {
                        self.ideas.quick = None;
                        if let Some(IdeaOutcome::Created { num }) = outcome {
                            self.open_idea(num, tx);
                            return;
                        }
                    }
                } else if let Some(q) = self.ideas.quick.as_mut().filter(|q| q.id == draft) {
                    q.error = None;
                    if q.title.text == title {
                        q.title.clear();
                    }
                    if q.summary.text == summary {
                        q.summary.clear();
                    }
                    tx.focus("quick-idea-title", true);
                }
            }
            IdeaAction::Decision { draft, num } => {
                let same_dialog = self.ideas.decision.as_ref().is_some_and(|d| d.id == draft);
                if same_dialog {
                    self.ideas.decision = None;
                }
                if let Some(IdeaOutcome::PromotedProject { slug }) = outcome {
                    if same_dialog || self.ideas.open == Some(num) {
                        self.show_project(&slug, tx);
                        return;
                    }
                }
            }
            IdeaAction::StartExp { draft } => {
                if self.ideas.start_exp.as_ref().is_some_and(|d| d.id == draft) {
                    self.ideas.start_exp = None;
                }
            }
            IdeaAction::StartDraftExp { draft } => {
                if self.ideas.start_draft_confirm.as_ref().is_some_and(|d| d.id == draft) {
                    self.ideas.start_draft_confirm = None;
                }
            }
            IdeaAction::ConcludeExp { draft } => {
                if self.ideas.conclude_exp.as_ref().is_some_and(|d| d.draft_id == draft) {
                    self.ideas.conclude_exp = None;
                }
            }
            IdeaAction::PlaybookSave { draft } | IdeaAction::PlaybookArchive { draft } => {
                if self.ideas.playbook_dialog.as_ref().is_some_and(|d| d.id == draft) {
                    self.ideas.playbook_dialog = None;
                }
            }
            IdeaAction::PlaybookCopy => {
                if let Some(IdeaOutcome::CopiedPlaybook { playbook }) = outcome {
                    self.load_ideas_overview();
                    if self.model.screen == Screen::Ideen && !self.ideas.has_dialog() {
                        self.ideas.playbook_dialog = Some(PlaybookDraft::from_item(Some(&playbook), self.workspace_language()));
                    }
                    return;
                }
            }
            IdeaAction::ArchiveIdea { draft, num } => {
                if self
                    .ideas
                    .archive_confirm
                    .as_ref()
                    .is_some_and(|(id, _, _)| *id == draft)
                {
                    self.ideas.archive_confirm = None;
                }
                if self.ideas.open == Some(num) {
                    self.ideas.open = None;
                    self.ideas.detail_draft = None;
                }
            }
            IdeaAction::SaveHeader { num, raw_title, saved_title, raw_summary, saved_summary } => {
                if let Some(d) = self.ideas.detail_draft.as_mut().filter(|d| d.num == num) {
                    d.mark_header_saved(&raw_title, &saved_title, &raw_summary, &saved_summary);
                }
            }
            IdeaAction::SaveBrief { num, raw, saved } => {
                if let Some(d) = self.ideas.detail_draft.as_mut().filter(|d| d.num == num) {
                    d.mark_brief_saved(&raw, &saved);
                }
            }
            IdeaAction::SaveNotes { num, raw_notes, saved_notes } => {
                if let Some(d) = self.ideas.detail_draft.as_mut().filter(|d| d.num == num) {
                    d.mark_notes_saved(&raw_notes, &saved_notes);
                }
            }
            IdeaAction::AddAssumption { num, text } => {
                if let Some(d) = self.ideas.detail_draft.as_mut().filter(|d| d.num == num) {
                    if d.new_assumption.text == text {
                        d.new_assumption.clear();
                    }
                }
            }
            IdeaAction::SaveAssumption { num, id, statement } => {
                if let Some(d) = self.ideas.detail_draft.as_mut().filter(|d| d.num == num) {
                    if let Some(form) = d.editing_assumption.as_mut().filter(|form| form.id == id) {
                        if form.statement.text == statement {
                            d.editing_assumption = None;
                        } else {
                            form.baseline = statement;
                        }
                    }
                }
            }
            IdeaAction::AddEvidence { num, editing_id, text, value, source, link } => {
                if let Some(d) = self.ideas.detail_draft.as_mut()
                    .filter(|d| d.num == num && d.evidence_open && d.editing_evidence_id == editing_id)
                {
                    let saved = [text, source, value, link];
                    if d.evidence_values() == saved.each_ref().map(String::as_str) {
                        d.close_evidence();
                    } else if editing_id.is_some() {
                        d.evidence_baseline = saved;
                    }
                }
            }
            IdeaAction::AddComment { num, text } => {
                if let Some(d) = self.ideas.detail_draft.as_mut().filter(|d| d.num == num) {
                    if d.comment.text == text {
                        d.comment.clear();
                    }
                }
            }
            IdeaAction::PromoteTask => {
                if let Some(IdeaOutcome::PromotedTask { num }) = outcome {
                    self.notice(messages::desktop_ideas_task_created(num), false);
                }
            }
            IdeaAction::Generic => {}
        }
        self.refresh_ideas_after_write();
    }

    pub fn idea_edit_failed(&mut self, action: &IdeaAction, message: &str) -> bool {
        match action {
            IdeaAction::QuickCreate { draft, .. } => {
                if let Some(q) = self.ideas.quick.as_mut().filter(|q| q.id == *draft) {
                    q.error = Some(message.to_owned());
                    return true;
                }
            }
            IdeaAction::Decision { draft, .. } => {
                if let Some(d) = self.ideas.decision.as_mut().filter(|d| d.id == *draft) {
                    d.error = Some(message.to_owned());
                    return true;
                }
            }
            IdeaAction::StartExp { draft } => {
                if let Some(e) = self.ideas.start_exp.as_mut().filter(|e| e.id == *draft) {
                    e.error = Some(message.to_owned());
                    return true;
                }
            }
            IdeaAction::StartDraftExp { draft } => {
                if let Some(c) = self.ideas.start_draft_confirm.as_mut().filter(|c| c.id == *draft) {
                    c.error = Some(message.to_owned());
                    return true;
                }
            }
            IdeaAction::ConcludeExp { draft } => {
                if let Some(c) = self.ideas.conclude_exp.as_mut().filter(|c| c.draft_id == *draft) {
                    c.error = Some(message.to_owned());
                    return true;
                }
            }
            IdeaAction::PlaybookSave { draft } | IdeaAction::PlaybookArchive { draft } => {
                if let Some(p) = self.ideas.playbook_dialog.as_mut().filter(|p| p.id == *draft) {
                    p.error = Some(message.to_owned());
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    pub fn refresh_ideas_after_write(&mut self) {
        if self.model.screen == Screen::Ideen || self.ideas.overview.is_some() {
            self.load_ideas_overview();
        }
        if let Some(num) = self.ideas.open {
            self.load_idea_detail(num);
        }
        if self.model.screen == Screen::Project {
            if let Some(slug) = self.model.project.clone() {
                self.load_project_ideas(&slug);
            }
        }
    }

    // ---- Concrete Actions ----

    pub fn submit_wand_capture(&mut self, tx: &mut Tx) {
        let raw_title = self.ideas.wand_title.text.clone();
        let raw_summary = self.ideas.wand_summary.text.clone();
        let title = raw_title.trim().to_string();
        if title.is_empty() {
            return;
        }
        let mut body = json!({ "title": title });
        let summary = raw_summary.trim().to_string();
        if !summary.is_empty() {
            body["summary"] = json!(summary);
        }
        self.submit_idea(
            "idea.create",
            body,
            Some(messages::desktop_ideas_idea_on_wall().into()),
            true,
            IdeaAction::WandCreate { title: raw_title, summary: raw_summary },
            tx,
        );
    }

    pub fn submit_quick_idea(&mut self, open_after: bool, tx: &mut Tx) {
        let Some(draft) = &mut self.ideas.quick else {
            return;
        };
        let draft_id = draft.id;
        let raw_title = draft.title.text.clone();
        let raw_summary = draft.summary.text.clone();
        let title = raw_title.trim().to_string();
        if title.is_empty() {
            draft.error = Some(messages::desktop_ideas_title_required().into());
            return;
        }
        draft.error = None;
        let mut body = json!({ "title": title });
        let summary = raw_summary.trim().to_string();
        if !summary.is_empty() {
            body["summary"] = json!(summary);
        }
        self.submit_idea(
            "idea.create",
            body,
            Some(messages::desktop_ideas_idea_saved().into()),
            true,
            IdeaAction::QuickCreate {
                draft: draft_id,
                open_after,
                title: raw_title,
                summary: raw_summary,
            },
            tx,
        );
    }

    pub fn toggle_idea_vote(&mut self, num: u32, my_vote: bool, tx: &mut Tx) {
        let op = if my_vote { "idea.unvote" } else { "idea.vote" };
        self.submit_idea(op, json!({ "id": num }), None, false, IdeaAction::Generic, tx);
    }

    pub fn pipeline_move(&mut self, num: u32, target: PipelineCol, tx: &mut Tx) {
        let Some(item) = self.ideas.active_ideas().iter().find(|i| i.num == num).cloned() else {
            return;
        };
        let current = PipelineCol::of_stage(&item.stage);
        if current == target {
            return;
        }
        self.ideas.pipeline_selected = Some(num);
        if target == PipelineCol::Entschieden {
            self.ideas.decision = Some(DecisionDraft::new(item.num, item.title, "geparkt"));
            tx.focus("decision-learning", true);
            return;
        }
        if current == PipelineCol::Entschieden {
            self.submit_idea(
                "idea.reopen",
                json!({ "id": num, "stage": target.stage_str() }),
                Some(messages::desktop_ideas_idea_reopened(num, target.label())),
                true,
                IdeaAction::Generic,
                tx,
            );
            return;
        }
        self.submit_idea(
            "idea.stage",
            json!({ "id": num, "stage": target.stage_str() }),
            Some(messages::desktop_ideas_idea_moved(num, target.label())),
            true,
            IdeaAction::Generic,
            tx,
        );
    }

    pub fn submit_decision(&mut self, tx: &mut Tx) {
        let Some(draft) = &mut self.ideas.decision else {
            return;
        };
        draft.error = None;
        let learning = draft.learning.text.trim().to_string();
        let trigger = draft.revisit_trigger.text.trim().to_string();
        if matches!(draft.decision, "geparkt" | "verworfen") && learning.is_empty() {
            draft.error = Some(messages::desktop_ideas_insight_required().into());
            return;
        }
        if draft.decision == "geparkt" && trigger.is_empty() {
            draft.error = Some(messages::desktop_ideas_trigger_required().into());
            return;
        }
        let draft_id = draft.id;
        let num = draft.num;
        let decision = draft.decision;
        let reason = draft.reason;
        let failed = draft.failed_assumption.text.trim().to_string();
        let revisit_on = draft.revisit_on.text.trim().to_string();
        if decision == "bauen" && draft.create_project {
            let mut body = json!({
                "id": num,
                "to": "project",
                "reason": reason,
            });
            if !learning.is_empty() {
                body["learning"] = json!(learning);
            }
            if let Some(slug) = &draft.existing_project {
                body["project"] = json!(slug);
            } else {
                let name = draft.project_name.text.trim();
                body["name"] = json!(if name.is_empty() { draft.title.as_str() } else { name });
                body["tier"] = json!("produkt");
            }
            self.submit_idea(
                "idea.promote",
                body,
                Some(messages::desktop_ideas_project_started(num)),
                false,
                IdeaAction::Decision { draft: draft_id, num },
                tx,
            );
            return;
        }
        let mut body = json!({
            "id": num,
            "decision": decision,
            "reason": reason,
        });
        if !failed.is_empty() {
            body["failedAssumption"] = json!(failed);
        }
        if !learning.is_empty() {
            body["learning"] = json!(learning);
        }
        if decision == "geparkt" {
            body["revisitTrigger"] = json!(trigger);
            if !revisit_on.is_empty() {
                body["revisitOn"] = json!(revisit_on);
            }
        }
        let caption = match decision {
            "bauen" => messages::desktop_ideas_idea_build(num),
            "geparkt" => messages::desktop_ideas_idea_parked(num),
            _ => messages::desktop_ideas_idea_discarded(num),
        };
        self.submit_idea(
            "idea.decide",
            body,
            Some(caption),
            true,
            IdeaAction::Decision { draft: draft_id, num },
            tx,
        );
    }

    pub fn open_start_experiment(&mut self, playbook_slug: Option<String>, tx: &mut Tx) {
        let Some(bundle) = self.ideas.current_detail().cloned() else {
            return;
        };
        let detail = bundle.detail;
        let riskiest: Vec<String> = detail
            .assumptions
            .iter()
            .find(|a| a.is_riskiest)
            .map(|a| vec![a.id.clone()])
            .unwrap_or_default();
        let preselected = playbook_slug
            .as_deref()
            .and_then(|slug| self.ideas.playbooks().iter().find(|p| p.slug == slug))
            .cloned();
        let mut draft = StartExpDraft {
            baseline: Default::default(),
            id: DraftId::default(),
            idea_num: detail.num,
            idea_title: detail.title,
            mode: ExpDialogMode::PickPlaybook,
            changes: ExperimentChanges::default(),
            title: TextEdit::default(),
            hypothesis: TextEdit::default(),
            metric: TextEdit::default(),
            threshold: TextEdit::default(),
            threshold_reason: TextEdit::default(),
            due_on: TextEdit::default(),
            assumption_ids: riskiest,
            override_warning: false,
            prototype_warning: detail.prototype_warning,
            error: None,
        };
        if let Some(pb) = preselected {
            apply_playbook_to_draft(&mut draft, pb, self.workspace_language());
        }
        self.ideas.start_exp = Some(draft);
        tx.focus("exp-hypothesis", true);
    }

    pub fn open_edit_experiment(&mut self, exp: &IdeaExperiment, tx: &mut Tx) {
        let Some(bundle) = self.ideas.current_detail() else {
            return;
        };
        let edit_of = |s: &str| {
            let mut t = TextEdit::default();
            t.text = s.to_owned();
            t
        };
        self.ideas.start_exp = Some(StartExpDraft {
            baseline: [
                exp.title.clone(), exp.hypothesis.clone(), exp.metric.clone(),
                exp.threshold.clone(), exp.due_on.clone().unwrap_or_default(),
            ],
            id: DraftId::default(),
            idea_num: bundle.detail.num,
            idea_title: bundle.detail.title.clone(),
            mode: ExpDialogMode::EditExisting {
                id: exp.id.clone(),
                running: exp.state == "laeuft",
                initial_threshold: exp.threshold.clone(),
            },
            changes: ExperimentChanges::default(),
            title: edit_of(&exp.title),
            hypothesis: edit_of(&exp.hypothesis),
            metric: edit_of(&exp.metric),
            threshold: edit_of(&exp.threshold),
            threshold_reason: TextEdit::default(),
            due_on: edit_of(exp.due_on.as_deref().unwrap_or("")),
            assumption_ids: exp.assumption_ids.clone(),
            override_warning: false,
            prototype_warning: false,
            error: None,
        });
        tx.focus("exp-hypothesis", true);
    }

    pub fn submit_experiment_dialog(&mut self, start_now: bool, tx: &mut Tx) {
        let Some(draft) = &mut self.ideas.start_exp else {
            return;
        };
        let draft_id = draft.id;
        let hyp = draft.hypothesis.text.trim().to_string();
        let metric = draft.metric.text.trim().to_string();
        let threshold = draft.threshold.text.trim().to_string();
        let due_on = draft.due_on.text.trim().to_string();
        if hyp.is_empty() || metric.is_empty() || threshold.is_empty() {
            draft.error = Some(messages::desktop_ideas_experiment_fields_required().into());
            return;
        }
        match draft.mode.clone() {
            ExpDialogMode::PickPlaybook => return,
            ExpDialogMode::StartPlaybook(pb) => {
                let show_warn = pb.slug == "prototyp-48h" && draft.prototype_warning;
                if show_warn && !draft.override_warning {
                    draft.error = Some(messages::desktop_ideas_prototype_ack().into());
                    return;
                }
                let body = draft.playbook_payload(&pb, start_now);
                let op = if start_now { "experiment.start" } else { "experiment.create" };
                let shown = pb.localized(crate::i18n::lang());
                let name = &shown.name;
                let caption = if start_now {
                    messages::desktop_ideas_experiment_named_started(pb.steps.len() as i64, name)
                } else {
                    messages::desktop_ideas_experiment_named_draft(name)
                };
                self.submit_idea(
                    op,
                    body,
                    Some(caption),
                    false,
                    IdeaAction::StartExp { draft: draft_id },
                    tx,
                );
            }
            ExpDialogMode::CreateDraft => {
                let title = draft.title.text.trim().to_string();
                if title.is_empty() {
                    draft.error = Some(messages::desktop_ideas_experiment_title_required().into());
                    return;
                }
                let mut body = json!({
                    "idea": draft.idea_num,
                    "title": title,
                    "hypothesis": hyp,
                    "metric": metric,
                    "threshold": threshold,
                    "assumptions": draft.assumption_ids,
                    "startNow": start_now,
                });
                if !due_on.is_empty() {
                    body["dueOn"] = json!(due_on);
                }
                let caption = if start_now {
                    messages::desktop_ideas_experiment_started().into()
                } else {
                    messages::desktop_ideas_experiment_draft_saved().into()
                };
                self.submit_idea(
                    "experiment.create",
                    body,
                    Some(caption),
                    false,
                    IdeaAction::StartExp { draft: draft_id },
                    tx,
                );
            }
            ExpDialogMode::EditExisting { id, running, initial_threshold } => {
                let mut body = json!({
                    "id": id,
                    "hypothesis": hyp,
                    "metric": metric,
                    "threshold": threshold,
                    "assumptions": draft.assumption_ids,
                });
                let title = draft.title.text.trim().to_string();
                if !title.is_empty() {
                    body["title"] = json!(title);
                }
                if running && threshold != initial_threshold {
                    let reason = draft.threshold_reason.text.trim();
                    if !reason.is_empty() {
                        body["thresholdChangeReason"] = json!(reason);
                    }
                }
                body["dueOn"] = if due_on.is_empty() { json!(null) } else { json!(due_on) };
                self.submit_idea(
                    "experiment.update",
                    body,
                    Some(messages::desktop_ideas_experiment_updated().into()),
                    true,
                    IdeaAction::StartExp { draft: draft_id },
                    tx,
                );
            }
        }
    }

    pub fn start_draft_experiment(
        &mut self,
        exp_id: String,
        title: String,
        playbook_slug: Option<&str>,
        prototype_warning: Option<bool>,
        tx: &mut Tx,
    ) {
        let needs_warn = playbook_slug == Some("prototyp-48h") && prototype_warning != Some(false);
        if needs_warn {
            self.ideas.start_draft_confirm = Some(StartDraftConfirm {
                id: DraftId::default(),
                exp_id,
                title,
                error: None,
            });
            return;
        }
        self.submit_idea(
            "experiment.start",
            json!({ "id": exp_id }),
            Some(messages::desktop_ideas_experiment_started().into()),
            false,
            IdeaAction::Generic,
            tx,
        );
    }

    pub fn confirm_start_draft_experiment(&mut self, tx: &mut Tx) {
        let Some(draft) = self.ideas.start_draft_confirm.as_mut() else {
            return;
        };
        draft.error = None;
        let draft_id = draft.id;
        let exp_id = draft.exp_id.clone();
        self.submit_idea(
            "experiment.start",
            json!({ "id": exp_id, "overrideWarning": true }),
            Some(messages::desktop_ideas_experiment_started().into()),
            false,
            IdeaAction::StartDraftExp { draft: draft_id },
            tx,
        );
    }

    pub fn open_conclude_experiment(
        &mut self,
        id: String,
        title: String,
        hypothesis: String,
        threshold: String,
        initial_threshold: Option<String>,
        tx: &mut Tx,
    ) {
        self.ideas.conclude_exp = Some(ConcludeExpDraft {
            draft_id: DraftId::default(),
            id,
            title,
            hypothesis,
            threshold,
            initial_threshold,
            result: TextEdit::default(),
            outcome: "bestanden",
            learning: TextEdit::default(),
            error: None,
        });
        tx.focus("conclude-result", true);
    }

    pub fn submit_conclude_experiment(&mut self, tx: &mut Tx) {
        let Some(draft) = &mut self.ideas.conclude_exp else {
            return;
        };
        let draft_id = draft.draft_id;
        let result = draft.result.text.trim().to_string();
        let learning = draft.learning.text.trim().to_string();
        if result.is_empty() || learning.is_empty() {
            draft.error = Some(messages::desktop_ideas_result_required().into());
            return;
        }
        draft.error = None;
        let body = json!({
            "id": draft.id,
            "result": result,
            "outcome": draft.outcome,
            "learning": learning,
        });
        self.submit_idea(
            "experiment.conclude",
            body,
            Some(messages::desktop_ideas_experiment_evaluated().into()),
            true,
            IdeaAction::ConcludeExp { draft: draft_id },
            tx,
        );
    }

    pub fn submit_playbook(&mut self, tx: &mut Tx) {
        let language = self.workspace_language();
        let Some(draft) = &mut self.ideas.playbook_dialog else {
            return;
        };
        let name = draft.name.text.trim().to_string();
        let when_to_use = draft.when_to_use.text.trim().to_string();
        let hyp = draft.hypothesis_template.text.trim().to_string();
        let metric = draft.metric.text.trim().to_string();
        let threshold = draft.default_threshold.text.trim().to_string();
        if name.is_empty() || when_to_use.is_empty() || hyp.is_empty() || metric.is_empty() || threshold.is_empty() {
            draft.error = Some(messages::desktop_ideas_required_fields().into());
            return;
        }
        let days = draft.typical_days();
        let duration_label = match draft.duration_label.text.trim() {
            "" => draft.default_duration_label(language),
            label => label.to_owned(),
        };
        let notice = {
            let s = draft.notice.text.trim();
            if s.is_empty() { None } else { Some(s.to_owned()) }
        };
        let steps: Vec<PlaybookStep> = draft
            .steps
            .iter()
            .filter_map(|s| {
                let title = s.title.text.trim();
                if title.is_empty() {
                    return None;
                }
                Some(PlaybookStep {
                    title: title.chars().take(100).collect(),
                    body: None,
                    weight: s.weight.into(),
                    default_assignee: s.default_assignee.into(),
                    day_offset: s.day_offset.text.trim().parse::<u32>().unwrap_or(0).min(90),
                })
            })
            .collect();
        if steps.is_empty() {
            draft.error = Some(messages::desktop_ideas_step_required().into());
            return;
        }
        draft.error = None;
        let draft_id = draft.id;
        if let Some(slug) = draft.editing_slug.clone() {
            self.submit_idea(
                "playbook.update",
                json!({
                    "slug": slug,
                    "name": name,
                    "whenToUse": when_to_use,
                    "hypothesisTemplate": hyp,
                    "metric": metric,
                    "defaultThreshold": threshold,
                    "typicalDurationDays": days,
                    "durationLabel": duration_label,
                    "steps": steps,
                    "notice": notice,
                }),
                Some(messages::desktop_ideas_template_saved().into()),
                false,
                IdeaAction::PlaybookSave { draft: draft_id },
                tx,
            );
        } else {
            let slug = {
                let s = draft.slug.text.trim();
                if s.is_empty() { slugify_german(&name) } else { s.to_owned() }
            };
            if slug.is_empty() {
                draft.error = Some(messages::desktop_ideas_slug_required().into());
                return;
            }
            self.submit_idea(
                "playbook.create",
                json!({
                    "slug": slug,
                    "name": name,
                    "whenToUse": when_to_use,
                    "hypothesisTemplate": hyp,
                    "metric": metric,
                    "defaultThreshold": threshold,
                    "typicalDurationDays": days,
                    "durationLabel": duration_label,
                    "steps": steps,
                    "notice": notice,
                }),
                Some(messages::desktop_ideas_template_created().into()),
                false,
                IdeaAction::PlaybookSave { draft: draft_id },
                tx,
            );
        }
    }

    pub fn copy_playbook(&mut self, pb: &PlaybookItem, tx: &mut Tx) {
        let shown = pb.localized(crate::i18n::lang());
        let suffix = ((self.shell.clock * 1000.0) as u64 % 899) + 100;
        let new_slug: String = format!("{}-kopie-{suffix}", pb.slug).chars().take(75).collect();
        self.submit_idea(
            "playbook.copy",
            json!({
                "slug": pb.slug,
                "newSlug": new_slug,
            }),
            Some(messages::desktop_ideas_playbook_copied(&shown.name)),
            false,
            IdeaAction::PlaybookCopy,
            tx,
        );
    }

    pub fn archive_playbook(&mut self, tx: &mut Tx) {
        let Some(draft) = &self.ideas.playbook_dialog else {
            return;
        };
        let draft_id = draft.id;
        let Some(slug) = draft.editing_slug.clone() else {
            return;
        };
        let name = draft.name.text.clone();
        self.submit_idea(
            "playbook.archive",
            json!({ "slug": slug }),
            Some(messages::desktop_ideas_playbook_archived(name)),
            true,
            IdeaAction::PlaybookArchive { draft: draft_id },
            tx,
        );
    }

    pub fn save_idea_header(&mut self, tx: &mut Tx) {
        let Some((detail, draft)) = self
            .ideas
            .current_detail()
            .map(|b| b.detail.clone())
            .zip(self.ideas.detail_draft.as_ref().cloned())
        else {
            return;
        };
        let raw_title = draft.title.text.clone();
        let raw_summary = draft.summary.text.clone();
        let clean_title = raw_title.trim().to_string();
        if clean_title.is_empty() {
            if let Some(d) = &mut self.ideas.detail_draft {
                d.title.text = detail.title;
            }
            return;
        }
        let clean_summary = {
            let s = raw_summary.trim();
            if s.is_empty() { None } else { Some(s.to_owned()) }
        };
        if clean_title == detail.title && clean_summary == detail.summary {
            return;
        }
        let saved_summary = clean_summary.clone().unwrap_or_default();
        self.submit_idea(
            "idea.update",
            json!({ "id": detail.num, "title": clean_title, "summary": clean_summary }),
            Some(messages::desktop_ideas_saved().into()),
            true,
            IdeaAction::SaveHeader {
                num: detail.num,
                raw_title,
                saved_title: clean_title,
                raw_summary,
                saved_summary,
            },
            tx,
        );
    }

    pub fn save_idea_brief(&mut self, tx: &mut Tx) {
        let Some(draft) = self.ideas.detail_draft.as_ref().cloned() else {
            return;
        };
        let raw = [
            draft.brief_for_whom.text.clone(),
            draft.brief_problem.text.clone(),
            draft.brief_today.text.clone(),
            draft.brief_solution.text.clone(),
            draft.brief_why_now.text.clone(),
        ];
        let saved = [
            raw[0].trim().to_owned(),
            raw[1].trim().to_owned(),
            raw[2].trim().to_owned(),
            raw[3].trim().to_owned(),
            raw[4].trim().to_owned(),
        ];
        let opt = |s: &str| if s.is_empty() { json!(null) } else { json!(s) };
        self.submit_idea(
            "idea.update",
            json!({
                "id": draft.num,
                "briefForWhom": opt(&saved[0]),
                "briefProblem": opt(&saved[1]),
                "briefToday": opt(&saved[2]),
                "briefSolution": opt(&saved[3]),
                "briefWhyNow": opt(&saved[4]),
            }),
            Some(messages::desktop_ideas_profile_saved().into()),
            true,
            IdeaAction::SaveBrief {
                num: draft.num,
                raw: Box::new(raw),
                saved: Box::new(saved),
            },
            tx,
        );
    }

    pub fn save_idea_notes(&mut self, tx: &mut Tx) {
        let Some((detail, draft)) = self
            .ideas
            .current_detail()
            .map(|b| b.detail.clone())
            .zip(self.ideas.detail_draft.as_ref().cloned())
        else {
            return;
        };
        let raw_notes = draft.notes.text.clone();
        let clean = {
            let s = raw_notes.trim();
            if s.is_empty() { None } else { Some(s.to_owned()) }
        };
        if clean == detail.notes_md {
            return;
        }
        let saved_notes = clean.clone().unwrap_or_default();
        self.submit_idea(
            "idea.update",
            json!({ "id": detail.num, "notesMd": clean }),
            Some(messages::desktop_ideas_notes_saved().into()),
            true,
            IdeaAction::SaveNotes {
                num: detail.num,
                raw_notes,
                saved_notes,
            },
            tx,
        );
    }

    pub fn set_idea_rating(&mut self, field: &str, value: u8, tx: &mut Tx) {
        let Some(detail) = self.ideas.current_detail().map(|b| b.detail.clone()) else {
            return;
        };
        let mut wert = detail
            .ratings
            .my_rating
            .as_ref()
            .map(|r| r.wert)
            .unwrap_or_else(|| detail.ratings.averages.wert.unwrap_or(3.0).round() as u8);
        let mut aufwand = detail
            .ratings
            .my_rating
            .as_ref()
            .map(|r| r.aufwand)
            .unwrap_or_else(|| detail.ratings.averages.aufwand.unwrap_or(3.0).round() as u8);
        let mut sicherheit = detail
            .ratings
            .my_rating
            .as_ref()
            .map(|r| r.sicherheit)
            .unwrap_or_else(|| detail.ratings.averages.sicherheit.unwrap_or(2.0).round() as u8);
        match field {
            "wert" => wert = value,
            "aufwand" => aufwand = value,
            _ => sicherheit = value,
        }
        self.submit_idea(
            "idea.rate",
            json!({ "id": detail.num, "wert": wert, "aufwand": aufwand, "sicherheit": sicherheit }),
            None,
            false,
            IdeaAction::Generic,
            tx,
        );
    }

    pub fn add_assumption(&mut self, tx: &mut Tx) {
        let Some(draft) = self.ideas.detail_draft.as_ref().cloned() else {
            return;
        };
        let raw_text = draft.new_assumption.text.clone();
        let stmt = raw_text.trim().to_string();
        if stmt.is_empty() {
            return;
        }
        self.submit_idea(
            "assumption.add",
            json!({
                "idea": draft.num,
                "statement": stmt,
                "kind": draft.new_assumption_kind,
                "importance": draft.new_assumption_imp,
                "uncertainty": draft.new_assumption_unc,
            }),
            Some(messages::desktop_ideas_assumption_added().into()),
            true,
            IdeaAction::AddAssumption { num: draft.num, text: raw_text },
            tx,
        );
    }

    pub fn save_editing_assumption(&mut self, tx: &mut Tx) {
        let Some((num, edit)) = self
            .ideas
            .detail_draft
            .as_ref()
            .and_then(|d| d.editing_assumption.clone().map(|e| (d.num, e)))
        else {
            return;
        };
        let raw_stmt = edit.statement.text.clone();
        let stmt = raw_stmt.trim().to_string();
        if stmt.is_empty() {
            return;
        }
        self.submit_idea(
            "assumption.update",
            json!({
                "id": edit.id,
                "statement": stmt,
                "kind": edit.kind,
                "importance": edit.importance,
                "uncertainty": edit.uncertainty,
                "state": edit.state,
            }),
            Some(messages::desktop_ideas_assumption_saved().into()),
            true,
            IdeaAction::SaveAssumption { num, id: edit.id, statement: raw_stmt },
            tx,
        );
    }

    pub fn submit_evidence(&mut self, tx: &mut Tx) {
        let Some(draft) = self.ideas.detail_draft.as_ref().cloned() else {
            return;
        };
        let raw_text = draft.ev_text.text.clone();
        let raw_value = draft.ev_value.text.clone();
        let raw_source = draft.ev_source.text.clone();
        let raw_link = draft.ev_link.text.clone();
        let text = raw_text.trim().to_string();
        if text.is_empty() {
            return;
        }
        let opt = |t: &TextEdit| {
            let s = t.text.trim();
            if s.is_empty() { json!(null) } else { json!(s) }
        };
        let action = IdeaAction::AddEvidence {
            num: draft.num,
            editing_id: draft.editing_evidence_id.clone(),
            text: raw_text,
            value: raw_value,
            source: raw_source,
            link: raw_link,
        };
        if let Some(id) = draft.editing_evidence_id {
            self.submit_idea(
                "evidence.update",
                json!({
                    "id": id,
                    "kind": draft.ev_kind,
                    "text": text,
                    "value": opt(&draft.ev_value),
                    "sourceLabel": opt(&draft.ev_source),
                    "link": opt(&draft.ev_link),
                    "verdict": draft.ev_verdict,
                    "strength": draft.ev_strength,
                    "assumption": draft.ev_assumption,
                    "experiment": draft.ev_experiment,
                }),
                Some(messages::desktop_ideas_evidence_updated().into()),
                true,
                action,
                tx,
            );
        } else {
            let strength_label = api::ideas::evidence_strength_label(draft.ev_strength);
            self.submit_idea(
                "evidence.add",
                json!({
                    "idea": draft.num,
                    "kind": draft.ev_kind,
                    "text": text,
                    "value": opt(&draft.ev_value),
                    "sourceLabel": opt(&draft.ev_source),
                    "link": opt(&draft.ev_link),
                    "verdict": draft.ev_verdict,
                    "strength": draft.ev_strength,
                    "assumption": draft.ev_assumption,
                    "experiment": draft.ev_experiment,
                }),
                Some(messages::desktop_ideas_evidence_captured(strength_label)),
                true,
                action,
                tx,
            );
        }
    }

    pub fn open_edit_evidence(&mut self, ev: &EvidenceItem, tx: &mut Tx) {
        let Some(draft) = &mut self.ideas.detail_draft else {
            return;
        };
        draft.evidence_open = true;
        draft.editing_evidence_id = Some(ev.id.clone());
        draft.ev_strength = if ev.strength == "einsatz" { "einsatz" } else { "meinung" };
        draft.ev_verdict = match ev.verdict.as_str() {
            "widerspricht" => "widerspricht",
            "neutral" => "neutral",
            _ => "stuetzt",
        };
        draft.ev_kind = match ev.kind.as_str() {
            "zahl" => "zahl",
            "zusage" => "zusage",
            "wettbewerber" => "wettbewerber",
            "demo" => "demo",
            "sonstiges" => "sonstiges",
            _ => "gespraech",
        };
        draft.ev_text.text = ev.text.clone();
        draft.ev_source.text = ev.source_label.clone().unwrap_or_default();
        draft.ev_value.text = ev.value.clone().unwrap_or_default();
        draft.ev_link.text = ev.link.clone().unwrap_or_default();
        draft.ev_assumption = ev.assumption_id.clone();
        draft.ev_experiment = ev.experiment_id.clone();
        draft.evidence_baseline = draft.evidence_values().map(str::to_owned);
        tx.focus("evidence-text", true);
    }

    pub fn submit_idea_comment(&mut self, tx: &mut Tx) {
        let Some(draft) = self.ideas.detail_draft.as_ref().cloned() else {
            return;
        };
        let raw_text = draft.comment.text.clone();
        let text = raw_text.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.submit_idea(
            "idea.comment.add",
            json!({ "id": draft.num, "text": text }),
            None,
            false,
            IdeaAction::AddComment { num: draft.num, text: raw_text },
            tx,
        );
    }


    pub fn copy_idea_link(&mut self, num: u32, tx: &mut Tx) {
        let link = format!("zack://ideen/I-{num}");
        tx.copy_then(link, move |s: &mut State, result, tx| {
            if result.is_ok() {
                let at = tx.clock() + 1.8;
                s.ideas.copied_until = Some(at);
                tx.wake_at_key(COPY_LINK_WAKE, at);
                s.play_user_sound(crate::preferences::Sound::Copy);
                s.notice(messages::desktop_ideas_copied_idea_link(num), false);
            } else {
                s.play_user_sound(crate::preferences::Sound::Error);
            }
        });
    }

    pub fn confirm_archive_idea(&mut self, tx: &mut Tx) {
        let Some((draft_id, num, _)) = self.ideas.archive_confirm.clone() else {
            return;
        };
        self.submit_idea(
            "idea.archive",
            json!({ "id": num }),
            Some(messages::desktop_ideas_idea_archived(num)),
            true,
            IdeaAction::ArchiveIdea { draft: draft_id, num },
            tx,
        );
    }

    pub fn ideas_capture(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let ctrl = event.mods.ctrl || event.mods.cmd || event.mods.logo;

        // Global Cmd/Ctrl+Enter inside QuickIdeaDialog submits "Speichern & nächste"
        if self.ideas.quick.is_some() && ctrl && event.key == Key::Enter {
            self.submit_quick_idea(false, tx);
            return true;
        }
        // Global Cmd/Ctrl+Enter inside IdeaPage comment input submits comment
        if ctrl && event.key == Key::Enter && tx.focused() == Some("idea-comment-input") {
            self.submit_idea_comment(tx);
            return true;
        }
        // When any idea dialog is open, don't let global single-letter shortcuts steal input.
        if self.ideas.has_dialog() {
            return false;
        }
        if tx.text_focused() || ctrl || event.mods.alt {
            return false;
        }
        // `idea.new` (I) opens QuickIdeaDialog, or focuses the Wand's capture on the Wand.
        if crate::keys::hit(self, event, tx, "idea.new") && !self.composer && self.panel.is_none() && !self.capture.visible {
            self.open_quick_idea(tx);
            return true;
        }
        if self.model.screen != Screen::Ideen || self.ideas.open.is_some() {
            return false;
        }
        // The pipeline takes the web's list keys; the other views are pointer only, as there.
        match self.ideas.tab {
            IdeaTab::Pipeline => self.pipeline_key(event, tx),
            _ => false,
        }
    }

    fn pipeline_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let hit = |state: &State, id: &str| crate::keys::hit(state, event, tx, id);
        let (move_left, move_right) = (hit(self, "task.moveLeft"), hit(self, "task.moveRight"));
        let (down, up) = (hit(self, "list.down"), hit(self, "list.up"));
        let (left, right, open) = (hit(self, "list.left"), hit(self, "list.right"), hit(self, "list.open"));
        let cols: [Vec<u32>; 4] = {
            let raw = self.ideas.pipeline_columns();
            [
                raw[0].iter().map(|i| i.num).collect(),
                raw[1].iter().map(|i| i.num).collect(),
                raw[2].iter().map(|i| i.num).collect(),
                raw[3].iter().map(|i| i.num).collect(),
            ]
        };
        let pos = self.ideas.pipeline_selected.and_then(|sel| {
            cols.iter()
                .enumerate()
                .find_map(|(c, list)| list.iter().position(|n| *n == sel).map(|r| (c, r)))
        });
        let first = || {
            cols.iter()
                .enumerate()
                .find_map(|(c, list)| list.first().map(|n| (c, *n)))
        };

        if move_left || move_right {
            if let Some((col_idx, _)) = pos {
                let delta: isize = if move_left { -1 } else { 1 };
                let next_col = col_idx as isize + delta;
                if (0..4).contains(&next_col) {
                    if let Some(num) = self.ideas.pipeline_selected {
                        self.pipeline_move(num, PipelineCol::ALL[next_col as usize], tx);
                    }
                }
            }
            return true;
        }
        if down {
            match pos {
                Some((c, r)) => {
                    let next = (r + 1).min(cols[c].len().saturating_sub(1));
                    self.ideas.pipeline_selected = cols[c].get(next).copied();
                }
                None => {
                    self.ideas.pipeline_selected = first().map(|(_, n)| n);
                }
            }
            return true;
        }
        if up {
            match pos {
                Some((c, r)) => {
                    self.ideas.pipeline_selected = cols[c].get(r.saturating_sub(1)).copied();
                }
                None => {
                    self.ideas.pipeline_selected = first().map(|(_, n)| n);
                }
            }
            return true;
        }
        if left || right {
            let delta: isize = if left { -1 } else { 1 };
            match pos {
                Some((c, r)) => {
                    let mut col = c as isize + delta;
                    while (0..4).contains(&col) {
                        if !cols[col as usize].is_empty() {
                            let idx = r.min(cols[col as usize].len() - 1);
                            self.ideas.pipeline_selected = Some(cols[col as usize][idx]);
                            break;
                        }
                        col += delta;
                    }
                }
                None => {
                    self.ideas.pipeline_selected = first().map(|(_, n)| n);
                }
            }
            return true;
        }
        if open {
            if let Some(num) = self.ideas.pipeline_selected {
                self.open_idea(num, tx);
                return true;
            }
        }
        false
    }
}

pub fn apply_playbook_to_draft(draft: &mut StartExpDraft, pb: PlaybookItem, language: crate::i18n::Lang) {
    draft.due_on.replace_text(&add_days_iso(pb.typical_duration_days));
    draft.baseline[4].clone_from(&draft.due_on.text);
    draft.override_warning = false;
    draft.error = None;
    draft.changes = ExperimentChanges::default();
    draft.mode = ExpDialogMode::StartPlaybook(pb);
    draft.refresh_workspace_defaults(language);
}

pub fn stage_tone_color(stage: &str) -> rune::Color {
    match stage {
        "validierung" | "bauen" => crate::theme::minze(),
        "geparkt" => crate::theme::bernstein(),
        "verworfen" => crate::theme::glut(),
        "auswahl" => crate::theme::strom(),
        _ => crate::theme::text_2(),
    }
}

#[allow(dead_code)]
pub fn idea_stage_label(stage: &str) -> &'static str {
    stage_label(stage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Api;
    use crate::api::ideas::{IdeaListItem, find_similar};

    #[test]
    fn finds_similar_ideas_matching_web_rules() {
        let item = |num: u32, title: &str, votes: usize| IdeaListItem {
            id: format!("id-{num}"),
            num,
            title: title.into(),
            stage: "funke".into(),
            votes,
            ..Default::default()
        };
        let list = vec![
            item(1, "Glasur-Katalog für gebrannte Probefliesen", 4),
            item(2, "Probenkarte für den Chor", 2),
            item(3, "Glasur-Farbfächer für die Werkstatt", 1),
        ];
        assert_eq!(find_similar("Gla", &list).len(), 0); // 1 short word (<4 chars) -> none
        let hits = find_similar("Glasur", &list);
        assert_eq!(hits.iter().map(|i| i.num).collect::<Vec<_>>(), vec![1, 3]);
        let two = find_similar("Glasur Katalog Probefliesen", &list);
        assert_eq!(two[0].num, 1);
    }

    #[test]
    fn slugifies_german_umlauts() {
        assert_eq!(slugify_german("Atelier-Check für Größe & Spaß"), "atelier-check-fuer-groesse-spass");
    }

    fn mock_state_on_ideen() -> (State, Tx) {
        let mut state = State::new();
        let mut mock = crate::mock::Mock::new();
        state.model.data = mock.snapshot().ok();
        state.mock = Some(mock);
        let mut tx = Tx::default();
        state.show(Screen::Ideen, &mut tx);
        (state, tx)
    }

    #[test]
    fn built_in_experiment_sends_only_edited_text_and_previews_workspace_copy() {
        use crate::i18n::Lang;
        let (mut state, mut tx) = mock_state_on_ideen();
        state.open_idea(4, &mut tx);
        state.open_start_experiment(Some("markt-wettbewerbscheck".into()), &mut tx);
        let draft = state.ideas.start_exp.as_mut().unwrap();
        let ExpDialogMode::StartPlaybook(pb) = &draft.mode else { panic!("template preview") };
        assert_eq!(draft.hypothesis.text, messages::server_playbooks_markt_wettbewerbscheck_hypothesis_template_in(Lang::De));
        for start_now in [false, true] {
            let unchanged = draft.playbook_payload(pb, start_now);
            for field in ["hypothesis", "metric", "threshold"] {
                assert!(unchanged.get(field).is_none());
            }
        }

        // Even editing a field to the other language's stock wording is a supplied value.
        let edited = messages::server_playbooks_markt_wettbewerbscheck_metric_in(Lang::De);
        draft.metric.replace_text(edited);
        draft.changes.metric = true;
        draft.refresh_workspace_defaults(Lang::En);
        let ExpDialogMode::StartPlaybook(pb) = &draft.mode else { panic!("template preview") };
        assert_eq!(draft.hypothesis.text, messages::server_playbooks_markt_wettbewerbscheck_hypothesis_template_in(Lang::En));
        assert_eq!(draft.metric.text, edited);
        let changed = draft.playbook_payload(pb, true);
        assert!(changed.get("hypothesis").is_none());
        assert_eq!(changed["metric"], edited);
        assert!(changed.get("threshold").is_none());
        assert_eq!(pb.steps[0].title, messages::server_playbooks_markt_wettbewerbscheck_step1_title_in(Lang::En));
    }

    #[test]
    fn new_playbook_saves_workspace_defaults() {
        for (language, hypothesis, duration, title) in [
            ("de", "Mindestens X % von Y tun Z.", "7 Tage", "Erster Schritt"),
            ("en", "At least X% of Y do Z.", "7 days", "First step"),
        ] {
            let (mut state, mut tx) = mock_state_on_ideen();
            state.model.data.as_mut().unwrap().me.workspace_language = Some(language.into());
            let mut draft = PlaybookDraft::from_item(None, state.workspace_language());
            assert_eq!(draft.hypothesis_template.text, hypothesis);
            assert_eq!(draft.duration_label.text, duration);
            assert_eq!(draft.steps[0].title.text, title);
            draft.slug.text = "test-template".into();
            draft.name.text = "Test".into();
            draft.when_to_use.text = "When testing".into();
            draft.metric.text = "Clicks".into();
            draft.default_threshold.text = "10".into();
            state.ideas.playbook_dialog = Some(draft);
            state.submit_playbook(&mut tx);

            let saved = state.ideas.playbooks().iter().find(|p| p.slug == "test-template").unwrap();
            assert_eq!(saved.hypothesis_template, hypothesis);
            assert_eq!(saved.duration_label, duration);
            assert_eq!(saved.steps[0].title, title);
        }
    }

    #[test]
    fn detail_reload_preserves_dirty_fields_and_updates_clean_ones() {
        let (mut state, mut tx) = mock_state_on_ideen();
        state.open_idea(1, &mut tx);
        let mut bundle = state.ideas.current_detail().unwrap().clone();

        // User edits title and notes, leaves summary untouched.
        {
            let draft = state.ideas.detail_draft.as_mut().unwrap();
            draft.title.text = "Eigener Entwurf".into();
            draft.notes.text = "Noch ungespeicherte Notiz".into();
        }

        // Background 20s poll arrives with server changes across all fields.
        bundle.detail.title = "Server-Titel".into();
        bundle.detail.summary = Some("Aktualisierte Kurzbeschreibung".into());
        bundle.detail.notes_md = Some("Alte Server-Notiz".into());
        state.ideas_loaded(
            IdeasPage::Detail(1),
            Ok(Loaded::Ideas(IdeasLoaded::Detail(bundle.clone()))),
        );

        let draft = state.ideas.detail_draft.as_ref().unwrap();
        assert_eq!(draft.title.text, "Eigener Entwurf", "dirty title must not be overwritten");
        assert_eq!(draft.notes.text, "Noch ungespeicherte Notiz", "dirty notes must not be overwritten");
        assert_eq!(
            draft.summary.text, "Aktualisierte Kurzbeschreibung",
            "clean summary should accept reload"
        );

        // Stale detail response for a different idea is ignored.
        let mut other = bundle.clone();
        other.detail.num = 2;
        other.detail.title = "Fremde Idee".into();
        state.ideas_loaded(IdeasPage::Detail(2), Ok(Loaded::Ideas(IdeasLoaded::Detail(other))));
        assert_eq!(state.ideas.detail_draft.as_ref().unwrap().num, 1);
        assert_eq!(state.ideas.detail_draft.as_ref().unwrap().title.text, "Eigener Entwurf");

        // Save completes while user already kept typing -> newer text stays dirty across reload.
        state.ideas.detail_draft.as_mut().unwrap().title.text = "Noch neuer".into();
        state.idea_edited(
            IdeaAction::SaveHeader {
                num: 1,
                raw_title: "Eigener Entwurf".into(),
                saved_title: "Eigener Entwurf".into(),
                raw_summary: "Aktualisierte Kurzbeschreibung".into(),
                saved_summary: "Aktualisierte Kurzbeschreibung".into(),
            },
            None,
            None,
            false,
            &mut tx,
        );
        assert_eq!(state.ideas.detail_draft.as_ref().unwrap().title.text, "Noch neuer");

        // Save completes when text matches submitted value -> becomes clean and accepts next reload.
        state.idea_edited(
            IdeaAction::SaveHeader {
                num: 1,
                raw_title: "Noch neuer".into(),
                saved_title: "Noch neuer".into(),
                raw_summary: "Aktualisierte Kurzbeschreibung".into(),
                saved_summary: "Aktualisierte Kurzbeschreibung".into(),
            },
            None,
            None,
            false,
            &mut tx,
        );
        bundle.detail.title = "Nachfolge-Server-Titel".into();
        state.ideas_loaded(IdeasPage::Detail(1), Ok(Loaded::Ideas(IdeasLoaded::Detail(bundle))));
        assert_eq!(state.ideas.detail_draft.as_ref().unwrap().title.text, "Nachfolge-Server-Titel");
    }

    #[test]
    fn stale_write_completions_do_not_clobber_active_screen_or_newer_drafts() {
        let (mut state, mut tx) = mock_state_on_ideen();
        state.open_idea(1, &mut tx);
        let arch_draft = DraftId::default();
        state.ideas.archive_confirm = Some((arch_draft, 1, "Idee 1".into()));

        // User dismisses archive confirmation and switches to I-2 before I-1 archive returns.
        state.ideas.archive_confirm = None;
        state.open_idea(2, &mut tx);
        state.ideas.detail_draft.as_mut().unwrap().comment.text = "Neuer Kommentar auf I-2".into();

        state.idea_edited(
            IdeaAction::ArchiveIdea { draft: arch_draft, num: 1 },
            None,
            None,
            false,
            &mut tx,
        );
        assert_eq!(state.ideas.open, Some(2), "archiving I-1 must not close I-2");
        assert_eq!(
            state.ideas.detail_draft.as_ref().unwrap().comment.text,
            "Neuer Kommentar auf I-2"
        );

        // User submits a comment on I-2 and immediately types a second comment before reply arrives.
        state.ideas.detail_draft.as_mut().unwrap().comment.text = "Zweiter Text".into();
        state.idea_edited(
            IdeaAction::AddComment { num: 2, text: "Erster Text".into() },
            None,
            None,
            false,
            &mut tx,
        );
        assert_eq!(
            state.ideas.detail_draft.as_ref().unwrap().comment.text,
            "Zweiter Text",
            "comment completion must not clear text typed after submit"
        );

        // Error from a dismissed dialog's DraftId does not attach to a newly opened dialog.
        let old_dialog = DraftId::default();
        state.ideas.quick = Some(QuickIdeaDraft::default());
        assert!(!state.idea_edit_failed(
            &IdeaAction::QuickCreate {
                draft: old_dialog,
                open_after: false,
                title: "Alt".into(),
                summary: String::new(),
            },
            "Fehler von altem Dialog",
        ));
        assert!(state.ideas.quick.as_ref().unwrap().error.is_none());
    }

    #[test]
    fn playbook_copy_opens_editor_directly_from_response_payload() {
        let (mut state, mut tx) = mock_state_on_ideen();
        let copied = PlaybookItem {
            id: "pb-copy-99".into(),
            slug: "prototyp-48h-kopie-999".into(),
            name: "48h-Prototyp (Kopie)".into(),
            when_to_use: "Wenn Annahmen geprüft sind".into(),
            hypothesis_template: "Kunden klicken".into(),
            metric: "Klickrate".into(),
            default_threshold: ">= 20%".into(),
            typical_duration_days: 2,
            duration_label: "48 Stunden".into(),
            steps: vec![],
            notice: None,
            built_in: false,
            archived_at: None,
        };
        assert!(!state.ideas.playbooks().iter().any(|p| p.slug == copied.slug));

        state.idea_edited(
            IdeaAction::PlaybookCopy,
            Some(IdeaOutcome::CopiedPlaybook { playbook: Box::new(copied.clone()) }),
            None,
            false,
            &mut tx,
        );

        let dialog = state.ideas.playbook_dialog.as_ref().expect("copied playbook editor should open");
        assert_eq!(dialog.editing_slug.as_deref(), Some("prototyp-48h-kopie-999"));
        assert_eq!(dialog.name.text, "48h-Prototyp (Kopie)");
    }

    #[test]
    fn experiment_update_sends_the_assumption_selection_even_when_cleared() {
        let (mut state, mut tx) = mock_state_on_ideen();
        state.open_idea(1, &mut tx);
        let exp = state.ideas.current_detail().unwrap().detail.experiments
            .iter().find(|e| e.id == "exp-1").unwrap().clone();
        assert_eq!(exp.assumption_ids, vec!["ass-1".to_string()]);
        state.open_edit_experiment(&exp, &mut tx);
        state.ideas.start_exp.as_mut().unwrap().assumption_ids.clear();
        state.submit_experiment_dialog(false, &mut tx);
        assert!(state.ideas.start_exp.is_none(), "dialog closes after the save");
        let saved = state.ideas.current_detail().unwrap().detail.experiments
            .iter().find(|e| e.id == "exp-1").unwrap().assumption_ids.clone();
        assert!(saved.is_empty(), "a cleared checklist must reach the server, got {saved:?}");
    }

    #[test]
    fn prototype_draft_starts_only_through_the_warning_confirmation() {
        let (mut state, mut tx) = mock_state_on_ideen();
        state.open_idea(3, &mut tx);
        assert!(state.ideas.current_detail().unwrap().detail.prototype_warning);
        state.submit_idea(
            "experiment.create",
            json!({ "idea": 3, "playbook": "prototyp-48h" }),
            None,
            false,
            IdeaAction::Generic,
            &mut tx,
        );
        let draft = |state: &State| {
            state.ideas.current_detail().unwrap().detail.experiments.iter()
                .find(|e| e.playbook_slug.as_deref() == Some("prototyp-48h")).unwrap().clone()
        };
        let exp = draft(&state);
        assert_eq!(exp.state, "entwurf");

        // The server refuses a bare start; the button must not send one.
        state.start_draft_experiment(exp.id.clone(), exp.title.clone(), Some("prototyp-48h"), Some(true), &mut tx);
        assert!(state.ideas.start_draft_confirm.is_some(), "the warning is shown first");
        assert_eq!(draft(&state).state, "entwurf");

        state.confirm_start_draft_experiment(&mut tx);
        assert!(state.ideas.start_draft_confirm.is_none());
        assert!(state.error.is_none(), "{:?}", state.error);
        assert_eq!(draft(&state).state, "laeuft");

        // From the experiments list the idea's warning is not loaded: confirm as well.
        state.close_idea_dialogs(&mut tx);
        state.start_draft_experiment("exp-x".into(), "X".into(), Some("prototyp-48h"), None, &mut tx);
        assert!(state.ideas.start_draft_confirm.is_some());
    }

    #[test]
    fn idea_reads_coalesce_while_one_is_out() {
        let mut loads = IdeaLoads::default();
        let overview = IdeasPage::Overview;
        // An edit's completion and the snapshot after it ask in the same frame: one read.
        assert!(loads.request(&overview, 10.0));
        assert!(!loads.request(&overview, 10.0));
        assert!(!loads.finished(&overview), "nothing asked later, no second read");
        // Asked again in a later frame while out: one more read when the answer arrives.
        assert!(loads.request(&overview, 11.0));
        assert!(!loads.request(&overview, 12.0));
        assert!(!loads.request(&overview, 13.0));
        assert!(loads.finished(&overview));
        // Other pages are independent, and a read lost for 30 s is sent again.
        assert!(loads.request(&IdeasPage::Detail(1), 20.0));
        assert!(loads.request(&IdeasPage::Detail(2), 20.0));
        assert!(!loads.request(&IdeasPage::Detail(1), 49.0));
        assert!(loads.request(&IdeasPage::Detail(1), 51.0));
    }
}
