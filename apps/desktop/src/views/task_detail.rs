use crate::i18n::messages;
use super::*;
use crate::{
    Panel, Pick, Picker, Submitted,
    api::{Edit, Page, Status, Task},
    task_detail::{Run, TextField, Write, stand_fields},
};

fn stand_lines(stand: &crate::api::Stand) -> [&str; 5] {
    [&stand.goal, &stand.done, &stand.next, &stand.where_, &stand.open]
}

fn edit_stand(state: &mut State, tx: &mut Tx) {
    if let Some(panel) = &mut state.panel {
        let lines = panel.task.stand.as_ref().map(stand_lines).unwrap_or_default();
        panel.extra.stand = Some(crate::task_detail::Editor::new(lines.map(TextEdit::new)));
        panel.activate_editor(crate::PanelEditor::Stand);
        panel.extra.detail_error = None;
        tx.focus("stand-goal", true);
        tx.scroll_into_view("stand-goal");
    }
}

fn save_stand(state: &mut State, tx: &mut Tx) {
    let Some(panel) = &state.panel else { return };
    let Some(editor) = &panel.extra.stand else { return };
    let values = editor.value.each_ref().map(|line| line.text.trim().to_owned());
    if values.iter().any(String::is_empty) {
        return;
    }
    let num = panel.task.num;
    state.submit(
        Edit::Panel(Write::Stand(num, values)),
        Submitted::PanelEdit(num, crate::task_detail::Revision::Stand(editor.id())),
        tx,
    );
}

pub fn has_stand(task: &Task) -> bool {
    task.stand.is_some() || task.clarifications.as_ref().is_some_and(|lines| !lines.is_empty())
}

pub fn stand(state: &State, panel: &Panel) -> El {
    let task = &panel.task;
    let has_stand = has_stand(task);
    let mut group = col().key("task-stand").w_full().gap(8.0);
    if let Some(editor) = &panel.extra.stand {
        group = group.child(label(if has_stand { messages::desktop_task_detail_status() } else { messages::desktop_task_detail_record_status() }, STRONG, text_1()));
        for (index, (key, caption, hint)) in stand_fields().into_iter().enumerate() {
            group = group.child(label(caption, META, text_2())).child(
                row().w_full().center_y().gap(6.0).child(
                input(&editor.value[index], &format!("stand-{key}"), caption, hint).grow(1.0).min_w(0.0)
                    .max_len(crate::text_limits::STAND_LINE)
                    .disabled(state.pending.is_some())
                    .on_edit(move |state: &mut State| &mut state.panel.as_mut().unwrap().extra.stand.as_mut().unwrap().value[index])
                    .on_submit(save_stand),
                ).children(super::mic(state, crate::dictate::Spot::Stand(index, editor.id()))),
            );
        }
        let save = ghost("stand-save", messages::desktop_task_detail_save_status(), None, save_stand).disabled(
            state.pending.is_some() || editor.value.iter().any(|line| line.text.trim().is_empty()),
        );
        return group.child(row().gap(8.0).flex_wrap().child(save).child(
            ghost("stand-cancel", messages::desktop_task_detail_cancel(), None, |state, tx| {
                if let Some(panel) = &mut state.panel {
                    panel.extra.stand = None;
                    panel.extra.detail_error = None;
                }
                tx.focus("stand-edit", true);
            }),
        ));
    }
    if !has_stand {
        return group.child(ghost("stand-edit", messages::desktop_task_detail_record_status(), None, edit_stand)
            .help(messages::desktop_task_detail_status_prompt()));
    }
    let taken = task.stand.as_ref().is_some_and(|stand| stand.current && stand.taken_over_at.is_some());
    group = group.child(row().w_full().gap(8.0).flex_wrap()
        .child(label(if taken { messages::desktop_task_detail_status_accepted() } else { messages::desktop_task_detail_status() }, STRONG, text_1()).grow(1.0))
        .child(ghost("stand-edit", messages::desktop_task_detail_revise(), None, edit_stand)));
    if let Some(stand) = &task.stand {
        for ((_, caption, _), value) in stand_fields().into_iter().zip(stand_lines(stand)) {
            group = group.child(label(format!("{caption} · {value}"), BODY, text_2()).wrap());
        }
    }
    for line in task.clarifications.iter().flatten() {
        group = group.child(label(format!("{} · {}", line.question, line.answer), META, text_2()).wrap());
    }
    group
}

