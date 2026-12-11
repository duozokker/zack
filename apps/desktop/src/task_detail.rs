use crate::i18n::messages;
use crate::{
    DraftId, State, Submitted,
    api::{self, Edit, HistoryEvent, Page, Task, TaskHit},
};
use rune::{TextEdit, Tx, WakeKey};
use serde::Deserialize;
use serde_json::{Value, json};

const RUN_WAKE: WakeKey = WakeKey::new(5);

pub(crate) fn stand_fields() -> [(&'static str, &'static str, &'static str); 5] {
    [
    ("goal", messages::desktop_task_detail_goal(), messages::desktop_task_detail_goal_prompt()),
    ("done", messages::labels_status_done(), messages::desktop_task_detail_done_prompt()),
    ("next", messages::desktop_task_detail_next_step(), messages::desktop_task_detail_next_step_prompt()),
    ("where", messages::desktop_task_detail_location(), messages::desktop_task_detail_location_prompt()),
    ("open", messages::desktop_task_detail_open_questions(), messages::desktop_task_detail_open_questions_prompt()),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextField {
    Title,
    Body,
}

impl TextField {
    pub fn key(self) -> &'static str {
        match self {
            Self::Title => "task-title-input",
            Self::Body => "task-body-input",
        }
    }
}

impl TextField {
    fn read(self, task: &Task) -> &str {
        match self {
            Self::Title => &task.title,
            Self::Body => task.body.as_deref().unwrap_or_default(),
        }
    }
}

pub struct Inline {
    original: String,
    pub(crate) id: DraftId,
    pub field: TextField,
    pub value: TextEdit,
    pub error: Option<String>,
}

impl Inline {
    pub fn dirty(&self) -> bool {
        self.value.text != self.original
    }
}

#[derive(Default)]
pub struct Extra {
    pub inline: Option<Inline>,
    pub menu: bool,
    pub answers: Option<Editor<Vec<TextEdit>>>,
    pub stand: Option<Editor<[TextEdit; 5]>>,
    pub due: Option<Editor<TextEdit>>,
    /// The date field sets the planned day (`todo.plan`), not the due date.
    pub due_plan: bool,
    pub plan_targets: Vec<u32>,
    pub link: Option<LinkSearch>,
    pub author: Option<String>,
    pub history: Option<api::Result<Vec<HistoryEvent>>>,
    pub runs: Option<api::Result<Vec<Run>>>,
    pub detail_error: Option<String>,
    /// The run whose retained output is open, and that output once loaded.
    pub run_output: Option<(String, Option<api::Result<String>>)>,
    /// The answer being typed for a run that waits for one.
    pub run_answer: Option<(String, TextEdit)>,
    /// The machine and harness choice for "Soll es ein Agent lösen?".
    pub picking: bool,
}

pub struct Editor<T> {
    id: DraftId,
    pub value: T,
}

impl<T> Editor<T> {
    pub fn new(value: T) -> Self {
        Self {
            id: DraftId::default(),
            value,
        }
    }

    pub(crate) fn id(&self) -> DraftId {
        self.id
    }
}

pub(crate) enum Revision {
    Inline {
        id: DraftId,
        text: String,
        saved: String,
    },
    Answers(DraftId, Vec<String>),
    Stand(DraftId),
    Due(DraftId, String),
    Link(DraftId, String, bool),
}

impl Revision {
    fn finish(self, panel: &mut crate::Panel, suggested: bool) {
        let extra = &mut panel.extra;
        match self {
            Self::Inline { id, text, saved } => {
                if let Some(draft) = extra.inline.as_mut().filter(|draft| draft.id == id) {
                    if draft.value.text == text {
                        extra.inline = None;
                    } else if !suggested {
                        // The detail refresh can arrive after this acknowledgment.
                        if draft.field.read(&panel.task) == draft.original {
                            match draft.field {
                                TextField::Title => panel.task.title.clone_from(&saved),
                                TextField::Body => {
                                    panel.task.body = (!saved.is_empty()).then(|| saved.clone());
                                }
                            }
                        }
                        draft.original = saved;
                    }
                }
            }
            Self::Stand(id) => {
                if extra.stand.take_if(|draft| draft.id == id).is_some() {
                    extra.detail_error = None;
                }
            }
            Self::Answers(id, text) => {
                extra.answers.take_if(|draft| {
                    draft.id == id && draft.value.iter().map(|field| &field.text).eq(&text)
                });
            }
            Self::Due(id, text) => {
                extra
                    .due
                    .take_if(|draft| draft.id == id && draft.value.text == text);
            }
            Self::Link(id, query, blocks) => {
                extra.link.take_if(|draft| {
                    draft.id == id && draft.input.text == query && draft.blocks == blocks
                });
            }
        }
    }
}

#[derive(Default)]
pub struct LinkSearch {
    id: DraftId,
    pub input: TextEdit,
    pub query: String,
    pub results: Vec<TaskHit>,
    pub error: Option<String>,
    pub blocks: bool,
}

#[derive(Clone, Debug)]
pub enum Write {
    Update(u32, Value),
    Stand(u32, [String; 5]),
    Link {
        task: u32,
        other: u32,
        kind: String,
        remove: bool,
    },
    CancelRun(String),
    Revert(String),
    /// `worker.assign`: the default, or a chosen machine and harness.
    Assign { task: u32, selection: Option<Value> },
    /// `run.resume` with the person's answer.
    Resume { id: String, answer: String },
    /// `run.acknowledge`: the person checked what an uncertain run left.
    Acknowledge { task: u32, run: String },
}

impl Write {
    pub fn payload(self) -> (&'static str, Value) {
        match self {
            Self::Stand(num, [goal, done, next, where_, open]) => (
                "task.stand",
                json!({ "id": num, "goal": goal, "done": done, "next": next, "where": where_, "open": open }),
            ),
            Self::Update(num, mut patch) => {
                patch["id"] = json!(num);
                ("task.update", patch)
            }
            Self::Link {
                task,
                other,
                kind,
                remove,
            } => (
                if remove { "task.unlink" } else { "task.link" },
                json!({ "id": task, "to": other, "kind": kind }),
            ),
            Self::CancelRun(id) => ("run.cancel", json!({ "id": id })),
            Self::Assign { task, selection } => (
                "worker.assign",
                match selection {
                    Some(selection) => json!({ "task": task, "selection": selection }),
                    None => json!({ "task": task }),
                },
            ),
            Self::Resume { id, answer } => ("run.resume", json!({ "id": id, "answer": answer })),
            Self::Acknowledge { task, run } => {
                ("run.acknowledge", json!({ "task": task, "uncertainRunId": run }))
            }
            Self::Revert(id) => ("history.revert", json!({ "id": id })),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    pub task: u32,
    pub title: String,
    pub handle: String,
    pub executor: String,
    pub state: String,
    pub active: bool,
    pub started_at: String,
    pub cancel_requested_at: Option<String>,
    pub evidence: Option<String>,
    pub url: Option<String>,
    #[serde(default)]
    pub awaiting_answer: bool,
    #[serde(default)]
    pub has_output: bool,
    #[serde(default)]
    pub final_message: Option<String>,
    #[serde(default)]
    pub machine: Option<String>,
}

impl State {
    pub fn edit_inline(&mut self, field: TextField, tx: &mut Tx) {
        let Some(panel) = &mut self.panel else { return };
        if self.pending.is_some() {
            return;
        }
        let current = field.read(&panel.task);
        let mut value = TextEdit::default();
        value.replace_text(current);
        panel.extra.inline = Some(Inline {
            original: current.to_owned(),
            id: DraftId::default(),
            field,
            value,
            error: None,
        });
        panel.activate_editor(crate::PanelEditor::Inline);
        tx.focus(field.key(), true);
    }

    pub fn save_inline(&mut self, tx: &mut Tx) {
        let Some(panel) = &mut self.panel else { return };
        let Some(inline) = &mut panel.extra.inline else {
            return;
        };
        if self.pending.is_some() {
            return;
        }
        if inline.value.text == inline.original {
            panel.extra.inline = None;
            return;
        }
        let saved = match inline.field {
            TextField::Title => inline.value.text.split_whitespace().collect::<Vec<_>>().join(" "),
            TextField::Body => inline.value.text.trim().to_owned(),
        };
        let current = inline.field.read(&panel.task);
        if inline.field == TextField::Title && saved.is_empty() {
            inline.error = Some(messages::desktop_asse_task_title_required().into());
            return;
        }
        if saved == current {
            panel.extra.inline = None;
            return;
        }
        if current != inline.original {
            inline.error = Some(
                messages::desktop_task_detail_conflict().into(),
            );
            return;
        }
        let patch = match inline.field {
            TextField::Title => json!({ "title": saved }),
            TextField::Body => json!({ "body": (!saved.is_empty()).then_some(&saved) }),
        };
        let num = panel.task.num;
        inline.error = None;
        let revision = Revision::Inline {
            id: inline.id,
            text: inline.value.text.clone(),
            saved,
        };
        self.submit(
            Edit::Panel(Write::Update(num, patch)),
            Submitted::PanelEdit(num, revision),
            tx,
        );
    }

    pub fn panel_date(&mut self, tx: &mut Tx) {
        let Some(panel) = &self.panel else { return };
        let Some(field) = &panel.extra.due else {
            return;
        };
        let num = panel.task.num;
        let target = if panel.extra.due_plan { api::DateTarget::Plan(num) } else { api::DateTarget::Due(num) };
        let text = field.value.text.clone();
        self.date_field(target, &text, tx);
    }

    pub fn panel_answers(&mut self, tx: &mut Tx) {
        let Some(panel) = &self.panel else { return };
        let Some(fields) = &panel.extra.answers else {
            return;
        };
        let choices: Vec<_> = fields
            .value
            .iter()
            .map(|field| field.text.trim())
            .filter(|choice| !choice.is_empty())
            .collect();
        if choices.len() == 1 {
            self.error = Some(messages::desktop_task_detail_answers_minimum().into());
            return;
        }
        let num = panel.task.num;
        let options = (!choices.is_empty()).then_some(choices);
        self.submit(
            Edit::Panel(Write::Update(num, json!({ "options": options }))),
            Submitted::PanelEdit(
                num,
                Revision::Answers(
                    fields.id,
                    fields
                        .value
                        .iter()
                        .map(|field| field.text.clone())
                        .collect(),
                ),
            ),
            tx,
        );
    }

    pub fn link_task(&mut self, other: u32, tx: &mut Tx) {
        let Some(panel) = &self.panel else { return };
        let Some(search) = &panel.extra.link else {
            return;
        };
        let num = panel.task.num;
        let kind = if search.blocks { "blocks" } else { "relates" };
        self.submit(
            Edit::Panel(Write::Link {
                task: num,
                other,
                kind: kind.into(),
                remove: false,
            }),
            Submitted::PanelEdit(
                num,
                Revision::Link(search.id, search.input.text.clone(), search.blocks),
            ),
            tx,
        );
    }

    pub fn poll_task_detail(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        if let Some(panel) = &mut self.panel {
            let num = panel.task.num;
            if let Some(search) = &mut panel.extra.link {
                let query = search.input.text.trim();
                if query != search.query {
                    search.query = query.into();
                    search.results.clear();
                    search.error = None;
                    if !query.is_empty() {
                        let page = Page::LinkSearch(num, search.query.clone());
                        self.load(page);
                    }
                    changed = true;
                }
            }
        }
        let target = self
            .panel
            .as_ref()
            .map(|panel| Some(panel.task.num))
            .or_else(|| self.model.data.is_some().then_some(None));
        if let Some(task) = target.filter(|_| self.area_on("runner")) {
            if clock >= self.next_runs || Some(task) != self.run_target {
                self.next_runs = clock + 30.0;
                self.run_target = Some(task);
                self.load(Page::Runs(task));
                if task.is_some() {
                    // The dispatch in the panel needs the machines and the default.
                    self.load(Page::Agents(api::agents::AgentsPage::Workers));
                    self.load(Page::Agents(api::agents::AgentsPage::Defaults));
                    if let Some(id) = self.panel.as_ref().and_then(|p| p.extra.run_output.as_ref()).map(|(id, _)| id.clone()) {
                        self.load(Page::Agents(api::agents::AgentsPage::RunOutput(id)));
                    }
                }
                changed = true;
            }
            tx.wake_at_key(RUN_WAKE, self.next_runs);
        } else {
            self.run_target = None;
        }
        changed
    }

    pub fn refresh_task_log(&mut self) {
        if let Some(num) = self.inbox_ui.linked_handoff().filter(|r| r.has_link_details()).and_then(|r| r.task) {
            self.load_inbox_detail(Task { num, ..Default::default() });
            if self.inbox_ui.linked_history.is_some() {
                self.load(Page::TaskHistory(num));
            }
        }
        if let Some((num, history)) = self
            .panel
            .as_ref()
            .map(|panel| (panel.task.num, panel.extra.history.is_some()))
        {
            if history {
                self.load(Page::TaskHistory(num));
            }
        }
    }

    pub fn finish_panel_write(&mut self, submitted: Submitted, suggested: bool) {
        match submitted {
            Submitted::PanelEdit(num, revision) => {
                if let Some(panel) = self.panel.as_mut().filter(|panel| panel.task.num == num) {
                    revision.finish(panel, suggested);
                }
                if suggested {
                    self.notice(messages::desktop_task_detail_change_suggested(), false);
                }
            }
            Submitted::PanelRun => {
                self.run_target = None;
                self.next_runs = 0.0;
            }
            Submitted::PanelRevert(id) => {
                self.forget_reverted_event(&id);
                self.notice(messages::desktop_task_detail_undone(), false);
            }
            _ => {}
        }
        self.refresh_task_log();
    }

    pub fn pick_panel_field(&mut self, task: Task, key: &str, value: Option<String>, tx: &mut Tx) {
        if key == "dueOn" && value.as_deref() == Some("__custom") {
            if let Some(panel) = &mut self.panel {
                let mut field = TextEdit::default();
                field.replace_text(task.due_on.as_deref().unwrap_or_default());
                // Selected, so typed words replace the day instead of trailing it.
                field.set_selection(0, field.text.len());
                panel.activate_editor(crate::PanelEditor::Due);
                panel.extra.due = Some(Editor::new(field));
                panel.extra.due_plan = false;
                tx.focus("panel-due-input", true);
            }
            return;
        }
        self.submit(
            Edit::Panel(Write::Update(task.num, json!({ (key): value }))),
            Submitted::None,
            tx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{api::Api, mock::Mock};

    #[test]
    fn inline_refresh_does_not_overwrite_newer_text() {
        let mut state = State::new();
        let mut mock = Mock::new();
        state.model.data = mock.snapshot().ok();
        state.mock = Some(mock);
        let mut tx = Tx::default();
        for field in [TextField::Title, TextField::Body] {
            for changed in [false, true] {
                state.open_task(42, &mut tx);
                state.edit_inline(field, &mut tx);
                let panel = state.panel.as_mut().unwrap();
                if changed {
                    panel.extra.inline.as_mut().unwrap().value.text = "My edits".into();
                }
                let id = panel.task.id.clone();
                let mut refreshed = panel.task.clone();
                refreshed.title = "Newer title".into();
                refreshed.body = Some("Newer body".into());
                state.receive_detail(&id, Ok((refreshed, vec![])));

                state.save_inline(&mut tx);

                let panel = state.panel.as_ref().unwrap();
                assert_eq!(panel.task.title, "Newer title");
                assert_eq!(panel.task.body.as_deref(), Some("Newer body"));
                if changed {
                    let draft = panel.extra.inline.as_ref().unwrap();
                    assert_eq!(draft.value.text, "My edits");
                    assert!(draft.error.is_some());
                } else {
                    assert!(panel.extra.inline.is_none());
                }
            }
        }
    }
}
