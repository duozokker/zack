use crate::i18n::messages;
use super::*;
use crate::{
    Panel, Pick, Picker, Submitted,
    api::{Comment, Edit, Priority, Status, Task},
    task_detail::TextField,
};
use rune::ScrollSpec;
use serde_json::Value;

pub fn view(state: &State, panel: &Panel, look: Look, insets: rune::ChromeInsets, width: f32) -> El {
    let task = &panel.task;
    // Keep clear of Windows' caption buttons, which sit over the top right corner.
    let top = if insets.trailing > 0.0 { insets.height + 6.0 } else { 10.0 };
    let mut sheet = theme::overlay_sheet(
        col()
            .key("task-panel")
            .role("dialog")
            .label(messages::desktop_task_detail_title())
            .pin(None, Some(top), Some(10.0), Some(10.0))
            .w((width - 20.0).clamp(0.0, 468.0))
            .radius(22.0)
            .pt(14.0)
            .pb(14.0)
            .gap(12.0),
    );
    sheet = super::sheets::overlay_motion(sheet, look, Transition::offset(36.0, 0.0));
    let head = row()
        .w_full()
        .px(18.0)
        .gap(10.0)
        .center_y()
        .child(status_capsule(task, state.finishing(&task.id)))
        .child(label(task.reference(), MONO, text_3()))
        .child(el().grow(1.0))
        .child(super::task_detail::more_button())
        .child(round("close-panel", messages::common_close(), &icons::CLOSE, request_close));
    let mut body = col()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .px(24.0)
        .gap(18.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .children(panel.extra.detail_error.as_ref().map(|message| label(message, META, glut()).wrap().role("status")))
        .children(super::asse::task_routine_link(task))
        // A choice is clicked, not read: the options come first.
        .children(answers(state, task))
        .child(super::task_detail::editor(state, panel, TextField::Title))
        .child(super::task_detail::editor(state, panel, TextField::Body))
        .children(super::task_detail::more(state, panel))
        .children(super::task_detail::forms(state, panel));
    let stand_active = super::task_detail::has_stand(task) || panel.extra.stand.is_some();
    if stand_active {
        body = body.child(super::task_detail::stand(state, panel));
    }
    body = body.children(super::memo::detail(state, task));
    if let Some(blocker) = &task.blocker {
        let unblock = task.clone();
        body = body.child(
            row()
                .w_full()
                .padding(12.0)
                .gap(10.0)
                .radius(14.0)
                .fill(bernstein().alpha(0.1))
                .border(1.0, bernstein().alpha(0.4))
                .child(icon(&icons::BLOCK, 16.0, bernstein()))
                .child(label(blocker, BODY, bernstein()).wrap().grow(1.0).min_w(0.0))
                .child(ghost("unblock", messages::desktop_task_detail_unblock(), None, move |s: &mut State, tx| {
                    s.submit(Edit::Unblock(unblock.clone()), Submitted::None, tx)
                })),
        );
    }
    body = body.child(people(state, task)).child(fields(state, task)).child(actions(state, panel))
        .children(super::task_detail::creator(state, task));
    body = body.child(super::task_detail::links(state, panel));
    body = body.children(super::time::task_panel_time(state, task));
    body = body.children(super::task_detail::dispatch(state, task));
    body = body.children(state.area_on("runner").then(|| super::task_detail::run_section(state, panel.extra.runs.as_ref(), false)).flatten())
        .child(comments(state, panel))
        .child(super::task_detail::history(state, panel));
    if !stand_active && !matches!(task.status, Status::Draft | Status::Trash) {
        body = body.child(super::task_detail::stand(state, panel));
    }
    // In the sheet's content column; Enter sends, Shift+Enter breaks the line.
    let footer = row()
        .w_full()
        .px(24.0)
        .gap(8.0)
        .items_end()
        .child(
            super::compose_fields::message(&panel.input, "comment-input", messages::desktop_task_detail_comment_placeholder(), 44.0)
                .grow(1.0)
                .min_w(0.0)
                .on_edit(|state: &mut State| &mut state.panel.as_mut().unwrap().input)
                .on_submit(State::comment),
        )
        .children(mic(state, crate::dictate::Spot::Comment).map(|mic| mic.mb(6.0)))
        .child(
            theme::orb(state.art.as_ref(), 40.0)
                .mb(2.0)
                .key("send-comment")
                .role("button")
                .label(messages::desktop_task_detail_send())
                .focusable(true)
                .press_on_return()
                .press_scale(0.92)
                .on_press_tx(State::comment)
                .child(icon(&icons::ARROW_UP, 16.0, on_chrome())),
        );
    sheet = sheet.child(head).child(body).child(footer);
    // Clicks beside the sheet close it.
    super::file_drop::Place::Refuse.target(overlay_fade(el().key("detail-overlay")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).modal_trap()))
        .on_escape(State::dismiss_panel)
        .child(
            layer()
                .fill(shade(0.25))
                .on_press_tx(State::dismiss_panel),
        )
        .child(sheet)
}