pub fn editor(state: &State, panel: &Panel, field: TextField) -> El {
    let (caption, value, style) = match field {
        TextField::Title => (messages::errors_field_timeline_title(), panel.task.title.as_str(), PANEL),
        TextField::Body => (
            messages::errors_field_timeline_body(),
            panel.task.body.as_deref().unwrap_or_default(),
            BODY,
        ),
    };
    if let Some(editor) = panel
        .extra
        .inline
        .as_ref()
        .filter(|editor| editor.field == field)
    {
        let field_view = if field == TextField::Title {
            input(&editor.value, field.key(), caption, caption)
        } else {
            super::compose_fields::multiline(
                &editor.value,
                field.key(),
                messages::desktop_task_detail_add_description(),
                120.0,
            )
        };
        let field_view = field_view
                    .on_edit(|state: &mut State| {
                        &mut state
                            .panel
                            .as_mut()
                            .unwrap()
                            .extra
                            .inline
                            .as_mut()
                            .unwrap()
                            .value
                    })
                    .on_submit(State::save_inline)
                    .on_focus_change(|state: &mut State, focused, tx| {
                        // Pressing the microphone moves focus to it; the dictation saves later.
                        if !focused && state.dictate.active.is_none() {
                            state.save_inline(tx);
                        }
                    });
        return col()
            .w_full()
            .gap(4.0)
            .child(
                row().w_full().gap(6.0).items_start()
                    .child(field_view.grow(1.0).min_w(0.0))
                    .children(mic(state, crate::dictate::Spot::Inline(field))),
            )
            .children(
                editor
                    .error
                    .as_ref()
                    .map(|message| label(message, META, glut()).wrap().role("status")),
            );
    }
    let editing_key = if field == TextField::Title {
        "edit-task-title"
    } else {
        "edit-task-body"
    };
    let shown = if value.is_empty() {
        messages::desktop_task_detail_add_description()
    } else {
        value
    };
    col()
        .key(editing_key)
        .role("button")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .w_full()
        .padding(4.0)
        .radius(8.0)
        .hover_fill(fill_1())
        .focus_ring(2.0, 2.0, strom())
        .on_press_tx(move |state: &mut State, tx| state.edit_inline(field, tx))
        .child(
            label(
                shown,
                style,
                if field == TextField::Title {
                    text_1()
                } else {
                    text_2()
                },
            )
            .w_full()
            .wrap(),
        )
}

pub fn more_button() -> El {
    ghost("task-more", messages::desktop_task_detail_more_actions(), None, |state, _| {
        if let Some(panel) = &mut state.panel {
            panel.extra.menu = !panel.extra.menu;
            if panel.extra.menu {
                panel.activate_editor(crate::PanelEditor::Menu);
            }
        }
    })
}

pub fn more(state: &State, panel: &Panel) -> Option<El> {
    let task = &panel.task;
    if !panel.extra.menu {
        return None;
    }
    let mut menu = tile(col().w_full().gap(4.0).radius(14.0).padding(10.0));
    let entry = |key: &str, caption: &str, next: Status| {
        let task = task.clone();
        ghost(key, caption, None, move |state, tx| {
            if let Some(panel) = &mut state.panel {
                panel.extra.menu = false;
            }
            state.task_status(task.clone(), next, tx);
        })
    };
    let open = matches!(
        task.status,
        Status::Todo | Status::Doing | Status::Backlog | Status::Review
    );
    if open {
        menu = menu.child(if task.status == Status::Doing {
            entry("task-pause", messages::desktop_task_detail_pause(), Status::Todo)
        } else {
            entry("task-start", messages::desktop_task_detail_start(), Status::Doing)
        });
    }
    if !matches!(task.status, Status::Draft | Status::Backlog | Status::Trash) {
        menu = menu.child(entry("task-backlog", messages::desktop_task_detail_move_to_backlog(), Status::Backlog));
    }
    if crate::plan::plannable(task) {
        let task = task.clone();
        menu = menu.child(ghost("task-plan", messages::desktop_task_detail_plan_day(), Some(&icons::CALENDAR), move |state, _| {
            if let Some(panel) = &mut state.panel {
                panel.extra.menu = false;
            }
            state.open_plan_picker(task.clone());
        }));
    }
    if matches!(task.status, Status::Todo | Status::Backlog | Status::Doing)
        && state
            .model
            .data
            .as_ref()
            .is_some_and(|data| data.mine(task))
    {
        let task = task.clone();
        menu = menu.child(ghost(
            "task-pinnwand",
            messages::desktop_task_detail_return_to_pinboard(),
            None,
            move |state, tx| {
                if let Some(panel) = &mut state.panel {
                    panel.extra.menu = false;
                }
                state.submit(Edit::Release(task.clone()), Submitted::None, tx);
            },
        ));
    }
    if task.status == Status::Done {
        menu = menu.child(entry("task-reopen", messages::desktop_task_detail_reopen(), Status::Todo));
    }
    let blocker = if task.blocker.is_some() {
        messages::desktop_task_detail_change_blocker()
    } else {
        messages::desktop_task_detail_set_blocker()
    };
    let answers = if task
        .options
        .as_ref()
        .is_some_and(|answers| !answers.is_empty())
    {
        messages::desktop_task_detail_change_answers()
    } else {
        messages::desktop_task_detail_answers()
    };
    menu = menu
        .child(ghost(
            "task-blocker",
            blocker,
            Some(&icons::BLOCK),
            |state, tx| {
                if let Some(panel) = &mut state.panel {
                    panel.extra.menu = false;
                    let mut field = TextEdit::default();
                    field.replace_text(panel.task.blocker.as_deref().unwrap_or_default());
                    panel.activate_editor(crate::PanelEditor::Blocking);
                    panel.blocking = Some(field);
                    tx.focus("block-text", true);
                }
            },
        ))
        .child(ghost("task-options", answers, None, |state, tx| {
            if let Some(panel) = &mut state.panel {
                panel.extra.menu = false;
                let mut fields: Vec<_> = panel
                    .task
                    .options
                    .iter()
                    .flatten()
                    .map(|choice| {
                        let mut field = TextEdit::default();
                        field.replace_text(choice);
                        field
                    })
                    .collect();
                fields.resize_with(2.max(fields.len()), TextEdit::default);
                panel.activate_editor(crate::PanelEditor::Answers);
                panel.extra.answers = Some(crate::task_detail::Editor::new(fields));
                tx.focus("panel-option-0", true);
            }
        }));
    if !matches!(task.status, Status::Trash | Status::Draft) {
        menu = menu.child(entry("task-trash", messages::desktop_task_detail_move_to_trash(), Status::Trash));
    }
    Some(menu)
}

