use crate::i18n::messages;
use super::*;
use super::ideas::IdeaButton;
use crate::{
    api::ideas::{
        decision_reasons, decision_reason_label, find_similar, playbook_assignee_label,
        stage_label,
    },
    ideas::{
        ConcludeExpDraft, DecisionDraft, ExpDialogMode, PlaybookDraft, PlaybookStepDraft,
        QuickIdeaDraft, StartDraftConfirm, StartExpDraft,
        apply_playbook_to_draft, stage_tone_color,
    },
};
use rune::ScrollSpec;

fn dialog_has_draft(state: &State, key: &str) -> bool {
    let ideas = &state.ideas;
    use crate::draft_changed;
    match key {
        "quick-idea-dialog" => ideas.quick.as_ref().is_some_and(|form|
            draft_changed(Some([form.title.text.as_str(), &form.summary.text]), ["", ""])),
        "decision-dialog" => ideas.decision.as_ref().is_some_and(|form| {
            let building = form.decision == "bauen";
            draft_changed(Some(form.learning.text.as_str()), "")
                || draft_changed((!building).then_some(form.failed_assumption.text.as_str()), "")
                || draft_changed((form.decision == "geparkt").then_some([
                    form.revisit_trigger.text.as_str(), &form.revisit_on.text,
                ]), ["", ""])
                || draft_changed((building && form.create_project && form.existing_project.is_none())
                    .then_some(form.project_name.text.as_str()), form.title.as_str())
        }),
        "start-exp-dialog" => ideas.start_exp.as_ref().is_some_and(StartExpDraft::has_draft),
        "conclude-exp-dialog" => ideas.conclude_exp.as_ref().is_some_and(|form|
            draft_changed(Some([form.result.text.as_str(), &form.learning.text]), ["", ""])),
        "playbook-dialog" => ideas.playbook_dialog.as_ref().is_some_and(PlaybookDraft::has_draft),
        _ => false,
    }
}

pub fn overlays(state: &State, look: Look, size: (f32, f32)) -> Vec<El> {
    let mut out = Vec::new();
    if let Some(draft) = &state.ideas.quick {
        out.push(quick_idea_dialog(state, draft, look, size));
    }
    if let Some(draft) = &state.ideas.decision {
        out.push(decision_dialog(state, draft, look, size));
    }
    if let Some(draft) = &state.ideas.start_exp {
        out.push(start_experiment_dialog(state, draft, look, size));
    }
    if let Some(draft) = &state.ideas.start_draft_confirm {
        out.push(start_draft_confirm_dialog(state, draft, look, size));
    }
    if let Some(draft) = &state.ideas.conclude_exp {
        out.push(conclude_experiment_dialog(state, draft, look, size));
    }
    if let Some(draft) = &state.ideas.playbook_dialog {
        out.push(playbook_dialog(state, draft, look, size));
    }
    if let Some((_, num, title)) = &state.ideas.archive_confirm {
        out.push(archive_confirm_dialog(state, *num, title, look, size));
    }
    out
}

pub fn multiline_input(value: &TextEdit, key: &str, caption: &str, hint: &str, min_h: f32) -> El {
    well(
        text_input(value, BODY)
            .key(key)
            .label(caption)
            .return_inserts_newline(true)
            .w_full()
            .min_h(min_h)
            .px(13.0)
            .py(10.0)
            .radius(12.0)
            .color(text_1()),
    )
    .placeholder(hint, text_3())
}

pub fn dialog_shell(
    key: &str,
    title: &str,
    description: Option<&str>,
    width: f32,
    size: (f32, f32),
    look: Look,
    body: El,
    footer: Option<El>,
) -> El {
    let dismiss: fn(&mut crate::ideas::Ideas) = match key {
        "quick-idea-dialog" => |ideas| ideas.quick = None,
        "decision-dialog" => |ideas| ideas.decision = None,
        "start-exp-dialog" => |ideas| ideas.start_exp = None,
        "start-draft-dialog" => |ideas| ideas.start_draft_confirm = None,
        "conclude-exp-dialog" => |ideas| ideas.conclude_exp = None,
        "playbook-dialog" => |ideas| ideas.playbook_dialog = None,
        "archive-idea-dialog" => |ideas| ideas.archive_confirm = None,
        _ => unreachable!("unknown idea dialog: {key}"),
    };
    let close = move |s: &mut State, tx: &mut Tx| {
        dismiss(&mut s.ideas);
        tx.blur();
    };
    let w = (size.0 - 28.0).clamp(320.0, width);
    let max_h = (size.1 - 48.0).clamp(280.0, 740.0);
    let mut head = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(4.0)
        .child(label(title, PANEL, text_1()).wrap());
    if let Some(desc) = description {
        head = head.child(label(desc, META, text_2()).wrap());
    }
    let sheet = theme::sheet(
        col()
            .key(key)
            .role("dialog")
            .label(title)
            .w(w)
            .max_h(max_h)
            .min_h(0.0)
            .padding(22.0)
            .gap(14.0)
            .radius(24.0),
        look.blur,
    )
    .child(
        row()
            .w_full()
            .gap(10.0)
            .items_start()
            .child(head)
            .child(round(
                &format!("{key}-close"),
                messages::common_close(),
                &icons::CLOSE,
                close,
            )),
    )
    .child(
        col()
            .w_full()
            .min_h(0.0)
            .shrink()
            .scroll(ScrollSpec { stick_bottom: false })
            .child(body),
    )
    .children(footer);
    let surface = key.to_owned();
    sheets::dismissible_scrim(&format!("{key}-overlay"), move |s: &mut State, tx| {
            if dialog_has_draft(s, &surface) { tx.blur(); } else { close(s, tx); }
        }).child(
        col()
            .pin(Some(14.0), Some(20.0), Some(14.0), Some(20.0))
            .center()
            .child(sheets::rise(sheet, look, 18.0)),
    )
}