fn request_close(state: &mut State, tx: &mut Tx) {
    if let Some(panel) = &mut state.panel
        && panel.has_draft()
    {
        panel.confirm_discard = true;
        tx.focus_when_shown("task-discard-stay", true);
    } else {
        state.panel = None;
        tx.blur();
    }
}

pub(super) fn discard_dialog(panel: &Panel, look: Look) -> Option<El> {
    panel.confirm_discard.then(|| super::time::modal_shell(
        "task-discard", messages::web_tasks_not_saved_title(), 480.0, look,
        |s, _| { if let Some(panel) = &mut s.panel { panel.confirm_discard = false; } },
        col().gap(12.0)
            .children(panel.extra.inline.as_ref().and_then(|inline| inline.error.as_deref())
                .map(|error| label(error, BODY, text_2()).wrap()))
            .child(row().w_full().justify_end().gap(8.0)
                .child(ghost("task-discard-leave", messages::web_tasks_discard_and_leave(), None, |s, tx| {
                    s.panel = None;
                    tx.blur();
                }))
                .child(ghost("task-discard-stay", messages::web_tasks_stay_and_keep(), None, |s, _| {
                    if let Some(panel) = &mut s.panel { panel.confirm_discard = false; }
                }))),
    ))
}

fn status_capsule(task: &Task, finishing: bool) -> El {
    let caption = if task.blocker.is_some() { messages::desktop_task_detail_blocked() } else { task.status.label() };
    row()
        .h(32.0)
        .pl(7.0)
        .pr(12.0)
        .gap(8.0)
        .center_y()
        .radius(999.0)
        .fill(fill_1())
        .border(1.0, line_strong())
        .child(ring(task, 18.0, finishing))
        .child(label(caption, META_STRONG, text_1()))
}

fn people(state: &State, task: &Task) -> El {
    let data = state.model.data.as_ref();
    let assignee = data.and_then(|d| d.actor(task.assignee_id.as_deref(), task.assignee.as_deref()));
    let mine = data.is_some_and(|d| d.mine(task));
    let role = match (assignee.is_some(), task.status) {
        (false, _) => messages::desktop_task_detail_unassigned_prompt(),
        (true, Status::Doing) => messages::desktop_task_detail_doing_role(),
        (true, Status::Review) => messages::desktop_task_detail_awaiting_approval(),
        (true, Status::Draft) => messages::desktop_task_detail_should_decide(),
        _ => messages::desktop_task_detail_next_to_act(),
    };
    let name = assignee.map(|a| a.display().to_string()).unwrap_or_else(|| messages::desktop_task_detail_unassigned().into());
    let pick = task.clone();
    let mut line = row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(
            row()
                .key("pick-assignee")
                .role("button")
                .label(messages::desktop_task_detail_assignee())
                .focusable(true)
                .press_on_return()
                .grow(1.0)
                .min_w(0.0)
                .padding(4.0)
                .gap(12.0)
                .center_y()
                .radius(999.0)
                .hover_fill(fill_1())
                .on_press_tx(move |s: &mut State, _| {
                    s.picker = Some(Picker { pick: Pick::Assign(pick.clone()), selected: 0 })
                })
                .child(avatar(assignee, 40.0))
                .child(
                    col()
                        .min_w(0.0)
                        .child(label(name, STRONG, text_1()).truncate())
                        .child(label(role, META, text_3())),
                ),
        );
    let claimed = task.clone();
    if assignee.is_none() {
        line = line.child(ghost("claim", messages::desktop_task_detail_claim(), Some(&icons::USER), move |s: &mut State, tx| {
            s.submit(Edit::Claim(claimed.clone()), Submitted::None, tx)
        }));
    } else if mine {
        line = line.child(ghost("release", messages::desktop_task_detail_release(), None, move |s: &mut State, tx| {
            s.submit(Edit::Release(claimed.clone()), Submitted::None, tx)
        }));
    }
    line
}