pub fn forms(state: &State, panel: &Panel) -> Option<El> {
    let editor = panel.editors.iter().rev().copied().find(|editor| {
        matches!(editor, crate::PanelEditor::Due | crate::PanelEditor::Answers)
            && panel.editor_is_open(*editor)
    })?;
    if editor == crate::PanelEditor::Due {
        let date = panel.extra.due.as_ref()?;
        return Some(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    input(&date.value, "panel-due-input", if panel.extra.due_plan { messages::desktop_task_detail_plan_for() } else { messages::desktop_task_detail_due_on() }, crate::plan::date_hint())
                        .grow(1.0)
                        .min_w(0.0)
                        .max_len(crate::plan::DATE_WORDS)
                        .on_edit(|state: &mut State| {
                            &mut state
                                .panel
                                .as_mut()
                                .unwrap()
                                .extra
                                .due
                                .as_mut()
                                .unwrap()
                                .value
                        })
                        .on_submit(State::panel_date),
                )
                .child(ghost(
                    "panel-date-submit",
                    messages::desktop_task_detail_accept(),
                    None,
                    State::panel_date,
                )),
        );
    }
    let fields = &panel.extra.answers.as_ref()?.value;
    let mut form = tile(col().w_full().padding(12.0).gap(8.0).radius(14.0)).child(label(
        messages::desktop_task_detail_answers(),
        META_STRONG,
        text_1(),
    ));
    for (index, field) in fields.iter().enumerate() {
        let caption = messages::desktop_task_detail_option_number(index + 1);
        form = form.child(
            input(field, &format!("panel-option-{index}"), &caption, &caption)
                .max_len(crate::text_limits::ANSWER_OPTION)
                .on_edit(move |state: &mut State| {
                    &mut state
                        .panel
                        .as_mut()
                        .unwrap()
                        .extra
                        .answers
                        .as_mut()
                        .unwrap()
                        .value[index]
                })
                .on_submit(State::panel_answers),
        );
    }
    Some(
        form.child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .children((fields.len() < 4).then(|| {
                    ghost(
                        "panel-option-add",
                        messages::desktop_task_detail_add_option(),
                        None,
                        |state, tx| {
                            if let Some(fields) = state
                                .panel
                                .as_mut()
                                .and_then(|panel| panel.extra.answers.as_mut())
                            {
                                let index = fields.value.len();
                                if index < 4 {
                                    fields.value.push(TextEdit::default());
                                    tx.focus(format!("panel-option-{index}"), true);
                                }
                            }
                        },
                    )
                }))
                .child(ghost(
                    "panel-options-cancel",
                    messages::desktop_task_detail_cancel(),
                    None,
                    |state, tx| {
                        if let Some(panel) = &mut state.panel {
                            panel.extra.answers = None;
                        }
                        tx.focus("task-more", true);
                    },
                ))
                .child(primary(
                    state,
                    "panel-options-submit",
                    messages::settings_save(),
                    116.0,
                    State::panel_answers,
                )),
        ),
    )
}

pub fn creator(state: &State, task: &Task) -> Option<El> {
    let actor = state
        .model
        .data
        .as_ref()?
        .actor(task.creator_id.as_deref(), task.creator.as_deref())?;
    Some(
        row()
            .center_y()
            .gap(8.0)
            .child(avatar(Some(actor), 20.0))
            .child(label(messages::desktop_task_detail_created_by(actor.display()), META, text_2()).wrap()),
    )
}