fn error_line(err: Option<&str>) -> Option<El> {
    let msg = err?;
    Some(
        row()
            .key("idea-dialog-error")
            .role("status")
            .w_full()
            .gap(8.0)
            .center_y()
            .child(bead(glut(), 7.0))
            .child(label(msg, META, glut_ink()).wrap().grow(1.0).min_w(0.0)),
    )
}

fn segment_btn(
    key: &str,
    caption: &str,
    active: bool,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let mut btn = row()
        .key(key)
        .role("button")
        .label(caption)
        .a11y_selected(active)
        .focusable(true)
        .press_on_return()
        .h(30.0)
        .px(12.0)
        .center_y()
        .radius(999.0)
        .hover_fill(fill_1())
        .press_scale(0.97)
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .on_press_tx(press)
        .child(label(caption, META_STRONG, if active { text_1() } else { text_2() }));
    if active {
        btn = lit(btn.fill(contrast().alpha(0.08)));
    }
    btn
}

fn danger_btn(key: &str, caption: &str, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    row()
        .key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .h(34.0)
        .px(14.0)
        .center_y()
        .radius(999.0)
        .fill(glut().alpha(0.18))
        .border(1.0, glut().alpha(0.55))
        .hover_fill(glut().alpha(0.28))
        .press_scale(0.965)
        .focus_ring(2.0, 2.0, glut().alpha(0.8))
        .on_press_tx(press)
        .child(label(caption, META_STRONG, glut_ink()))
}

fn quick_idea_dialog(state: &State, draft: &QuickIdeaDraft, look: Look, size: (f32, f32)) -> El {
    let similar = find_similar(&draft.title.text, state.ideas.all_ideas());
    let mut body = col()
        .w_full()
        .gap(12.0)
        .child(
            input(&draft.title, "quick-idea-title", messages::desktop_idea_dialogs_idea(), messages::desktop_idea_dialogs_one_sentence())
                .max_len(crate::text_limits::IDEA_TITLE)
                .on_edit(|s: &mut State| &mut s.ideas.quick.as_mut().unwrap().title)
                .on_submit(|s: &mut State, tx| s.submit_quick_idea(true, tx)),
        )
        .child(
            multiline_input(
                &draft.summary,
                "quick-idea-summary",
                messages::errors_field_idea_summary(),
                messages::desktop_idea_dialogs_problem_prompt(),
                72.0,
            )
            .max_len(crate::text_limits::IDEA_SHORT)
            .on_edit(|s: &mut State| &mut s.ideas.quick.as_mut().unwrap().summary),
        );
    if !similar.is_empty() {
        let mut list = col().w_full().gap(4.0);
        for item in similar {
            let num = item.num;
            let color = stage_tone_color(&item.stage);
            list = list.child(
                row()
                    .key(format!("quick-similar-{num}"))
                    .role("button")
                    .label(&item.title)
                    .focusable(true)
                    .press_on_return()
                    .w_full()
                    .h(32.0)
                    .px(10.0)
                    .gap(8.0)
                    .center_y()
                    .radius(10.0)
                    .hover_fill(fill_2())
                    .idea_reference(num)
                    .child(label(format!("I-{num}"), MONO, text_3()))
                    .child(label(&item.title, META, text_1()).grow(1.0).min_w(0.0).truncate())
                    .child(super::lists::capsule(stage_label(&item.stage), color)),
            );
        }
        body = body.child(
            tile(col().w_full().padding(12.0).gap(6.0).radius(14.0))
                .child(label(messages::desktop_idea_dialogs_similar(), EYEBROW, text_3()))
                .child(list),
        );
    }
    body = body.children(error_line(draft.error.as_deref())).child(
        row()
            .w_full()
            .pt(4.0)
            .gap(8.0)
            .center_y()
            .child(shortcut(&format!("{} ↵", theme::mod_key()), messages::desktop_idea_dialogs_next()))
            .child(el().grow(1.0))
            .child(ghost("quick-idea-cancel", messages::desktop_idea_dialogs_cancel(), None, |s, tx| {
                s.close_idea_dialogs(tx);
            }))
            .child(ghost("quick-idea-next", messages::desktop_idea_dialogs_save_and_next(), None, |s, tx| {
                s.submit_quick_idea(false, tx);
            }))
            .child(primary(state, "quick-idea-submit", messages::desktop_idea_dialogs_record(), 122.0, |s, tx| {
                s.play_user_sound(crate::preferences::Sound::Press);
                s.submit_quick_idea(true, tx);
            })),
    );
    dialog_shell(
        "quick-idea-dialog",
        messages::desktop_idea_dialogs_capture_idea(),
        Some(messages::desktop_idea_dialogs_title_hint()),
        560.0,
        size,
        look,
        body,
        None,
    )
}