fn field(key: &str, content: El, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    row()
        .key(key)
        .role("button")
        .focusable(true)
        .press_on_return()
        .h(32.0)
        .px(11.0)
        .gap(7.0)
        .center_y()
        .radius(999.0)
        .fill(fill_1())
        .border(1.0, line())
        .hover_border(line_strong())
        .hover_fill(fill_2())
        .press_scale(0.965)
        .motion(rune::tok::motion::SNAPPY)
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .on_press_tx(press)
        .child(content)
}

fn fields(state: &State, task: &Task) -> El {
    let data = state.model.data.as_ref();
    let project = data.and_then(|d| d.project(task));
    let picker = |pick: Pick| {
        move |s: &mut State, _: &mut Tx| s.picker = Some(Picker { pick: pick.clone(), selected: 0 })
    };
    let mut chips = row().w_full().gap(6.0).flex_wrap();
    chips = chips.child(
        field(
            "field-project",
            row()
                .gap(7.0)
                .center_y()
                .children(project.map(|p| bead(project_hue(data, p), 7.0)))
                .child(label(project.map_or(messages::desktop_task_detail_no_project(), |p| p.name.as_str()), META_STRONG, text_1())),
            picker(Pick::Project(task.clone())),
        )
        .label(messages::labels_field_project()),
    );
    chips = chips.child(
        field(
            "field-weight",
            row()
                .gap(7.0)
                .center_y()
                .child(weight_bars(task.weight.as_deref(), text_2()))
                .child(label(crate::api::weight_label(task.weight.as_deref()), META_STRONG, text_1())),
            picker(Pick::Weight(task.clone())),
        )
        .label(messages::labels_field_weight()),
    );
    let high = task.priority == Priority::High;
    let mut priority = field(
        "field-priority",
        row()
            .gap(7.0)
            .center_y()
            .child(icon(&icons::FLAG, 13.0, if high { glut() } else { text_2() }))
            .child(label(task.priority.label(), META_STRONG, if high { glut_ink() } else { text_1() })),
        picker(Pick::Priority(task.clone())),
    )
    .label(messages::desktop_task_detail_priority());
    if high {
        priority = priority.fill(glut().alpha(0.14)).border(1.0, glut().alpha(0.45));
    }
    chips = chips.child(priority);
    let due = task
        .due_on
        .as_deref()
        .and_then(due_label)
        .map_or(messages::desktop_task_detail_no_due_date().to_string(), |(d, _)| d);
    chips = chips.child(
        field(
            "field-due",
            row()
                .gap(7.0)
                .center_y()
                .child(icon(&icons::CALENDAR, 13.0, text_2()))
                .child(label(due, META_STRONG, text_1())),
            picker(Pick::Due(task.clone())),
        )
        .label(messages::labels_field_due()),
    );
    // The planned day, as on the web: a chip while the task is open and planned.
    if crate::plan::plannable(task)
        && let Some((day, _)) = task.planned_on.as_deref().and_then(due_label)
    {
        let planned = task.clone();
        chips = chips.child(
            field(
                "field-plan",
                row().gap(7.0).center_y()
                    .child(icon(&icons::TODAY, 13.0, strom()))
                    .child(label(messages::desktop_task_detail_planned_day(day), META_STRONG, text_1())),
                move |s: &mut State, _: &mut Tx| s.open_plan_picker(planned.clone()),
            )
            .label(messages::desktop_task_detail_planned())
            .fill(strom().alpha(0.14))
            .border(1.0, strom().alpha(0.35)),
        );
    }
    chips = chips.children(super::task_detail::side(state, task));
    if let Some(idea_num) = task.idea {
        chips = chips.child(
            field(
                &format!("field-idea-{idea_num}"),
                row()
                    .gap(7.0)
                    .center_y()
                    .child(icon(&icons::BULB, 13.0, strom()))
                    .child(label(messages::desktop_task_detail_originating_idea(idea_num), META_STRONG, text_1())),
                move |s: &mut State, tx| s.open_idea(idea_num, tx),
            )
            .label(messages::desktop_task_detail_origin()),
        );
    }
    for tag in task.tags.iter().flatten() {
        chips = chips.child(chip(label(format!("#{tag}"), META, text_2())));
    }
    chips
}

