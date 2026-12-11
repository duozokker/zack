use crate::i18n::messages;
use crate::{
    State, Submitted,
    api::{self, Edit, Page, Snapshot, Status, Task},
};
use rune::{KeyEvent, TextEdit, Tx};
use std::cmp::Ordering;

pub const BOARD: [Status; 4] = [Status::Backlog, Status::Todo, Status::Doing, Status::Review];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Number,
    Title,
    Status,
    Person,
    Project,
    Weight,
    Priority,
    Due,
    Updated,
}

impl Column {
    pub fn label(self) -> &'static str {
        match self {
            Self::Number => messages::desktop_lists_id(),
            Self::Title => messages::errors_field_timeline_title(),
            Self::Status => messages::desktop_lists_status(),
            Self::Person => messages::labels_field_assignee(),
            Self::Project => messages::labels_field_project(),
            Self::Weight => messages::labels_field_weight(),
            Self::Priority => messages::labels_field_priority(),
            Self::Due => messages::labels_field_due(),
            Self::Updated => messages::desktop_lists_changed(),
        }
    }

    pub fn value(self, data: &Snapshot, task: &Task) -> String {
        match self {
            Self::Number => task.reference(),
            Self::Title => task.title.clone(),
            Self::Status => task.status.label().into(),
            Self::Person => data
                .actor(task.assignee_id.as_deref(), task.assignee.as_deref())
                .map_or_else(String::new, |actor| actor.display().into()),
            Self::Project => data
                .project(task)
                .map_or_else(String::new, |project| project.name.clone()),
            Self::Weight => api::weight_label(task.weight.as_deref()).into(),
            Self::Priority => task.priority.label().into(),
            Self::Due => task
                .due_on
                .as_deref()
                .and_then(crate::views::due_label)
                .map_or_else(String::new, |(label, _)| label),
            Self::Updated => crate::views::ago(task.updated_at.as_deref()).unwrap_or_default(),
        }
    }

    fn rank(self, data: &Snapshot, task: &Task) -> Option<String> {
        Some(match self {
            Self::Number => format!("{:010}", task.num),
            Self::Status => match task.status {
                Status::Doing => "0",
                Status::Review => "1",
                Status::Todo => "2",
                Status::Backlog => "3",
                Status::Draft => "4",
                Status::Done => "5",
                Status::Trash => "6",
                Status::Unknown => "7",
            }
            .into(),
            Self::Priority => match task.priority {
                api::Priority::High => "0",
                api::Priority::Mid => "1",
                api::Priority::Low => "2",
                api::Priority::Unknown => "3",
            }
            .into(),
            Self::Weight => match task.weight.as_deref() {
                Some("big") => "0",
                Some("hard") => "1",
                _ => "2",
            }
            .into(),
            Self::Due => task.due_on.clone()?,
            Self::Updated => task.updated_at.clone()?,
            _ => self.value(data, task).to_lowercase(),
        })
        .filter(|value| !value.is_empty())
    }
}

pub fn compare(
    data: &Snapshot,
    a: &Task,
    b: &Task,
    (column, descending): (Column, bool),
) -> Ordering {
    let order = match (column.rank(data, a), column.rank(data, b)) {
        (Some(a), Some(b)) if descending => b.cmp(&a),
        (Some(a), Some(b)) => a.cmp(&b),
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        _ => Ordering::Equal,
    };
    order.then_with(|| a.num.cmp(&b.num))
}

#[derive(Default)]
pub struct Lists {
    pub team_owner: Option<String>,
    pub trash_focused: bool,
    pub selection: crate::task_selection::Selection,
    pub trash_open: bool,
    pub trash: Option<api::Result<Vec<Task>>>,
    pub restore: Option<(Task, TextEdit)>,
    pub board_selected: Option<u32>,
}

impl State {
    pub fn toggle_trash(&mut self, _: &mut Tx) {
        self.lists.trash_open = !self.lists.trash_open;
        self.lists.trash_focused = self.lists.trash_open;
        self.lists.selection = Default::default();
        if self.lists.trash_open {
            self.load(Page::Trash);
        } else {
            self.lists.restore = None;
        }
    }

    pub fn refresh_list_data(&mut self) {
        if self.model.screen == crate::Screen::Backlog && self.lists.trash_open {
            self.load(Page::Trash);
        }
        if self.model.screen == crate::Screen::Alle
            && !self.model.board
            && (self.model.filter.show_done || self.model.filter.status == Some(Status::Done))
        {
            self.load(Page::DoneTasks);
        }
    }

