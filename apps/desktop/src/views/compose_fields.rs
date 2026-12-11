use crate::i18n::messages;
use super::*;
use crate::{
    Pick, Picker,
    composer::{self, Field},
};

/// A task description. The server never refuses a person's text for its length
/// (packages/core/src/text-limits.ts), so the field does not cap it either.
pub fn multiline(value: &TextEdit, key: &str, caption: &str, height: f32) -> El {
    well(
        text_input(value, BODY)
            .key(key)
            .label(caption)
            .placeholder(caption, text_3())
            .return_inserts_newline(true)
            .w_full()
            .h(height)
            .px(14.0)
            .py(10.0)
            .radius(12.0)
            .color(text_1()),
    )
}

/// A message field (comments, answers): Enter sends, Shift+Enter breaks the line, and it
/// grows with what is typed. Long-form text (a description, a wiki page) uses `multiline`.
/// The server never refuses a person's comment for its length, so the field does not cap it.
pub fn message(value: &TextEdit, key: &str, caption: &str, height: f32) -> El {
    well(
        text_input(value, BODY)
            .key(key)
            .label(caption)
            .placeholder(caption, text_3())
            .w_full()
            .min_h(height)
            .max_h(160.0)
            .px(14.0)
            .py(11.0)
            .radius(14.0)
            .color(text_1()),
    )
}

pub fn fields(state: &State) -> El {
    let task = composer::effective(state);
    let data = state.model.data.as_ref();
    let person = task
        .assignee
        .as_ref()
        .and_then(|handle| data.and_then(|data| data.actor(None, Some(handle))));
    let project = task.project.as_ref().and_then(|slug| {
        data.and_then(|data| data.projects.iter().find(|project| &project.slug == slug))
    });
    let priority = match task.priority {
        Some(crate::api::Priority::High) => messages::labels_priority_high(),
        Some(crate::api::Priority::Low) => messages::labels_priority_low(),
        _ => messages::labels_priority_mid(),
    };
    let people = person.map_or(messages::desktop_capture_nobody(), |person| person.display());
    let project_name = project.map_or(messages::desktop_capture_no_project(), |project| project.name.as_str());
    let due = task
        .due_on
        .as_deref()
        .and_then(due_label)
        .map(|(label, _)| label);
    let mut chips = row().w_full().gap(6.0).center_y().flex_wrap();
    for (field, value) in [
        (Field::Person, Some(people)),
        (Field::Project, Some(project_name)),
        (
            Field::Side,
            task.side
                .as_deref()
                .map(|side| if side == "sales" { messages::labels_side_sales() } else { messages::labels_side_product() }),
        ),
        (
            Field::Weight,
            Some(crate::api::weight_label(task.weight.as_deref())),
        ),
        (Field::Priority, Some(priority)),
        (Field::Due, due.as_deref()),
    ] {
        if field == Field::Side && value.is_none() {
            continue;
        }
        let caption = value.map_or_else(
            || field.label().into(),
            |value| format!("{} · {value}", field.label()),
        );
        chips = chips.child(
            ghost(field.key(), &caption, None, move |state, tx| {
                state.picker = Some(Picker {
                    pick: Pick::ComposerField(field),
                    selected: 0,
                });
                tx.blur();
            })
            .max_w(164.0)
            .min_w(0.0)
            .shrink(),
        );
    }
    let mut fields = col().w_full().gap(10.0);
    let suggestions = composer::suggestions(state);
    if !suggestions.is_empty() {
        let active = state.compose.suggest.min(suggestions.len() - 1);
        let mut list = tile(col().w_full().gap(3.0).padding(5.0).radius(14.0)).role("listbox");
        for (index, (caption, _)) in suggestions.into_iter().enumerate() {
            let item = ghost(
                &format!("compose-token-{index}"),
                &caption,
                None,
                move |state, tx| state.accept_compose_token(index, tx),
            );
            list = list.child(if index == active { lit(item) } else { item });
        }
        fields = fields.child(list);
    }
    fields = fields
        .child(
            row().w_full().gap(6.0).items_start()
                .child(
                    multiline(
                        &state.compose.body,
                        "composer-body",
                        messages::desktop_capture_optional_details(),
                        76.0,
                    )
                    .on_edit(|state: &mut State| &mut state.compose.body)
                    .grow(1.0)
                    .min_w(0.0),
                )
                .children(mic(state, crate::dictate::Spot::ComposeBody)),
        )
        .child(chips);
    if state.compose.custom_due {
        fields = fields.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    input(
                        &state.compose.due,
                        "compose-due-input",
                        messages::desktop_capture_due_on(),
                        crate::plan::date_hint(),
                    )
                    .grow(1.0)
                    .max_len(crate::plan::DATE_WORDS)
                    .on_edit(|state: &mut State| &mut state.compose.due)
                    .on_submit(State::apply_compose_due),
                )
                .child(ghost(
                    "compose-due-apply",
                    messages::desktop_capture_apply(),
                    None,
                    State::apply_compose_due,
                )),
        );
    }
    let count = state.compose.answers.len();
    let mut options = col().w_full().gap(6.0);
    if count > 0 {
        for (index, answer) in state.compose.answers.iter().enumerate() {
            let name = messages::desktop_capture_option_number(index + 1);
            options = options.child(
                input(answer, &format!("compose-option-{index}"), &name, &name)
                    .max_len(crate::text_limits::ANSWER_OPTION)
                    .on_edit(move |state: &mut State| &mut state.compose.answers[index])
                    .on_submit(|state: &mut State, tx| state.create(false, tx)),
            );
        }
        let buttons = row()
            .gap(6.0)
            .children((count < 4).then(|| {
                ghost(
                    "compose-option-add",
                    messages::desktop_capture_add_option(),
                    None,
                    |state, tx| {
                        let index = state.compose.answers.len();
                        if index < 4 {
                            state.compose.answers.push(TextEdit::default());
                            tx.focus(format!("compose-option-{index}"), true);
                        }
                    },
                )
            }))
            .child(ghost(
                "compose-option-clear",
                messages::desktop_capture_remove_answers(),
                None,
                |state, tx| {
                    state.compose.answers.clear();
                    tx.focus("compose-options", true);
                },
            ));
        options = options.child(buttons);
    } else {
        options = options.child(ghost(
            "compose-options",
            messages::desktop_capture_answers(),
            None,
            |state, tx| {
                state.compose.answers = vec![TextEdit::default(), TextEdit::default()];
                tx.focus("compose-option-0", true);
            },
        ));
    }
    fields.child(options)
}