fn decision_dialog(state: &State, draft: &DecisionDraft, look: Look, size: (f32, f32)) -> El {
    let tabs = row()
        .padding(3.0)
        .gap(3.0)
        .radius(999.0)
        .fill(shade(0.32))
        .border(1.0, line())
        .child(segment_btn("dec-bauen", messages::desktop_idea_dialogs_build(), draft.decision == "bauen", |s, _| {
            if let Some(d) = &mut s.ideas.decision {
                d.decision = "bauen";
                d.reason = "anderes";
                d.error = None;
            }
        }))
        .child(segment_btn("dec-geparkt", messages::desktop_idea_dialogs_park(), draft.decision == "geparkt", |s, _| {
            if let Some(d) = &mut s.ideas.decision {
                d.decision = "geparkt";
                if d.reason == "anderes" {
                    d.reason = "kein_akutes_problem";
                }
                d.error = None;
            }
        }))
        .child(segment_btn("dec-verworfen", messages::desktop_idea_dialogs_discard(), draft.decision == "verworfen", |s, _| {
            if let Some(d) = &mut s.ideas.decision {
                d.decision = "verworfen";
                if d.reason == "anderes" {
                    d.reason = "kein_akutes_problem";
                }
                d.error = None;
            }
        }));

    let mut body = col().w_full().gap(12.0).child(row().child(tabs));

    // Reason chips
    let mut reasons = row().w_full().gap(6.0).flex_wrap();
    for (code, caption) in decision_reasons() {
        let active = draft.reason == code;
        reasons = reasons.child(segment_btn(
            &format!("dec-reason-{code}"),
            caption,
            active,
            move |s, _| {
                if let Some(d) = &mut s.ideas.decision {
                    d.reason = code;
                }
            },
        ));
    }

    if draft.decision == "bauen" {
        let checked = draft.create_project;
        body = body.child(
            row()
                .key("dec-create-project")
                .role("button")
                .label(messages::desktop_idea_dialogs_create_or_link_project())
                .focusable(true)
                .press_on_return()
                .w_full()
                .gap(10.0)
                .center_y()
                .padding(8.0)
                .radius(12.0)
                .hover_fill(fill_1())
                .on_press_tx(|s: &mut State, _| {
                    if let Some(d) = &mut s.ideas.decision {
                        d.create_project = !d.create_project;
                    }
                })
                .child(
                    el().size(18.0, 18.0)
                        .radius(5.0)
                        .center()
                        .fill(if checked { strom().alpha(0.35) } else { fill_1() })
                        .border(1.2, if checked { strom() } else { line_strong() })
                        .children(checked.then(|| icon(&icons::CHECK, 12.0, text_1()))),
                )
                .child(
                    label(
                        messages::desktop_idea_dialogs_create_or_link_and_transfer(),
                        META,
                        text_1(),
                    )
                    .wrap()
                    .grow(1.0)
                    .min_w(0.0),
                ),
        );
        if checked {
            let mut proj_chips = row().w_full().gap(6.0).flex_wrap().child(segment_btn(
                "dec-proj-new",
                messages::desktop_idea_dialogs_new_product_project(),
                draft.existing_project.is_none(),
                |s, _| {
                    if let Some(d) = &mut s.ideas.decision {
                        d.existing_project = None;
                    }
                },
            ));
            if let Some(data) = &state.model.data {
                for p in &data.projects {
                    let slug = p.slug.clone();
                    let active = draft.existing_project.as_deref() == Some(p.slug.as_str());
                    proj_chips = proj_chips.child(segment_btn(
                        &format!("dec-proj-{}", p.slug),
                        &p.name,
                        active,
                        move |s, _| {
                            if let Some(d) = &mut s.ideas.decision {
                                d.existing_project = Some(slug.clone());
                            }
                        },
                    ));
                }
            }
            let mut box_el = tile(col().w_full().padding(12.0).gap(10.0).radius(14.0))
                .child(label(messages::desktop_idea_dialogs_assign_project(), EYEBROW, text_3()))
                .child(proj_chips);
            if draft.existing_project.is_none() {
                box_el = box_el
                    .child(label(messages::desktop_idea_dialogs_short_project_name(), EYEBROW, text_3()))
                    .child(
                        input(&draft.project_name, "dec-project-name", messages::desktop_idea_dialogs_short_project_name(), messages::desktop_idea_dialogs_project_name())
                            .on_edit(|s: &mut State| &mut s.ideas.decision.as_mut().unwrap().project_name),
                    );
            }
            body = body.child(box_el);
        }
        body = body
            .child(label(messages::desktop_idea_dialogs_reason(), EYEBROW, text_3()))
            .child(reasons)
            .child(label(messages::desktop_idea_dialogs_optional_decision_note(), EYEBROW, text_3()))
            .child(
                multiline_input(
                    &draft.learning,
                    "decision-learning",
                    messages::desktop_idea_dialogs_decision_note(),
                    messages::desktop_idea_dialogs_evidence_prompt(),
                    64.0,
                )
                .on_edit(|s: &mut State| &mut s.ideas.decision.as_mut().unwrap().learning),
            );
    } else {
        body = body
            .child(
                label(
                    messages::desktop_idea_dialogs_decision_hint(),
                    META,
                    text_2(),
                )
                .wrap(),
            )
            .child(label(messages::desktop_idea_dialogs_reason_label(decision_reason_label(draft.reason)), EYEBROW, text_3()))
            .child(reasons)
            .child(label(messages::desktop_idea_dialogs_failed_assumption_prompt(), EYEBROW, text_3()))
            .child(
                multiline_input(
                    &draft.failed_assumption,
                    "decision-failed",
                    messages::desktop_idea_dialogs_failed_assumption(),
                    messages::desktop_idea_dialogs_decision_example(),
                    60.0,
                )
                .on_edit(|s: &mut State| &mut s.ideas.decision.as_mut().unwrap().failed_assumption),
            )
            .child(label(messages::desktop_idea_dialogs_lessons_prompt(), EYEBROW, text_3()))
            .child(
                multiline_input(
                    &draft.learning,
                    "decision-learning",
                    messages::desktop_idea_dialogs_insight(),
                    messages::desktop_idea_dialogs_insight_placeholder(),
                    68.0,
                )
                .on_edit(|s: &mut State| &mut s.ideas.decision.as_mut().unwrap().learning),
            );
        if draft.decision == "geparkt" {
            body = body.child(
                row()
                    .w_full()
                    .gap(10.0)
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(6.0)
                            .child(label(messages::desktop_idea_dialogs_revisit_trigger(), EYEBROW, text_3()))
                            .child(
                                input(
                                    &draft.revisit_trigger,
                                    "decision-revisit-trigger",
                                    messages::desktop_idea_dialogs_trigger(),
                                    messages::desktop_idea_dialogs_trigger_example(),
                                )
                                .on_edit(|s: &mut State| {
                                    &mut s.ideas.decision.as_mut().unwrap().revisit_trigger
                                }),
                            ),
                    )
                    .child(
                        col()
                            .w(165.0)
                            .gap(6.0)
                            .child(label(messages::desktop_idea_dialogs_optional_follow_up(), EYEBROW, text_3()))
                            .child(
                                input(
                                    &draft.revisit_on,
                                    "decision-revisit-on",
                                    messages::desktop_idea_dialogs_date(),
                                    messages::desktop_idea_dialogs_iso_date_placeholder(),
                                )
                                .on_edit(|s: &mut State| {
                                    &mut s.ideas.decision.as_mut().unwrap().revisit_on
                                }),
                            ),
                    ),
            );
        }
    }

    let submit_el = match draft.decision {
        "bauen" => primary(
            state,
            "decision-submit",
            if draft.create_project { messages::desktop_idea_dialogs_build_and_start() } else { messages::desktop_idea_dialogs_move_to_build() },
            if draft.create_project { 210.0 } else { 156.0 },
            |s, tx| s.submit_decision(tx),
        ),
        "verworfen" => danger_btn("decision-submit", messages::desktop_idea_dialogs_discard_idea(), |s, tx| s.submit_decision(tx)),
        _ => primary(state, "decision-submit", messages::desktop_idea_dialogs_park_idea(), 128.0, |s, tx| s.submit_decision(tx)),
    };

    body = body.children(error_line(draft.error.as_deref())).child(
        row()
            .w_full()
            .pt(6.0)
            .gap(8.0)
            .justify_end()
            .center_y()
            .child(ghost("decision-cancel", messages::desktop_idea_dialogs_cancel(), None, |s, tx| {
                s.close_idea_dialogs(tx);
            }))
            .child(submit_el),
    );

    dialog_shell(
        "decision-dialog",
        &messages::desktop_idea_dialogs_decide_idea(draft.num),
        Some(&draft.title),
        580.0,
        size,
        look,
        body,
        None,
    )
}