    pub fn restore_task(&mut self, tx: &mut Tx) {
        let Some((task, reason)) = &self.lists.restore else {
            return;
        };
        let reason = reason.text.trim();
        if reason.chars().count() < 3 {
            self.error = Some(messages::desktop_lists_restore_reason_length().into());
            return;
        }
        self.submit(
            Edit::Restore(task.clone(), reason.into(), Status::Backlog),
            Submitted::Restored,
            tx,
        );
    }

    pub fn extend_task(&mut self, task: Task, tx: &mut Tx) {
        if task.due_on.is_none() {
            self.submit(Edit::Extend(task), Submitted::None, tx);
        }
    }

    pub fn board_move(&mut self, num: u32, status: Status, tx: &mut Tx) {
        let ids = crate::views::task_drag::capture(self, num);
        crate::views::task_drag::land(self, ids, &crate::views::task_drag::Target::Status(status), true, tx);
    }

    /// The web's "Papierkorb": the Backlog with its trash open.
    pub fn show_trash(&mut self, tx: &mut Tx) {
        self.show(crate::Screen::Backlog, tx);
        if !self.lists.trash_open {
            self.toggle_trash(tx);
        }
        tx.scroll_into_view("trash-section");
    }

    pub fn board_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        use crate::keys::hit;
        let left = hit(self, event, tx, "list.left") || hit(self, event, tx, "task.moveLeft");
        let right = hit(self, event, tx, "list.right") || hit(self, event, tx, "task.moveRight");
        let delta = if left || hit(self, event, tx, "list.up") {
            -1
        } else if right || hit(self, event, tx, "list.down") {
            1
        } else {
            0
        };
        let tasks = self.model.tasks();
        let columns = BOARD.map(|status| {
            tasks
                .iter()
                .copied()
                .filter(|task| task.status == status)
                .collect::<Vec<_>>()
        });
        let current = self.lists.board_selected.and_then(|selected| {
            columns.iter().enumerate().find_map(|(column, cards)| {
                cards
                    .iter()
                    .position(|task| task.num == selected)
                    .map(|row| (column, row))
            })
        });
        if delta != 0 {
            let horizontal = left || right;
            let moving = hit(self, event, tx, "task.moveLeft") || hit(self, event, tx, "task.moveRight");
            if let Some((column, row)) = current {
                if horizontal {
                    if moving {
                        if let Some(next) = column
                            .checked_add_signed(delta)
                            .and_then(|next| BOARD.get(next))
                        {
                            let num = columns[column][row].num;
                            self.board_move(num, *next, tx);
                        }
                    } else {
                        let mut next = column;
                        while let Some(candidate) = next
                            .checked_add_signed(delta)
                            .filter(|n| *n < columns.len())
                        {
                            next = candidate;
                            if !columns[next].is_empty() {
                                Self::select_board(
                                    &mut self.lists,
                                    columns[next][row.min(columns[next].len() - 1)],
                                    tx,
                                );
                                break;
                            }
                        }
                    }
                } else {
                    Self::select_board(
                        &mut self.lists,
                        columns[column][row
                            .saturating_add_signed(delta)
                            .min(columns[column].len() - 1)],
                        tx,
                    );
                }
            } else if let Some(first) = columns.iter().find_map(|cards| cards.first()) {
                Self::select_board(&mut self.lists, first, tx);
            }
            return true;
        }
        let Some((column, row)) = current else {
            return false;
        };
        let task = columns[column][row].clone();
        if hit(self, event, tx, "list.open") && tx.focused().is_none_or(|key| key == "zack") {
            self.open_panel(task, tx);
            return true;
        }
        if hit(self, event, tx, "task.done") {
            self.task_status(task, Status::Done, tx);
            return true;
        }
        self.task_picker_key(event, &task, tx)
    }

    fn select_board(lists: &mut Lists, task: &Task, tx: &mut Tx) {
        lists.board_selected = Some(task.num);
        let key = format!("board-{}", task.id);
        tx.scroll_into_view(key.clone());
        tx.focus_when_shown(key, true);
    }

    pub fn task_picker_key(&mut self, event: &KeyEvent, task: &Task, tx: &Tx) -> bool {
        use crate::{Pick, Picker, keys::hit};
        let pick = if hit(self, event, tx, "task.assign") && !matches!(task.status, Status::Draft | Status::Review) {
            Pick::Assign(task.clone())
        } else if hit(self, event, tx, "task.priority") {
            Pick::Priority(task.clone())
        } else if hit(self, event, tx, "task.project") {
            Pick::Project(task.clone())
        } else if crate::plan::plannable(task) && hit(self, event, tx, "task.plan") {
            Pick::Plan(task.clone())
        } else {
            return false;
        };
        self.picker = Some(Picker { pick, selected: 0 });
        true
    }
}