fn actions(state: &State, panel: &Panel) -> El {
    let task = &panel.task;
    if let Some(note) = &panel.closing {
        return col()
            .w_full()
            .padding(14.0)
            .gap(10.0)
            .radius(16.0)
            .fill(contrast().alpha(0.04))
            .border(1.0, line())
            .child(label(messages::desktop_task_detail_evidence_prompt(), META_STRONG, text_1()))
            .child(
                super::input(note, "close-note", messages::desktop_task_detail_evidence(), messages::desktop_task_detail_evidence_placeholder())
                    .on_edit(|s: &mut State| s.panel.as_mut().unwrap().closing.as_mut().unwrap())
                    .on_submit(State::close_with_note),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(label(
                        if task.weight.as_deref() == Some("big") {
                            messages::desktop_task_detail_big_approval()
                        } else {
                            messages::desktop_task_detail_evidence_history()
                        },
                        META,
                        text_3(),
                    ).grow(1.0))
                    .child(primary(state, "confirm-done", messages::labels_status_done(), 120.0, State::close_with_note)),
            );
    }
    if let Some(text) = &panel.blocking {
        return col()
            .w_full()
            .padding(14.0)
            .gap(10.0)
            .radius(16.0)
            .fill(bernstein().alpha(0.06))
            .border(1.0, bernstein().alpha(0.3))
            .child(label(messages::desktop_task_detail_blocker_prompt(), META_STRONG, text_1()))
            .child(
                super::input(text, "block-text", messages::desktop_task_detail_blocker(), messages::desktop_task_detail_blocker_example())
                    .on_edit(|s: &mut State| s.panel.as_mut().unwrap().blocking.as_mut().unwrap())
                    .on_submit(State::block_with_text),
            )
            .child(row().w_full().justify_end().child(ghost(
                "confirm-block",
                messages::desktop_task_detail_block(),
                Some(&icons::BLOCK),
                State::block_with_text,
            )));
    }
    let mut row_ = row().w_full().gap(8.0).flex_wrap();
    let status = |key: &str, caption: &str, glyph: Option<&'static rune::Icon>, next: Status| {
        let moved = task.clone();
        ghost(key, caption, glyph, move |s: &mut State, tx| s.task_status(moved.clone(), next, tx))
    };
    match task.status {
        Status::Draft => {
            row_ = row_
                .child(status("approve", messages::desktop_task_detail_approve(), Some(&icons::CHECK), Status::Todo))
                .child(status("reject", messages::desktop_task_detail_discard(), Some(&icons::TRASH), Status::Done));
        }
        Status::Review => {
            let rejected = task.clone();
            row_ = row_
                .child(status("approve", messages::desktop_task_detail_approve(), Some(&icons::CHECK), Status::Done))
                .child(ghost("reject", messages::desktop_task_detail_hand_back(), None, move |s: &mut State, tx| {
                    s.submit(Edit::Reject(rejected.clone()), Submitted::None, tx)
                }));
        }
        Status::Done => return row_.child(status("reopen", messages::desktop_task_detail_reopen(), None, Status::Todo)),
        Status::Trash => return row_,
        _ => {
            row_ = row_.child(
                ghost("start-close", messages::desktop_task_detail_complete(), Some(&icons::CHECK), |s: &mut State, tx| {
                    if let Some(panel) = &mut s.panel {
                        panel.activate_editor(crate::PanelEditor::Closing);
                        panel.closing = Some(TextEdit::default());
                    }
                    tx.focus("close-note", true);
                }),
            );
            if task.status != Status::Doing {
                row_ = row_.child(status("start", messages::desktop_task_detail_start(), Some(&icons::PLAY), Status::Doing));
            }
            if task.blocker.is_none() {
                row_ = row_.child(ghost("start-block", messages::desktop_task_detail_block_action(), Some(&icons::BLOCK), |s: &mut State, tx| {
                    if let Some(panel) = &mut s.panel {
                        panel.activate_editor(crate::PanelEditor::Blocking);
                        panel.blocking = Some(TextEdit::default());
                    }
                    tx.focus("block-text", true);
                }));
            }
            if task.status == Status::Backlog {
                row_ = row_.child(status("to-today", messages::desktop_task_detail_move_to_today(), None, Status::Todo));
            } else {
                row_ = row_.child(status("to-backlog", messages::labels_status_backlog(), Some(&icons::BACKLOG), Status::Backlog));
            }
        }
    }
    row_
}