fn start_experiment_dialog(state: &State, draft: &StartExpDraft, look: Look, size: (f32, f32)) -> El {
    let dialog_title = match &draft.mode {
        ExpDialogMode::EditExisting { .. } => messages::desktop_idea_dialogs_edit_experiment(),
        ExpDialogMode::CreateDraft => messages::desktop_idea_dialogs_custom_experiment(),
        _ => messages::desktop_idea_dialogs_start_from_template(),
    };
    let desc = format!("I-{} · {}", draft.idea_num, draft.idea_title);

    if matches!(draft.mode, ExpDialogMode::PickPlaybook) {
        let suggested_slug = state
            .ideas
            .current_detail()
            .and_then(|b| b.detail.suggested_next_step.playbook.as_deref());
        let mut list = col().w_full().gap(8.0);
        for pb in state.ideas.playbooks() {
            let picked = pb.clone();
            let pb = pb.localized(crate::i18n::lang());
            let is_suggested = suggested_slug == Some(pb.slug.as_str());
            let mut card = tile(
                col()
                    .key(format!("pick-pb-{}", pb.slug))
                    .role("button")
                    .label(&pb.name)
                    .focusable(true)
                    .press_on_return()
                    .w_full()
                    .padding(13.0)
                    .gap(6.0)
                    .radius(14.0),
            )
            .hover_border(line_strong())
            .press_scale(0.985)
            .on_press_tx(move |s: &mut State, tx| {
                let language = s.workspace_language();
                if let Some(d) = &mut s.ideas.start_exp {
                    apply_playbook_to_draft(d, picked.clone(), language);
                }
                tx.focus("exp-hypothesis", true);
            })
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(label(&pb.name, STRONG, text_1()).grow(1.0).min_w(0.0).truncate())
                    .child(label(&pb.duration_label, MONO, text_3())),
            )
            .child(label(&pb.when_to_use, META, text_2()).wrap())
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(label(messages::desktop_idea_dialogs_step_count(pb.steps.len() as i64), META, text_3()))
                    .children(is_suggested.then(|| super::lists::capsule(messages::desktop_idea_dialogs_recommended(), minze())))
                    .children(pb.notice.as_ref().map(|_| super::lists::capsule(messages::desktop_idea_dialogs_legal_notice(), bernstein()))),
            );
            if is_suggested {
                card = card.border(1.0, strom().alpha(0.55));
            }
            list = list.child(card);
        }
        let body = col()
            .w_full()
            .gap(12.0)
            .child(
                label(
                    messages::desktop_idea_dialogs_pick_template_step(),
                    META,
                    text_2(),
                )
                .wrap(),
            )
            .child(list)
            .child(
                row()
                    .w_full()
                    .pt(6.0)
                    .gap(8.0)
                    .center_y()
                    .child(ghost("exp-custom-draft", messages::desktop_idea_dialogs_no_template(), None, |s, tx| {
                        if let Some(d) = &mut s.ideas.start_exp {
                            d.mode = ExpDialogMode::CreateDraft;
                            d.error = None;
                        }
                        tx.focus("exp-title", true);
                    }))
                    .child(el().grow(1.0))
                    .child(ghost("exp-pick-close", messages::common_close(), None, |s, tx| {
                        s.close_idea_dialogs(tx);
                    })),
            );
        return dialog_shell("start-exp-dialog", dialog_title, Some(&desc), 660.0, size, look, body, None);
    }

    let mut body = col().w_full().gap(12.0);
    if let ExpDialogMode::StartPlaybook(pb) = &draft.mode {
        let viewer = pb.localized(crate::i18n::lang());
        body = body.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(super::lists::capsule(&pb.name, text_1()))
                .child(label(&viewer.duration_label, MONO, text_3()))
                .child(el().grow(1.0))
                .child(ghost("exp-other-pb", messages::desktop_idea_dialogs_another_template(), None, |s, _| {
                    if let Some(d) = &mut s.ideas.start_exp {
                        d.mode = ExpDialogMode::PickPlaybook;
                    }
                })),
        );
        if pb.slug == "prototyp-48h" && draft.prototype_warning {
            let checked = draft.override_warning;
            body = body.child(
                col()
                    .w_full()
                    .padding(14.0)
                    .gap(8.0)
                    .radius(14.0)
                    .fill(bernstein().alpha(0.12))
                    .border(1.0, bernstein().alpha(0.45))
                    .child(label(messages::desktop_idea_dialogs_validate_demand(), STRONG, bernstein()))
                    .child(
                        label(
                            messages::desktop_idea_dialogs_prototype_risk(),
                            META,
                            text_2(),
                        )
                        .wrap(),
                    )
                    .child(
                        row()
                            .key("exp-override-warning")
                            .role("button")
                            .label(messages::desktop_idea_dialogs_acknowledge_prototype())
                            .focusable(true)
                            .press_on_return()
                            .gap(8.0)
                            .center_y()
                            .on_press_tx(|s: &mut State, _| {
                                if let Some(d) = &mut s.ideas.start_exp {
                                    d.override_warning = !d.override_warning;
                                }
                            })
                            .child(
                                el().size(18.0, 18.0)
                                    .radius(5.0)
                                    .center()
                                    .fill(if checked { bernstein().alpha(0.35) } else { fill_1() })
                                    .border(1.2, bernstein())
                                    .children(checked.then(|| icon(&icons::CHECK, 12.0, text_1()))),
                            )
                            .child(label(messages::desktop_idea_dialogs_acknowledge_prototype(), META_STRONG, text_1())),
                    ),
            );
        }
        if let Some(notice) = &viewer.notice {
            body = body.child(
                el().w_full()
                    .padding(12.0)
                    .radius(12.0)
                    .fill(fill_1())
                    .border(1.0, bernstein().alpha(0.3))
                    .child(label(notice, META, text_2()).wrap()),
            );
        }
    }

    if matches!(draft.mode, ExpDialogMode::CreateDraft | ExpDialogMode::EditExisting { .. }) {
        body = body
            .child(label(messages::errors_field_timeline_title(), EYEBROW, text_3()))
            .child(
                input(&draft.title, "exp-title", messages::errors_field_timeline_title(), messages::desktop_idea_dialogs_experiment_name())
                    .on_edit(|s: &mut State| &mut s.ideas.start_exp.as_mut().unwrap().title),
            );
    }

    body = body
        .child(label(messages::desktop_idea_dialogs_hypothesis_prompt(), EYEBROW, text_3()))
        .child(
            multiline_input(&draft.hypothesis, "exp-hypothesis", messages::desktop_idea_dialogs_hypothesis(), messages::desktop_idea_dialogs_hypothesis_example(), 62.0)
                .on_edit(|s: &mut State| &mut s.ideas.start_exp.as_mut().unwrap().hypothesis)
                .on_input_change(|s: &mut State, _| {
                    if let Some(draft) = &mut s.ideas.start_exp {
                        draft.changes.hypothesis = true;
                    }
                }),
        )
        .child(
            row()
                .w_full()
                .gap(10.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(6.0)
                        .child(label(messages::desktop_idea_dialogs_metric(), EYEBROW, text_3()))
                        .child(
                            multiline_input(&draft.metric, "exp-metric", messages::desktop_idea_dialogs_metric(), messages::desktop_idea_dialogs_metric_prompt(), 82.0)
                                .on_edit(|s: &mut State| &mut s.ideas.start_exp.as_mut().unwrap().metric)
                .on_input_change(|s: &mut State, _| {
                    if let Some(draft) = &mut s.ideas.start_exp {
                        draft.changes.metric = true;
                    }
                }),
                        ),
                )
                .child(
                    col()
                        .w(165.0)
                        .gap(6.0)
                        .child(label(messages::desktop_idea_dialogs_timebox_until(), EYEBROW, text_3()))
                        .child(
                            input(&draft.due_on, "exp-due", messages::desktop_idea_dialogs_timebox_until(), messages::desktop_idea_dialogs_iso_date_placeholder())
                                .on_edit(|s: &mut State| &mut s.ideas.start_exp.as_mut().unwrap().due_on),
                        ),
                ),
        )
        .child(label(messages::desktop_idea_dialogs_locked_threshold(), EYEBROW, text_3()))
        .child(
            multiline_input(&draft.threshold, "exp-threshold", messages::desktop_idea_dialogs_threshold(), messages::desktop_idea_dialogs_threshold_example(), 72.0)
                .on_edit(|s: &mut State| &mut s.ideas.start_exp.as_mut().unwrap().threshold)
                .on_input_change(|s: &mut State, _| {
                    if let Some(draft) = &mut s.ideas.start_exp {
                        draft.changes.threshold = true;
                    }
                }),
        );

    if let ExpDialogMode::EditExisting { running: true, initial_threshold, .. } = &draft.mode {
        if draft.threshold.text.trim() != initial_threshold {
            body = body
                .child(label(messages::desktop_idea_dialogs_threshold_change_reason(), EYEBROW, bernstein()))
                .child(
                    input(
                        &draft.threshold_reason,
                        "exp-threshold-reason",
                        messages::desktop_idea_dialogs_change_reason(),
                        messages::desktop_idea_dialogs_threshold_change_prompt(),
                    )
                    .on_edit(|s: &mut State| &mut s.ideas.start_exp.as_mut().unwrap().threshold_reason),
                );
        }
    }

    // Open assumptions checklist
    if let Some(bundle) = state.ideas.current_detail() {
        let open_ass: Vec<_> = bundle
            .detail
            .assumptions
            .iter()
            .filter(|a| a.state == "offen" || a.state == "wird_geprueft")
            .collect();
        if !open_ass.is_empty() {
            let mut list = col().w_full().gap(6.0);
            for a in open_ass {
                let aid = a.id.clone();
                let checked = draft.assumption_ids.contains(&a.id);
                list = list.child(
                    tile(
                        row()
                            .key(format!("exp-ass-{}", a.id))
                            .role("button")
                            .label(&a.statement)
                            .focusable(true)
                            .press_on_return()
                            .w_full()
                            .padding(10.0)
                            .gap(10.0)
                            .center_y()
                            .radius(12.0),
                    )
                    .on_press_tx(move |s: &mut State, _| {
                        if let Some(d) = &mut s.ideas.start_exp {
                            if let Some(pos) = d.assumption_ids.iter().position(|id| id == &aid) {
                                d.assumption_ids.remove(pos);
                            } else {
                                d.assumption_ids.push(aid.clone());
                            }
                        }
                    })
                    .child(
                        el().size(18.0, 18.0)
                            .radius(5.0)
                            .center()
                            .fill(if checked { strom().alpha(0.35) } else { fill_1() })
                            .border(1.2, if checked { strom() } else { line_strong() })
                            .children(checked.then(|| icon(&icons::CHECK, 12.0, text_1()))),
                    )
                    .child(label(&a.statement, META, text_1()).wrap().grow(1.0).min_w(0.0))
                    .children(a.is_riskiest.then(|| super::lists::capsule(messages::desktop_idea_dialogs_riskiest(), glut()))),
                );
            }
            body = body
                .child(label(messages::desktop_idea_dialogs_tested_assumptions(), EYEBROW, text_3()))
                .child(list);
        }
    }

    if let ExpDialogMode::StartPlaybook(pb) = &draft.mode {
        let mut steps_el = col().w_full().gap(4.0);
        for s in &pb.steps {
            steps_el = steps_el.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(label(messages::desktop_ideas_day_offset_compact(s.day_offset), MONO, text_3()))
                    .child(label(&s.title, META, text_1()).grow(1.0).min_w(0.0).wrap())
                    .child(label(playbook_assignee_label(&s.default_assignee), META, text_3())),
            );
        }
        body = body.child(
            tile(col().w_full().padding(12.0).gap(6.0).radius(14.0))
                .child(label(messages::desktop_idea_dialogs_tasks_to_create(pb.steps.len()), EYEBROW, text_3()))
                .child(steps_el),
        );
    }

    body = body.children(error_line(draft.error.as_deref()));

    let footer = match &draft.mode {
        ExpDialogMode::EditExisting { .. } => row()
            .w_full()
            .pt(6.0)
            .gap(8.0)
            .justify_end()
            .center_y()
            .child(ghost("exp-cancel", messages::desktop_idea_dialogs_cancel(), None, |s, tx| {
                s.close_idea_dialogs(tx);
            }))
            .child(primary(state, "exp-save", messages::settings_save(), 120.0, |s, tx| {
                s.submit_experiment_dialog(false, tx);
            })),
        _ => row()
            .w_full()
            .pt(6.0)
            .gap(8.0)
            .justify_end()
            .center_y()
            .child(ghost("exp-cancel", messages::desktop_idea_dialogs_cancel(), None, |s, tx| {
                s.close_idea_dialogs(tx);
            }))
            .child(ghost("exp-draft-save", messages::desktop_idea_dialogs_save_draft(), None, |s, tx| {
                s.submit_experiment_dialog(false, tx);
            }))
            .child(primary(state, "exp-start-submit", messages::desktop_idea_dialogs_start_experiment(), 168.0, |s, tx| {
                s.submit_experiment_dialog(true, tx);
            })),
    };
    dialog_shell("start-exp-dialog", dialog_title, Some(&desc), 660.0, size, look, body, Some(footer))
}