pub fn side(state: &State, task: &Task) -> Option<El> {
    if !crate::composer::is_product(state, task.project.as_deref()) {
        return None;
    }
    let caption = if task.side.as_deref() == Some("sales") {
        messages::desktop_task_detail_side_sales()
    } else {
        messages::desktop_task_detail_side_product()
    };
    let task = task.clone();
    Some(ghost("field-side", caption, None, move |state, tx| {
        state.picker = Some(Picker {
            pick: Pick::PanelSide(task.clone()),
            selected: 0,
        });
        tx.blur();
    }))
}

pub fn links(state: &State, panel: &Panel) -> El {
    let task = &panel.task;
    let links = task.links.as_deref().unwrap_or_default();
    let mut group = col().w_full().gap(6.0).child(
        row()
            .w_full()
            .center_y()
            .child(label(messages::desktop_task_detail_linked(), META_STRONG, text_2()).grow(1.0))
            .children(panel.extra.link.is_none().then(|| {
                ghost(
                    "task-link-add",
                    messages::desktop_task_detail_link_task(),
                    Some(&icons::LINK),
                    |state, tx| {
                        if let Some(panel) = &mut state.panel {
                            panel.activate_editor(crate::PanelEditor::Link);
                            panel.extra.link = Some(Default::default());
                        }
                        tx.focus("link-query", true);
                    },
                )
            })),
    );
    if links.is_empty() && panel.extra.link.is_none() {
        group = group.child(label(messages::desktop_task_detail_no_links(), META, text_3()));
    }
    for link in links {
        let outgoing = link.from == task.num;
        let other = if outgoing { link.to } else { link.from };
        let verb = match (link.kind.as_str(), outgoing) {
            ("blocks", true) => messages::desktop_task_detail_blocks(),
            ("blocks", false) => messages::desktop_task_detail_blocked_by(),
            ("duplicates", _) => messages::desktop_task_detail_duplicates(),
            _ => messages::desktop_task_detail_related(),
        };
        let title = state
            .model
            .data
            .as_ref()
            .and_then(|data| {
                data.tasks
                    .iter()
                    .chain(&data.done)
                    .find(|task| task.num == other)
            })
            .map_or("", |task| task.title.as_str());
        let kind = link.kind.clone();
        let from = link.from;
        let to = link.to;
        let caption = format!("Z-{other} {title}");
        let open = move |s: &mut State, tx: &mut Tx| s.open_task(other, tx);
        let button = ghost_frame(&format!("link-{other}"), &caption, open)
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .child(label(&caption, META_STRONG, text_1()).min_w(0.0).shrink().truncate());
        group = group.child(
            row()
                .w_full()
                .gap(5.0)
                .center_y()
                .child(label(verb, META, text_2()))
                .child(super::context::reference(button, open))
                .child(round(
                    &format!("unlink-{other}"),
                    messages::desktop_task_detail_unlink(),
                    &icons::CLOSE,
                    move |state, tx| {
                        state.submit(
                            Edit::Panel(Write::Link {
                                task: from,
                                other: to,
                                kind: kind.clone(),
                                remove: true,
                            }),
                            Submitted::None,
                            tx,
                        )
                    },
                ).min_w(32.0)),
        );
    }
    if let Some(search) = &panel.extra.link {
        let mut picker = tile(col().w_full().padding(10.0).gap(6.0).radius(14.0))
            .child(
                input(
                    &search.input,
                    "link-query",
                    messages::desktop_task_detail_find_task(),
                    messages::desktop_task_detail_find_task(),
                )
                .on_edit(|state: &mut State| {
                    &mut state
                        .panel
                        .as_mut()
                        .unwrap()
                        .extra
                        .link
                        .as_mut()
                        .unwrap()
                        .input
                }),
            )
            .child(
                row()
                    .gap(6.0)
                    .child(ghost(
                        "link-kind",
                        if search.blocks {
                            messages::desktop_task_detail_blocked()
                        } else {
                            messages::desktop_task_detail_link_related()
                        },
                        None,
                        |state, _| {
                            if let Some(search) =
                                state.panel.as_mut().and_then(|p| p.extra.link.as_mut())
                            {
                                search.blocks = !search.blocks;
                            }
                        },
                    ))
                    .child(ghost("link-cancel", messages::desktop_task_detail_cancel(), None, |state, tx| {
                        if let Some(panel) = &mut state.panel {
                            panel.extra.link = None;
                        }
                        tx.focus("task-link-add", true);
                    })),
            );
        for hit in &search.results {
            let other = hit.num;
            if other == task.num
                || links
                    .iter()
                    .any(|link| link.from == other || link.to == other)
            {
                continue;
            }
            picker = picker.child(ghost(
                &format!("link-hit-{other}"),
                &format!("Z-{other} · {}", hit.title),
                None,
                move |state, tx| {
                    state.link_task(other, tx);
                },
            ));
        }
        picker = picker.children(
            search
                .error
                .as_ref()
                .map(|message| label(message, META, glut()).wrap()),
        );
        group = group.child(picker);
    }
    group
}

