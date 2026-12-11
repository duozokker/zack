//! Day planning ("Für Tag einplanen", `todo.plan`) and dates typed in plain words
//! (`time.parse`), as on the web: the plan picker offers the same days, and a date field takes
//! "übermorgen" or "nächsten Dienstag" as well as 2026-12-18.
use crate::i18n::messages;
use crate::{
    Pick, Picker, State, Submitted,
    api::{self, DateMatch, DateTarget, Edit, Page, Status, Task},
    composer::Field,
    task_detail::{Editor, Revision, Write},
};
use chrono::{Datelike, Days, NaiveDate};
use rune::{TextEdit, Tx};
use serde_json::json;

/// How much of a date field `time.parse` reads.
pub const DATE_WORDS: usize = 400;
/// What the date fields say they take.
pub fn date_hint() -> &'static str {
    messages::desktop_capture_date_hint()
}

/// Whether a task can be planned for a day: not a draft, not in review, not closed.
pub fn plannable(task: &Task) -> bool {
    !matches!(task.status, Status::Draft | Status::Review | Status::Done | Status::Trash)
}

/// The web's plan picker: today, tomorrow, Friday, next Monday (each once), no day.
pub fn options() -> Vec<(String, Option<String>)> {
    let today = crate::views::today_date();
    let weekday = today.weekday().num_days_from_monday();
    let monday = today + Days::new(u64::from(7 - weekday));
    let until_friday = (11 - weekday) % 7;
    let friday = today + Days::new(u64::from(if until_friday == 0 { 7 } else { until_friday }));
    let mut seen = Vec::new();
    let mut list: Vec<(String, Option<String>)> = [
        (messages::dates_today(), today),
        (messages::dates_tomorrow(), today + Days::new(1)),
        (messages::desktop_capture_friday(), friday),
        (messages::capture_next_monday(), monday),
    ]
    .into_iter()
    .filter(|(_, date)| if seen.contains(date) { false } else { seen.push(*date); true })
    .map(|(caption, date)| (caption.to_string(), Some(date.to_string())))
    .collect();
    list.push((messages::capture_unscheduled().into(), None));
    list.push((messages::capture_date().into(), Some("__custom".into())));
    list
}

/// The web's one-click entry in the task menu: Friday from Monday to Thursday, otherwise Monday.
pub fn quick(today: NaiveDate) -> (&'static str, String) {
    let day = today.weekday().num_days_from_monday();
    if day <= 3 {
        (messages::desktop_capture_plan_friday(), (today + Days::new(u64::from(4 - day))).to_string())
    } else {
        (messages::desktop_capture_plan_monday(), (today + Days::new(u64::from(7 - day))).to_string())
    }
}

impl State {
    pub fn open_plan_picker(&mut self, task: Task) {
        if plannable(&task) {
            self.picker = Some(Picker { pick: Pick::Plan(task), selected: 0 });
        }
    }

    pub fn plan_task(&mut self, task: Task, on: Option<String>, tx: &mut Tx) {
        if plannable(&task) {
            self.submit(Edit::Plan(task, on), Submitted::None, tx);
        }
    }

    /// "Datum eingeben …" in the plan picker: the panel's date field, for the planned day.
    pub fn plan_custom(&mut self, task: Task, targets: Vec<u32>, tx: &mut Tx) {
        if self.panel.as_ref().is_none_or(|panel| panel.task.num != task.num) {
            self.open_task(task.num, tx);
        }
        if let Some(panel) = &mut self.panel {
            let mut field = TextEdit::default();
            field.replace_text(task.planned_on.as_deref().unwrap_or_default());
            // Selected, so typed words replace the day instead of trailing it.
            field.set_selection(0, field.text.len());
            panel.activate_editor(crate::PanelEditor::Due);
            panel.extra.due = Some(Editor::new(field));
            panel.extra.due_plan = true;
            panel.extra.plan_targets = targets;
            tx.focus("panel-due-input", true);
        }
    }