fn conclude_experiment_dialog(
    state: &State,
    draft: &ConcludeExpDraft,
    look: Look,
    size: (f32, f32),
) -> El {
    let mut summary_card = tile(col().w_full().padding(12.0).gap(6.0).radius(14.0))
        .child(label(&draft.hypothesis, META, text_2()).wrap())
        .child(label(messages::desktop_idea_dialogs_threshold_value(&draft.threshold), META_STRONG, text_1()).wrap());
    if let Some(init) = &draft.initial_threshold {
        if init != &draft.threshold {
            summary_card = summary_card.child(
                label(messages::desktop_idea_dialogs_original_threshold(init), META, bernstein()).wrap(),
            );
        }
    }
    let outcomes = row()
        .padding(3.0)
        .gap(3.0)
        .radius(999.0)
        .fill(shade(0.32))
        .border(1.0, line())
        .child(segment_btn("out-bestanden", messages::desktop_idea_dialogs_passed(), draft.outcome == "bestanden", |s, _| {
            if let Some(c) = &mut s.ideas.conclude_exp {
                c.outcome = "bestanden";
            }
        }))
        .child(segment_btn(
            "out-durchgefallen",
            messages::desktop_idea_dialogs_failed(),
            draft.outcome == "durchgefallen",
            |s, _| {
                if let Some(c) = &mut s.ideas.conclude_exp {
                    c.outcome = "durchgefallen";
                }
            },
        ))
        .child(segment_btn("out-unklar", messages::desktop_idea_dialogs_unclear(), draft.outcome == "unklar", |s, _| {
            if let Some(c) = &mut s.ideas.conclude_exp {
                c.outcome = "unklar";
            }
        }));

    let body = col()
        .w_full()
        .gap(12.0)
        .child(summary_card)
        .child(label(messages::desktop_idea_dialogs_result_input(), EYEBROW, text_3()))
        .child(
            input(
                &draft.result,
                "conclude-result",
                messages::desktop_idea_dialogs_result(),
                messages::desktop_idea_dialogs_result_example(),
            )
            .on_edit(|s: &mut State| &mut s.ideas.conclude_exp.as_mut().unwrap().result),
        )
        .child(label(messages::desktop_idea_dialogs_verdict(), EYEBROW, text_3()))
        .child(row().child(outcomes))
        .child(label(messages::desktop_idea_dialogs_insight_prompt(), EYEBROW, text_3()))
        .child(
            multiline_input(
                &draft.learning,
                "conclude-learning",
                messages::desktop_idea_dialogs_insight(),
                messages::desktop_idea_dialogs_result_next_step_prompt(),
                68.0,
            )
            .on_edit(|s: &mut State| &mut s.ideas.conclude_exp.as_mut().unwrap().learning),
        )
        .children(error_line(draft.error.as_deref()))
        .child(
            row()
                .w_full()
                .pt(6.0)
                .gap(8.0)
                .justify_end()
                .center_y()
                .child(ghost("conclude-cancel", messages::desktop_idea_dialogs_cancel(), None, |s, tx| {
                    s.close_idea_dialogs(tx);
                }))
                .child(primary(state, "conclude-submit", messages::desktop_idea_dialogs_save_review(), 188.0, |s, tx| {
                    s.submit_conclude_experiment(tx);
                })),
        );

    dialog_shell(
        "conclude-exp-dialog",
        messages::desktop_idea_dialogs_review_experiment(),
        Some(&draft.title),
        540.0,
        size,
        look,
        body,
        None,
    )
}