fn task_history_caption(event: &crate::api::HistoryEvent, language: crate::i18n::Lang) -> &str {
    let task = &event.after;
    let handoff = match event.op.as_str() {
        "source.ingest" => task["sourceId"].is_string() && task["status"] == "todo",
        "source.voice" => task.get("sourceId").is_some_and(|id| id.is_null()),
        _ => false,
    };
    if handoff && event.entity == "task" && event.before.is_null()
        && task["assigneeId"].is_null()
    {
        messages::server_errors_audit_ai_handed_off_in(language)
    } else {
        event.summary.as_deref().unwrap_or(&event.op)
    }
}

#[test]
fn historical_source_handoff_uses_the_reader_language() {
    use crate::i18n::Lang;
    let mut event = crate::api::HistoryEvent {
        op: "source.ingest".into(), entity: "task".into(),
        summary: Some(messages::server_errors_audit_ai_handed_off_in(Lang::De).into()),
        after: serde_json::json!({"status":"todo","sourceId":"source","assigneeId":null}),
        ..Default::default()
    };
    for language in [Lang::En, Lang::De] {
        assert_eq!(task_history_caption(&event, language), messages::server_errors_audit_ai_handed_off_in(language));
    }
    event.after["status"] = serde_json::json!("draft");
    assert_eq!(task_history_caption(&event, Lang::En), event.summary.as_deref().unwrap());
    // An agent's unassigned voice handoff can itself be a draft.
    event.op = "source.voice".into();
    event.after["sourceId"] = serde_json::Value::Null;
    assert_eq!(task_history_caption(&event, Lang::En), messages::server_errors_audit_ai_handed_off_in(Lang::En));
}

pub fn history(state: &State, panel: &Panel) -> El {
    let group = col().w_full().gap(8.0).child(ghost(
        "task-history",
        messages::nav_history(),
        Some(&icons::HISTORY),
        move |state, _| {
            if let Some(panel) = &mut state.panel {
                if panel.extra.history.take().is_none() {
                    let num = panel.task.num;
                    panel.extra.history = Some(Ok(Vec::new()));
                    state.load(Page::TaskHistory(num));
                }
            }
        },
    ));
    history_rows(state, group, panel.extra.history.as_ref(), false)
}

pub fn linked_history(state: &State, num: u32) -> El {
    let group = col().w_full().gap(8.0).child(ghost("linked-task-history", messages::nav_history(), Some(&icons::HISTORY), move |state, _| {
        if state.inbox_ui.linked_history.take().is_none() {
            state.inbox_ui.linked_history = Some((num, Ok(Vec::new())));
            state.load(Page::TaskHistory(num));
        }
    }));
    history_rows(state, group, state.inbox_ui.linked_history.as_ref().filter(|(n, _)| *n == num).map(|(_, rows)| rows), true)
}

fn history_rows(state: &State, mut group: El, history: Option<&crate::api::Result<Vec<crate::api::HistoryEvent>>>, read_only: bool) -> El {
    match history {
        Some(Ok(events)) => {
            if events.is_empty() {
                group = group.child(label(messages::desktop_task_detail_empty_history(), META, text_3()));
            }
            for event in events {
                let caption = if event.for_owner_id.is_some() || event.op.starts_with("task.") || event.op == "comment.add" {
                    super::history::event_text(event, state.model.data.as_ref(), &[])
                } else if event.op.starts_with("request.") {
                    event.op.clone()
                } else {
                    task_history_caption(event, crate::i18n::lang()).to_owned()
                };
                let actor = event.actor.as_deref().unwrap_or(messages::desktop_task_detail_system());
                let when = ago(Some(&event.at)).unwrap_or_default();
                let id = event.id.clone();
                let cannot_revert = read_only || event.reverts_id.is_some()
                    || events
                        .iter()
                        .any(|other| other.reverts_id.as_deref() == Some(&id))
                    || (state
                        .model
                        .data
                        .as_ref()
                        .is_some_and(|data| data.me.agent())
                        && (event.actor_kind.as_deref() != Some("agent")
                            || event.for_owner_id.is_some()));
                let diff = state.model.data.as_ref().filter(|_| read_only).and_then(|data| super::history::change(event, data));
                let expanded = state.inbox_ui.linked_change.as_ref() == Some(&id);
                let toggle_id = id.clone();
                group = group.child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(2.0)
                                .child(label(&caption, META_STRONG, text_1()).wrap())
                                .child(label(format!("{actor} · {when}"), META, text_2()).wrap()),
                        )
                        .children(diff.as_ref().map(|_| ghost(
                            &format!("linked-change-{toggle_id}"),
                            if expanded { messages::desktop_history_hide_change() } else { messages::desktop_history_show_change() },
                            Some(&icons::CHEVRON), move |s, _| {
                                s.inbox_ui.linked_change = (!expanded).then(|| toggle_id.clone());
                            },
                        )))
                        .children((!cannot_revert).then(|| {
                            ghost(
                                &format!("revert-{id}"),
                                messages::desktop_task_detail_undo(),
                                None,
                                move |state, tx| {
                                    state.submit(
                                        Edit::Panel(Write::Revert(id.clone())),
                                        Submitted::PanelRevert(id.clone()),
                                        tx,
                                    );
                                },
                            )
                        })),
                );
                if let Some((before, after, _)) = diff.filter(|_| expanded) {
                    group = group.child(label(messages::desktop_history_before(before), META, text_2()).wrap())
                        .child(label(messages::desktop_history_after(after), META, text_1()).wrap());
                }
            }
        }
        Some(Err(error)) => group = group.child(label(error.one_line(), META, glut()).wrap()),
        None => {},
    }
    group
}