fn comments(state: &State, panel: &Panel) -> El {
    let data = state.model.data.as_ref();
    let filter = panel.extra.author.as_deref().unwrap_or(messages::nav_all());
    let mut list = col().w_full().gap(14.0).pb(8.0).child(row().w_full().center_y()
        .child(label(messages::desktop_task_detail_comments(), META_STRONG, text_2()).grow(1.0))
        .child(ghost("comment-filter", filter, None, |state, tx| {
            state.picker = Some(Picker { pick: Pick::PanelAuthor, selected: 0 });
            tx.blur();
        })));
    match &panel.comments {
        None => return list.child(label(messages::desktop_task_detail_comments_loading(), META, text_3())),
        Some(comments) if comments.is_empty() => {
            return list.child(label(messages::desktop_task_detail_no_comments(), META, text_3()));
        }
        Some(comments) => {
            for comment in comments.iter().filter(|comment| {
                panel.extra.author.as_ref().is_none_or(|handle| {
                    data.and_then(|data| data.actor(comment.author_id.as_deref(), comment.author.as_deref()))
                        .is_some_and(|actor| &actor.handle == handle)
                })
            }) {
                list = list.child(comment_view(state, data, &panel.task, comment));
            }
        }
    }
    list
}

fn comment_view(state: &State, data: Option<&crate::api::Snapshot>, task: &Task, comment: &Comment) -> El {
    let author = data.and_then(|d| d.actor(comment.author_id.as_deref(), comment.author.as_deref()));
    let agent = author.is_some_and(|a| a.agent()) || comment.actor_kind.as_deref() == Some("agent");
    let name = author
        .map(|a| a.display().to_string())
        .or_else(|| comment.author.clone())
        .unwrap_or_else(|| messages::desktop_task_detail_unknown().into());
    let mut head = row().gap(8.0).center_y();
    if agent {
        head = head
            .child(icon(&icons::SPARK, 10.0, hex(SCHIMMER[0])).label(messages::labels_weight_easy_hint()))
            .child(label(name, MONO.lh(18.0), text_1()));
    } else {
        head = head.child(label(name, META_STRONG, text_1()));
    }
    if let Some(age) = ago(comment.created_at.as_deref()) {
        head = head.child(label(age, META, text_3()));
    }
    let mut content = col().grow(1.0).min_w(0.0).gap(4.0).child(head);
    if comment.suggestion() {
        let resolved = comment.resolved_at.is_some();
        let mut card = col()
            .w_full()
            .padding(12.0)
            .gap(10.0)
            .radius(14.0)
            .fill(contrast().alpha(0.05))
            .border(1.0, hex(SCHIMMER[1]).alpha(0.4))
            .child(label(if resolved { messages::desktop_task_detail_suggestion_resolved() } else { messages::desktop_task_detail_suggestion() }, EYEBROW, hex(SCHIMMER[0])))
            .child(patch_view(comment.patch.as_ref(), task));
        if !resolved {
            if let Some(id) = comment.id.clone() {
                let (apply_task, drop_task, drop_id) = (task.clone(), task.clone(), id.clone());
                card = card.child(
                    row()
                        .gap(8.0)
                        .child(ghost(&format!("apply-{id}"), messages::desktop_task_detail_accept(), Some(&icons::CHECK), move |s: &mut State, tx| {
                            s.submit(Edit::Suggestion(apply_task.clone(), id.clone(), true), Submitted::None, tx)
                        }))
                        .child(ghost(&format!("dismiss-{drop_id}"), messages::desktop_task_detail_discard(), None, move |s: &mut State, tx| {
                            s.submit(Edit::Suggestion(drop_task.clone(), drop_id.clone(), false), Submitted::None, tx)
                        })),
                );
            }
        } else {
            card = card.opacity(0.6);
        }
        content = content.child(card);
    } else if agent {
        content = content.child(
            label(&comment.body, BODY, text_1())
                .w_full()
                .wrap()
                .selectable(true)
                .padding(12.0)
                .radius(12.0)
                .fill(contrast().alpha(0.05))
                .border_sides([0.0, 0.0, 0.0, 2.0], hex(SCHIMMER[1])),
        );
    } else {
        content = content.child(label(&comment.body, BODY, text_1()).w_full().wrap().selectable(true));
    }
    let _ = state;
    row().w_full().gap(12.0).items_start().child(avatar(author, 28.0)).child(content)
}