fn playbook_dialog(state: &State, draft: &PlaybookDraft, look: Look, size: (f32, f32)) -> El {
    let language = state.workspace_language();
    let title = match &draft.editing_slug {
        Some(_) => messages::desktop_idea_dialogs_edit_template(&draft.name.text),
        None => messages::desktop_idea_dialogs_create_template().into(),
    };
    let mut steps_col = col().w_full().gap(8.0);
    for (idx, step) in draft.steps.iter().enumerate() {
        let next_assignee = match step.default_assignee {
            "owner" => "agent",
            "agent" => "nobody",
            _ => "owner",
        };
        let next_weight = match step.weight {
            "easy" => "hard",
            "hard" => "big",
            _ => "easy",
        };
        let weight_label = match step.weight {
            "easy" => messages::labels_weight_easy(),
            "hard" => messages::desktop_idea_dialogs_challenging(),
            _ => messages::labels_weight_big(),
        };
        steps_col = steps_col.child(
            tile(col().w_full().padding(10.0).gap(8.0).radius(12.0))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            input(
                                &step.title,
                                &format!("pb-step-title-{idx}"),
                                messages::desktop_idea_dialogs_task_title(),
                                messages::desktop_idea_dialogs_task_title(),
                            )
                                .grow(1.0)
                                .min_w(0.0)
                                .on_edit(move |s: &mut State| {
                                    &mut s.ideas.playbook_dialog.as_mut().unwrap().steps[idx].title
                                })
                                .on_input_change(move |s: &mut State, _| {
                                    if let Some(draft) = &mut s.ideas.playbook_dialog {
                                        draft.steps[idx].preset_title = false;
                                    }
                                }),
                        )
                        .child(round(
                            &format!("pb-step-rm-{idx}"),
                            messages::desktop_idea_dialogs_remove_step(),
                            &icons::TRASH,
                            move |s, _| {
                                if let Some(pb) = &mut s.ideas.playbook_dialog {
                                    if pb.steps.len() > 1 && idx < pb.steps.len() {
                                        pb.steps.remove(idx);
                                    }
                                }
                            },
                        )),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(ghost(
                            &format!("pb-step-asg-{idx}"),
                            playbook_assignee_label(step.default_assignee),
                            None,
                            move |s, _| {
                                if let Some(pb) = &mut s.ideas.playbook_dialog {
                                    pb.steps[idx].default_assignee = next_assignee;
                                }
                            },
                        ))
                        .child(ghost(
                            &format!("pb-step-w-{idx}"),
                            weight_label,
                            None,
                            move |s, _| {
                                if let Some(pb) = &mut s.ideas.playbook_dialog {
                                    pb.steps[idx].weight = next_weight;
                                }
                            },
                        ))
                        .child(label(messages::desktop_idea_dialogs_day_plus(), META, text_3()))
                        .child(
                            input(&step.day_offset, &format!("pb-step-day-{idx}"), messages::desktop_idea_dialogs_day_offset(), "0")
                                .w(64.0)
                                .on_edit(move |s: &mut State| {
                                    &mut s.ideas.playbook_dialog.as_mut().unwrap().steps[idx].day_offset
                                }),
                        ),
                ),
        );
    }

    let top_right = if draft.editing_slug.is_none() {
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(6.0)
            .child(label(messages::desktop_idea_dialogs_cli_slug(), EYEBROW, text_3()))
            .child(
                input(&draft.slug, "pb-slug", messages::desktop_idea_dialogs_slug(), messages::desktop_idea_dialogs_slug_example())
                    .on_edit(|s: &mut State| &mut s.ideas.playbook_dialog.as_mut().unwrap().slug),
            )
    } else {
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(6.0)
            .child(label(messages::desktop_idea_dialogs_duration_display(), EYEBROW, text_3()))
            .child(
                input(&draft.duration_label, "pb-duration-label", messages::desktop_idea_dialogs_duration(), &draft.default_duration_label(language))
                    .on_edit(|s: &mut State| &mut s.ideas.playbook_dialog.as_mut().unwrap().duration_label)
                    .on_input_change(|s: &mut State, _| {
                        if let Some(draft) = &mut s.ideas.playbook_dialog {
                            draft.preset_duration = false;
                        }
                    }),
            )
    };

    let body = col()
        .w_full()
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(6.0)
                        .child(label(messages::settings_name(), EYEBROW, text_3()))
                        .child(
                            input(&draft.name, "pb-name", messages::settings_name(), messages::desktop_idea_dialogs_template_name())
                                .on_edit(|s: &mut State| &mut s.ideas.playbook_dialog.as_mut().unwrap().name),
                        ),
                )
                .child(top_right),
        )
        .child(label(messages::desktop_idea_dialogs_when_useful_question(), EYEBROW, text_3()))
        .child(
            multiline_input(&draft.when_to_use, "pb-when", messages::desktop_idea_dialogs_when_useful(), messages::desktop_idea_dialogs_template_when_used(), 56.0)
                .on_edit(|s: &mut State| &mut s.ideas.playbook_dialog.as_mut().unwrap().when_to_use),
        )
        .child(label(messages::desktop_idea_dialogs_hypothesis_template(), EYEBROW, text_3()))
        .child(
            multiline_input(
                &draft.hypothesis_template,
                "pb-hyp",
                messages::desktop_idea_dialogs_hypothesis_template(),
                messages::desktop_idea_dialogs_hypothesis_example_sentence(),
                56.0,
            )
            .on_edit(|s: &mut State| &mut s.ideas.playbook_dialog.as_mut().unwrap().hypothesis_template)
            .on_input_change(|s: &mut State, _| {
                if let Some(draft) = &mut s.ideas.playbook_dialog {
                    draft.preset_hypothesis = false;
                }
            }),
        )
        .child(
            row()
                .w_full()
                .gap(10.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(6.0)
                        .child(label(messages::desktop_idea_dialogs_metric(), EYEBROW, text_3()))
                        .child(
                            input(&draft.metric, "pb-metric", messages::desktop_idea_dialogs_metric(), messages::desktop_idea_dialogs_metric_example())
                                .on_edit(|s: &mut State| &mut s.ideas.playbook_dialog.as_mut().unwrap().metric),
                        ),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(6.0)
                        .child(label(messages::desktop_idea_dialogs_default_threshold(), EYEBROW, text_3()))
                        .child(
                            input(&draft.default_threshold, "pb-threshold", messages::desktop_idea_dialogs_default_threshold(), messages::desktop_idea_dialogs_threshold_example())
                                .on_edit(|s: &mut State| &mut s.ideas.playbook_dialog.as_mut().unwrap().default_threshold),
                        ),
                )
                .child(
                    col()
                        .w(88.0)
                        .gap(6.0)
                        .child(label(messages::desktop_idea_dialogs_days(), EYEBROW, text_3()))
                        .child(
                            input(&draft.typical_duration_days, "pb-days", messages::desktop_idea_dialogs_days(), "7")
                                .on_edit(|s: &mut State| &mut s.ideas.playbook_dialog.as_mut().unwrap().typical_duration_days),
                        ),
                ),
        )
        .child(label(messages::desktop_idea_dialogs_optional_notice(), EYEBROW, text_3()))
        .child(
            multiline_input(&draft.notice, "pb-notice", messages::desktop_idea_dialogs_note(), messages::desktop_idea_dialogs_optional_template_note(), 48.0)
                .on_edit(|s: &mut State| &mut s.ideas.playbook_dialog.as_mut().unwrap().notice),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .child(label(messages::desktop_idea_dialogs_steps_label(draft.steps.len()), EYEBROW, text_3()).grow(1.0))
                .child(ghost("pb-add-step", messages::desktop_idea_dialogs_add_step(), Some(&icons::PLUS), |s, _| {
                    if let Some(pb) = &mut s.ideas.playbook_dialog {
                        let day = pb.steps.len().to_string();
                        let mut day_offset = TextEdit::default();
                        day_offset.text = day;
                        pb.steps.push(PlaybookStepDraft {
                            baseline: [String::new(), day_offset.text.clone()],
                            preset_title: false,
                            title: TextEdit::default(),
                            weight: "easy",
                            default_assignee: "agent",
                            day_offset,
                        });
                    }
                })),
        )
        .child(steps_col)
        .children(error_line(draft.error.as_deref()));

    let footer = row()
        .w_full()
        .pt(8.0)
        .gap(8.0)
        .center_y()
        .children(draft.editing_slug.as_ref().filter(|_| !draft.built_in).map(|slug| {
            let actions = super::ideas::playbook_actions(slug);
            let title = messages::desktop_idea_dialogs_archive();
            danger_btn("pb-archive", title, actions.handler(title)).disabled(!actions.available(state, title))
        }))
        .child(el().grow(1.0))
        .child(ghost("pb-cancel", messages::desktop_idea_dialogs_cancel(), None, |s, tx| {
            s.close_idea_dialogs(tx);
        }))
        .child(primary(state, "pb-save", messages::settings_save(), 118.0, |s, tx| {
            s.submit_playbook(tx);
        }));

    dialog_shell("playbook-dialog", &title, None, 680.0, size, look, body, Some(footer))
}