pub fn run_section(
    state: &State,
    result: Option<&crate::api::Result<Vec<Run>>>,
    team: bool,
) -> Option<El> {
    let runs = match result? {
        Ok(runs) if team || !runs.is_empty() => runs,
        Ok(_) => return None,
        Err(error) => return Some(label(error.one_line(), META, glut()).wrap()),
    };
    let mut group = col().w_full().gap(8.0).child(section(
        if team {
            messages::desktop_task_detail_active_runs()
        } else {
            messages::desktop_task_detail_agent_runs()
        },
        None,
    ));
    if runs.is_empty() {
        group = group.child(label(messages::desktop_task_detail_no_running_agent(), META, text_3()));
    }
    for run in runs {
        let (caption, tone) = if run.active && run.cancel_requested_at.is_some() {
            (
                if run.executor == "t3" {
                    messages::desktop_task_detail_cancel_in_t3()
                } else {
                    messages::desktop_task_detail_cancel_requested()
                },
                bernstein(),
            )
        } else if run.active {
            (messages::desktop_task_detail_running(), hex(SCHIMMER[0]))
        } else {
            match run.state.as_str() {
                "succeeded" => (messages::desktop_task_detail_for_approval(), glut()),
                "blocked" => (messages::desktop_task_detail_blocked(), bernstein()),
                "needs_input" => (messages::desktop_task_detail_waiting_for_reply(), glut()),
                "cancelled" => (messages::desktop_task_detail_cancelled(), text_3()),
                "lost" => (messages::desktop_task_detail_connection_lost(), text_3()),
                _ => (messages::desktop_task_detail_lease_expired(), text_3()),
            }
        };
        let can_cancel = run.active
            && run.cancel_requested_at.is_none()
            && state
                .model
                .data
                .as_ref()
                .is_some_and(|data| !data.me.agent() || data.me.handle == run.handle);
        let id = run.id.clone();
        let mut item = tile(col().w_full().padding(10.0).gap(5.0).radius(12.0));
        if team {
            let num = run.task;
            let open = move |s: &mut State, tx: &mut Tx| s.open_task(num, tx);
            item = item.child(super::context::reference(ghost(
                &format!("open-run-{}", run.id),
                &format!("Z-{num} · {}", run.title),
                None,
                open,
            ), open));
        }
        item = item.child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .center_y()
                .child(bead(tone, 7.0))
                .child(label(caption, META, tone))
                .child(label(&run.handle, MONO, text_2()))
                .children(ago(Some(&run.started_at)).map(|when| label(when, META, text_3())))
                .child(el().grow(1.0))
                .children(can_cancel.then(|| {
                    ghost(
                        &format!("cancel-run-{id}"),
                        messages::desktop_task_detail_cancel(),
                        None,
                        move |state, tx| {
                            state.submit(
                                Edit::Panel(Write::CancelRun(id.clone())),
                                Submitted::PanelRun,
                                tx,
                            )
                        },
                    )
                })),
        );
        if let Some(machine) = run.machine.as_ref().filter(|_| !team) {
            item = item.child(label(format!("{machine} · {}", run.executor), META, text_3()));
        }
        if let Some(message) = run.final_message.as_ref().filter(|m| Some(*m) != run.evidence.as_ref()) {
            item = item.child(label(message, META, text_2()).wrap().selectable(true));
        }
        if let Some(evidence) = &run.evidence {
            item = item.child(label(evidence, META, text_2()).wrap().selectable(true));
        }
        if !team {
            item = item.children(run_details(state, run));
        }
        if let Some(url) = run
            .url
            .as_ref()
            .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
            .cloned()
        {
            item = item.child(ghost(
                &format!("run-pr-{}", run.id),
                messages::desktop_task_detail_pull_request(),
                Some(&icons::EXTERNAL),
                move |state, tx| state.open_url(&url, tx),
            ));
        }
        group = group.child(item);
    }
    Some(group)
}

