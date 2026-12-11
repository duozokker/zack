use crate::i18n::messages;
use crate::{
    Pick, Picker, Screen, State, Submitted,
    api::{Edit, Status, Task},
};
use rune::{TextEdit, Tx};

#[derive(Default)]
pub struct Shell {
    pub help: bool,
    pub compact: bool,
    navigate_until: Option<f64>,
    pub clock: f64,
}

impl Shell {
    pub fn cancel_navigation(&mut self) {
        self.navigate_until = None;
    }

    /// A G sequence was started and waits for its second key.
    pub fn navigating(&self) -> bool {
        self.navigate_until.is_some_and(|until| self.clock <= until)
    }
}

#[derive(Clone)]
pub enum TaskCommand {
    Status(Status),
    ApproveDraft,
    DiscardDraft,
    Assign,
    Priority,
    Project,
    Block,
    Open,
    /// Due tomorrow (the web’s due-tomorrow action).
    Tomorrow,
    /// The due-date picker.
    Due,
    /// Due on a day the palette's query named.
    DueOn(String),
    /// The plan picker: the day the task is on the list.
    Plan,
    /// To a person the palette's query named.
    AssignTo(String),
}

/// Tomorrow as `YYYY-MM-DD` in local time.
pub fn tomorrow() -> String {
    (chrono::Local::now().date_naive() + chrono::Duration::days(1)).format("%Y-%m-%d").to_string()
}

pub fn context_task(state: &State) -> Option<Task> {
    state
        .panel
        .as_ref()
        .map(|panel| panel.task.clone())
        .or_else(|| {
            if state.model.screen == Screen::Alle && state.model.board {
                state
                    .model
                    .tasks()
                    .into_iter()
                    .find(|task| Some(task.num) == state.lists.board_selected)
                    .cloned()
            } else {
                state.model.selected_task()
            }
        })
}

/// The palette's verbs for a task, as the web's (`CommandPalette.tsx`, "task-context"): a draft
/// is approved or rejected; every other task gets the same list whatever its status.
pub fn task_commands(task: &Task, panel_open: bool) -> Vec<(&'static str, TaskCommand)> {
    use TaskCommand as Command;
    let mut list = Vec::new();
    if task.status == Status::Draft {
        list.push((messages::desktop_shell_approve_draft(), Command::ApproveDraft));
        list.push((messages::desktop_shell_discard_draft(), Command::DiscardDraft));
    } else {
        list.push(if task.status == Status::Doing {
            (messages::desktop_shell_pause(), Command::Status(Status::Todo))
        } else {
            (messages::desktop_shell_start(), Command::Status(Status::Doing))
        });
        list.push((messages::desktop_shell_done(), Command::Status(Status::Done)));
        list.push((messages::desktop_shell_tomorrow(), Command::Tomorrow));
        list.push((messages::desktop_shell_set_due(), Command::Due));
        if crate::plan::plannable(task) {
            list.push((messages::desktop_shell_plan(), Command::Plan));
        }
        list.push((messages::desktop_shell_assign(), Command::Assign));
        list.push(if task.blocker.is_some() {
            (messages::desktop_shell_unblock(), Command::Block)
        } else {
            (messages::desktop_shell_block(), Command::Block)
        });
        list.push((messages::desktop_shell_backlog(), Command::Status(Status::Backlog)));
        list.push((messages::desktop_shell_move_project(), Command::Project));
        list.push((messages::desktop_shell_change_priority(), Command::Priority));
    }
    if !panel_open {
        list.push((messages::desktop_shell_details(), Command::Open));
    }
    list.push((messages::desktop_shell_trash(), Command::Status(Status::Trash)));
    list
}

impl State {
    pub fn toggle_rail(&mut self, _: &mut Tx) {
        self.shell.compact = !self.shell.compact;
    }

    pub fn open_help(&mut self, tx: &mut Tx) {
        self.palette = None;
        self.shell.help = true;
        tx.focus("help-close", true);
    }

    pub fn alle_view(&mut self, key: char, tx: &mut Tx) {
        self.model.graph = key == 'r';
        self.model.board = key == 'o';
        self.model.table = key == 'e';
        self.show(Screen::Alle, tx);
    }

    /// A G sequence: `g` starts it, the second key names a `nav.*` or `alle.*` row of the table.
    pub fn sequence_key(&mut self, key: char, tx: &mut Tx) -> bool {
        if self
            .shell
            .navigate_until
            .take()
            .is_some_and(|until| self.shell.clock <= until)
            && let Some(id) = crate::keys::sequence(self, tx, key)
        {
            if let Some(screen) = crate::keys::nav_screen(id) {
                if self.screen_visible(screen) {
                    self.show(screen, tx);
                    return true;
                }
            } else if let Some(view) = crate::keys::alle_view(id) {
                self.alle_view(view, tx);
                return true;
            }
        }
        if key == 'g' && !tx.key_repeat() {
            self.shell.navigate_until = Some(self.shell.clock + 1.0);
            return true;
        }
        false
    }

    pub fn run_task_command(&mut self, num: u32, action: TaskCommand, tx: &mut Tx) {
        let Some(task) = context_task(self).filter(|task| task.num == num) else {
            return;
        };
        let pick = match action {
            TaskCommand::Status(status) => return self.task_status(task, status, tx),
            TaskCommand::ApproveDraft => return self.task_status(task, Status::Todo, tx),
            TaskCommand::DiscardDraft => return self.task_status(task, Status::Done, tx),
            TaskCommand::Open => return self.open_task(num, tx),
            TaskCommand::Block if task.blocker.is_some() => {
                return self.submit(Edit::Unblock(task), Submitted::None, tx);
            }
            TaskCommand::Block => {
                self.open_task(num, tx);
                if let Some(panel) = &mut self.panel {
                    panel.activate_editor(crate::PanelEditor::Blocking);
                    panel.blocking = Some(TextEdit::default());
                }
                tx.focus("block-text", true);
                return;
            }
            TaskCommand::Tomorrow => {
                return self.submit(Edit::Update(task, crate::api::Field::Due(Some(tomorrow()))), Submitted::None, tx);
            }
            TaskCommand::DueOn(day) => {
                return self.submit(Edit::Update(task, crate::api::Field::Due(Some(day))), Submitted::None, tx);
            }
            TaskCommand::AssignTo(handle) => return self.submit(Edit::Assign(task, Some(handle)), Submitted::None, tx),
            TaskCommand::Due => Pick::Due(task),
            TaskCommand::Plan => Pick::Plan(task),
            TaskCommand::Assign => Pick::Assign(task),
            TaskCommand::Priority => Pick::Priority(task),
            TaskCommand::Project => Pick::Project(task),
        };
        self.picker = Some(Picker { pick, selected: 0 });
    }
}