fn archive_confirm_dialog(
    _state: &State,
    num: u32,
    title: &str,
    look: Look,
    size: (f32, f32),
) -> El {
    let body = col()
        .w_full()
        .gap(14.0)
        .child(
            label(
                messages::desktop_idea_dialogs_archive_confirm(num, title),
                BODY,
                text_2(),
            )
            .wrap(),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .center_y()
                .child(ghost("archive-idea-cancel", messages::desktop_idea_dialogs_cancel(), None, |s, tx| {
                    s.close_idea_dialogs(tx);
                }))
                .child(danger_btn("archive-idea-confirm", messages::desktop_idea_dialogs_archive(), |s, tx| {
                    s.confirm_archive_idea(tx);
                })),
        );
    dialog_shell("archive-idea-dialog", messages::desktop_idea_dialogs_archive_idea(), None, 460.0, size, look, body, None)
}

fn start_draft_confirm_dialog(
    state: &State,
    draft: &StartDraftConfirm,
    look: Look,
    size: (f32, f32),
) -> El {
    let mut body = col()
        .w_full()
        .gap(14.0)
        .child(
            label(
                messages::desktop_idea_dialogs_prototype_warning(&draft.title),
                BODY,
                text_2(),
            )
            .wrap(),
        );
    if let Some(err) = &draft.error {
        body = body.child(label(err, META, glut()).wrap());
    }
    body = body.child(
        row()
            .w_full()
            .gap(8.0)
            .justify_end()
            .center_y()
            .child(ghost("start-draft-cancel", messages::desktop_idea_dialogs_cancel(), None, |s, tx| {
                s.close_idea_dialogs(tx);
            }))
            .child(primary(state, "start-draft-confirm", messages::desktop_idea_dialogs_start_anyway(), 160.0, |s, tx| {
                s.confirm_start_draft_experiment(tx);
            })),
    );
    dialog_shell(
        "start-draft-dialog",
        messages::desktop_idea_dialogs_prototype_anyway(),
        None,
        480.0,
        size,
        look,
        body,
        None,
    )
}