/// Waiting runs take an answer; finished and live ones show what they retained.
fn run_details(state: &State, run: &Run) -> Vec<El> {
    let mut parts = Vec::new();
    let Some(panel) = &state.panel else { return parts };
    let human = state.model.data.as_ref().is_some_and(|data| !data.me.agent());
    if run.awaiting_answer && human {
        let id = run.id.clone();
        let typing = panel.extra.run_answer.as_ref().filter(|(open, _)| *open == run.id);
        let empty = TextEdit::default();
        let value = typing.map_or(&empty, |(_, text)| text);
        let send = {
            let id = id.clone();
            move |s: &mut State, tx: &mut Tx| {
                let Some(answer) = s
                    .panel
                    .as_ref()
                    .and_then(|panel| panel.extra.run_answer.as_ref())
                    .filter(|(open, text)| *open == id && !text.text.trim().is_empty())
                    .map(|(_, text)| text.text.trim().chars().take(500).collect::<String>())
                else {
                    return;
                };
                if let Some(panel) = &mut s.panel {
                    panel.extra.run_answer = None;
                }
                s.submit(
                    Edit::Panel(Write::Resume { id: id.clone(), answer }),
                    Submitted::PanelRun,
                    tx,
                );
            }
        };
        let edit_id = id.clone();
        parts.push(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    input(value, &format!("run-answer-{id}"), messages::desktop_task_detail_session_reply(), messages::desktop_task_detail_session_reply_placeholder())
                        .max_len(crate::text_limits::RUN_ANSWER)
                        .grow(1.0)
                        .on_edit(move |s: &mut State| {
                            let panel = s.panel.as_mut().unwrap();
                            if panel.extra.run_answer.as_ref().is_none_or(|(open, _)| *open != edit_id) {
                                panel.activate_editor(crate::PanelEditor::RunAnswer);
                                panel.extra.run_answer = Some((edit_id.clone(), TextEdit::default()));
                            }
                            &mut panel.extra.run_answer.as_mut().unwrap().1
                        })
                        .on_submit(send.clone()),
                )
                .child(
                    ghost(&format!("run-resume-{id}"), messages::desktop_task_detail_resume_session(), None, send)
                        .disabled(state.pending.is_some() || value.text.trim().is_empty()),
                ),
        );
    }
    if run.has_output {
        let open = panel.extra.run_output.as_ref().filter(|(open, _)| *open == run.id);
        let id = run.id.clone();
        parts.push(
            row().child(
                ghost(&format!("run-output-{}", run.id), messages::desktop_task_detail_recent_output(), None, move |s, _| {
                    let Some(panel) = &mut s.panel else { return };
                    if panel.extra.run_output.take().is_some_and(|(open, _)| open == id) {
                        return;
                    }
                    panel.extra.run_output = Some((id.clone(), None));
                    s.load(Page::Agents(crate::api::agents::AgentsPage::RunOutput(id.clone())));
                })
                .a11y_selected(open.is_some()),
            ),
        );
        if let Some((_, output)) = open {
            parts.push(match output {
                Some(Ok(output)) => well(
                    label(output, MONO, text_2()).w_full().wrap().selectable(true).padding(10.0).radius(10.0),
                ),
                Some(Err(error)) => label(error.one_line(), META, glut()).wrap(),
                None => label(messages::desktop_task_detail_loading(), META, text_3()),
            });
        }
    }
    parts
}