    /// A date field's text: a date as is, otherwise words for the server to read.
    pub fn date_field(&mut self, target: DateTarget, text: &str, tx: &mut Tx) {
        let text = text.trim();
        if text.is_empty() {
            return self.apply_date(target, None, tx);
        }
        if let Ok(date) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
            return self.apply_date(target, Some(date.to_string()), tx);
        }
        let page = Page::DateWords(target, text.to_string());
        if let Some(mock) = &mut self.mock {
            let result = api::Api::load(mock, &page);
            self.date_words(target, text.to_string(), result, tx);
        } else if let Some(worker) = &self.worker {
            worker.send(crate::live::Request::Load(page));
        }
    }

    /// The server's reading came back; it applies only while the field still holds the words.
    pub fn date_words(&mut self, target: DateTarget, text: String, result: api::Result<api::Loaded>, tx: &mut Tx) {
        let current = match target {
            DateTarget::Compose => self.compose.custom_due.then(|| self.compose.due.text.trim().to_string()),
            DateTarget::Due(num) | DateTarget::Plan(num) => self.panel.as_ref()
                .filter(|panel| panel.task.num == num && panel.extra.due_plan == matches!(target, DateTarget::Plan(_)))
                .and_then(|panel| panel.extra.due.as_ref()).map(|field| field.value.text.trim().to_string()),
        };
        if current.as_deref() != Some(text.as_str()) {
            return;
        }
        match result {
            Ok(api::Loaded::DateWords(Some(DateMatch { date: Some(date), .. }))) => self.apply_date(target, Some(date), tx),
            Ok(_) => self.error = Some(messages::desktop_capture_date_not_recognised(date_hint(), &text)),
            Err(error) => self.error = Some(error.one_line()),
        }
    }

    fn apply_date(&mut self, target: DateTarget, date: Option<String>, tx: &mut Tx) {
        match target {
            DateTarget::Compose => self.choose_compose_field(Field::Due, date, tx),
            DateTarget::Due(num) | DateTarget::Plan(num) => {
                let Some(panel) = self.panel.as_ref().filter(|panel| panel.task.num == num) else { return };
                let Some(field) = &panel.extra.due else { return };
                let revision = Revision::Due(field.id(), field.value.text.clone());
                let edit = if panel.extra.due_plan {
                    if !panel.extra.plan_targets.is_empty() {
                        let edit = self.selection_edit(&panel.extra.plan_targets, Edit::Plan(panel.task.clone(), date));
                        self.submit(edit, Submitted::PanelEdit(num, revision), tx);
                        return;
                    }
                    if !plannable(&panel.task) {
                        self.error = Some(messages::desktop_capture_cannot_plan().into());
                        return;
                    }
                    Edit::Plan(panel.task.clone(), date)
                } else {
                    Edit::Panel(Write::Update(num, json!({ "dueOn": date })))
                };
                self.submit(edit, Submitted::PanelEdit(num, revision), tx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_picker_offers_each_day_once_then_no_day_and_a_typed_date() {
        let list = options();
        let days: Vec<_> = list.iter().filter_map(|(_, date)| date.clone()).filter(|d| d != "__custom").collect();
        let mut unique = days.clone();
        unique.dedup();
        assert_eq!(days, unique);
        assert_eq!(list[0].0, "Heute");
        assert_eq!(list[list.len() - 2], ("Kein Tag (Backlog)".to_string(), None));
        assert_eq!(list.last().unwrap().1.as_deref(), Some("__custom"));
    }

    #[test]
    fn the_palette_offers_planning_where_the_web_does() {
        use crate::shell::{TaskCommand, task_commands};
        let mut task = Task { num: 7, status: Status::Todo, ..Task::default() };
        let plans = |task: &Task| task_commands(task, false).iter().any(|(label, c)| *label == "Für Tag einplanen …" && matches!(c, TaskCommand::Plan));
        assert!(plans(&task));
        for status in [Status::Draft, Status::Done, Status::Trash] {
            task.status = status;
            assert!(!plans(&task), "{status:?}");
        }
    }

    #[test]
    fn the_quick_entry_plans_friday_in_the_week_and_monday_from_friday_on() {
        let thursday = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        assert_eq!(quick(thursday), ("Für Freitag einplanen", "2026-12-11".into()));
        let friday = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        assert_eq!(quick(friday), ("Für Montag einplanen", "2026-12-14".into()));
        let sunday = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
        assert_eq!(quick(sunday), ("Für Montag einplanen", "2026-12-14".into()));
    }

    #[test]
    fn planning_by_words_writes_the_day_the_server_read_and_undo_names_it() {
        use crate::{api::Api, mock::Mock};
        let mut state = State::new();
        let mut mock = Mock::new();
        state.model.data = mock.snapshot().ok();
        state.mock = Some(mock);
        let mut tx = Tx::default();
        let task = state.model.data.as_ref().unwrap().tasks.iter().find(|t| t.status == Status::Todo).unwrap().clone();
        state.plan_custom(task.clone(), Vec::new(), &mut tx);
        state.panel.as_mut().unwrap().extra.due.as_mut().unwrap().value.replace_text("übermorgen");
        state.date_field(DateTarget::Plan(task.num), "übermorgen", &mut tx);
        let planned = state.model.data.as_ref().unwrap().tasks.iter().find(|t| t.num == task.num).unwrap();
        let expected = crate::views::today_date() + Days::new(2);
        assert_eq!(planned.planned_on.as_deref(), Some(expected.to_string().as_str()));
        assert!(state.panel.as_ref().unwrap().extra.due.is_none(), "the field closes once the day is set");
        // Words nobody can read leave the field and say so.
        state.plan_custom(task.clone(), Vec::new(), &mut tx);
        state.panel.as_mut().unwrap().extra.due.as_mut().unwrap().value.replace_text("irgendwann");
        state.date_field(DateTarget::Plan(task.num), "irgendwann", &mut tx);
        assert!(state.error.as_deref().is_some_and(|e| e.starts_with("Kein Datum erkannt")));
        assert!(state.panel.as_ref().unwrap().extra.due.is_some());
    }
}