/// The fields a suggestion changes, old value struck through above the new one.
pub fn patch_view(patch: Option<&Value>, task: &Task) -> El {
    let mut list = col().w_full().gap(8.0);
    let Some(fields) = patch.and_then(Value::as_object) else {
        return list.child(label(messages::desktop_task_detail_task_change(), BODY, text_2()));
    };
    let base = fields.get("base").and_then(Value::as_object);
    for (key, value) in fields.iter().filter(|(k, _)| k.as_str() != "base") {
        let name = match key.as_str() {
            "title" => messages::errors_field_timeline_title(),
            "body" => messages::errors_field_timeline_body(),
            "priority" => messages::desktop_task_detail_priority(),
            "weight" => messages::labels_field_weight(),
            "dueOn" => messages::labels_field_due(),
            "project" => messages::labels_field_project(),
            "side" => messages::project_task_side_sides(),
            other => other,
        };
        let show = |v: Option<&Value>| match v {
            Some(Value::String(s)) if key == "side" && s == "sales" =>
                messages::project_task_side_sales().into(),
            Some(Value::String(s)) if key == "side" && s == "produkt" =>
                messages::project_task_side_product().into(),
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => "–".into(),
            Some(other) => other.to_string(),
        };
        let before = base
            .and_then(|b| b.get(key))
            .map(|v| show(Some(v)))
            .or_else(|| (key == "title").then(|| task.title.clone()))
            .unwrap_or_else(|| "–".into());
        let after = show(Some(value));
        list = list.child(
            col()
                .w_full()
                .gap(3.0)
                .child(label(name, EYEBROW, text_3()))
                .child(
                    rune::text(&before)
                        .font(BODY)
                        .color(text_3())
                        .strike(0, before.len(), Some(text_3()))
                        .w_full()
                        .wrap(),
                )
                .child(label(after, STRONG, text_1()).w_full().wrap()),
        );
    }
    list
}

/// The question on a task, first in the sheet: one click answers it, closes the sheet and says
/// where the answer went. "Etwas anderes" puts the caret in the comment field, which sends on
/// Enter. The server takes one option per task (`task.answer`), so there is no multiple choice.
fn answers(state: &State, task: &Task) -> Option<El> {
    if let Some(answer) = &task.answer {
        return Some(
            row()
                .key("panel-answered")
                .gap(8.0)
                .center_y()
                .child(icon(&icons::CHECK, 14.0, minze()))
                .child(label(messages::desktop_task_detail_answer_label(), META, text_2()))
                .child(label(answer, STRONG, minze())),
        );
    }
    let options = task.options.as_ref().filter(|o| !o.is_empty())?;
    if matches!(task.status, Status::Done | Status::Trash)
        || !state.model.data.as_ref().is_some_and(|data| task.assignee_id.is_none() || data.mine(task))
    {
        return None;
    }
    let mut list = col().key("panel-answers").w_full().gap(6.0).child(label(messages::desktop_task_detail_question(), META_STRONG, text_2()));
    for (index, option) in options.iter().take(4).enumerate() {
        let answered = task.clone();
        let value = option.clone();
        list = list.child(
            row()
                .key(format!("panel-answer-{}", index + 1))
                .role("button")
                .label(option)
                .focusable(true)
                .press_on_return()
                .w_full()
                .min_h(42.0)
                .px(12.0)
                .py(6.0)
                .gap(10.0)
                .center_y()
                .radius(12.0)
                .fill(contrast().alpha(0.06))
                .border(1.0, line_strong())
                .hover_fill(fill_2())
                .press_scale(0.985)
                .on_press_tx(move |s: &mut State, tx| {
                    if s.pending.is_some() {
                        return;
                    }
                    s.submit(Edit::Answer(answered.clone(), value.clone()), Submitted::None, tx);
                    s.panel = None;
                    tx.blur();
                })
                .child(keycap(&(index + 1).to_string()))
                .child(label(option, BODY, text_1()).grow(1.0).min_w(0.0).wrap()),
        );
    }
    list = list.child(
        row()
            .key("panel-answer-other")
            .role("button")
            .label(messages::desktop_task_detail_different_answer())
            .focusable(true)
            .press_on_return()
            .w_full()
            .h(36.0)
            .px(12.0)
            .gap(10.0)
            .center_y()
            .radius(12.0)
            .border(1.0, line())
            .border_dash(4.0, 4.0)
            .hover_fill(fill_1())
            .on_press_tx(|_: &mut State, tx| tx.focus("comment-input", true))
            .child(label(messages::desktop_task_detail_different_answer_placeholder(), BODY, text_2()).grow(1.0))
            .child(label(messages::desktop_task_detail_comment_answer_hint(), META, text_3())),
    );
    Some(list)
}