/// "Soll es ein Agent lösen?" and where it stands, as the web's task dispatch.
pub fn dispatch(state: &State, task: &Task) -> Option<El> {
    if !state.area_on("runner") {
        return None;
    }
    let data = state.model.data.as_ref()?;
    let mut parts = Vec::new();
    if let Some(run) = task.uncertain_run_id.clone() {
        let num = task.num;
        let mut notice = col()
            .key("uncertain-run")
            .gap(6.0)
            .child(
                label(
                    messages::desktop_task_detail_previous_run_warning(),
                    META,
                    bernstein(),
                )
                .wrap(),
            );
        if !data.me.agent() {
            notice = notice.child(row().child(
                ghost("run-acknowledge", messages::desktop_task_detail_resume_runs(), None, move |s, tx| {
                    s.submit(
                        Edit::Panel(Write::Acknowledge { task: num, run: run.clone() }),
                        Submitted::PanelRun,
                        tx,
                    )
                })
                .disabled(state.pending.is_some()),
            ));
        }
        parts.push(notice);
    }
    let easy = task.weight.as_deref() == Some("easy")
        && matches!(task.status, Status::Todo | Status::Backlog | Status::Doing);
    if data.me.agent() || !easy {
        return (!parts.is_empty()).then(|| col().w_full().gap(8.0).children(parts));
    }
    let workers = match &state.agents.runner.workers {
        Some(Ok(workers)) => workers.as_slice(),
        _ => &[],
    };
    let runs = match state.panel.as_ref().and_then(|panel| panel.extra.runs.as_ref()) {
        Some(Ok(runs)) => runs.as_slice(),
        _ => &[],
    };
    let active = runs.iter().find(|run| run.active);
    let pref = task.run_preference.as_ref();
    let target = pref.and_then(|pref| {
        workers.iter().find(|worker| {
            worker.agent_id == pref.agent_id
                && worker.harnesses.contains(&pref.harness)
                && match &pref.worker_id {
                    Some(id) => worker.id == *id,
                    None => worker.online && worker.state == "ready",
                }
        })
    });
    let name = target.map(|worker| worker.machine.clone()).or_else(|| {
        pref.map(|pref| {
            data.actors
                .iter()
                .find(|actor| actor.id == pref.agent_id)
                .map_or(messages::labels_weight_easy_hint().into(), |actor| actor.handle.clone())
        })
    });
    let line = match (active, &name) {
        (Some(run), _) => Some(format!(
            "{}{}",
            if run.state == "needs_input" { messages::desktop_task_detail_needs_reply() } else { messages::desktop_task_detail_running_now() },
            run.machine.as_ref().map_or(String::new(), |machine| messages::desktop_task_detail_on_machine(machine))
        )),
        (None, Some(name)) => Some(if task.blocker.is_some() {
            messages::desktop_task_detail_blocked().into()
        } else if let Some(channel) = &task.agent_delivery {
            messages::desktop_task_detail_notified_via(if channel == "slack" { messages::desktop_task_detail_slack() } else { messages::desktop_task_detail_webhook() }, name)
        } else if task.status == Status::Backlog {
            messages::desktop_task_detail_missed_dispatch(name)
        } else if target.is_some_and(|worker| worker.online && worker.state == "ready") {
            messages::desktop_task_detail_scheduled_worker(name)
        } else {
            messages::desktop_task_detail_waiting_for_worker(name)
        }),
        (None, None) => None,
    };
    let mut block = col().key("dispatch").w_full().gap(8.0).label(messages::desktop_task_detail_assign_agent());
    if let Some(line) = line {
        block = block.child(label(line, META, text_2()).wrap());
    }
    let open = task.options.as_ref().is_none_or(Vec::is_empty) || task.answer.is_some();
    let default = match &state.agents.runner.defaults {
        Some(Ok(defaults)) => defaults.personal.is_some() || defaults.workspace.is_some(),
        _ => false,
    };
    let picking = state.panel.as_ref().is_some_and(|panel| panel.extra.picking);
    let num = task.num;
    if active.is_none() && task.blocker.is_none() && open {
        let mut buttons = row().gap(8.0).child(
            ghost("dispatch-agent", messages::desktop_task_detail_should_agent_do_this(), None, move |s, tx| {
                if default {
                    s.submit(Edit::Panel(Write::Assign { task: num, selection: None }), Submitted::PanelRun, tx);
                } else if let Some(panel) = &mut s.panel {
                    panel.extra.picking = !panel.extra.picking;
                }
            })
            .disabled(state.pending.is_some()),
        );
        if default {
            buttons = buttons.child(
                ghost("dispatch-pick", messages::desktop_task_detail_pick_computer(), None, |s, _| {
                    if let Some(panel) = &mut s.panel {
                        panel.extra.picking = !panel.extra.picking;
                    }
                })
                .a11y_selected(picking),
            );
        }
        block = block.child(buttons);
    }
    if picking && active.is_none() {
        let mut choices = row().w_full().gap(6.0).flex_wrap();
        let available: Vec<_> = workers.iter().filter(|worker| worker.online && worker.state == "ready").collect();
        for worker in &available {
            for harness in &worker.harnesses {
                let selection = serde_json::json!({
                    "agent": worker.handle,
                    "workerId": worker.id,
                    "harness": harness,
                });
                choices = choices.child(
                    ghost(
                        &format!("dispatch-{}-{harness}", worker.id),
                        &format!("{} · {harness}", worker.machine),
                        None,
                        move |s, tx| {
                            if let Some(panel) = &mut s.panel {
                                panel.extra.picking = false;
                            }
                            s.submit(
                                Edit::Panel(Write::Assign { task: num, selection: Some(selection.clone()) }),
                                Submitted::PanelRun,
                                tx,
                            )
                        },
                    )
                    .disabled(state.pending.is_some()),
                );
            }
        }
        if !available.iter().any(|worker| !worker.harnesses.is_empty()) {
            choices = choices.child(label(messages::desktop_task_detail_no_computer_online(), META, text_2()).wrap());
        }
        block = block.child(choices);
    }
    parts.push(block);
    Some(col().w_full().gap(8.0).children(parts))
}
