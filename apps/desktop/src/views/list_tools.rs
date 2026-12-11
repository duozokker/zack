use crate::i18n::messages;
use super::*;
use crate::{
    api::{Status, Task},
    list_tools::Column,
};
use rune::ScrollSpec;

pub fn table_scene(state: &mut State) {
    state.model.show(Screen::Alle);
    state.model.table = true;
}

pub fn trash_scene(state: &mut State) {
    state.model.show(Screen::Backlog);
    state.toggle_trash(&mut Tx::default());
}

pub fn table(state: &State, tasks: &[&Task], available_width: f32) -> El {
    let Some(data) = &state.model.data else {
        return el();
    };
    let columns = [
        (Column::Number, 52.0),
        (Column::Title, 0.0),
        (Column::Status, 72.0),
        (Column::Person, 76.0),
        (Column::Project, 81.0),
        (Column::Weight, 61.0),
        (Column::Priority, 53.0),
        (Column::Due, 53.0),
        (Column::Updated, 101.0),
    ];
    let cell_sizing = |cell: El, width: f32| {
        if width == 0.0 {
            cell.w(0.0).grow(1.0).min_w(0.0)
        } else {
            cell.w(width).min_w(0.0).shrink()
        }
    };
    let mut headings = row().w_full().gap(4.0).px(6.0).center_y();
    for (index, (column, width)) in columns.into_iter().enumerate() {
        let marker = match state.model.sort {
            Some((selected, false)) if selected == column => " ↑",
            Some((selected, true)) if selected == column => " ↓",
            _ => "",
        };
        let mut heading = row()
            .key(format!("table-sort-{index}"))
            .role("button")
            .label(column.label())
            .focusable(true)
            .press_on_return()
            .h(34.0)
            .gap(2.0)
            .center_y()
            .radius(8.0)
            .hover_fill(fill_1())
            .focus_ring(2.0, 2.0, strom())
            .on_press_tx(move |state: &mut State, _| {
                let selected = state.model.selected_task().map(|task| task.num);
                let descending =
                    matches!(state.model.sort, Some((current, false)) if current == column);
                state.model.sort = Some((column, descending));
                state.model.selected = selected
                    .and_then(|num| state.model.tasks().iter().position(|task| task.num == num))
                    .unwrap_or(0);
            })
            .child(
                label(format!("{}{marker}", column.label()), META_STRONG, text_2())
                    .truncate()
                    .min_w(0.0),
            );
        heading = cell_sizing(heading, width);
        headings = headings.child(heading);
    }
    let mut body = col()
        .key("table-body")
        .w_full()
        .gap(2.0)
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    if tasks.is_empty() {
        body = body.child(empty(
            if state.model.filter.active() {
                messages::desktop_lists_filtered_empty()
            } else {
                messages::desktop_lists_all_done()
            },
            "table-empty",
        ));
    }
    for (index, task) in tasks.iter().enumerate() {
        let opened = (*task).clone();
        let mut line = row()
            .key(task.row_key())
            .role("button")
            .label(&task.title)
            .a11y_selected(state.lists.selection.marked(task.num, state.model.selected == index))
            .focusable(true)
            .press_on_return()
            .w_full()
            .h(36.0)
            .px(6.0)
            .gap(4.0)
            .center_y()
            .radius(8.0)
            .hover_fill(fill_1())
            .on_press_tx(move |state: &mut State, tx| {
                state.press_task(opened.clone(), tx);
            });
        if state.lists.selection.marked(task.num, state.model.selected == index) {
            line = lit(line);
        }
        for (column, width) in columns {
            let style = if column == Column::Number { MONO } else { META };
            let value = column.value(data, task);
            line = line.child(cell_sizing(
                label(
                    value,
                    style,
                    if column == Column::Title {
                        text_1()
                    } else {
                        text_2()
                    },
                )
                .truncate(),
                width,
            ));
        }
        let line = task_drag::source(line, state, task);
        body = body.child(super::context::task(line, task));
    }
    col()
        .key("table-viewport")
        .mb(78.0)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll_x()
        .child(
            col()
                .key("alle-table")
                .role("table")
                .w(available_width.clamp(720.0, 1180.0))
                .h_full()
                .gap(3.0)
                .child(headings)
                .child(body),
        )
}

pub fn backlog_actions(task: &Task) -> El {
    let (today, extend, trash) = (task.clone(), task.clone(), task.clone());
    row()
        .gap(4.0)
        .center_y()
        .child(round(
            &format!("backlog-today-{}", task.id),
            messages::desktop_lists_move_to_today(),
            &icons::TODAY,
            move |state, tx| {
                state.task_status(today.clone(), Status::Todo, tx);
            },
        ))
        .children(task.due_on.is_none().then(|| {
            round(
                &format!("backlog-extend-{}", task.id),
                messages::desktop_lists_extend(),
                &icons::CLOCK,
                move |state, tx| {
                    state.extend_task(extend.clone(), tx);
                },
            )
        }))
        .child(round(
            &format!("backlog-drop-{}", task.id),
            messages::desktop_lists_dismiss(),
            &icons::TRASH,
            move |state, tx| {
                state.task_status(trash.clone(), Status::Trash, tx);
            },
        ))
}

pub fn trash(state: &State) -> El {
    let mut column = col()
        .key("trash-section")
        .w_full()
        .mt(26.0)
        .gap(8.0)
        .child(row().child(ghost(
            "toggle-trash",
            messages::labels_status_trash(),
            Some(&icons::TRASH),
            State::toggle_trash,
        )));
    if !state.lists.trash_open {
        return column;
    }
    let tasks = match state.lists.trash.as_ref() {
        Some(Ok(tasks)) if !tasks.is_empty() => tasks,
        Some(Err(error)) => return column.child(label(error.one_line(), META, glut()).wrap()),
        Some(Ok(_)) => return column.child(label(messages::desktop_lists_trash_empty(), META, text_3())),
        None => return column.child(label(messages::desktop_lists_loading(), META, text_3())),
    };
    let mut tasks: Vec<_> = tasks.iter().collect();
    tasks.sort_by(|a, b| b.trashed_at.cmp(&a.trashed_at));
    for task in tasks {
        let num = task.num;
        let record = task.clone();
        let opened = task.clone();
        let mut item = tile(col().w_full().padding(8.0).gap(6.0).radius(12.0)).child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    ghost(
                        &format!("trash-open-{num}"),
                        &task.title,
                        None,
                        move |state, tx| state.press_task(opened.clone(), tx),
                    )
                    .a11y_selected(state.lists.selection.ids.contains(&num))
                    .fill(if state.lists.selection.ids.contains(&num) { strom().alpha(0.13) } else { fill_1() })
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink(),
                )
                .child(ghost(
                    &format!("trash-restore-{num}"),
                    messages::desktop_lists_restore(),
                    None,
                    move |state, tx| {
                        state.lists.restore = Some((record.clone(), TextEdit::default()));
                        tx.focus("restore-reason", true);
                    },
                )),
        );
        if let Some((_, reason)) = state
            .lists
            .restore
            .as_ref()
            .filter(|(asking, _)| asking.num == task.num)
        {
            item = item.child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(
                        input(
                            reason,
                            "restore-reason",
                            messages::desktop_lists_restore_reason(),
                            messages::desktop_lists_restore_prompt(),
                        )
                        .min_w(0.0)
                        .grow(1.0)
                        .on_edit(|state: &mut State| &mut state.lists.restore.as_mut().unwrap().1)
                        .on_submit(State::restore_task),
                    )
                    .child(ghost(
                        "restore-cancel",
                        messages::desktop_lists_cancel(),
                        None,
                        move |state, tx| {
                            state.lists.restore = None;
                            tx.focus(format!("trash-restore-{num}"), true);
                        },
                    ))
                    .child(ghost(
                        "restore-submit",
                        messages::desktop_lists_move_to_backlog(),
                        None,
                        State::restore_task,
                    )),
            );
        }
        column = column.child(super::context::task(item, task));
    }
    column
}

pub fn target(element: El, state: &State, status: Status) -> El {
    task_drag::target(element, state, task_drag::Target::Status(status))
}

pub fn board_done(state: &State) -> El {
    target(
        tile(
            row()
                .key("board-done-drop")
                .label(messages::labels_status_done())
                .w_full()
                .h(34.0)
                .center()
                .gap(8.0)
                .radius(12.0)
                .child(icon(&icons::CHECK, 14.0, text_2()))
                .child(label(messages::labels_status_done(), META_STRONG, text_2())),
        ),
        state,
        Status::Done,
    )
}
