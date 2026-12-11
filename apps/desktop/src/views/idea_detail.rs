use crate::i18n::messages;
use super::*;
use crate::{
    api::ideas::{
        IdeaDetail,
        IdeaDetailBundle, assumption_kind_label, assumption_state_label, decision_reason_label,
        evidence_kind_label, evidence_strength_label, evidence_verdict_label, format_short_date,
        outcome_label, stage_label,
    },
    ideas::{
        AssumptionEditDraft, AssumptionMode, DetailDraft, IdeaAction,
        stage_tone_color,
    },
    views::ideas::{MatrixPoint, MatrixSpec, clean_math, scatter_matrix},
};
use rune::ScrollSpec;
use serde_json::json;

fn primary_btn(
    state: &State,
    key: &str,
    caption: &str,
    width: f32,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    theme::chrome_face(state.art.as_ref(), width, 36.0)
        .key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .press_scale(0.965)
        .motion(rune::tok::motion::SNAPPY)
        .focus_ring(2.0, 3.0, strom().alpha(0.8))
        .on_press_tx(press)
        .child(label(caption, STRONG, on_chrome()))
}

pub fn view(state: &State, _look: Look, content_w: f32) -> El {
    let Some(num) = state.ideas.open else {
        return el();
    };
    let max_w = content_w.clamp(560.0, 1180.0);

    let bundle: &IdeaDetailBundle = match &state.ideas.detail {
        Some((n, Ok(b))) if *n == num => b,
        Some((n, Err(err))) if *n == num => {
            return wrap(
                max_w,
                col()
                    .w_full()
                    .gap(14.0)
                    .child(back_bar())
                    .child(
                        tile(col().key("idea-detail-error").w_full().padding(20.0).gap(10.0).radius(18.0))
                            .child(label(messages::desktop_idea_detail_load_failed(), TITLE, text_1()))
                            .child(label(err.one_line(), BODY, glut_ink()).wrap())
                            .child(row().gap(8.0).child(ghost(
                                "idea-detail-back",
                                messages::desktop_idea_detail_back_to_ideas(),
                                None,
                                |s, tx| s.close_idea_detail(tx),
                            ))),
                    ),
            );
        }
        _ => {
            return wrap(
                max_w,
                col()
                    .w_full()
                    .gap(12.0)
                    .child(back_bar())
                    .child(label(messages::desktop_idea_detail_loading(), LEDE, text_2()).pt(16.0)),
            );
        }
    };

    let idea = &bundle.detail;
    let Some(draft) = state.ideas.detail_draft.as_ref().filter(|d| d.num == idea.num) else {
        return wrap(max_w, label(messages::desktop_idea_detail_loading(), LEDE, text_2()));
    };

    let is_decided = matches!(idea.stage.as_str(), "bauen" | "geparkt" | "verworfen");
    let riskiest = idea.assumptions.iter().find(|a| a.is_riskiest);
    let two_col = content_w >= 860.0;
    let left_w = if two_col { (max_w - 356.0).max(460.0) } else { max_w };

    let mut page = col().key(format!("idea-detail-{}", idea.num)).w_full().gap(16.0);

    // 1. Editable title
    let header_dirty = draft.title.text.trim() != idea.title
        || draft.summary.text.trim() != idea.summary.as_deref().unwrap_or("");
    let mut title_row = row()
        .w_full()
        .gap(10.0)
        .items_start()
        .child(
            rune::auto_grow(
                well(
                    text_input(&draft.title, PANEL)
                        .key("idea-detail-title")
                        .label(messages::errors_field_idea_title())
                        .max_len(crate::text_limits::IDEA_TITLE)
                        .w_full()
                        .px(12.0)
                        .py(8.0)
                        .radius(14.0)
                        .color(text_1())
                        .on_edit(|s: &mut State| &mut s.ideas.detail_draft.as_mut().unwrap().title)
                        .on_input_key(|s: &mut State, event, tx| {
                            if event.key == rune::Key::Enter {
                                s.save_idea_header(tx);
                                true
                            } else {
                                false
                            }
                        }),
                ),
                1,
                3,
            )
            .grow(1.0)
            .min_w(0.0),
        );
    if header_dirty {
        title_row = title_row.child(primary(state, "idea-header-save", messages::settings_save(), 112.0, |s, tx| {
            s.save_idea_header(tx);
        }));
    }
    page = page.child(title_row);

    // 2. Meta line: back, I-num, stage, agent, project, owner cycle, vote, Copy link, Archive
    let owner_label = idea
        .owner
        .as_deref()
        .and_then(|h| state.model.data.as_ref().and_then(|d| d.actor(None, Some(h))))
        .map(|a| a.name.clone())
        .or_else(|| idea.owner.clone())
        .unwrap_or_else(|| messages::desktop_idea_detail_no_owner().into());
    let idea_num = idea.num;
    let my_vote = idea.votes.my_vote;
    let commands = super::ideas::idea_actions(idea_num, false);
    let copied = state.ideas.copied_until.is_some();

    let mut meta = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(back_bar())
        .child(label("/", META, text_3()))
        .child(label(format!("I-{idea_num}"), MONO, text_2()))
        .child(super::lists::capsule(stage_label(&idea.stage), stage_tone_color(&idea.stage)));
    if idea.draft {
        meta = meta.child(super::lists::capsule(messages::labels_status_draft(), bernstein()));
    }
    if idea.creator_kind.as_deref() == Some("agent") {
        meta = meta.child(
            row()
                .h(22.0)
                .px(8.0)
                .gap(4.0)
                .center_y()
                .radius(999.0)
                .fill(fill_1())
                .border(1.0, line())
                .child(icon(&icons::SPARK, 11.0, strom()))
                .child(label(idea.creator.as_deref().unwrap_or("agent"), MONO, text_2())),
        );
    }
    if let Some(proj) = &idea.project {
        let slug = proj.slug.clone();
        meta = meta.child(
            row()
                .key("idea-linked-project")
                .role("button")
                .label(messages::desktop_idea_detail_display_project(&proj.name))
                .focusable(true)
                .press_on_return()
                .h(26.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .radius(999.0)
                .fill(minze().alpha(0.14))
                .border(1.0, minze().alpha(0.35))
                .on_press_tx(move |s: &mut State, tx| s.show_project(&slug, tx))
                .child(icon(&icons::LINK, 12.0, minze()))
                .child(label(messages::desktop_idea_detail_display_project(&proj.name), META_STRONG, minze())),
        );
    }

    let is_voted = my_vote;
    let vote_caption = idea.votes.count.to_string();
    let detail_vote_btn = row()
        .key("idea-detail-vote")
        .role("button")
        .label(if is_voted { messages::desktop_idea_detail_withdraw_vote() } else { messages::desktop_idea_detail_vote() })
        .focusable(true)
        .press_on_return()
        .h(32.0)
        .px(12.0)
        .gap(6.0)
        .center_y()
        .radius(999.0)
        .fill(if is_voted { strom().alpha(0.26) } else { fill_1() })
        .border(1.0, if is_voted { strom().alpha(0.6) } else { line() })
        .child(icon(&icons::ARROW_UP, 13.0, if is_voted { text_1() } else { text_2() }))
        .child(label(vote_caption, MONO, if is_voted { text_1() } else { text_2() }))
        .disabled(!commands.available(state, super::ideas::vote_title(my_vote)))
        .on_press_tx(commands.handler(super::ideas::vote_title(my_vote)));
    let mut right_meta = row()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(commands.named_button(state, "idea-owner-cycle", "idea-owner-cycle", &owner_label, Some(&icons::USER)))
        .child(detail_vote_btn)
        .child(commands.named_button(state,
            "idea-copy-link", messages::desktop_idea_detail_copy_link(),
            if copied { messages::desktop_idea_detail_copied() } else { messages::desktop_idea_detail_copy_link() },
            Some(&icons::COPY),
        ));
    if idea.archived_at.is_none() {
        right_meta = right_meta.child(commands.button(state,
            "idea-archive-btn", messages::desktop_idea_detail_archive(), Some(&icons::TRASH),
        ));
    }
    meta = meta.child(el().grow(1.0)).child(right_meta);
    page = page.child(commands.menu(meta.key("idea-detail-actions").focusable(true)));

    // 3. Editable summary
    page = page.child(
        super::idea_dialogs::multiline_input(
            &draft.summary,
            "idea-detail-summary",
            messages::errors_field_idea_summary(),
            messages::desktop_idea_detail_summary_placeholder(),
            54.0,
        )
        .max_len(crate::text_limits::IDEA_SHORT)
        .on_edit(|s: &mut State| &mut s.ideas.detail_draft.as_mut().unwrap().summary),
    );

    // 4. Draft approval banner (if draft)
    if idea.draft {
        page = page.child(
            tile(
                row()
                    .key("idea-draft-bar")
                    .w_full()
                    .padding(14.0)
                    .gap(12.0)
                    .center_y()
                    .radius(18.0),
            )
            .border(1.2, bernstein().alpha(0.55))
            .border_dash(4.0, 4.0)
            .child(
                label(messages::desktop_idea_detail_awaiting_approval(), STRONG, text_1())
                    .grow(1.0)
                    .wrap(),
            )
            .child(commands.named_button(state, "idea-draft-reject", "reject-draft", messages::desktop_idea_detail_discard(), None))
            .child(primary_btn(state, "idea-draft-approve", messages::desktop_idea_detail_approve(), 118.0,
                commands.handler(messages::desktop_idea_detail_approve()))
                .disabled(!commands.available(state, messages::desktop_idea_detail_approve()))),
        );
    }

    // 5. Decision bar OR Decision record
    page = page.child(if is_decided {
        decision_record(state, idea)
    } else {
        stage_and_decision_bar(state, idea)
    });

    // 6. Riskiest assumption + next step callout
    if !is_decided {
        page = page.child(next_step_callout(state, idea, riskiest));
    }

    // 7. Two-column main content
    let left_col = col()
        .w(if two_col { left_w } else { max_w })
        .grow(1.0)
        .min_w(0.0)
        .gap(16.0)
        .child(brief_section(idea, draft))
        .child(assumptions_section(state, idea, draft, left_w))
        .child(experiments_section(state, idea))
        .child(evidence_section(state, idea, draft))
        .child(notes_and_comments_section(state, idea, draft));

    let right_col = col()
        .w(if two_col { 336.0 } else { max_w })
        .min_w(0.0)
        .gap(16.0)
        .child(verdict_section(state, idea))
        .child(tasks_section(idea))
        .children(idea.source_quote.as_deref().map(|q| {
            tile(col().w_full().padding(14.0).gap(6.0).radius(18.0))
                .child(label(messages::desktop_idea_detail_from_transcript(), EYEBROW, text_3()))
                .child(
                    row()
                        .gap(10.0)
                        .child(el().w(2.0).min_h(22.0).fill(line_strong()))
                        .child(label(messages::desktop_history_quote(&q), META, text_2()).wrap().grow(1.0).min_w(0.0)),
                )
        }));

    let body = if two_col {
        row().w_full().gap(20.0).items_start().child(left_col).child(right_col)
    } else {
        col().w_full().gap(16.0).child(left_col).child(right_col)
    };

    wrap(max_w, page.child(body))
}

/// A section's title that opens and closes it, with its count (the web's `FoldCard`). The
/// working parts of the page start closed, so it opens on the verdict and the next step.
fn fold_title(state: &State, key: &'static str, title: &str, count: Option<usize>) -> (El, bool) {
    let open = state.ideas.folds.contains(key);
    let mut head = row()
        .key(key)
        .role("button")
        .expanded(open)
        .focusable(true)
        .press_on_return()
        .grow(1.0)
        .min_w(0.0)
        .min_h(32.0)
        .gap(9.0)
        .center_y()
        .radius(10.0)
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .on_press_tx(move |s: &mut State, _| {
            if !s.ideas.folds.remove(key) {
                s.ideas.folds.insert(key.to_owned());
            }
        })
        .child(icon(&icons::CHEVRON, 13.0, text_2()).rotate(if open { std::f32::consts::FRAC_PI_2 } else { 0.0 }))
        .child(label(title, TITLE, text_1()));
    if let Some(count) = count {
        head = head.child(label(count.to_string(), BODY, text_3()));
    }
    (head, open)
}

fn wrap(max_w: f32, content: El) -> El {
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(28.0)
        .pb(36.0)
        .items_center()
        .scroll(ScrollSpec { stick_bottom: false })
        .scroll_edge_fade(20.0)
        .child(col().w_full().max_w(max_w).child(content))
}

fn back_bar() -> El {
    row()
        .key("idea-back-btn")
        .role("button")
        .label(messages::desktop_idea_detail_back_to_ideas())
        .focusable(true)
        .press_on_return()
        .px(8.0)
        .h(28.0)
        .center_y()
        .radius(8.0)
        .hover_fill(fill_1())
        .on_press_tx(State::idea_page_escape)
        .child(label(messages::desktop_idea_detail_back_to_ideas_arrow(), META_STRONG, text_2()))
}

pub(super) fn next_human_owner(state: &State, current: Option<&str>) -> Option<String> {
    let humans: Vec<String> = state
        .model
        .data
        .as_ref()
        .map(|d| {
            d.actors
                .iter()
                .filter(|a| !a.agent() && a.disabled_at.is_none())
                .map(|a| a.handle.clone())
                .collect()
        })
        .unwrap_or_default();
    if humans.is_empty() {
        return None;
    }
    match current {
        None => Some(humans[0].clone()),
        Some(h) => {
            let pos = humans.iter().position(|x| x == h);
            match pos {
                Some(i) if i + 1 < humans.len() => Some(humans[i + 1].clone()),
                _ => None,
            }
        }
    }
}

fn stage_and_decision_bar(state: &State, idea: &IdeaDetail) -> El {
    let num = idea.num;
    let commands = super::ideas::idea_actions(num, false);
    let mut stages = row().gap(6.0).flex_wrap();
    for st in ["funke", "auswahl", "validierung"] {
        let active = idea.stage == st;
        let mut btn = row()
            .key(format!("idea-stage-{st}"))
            .role("button")
            .label(stage_label(st))
            .a11y_selected(active)
            .focusable(true)
            .press_on_return()
            .h(30.0)
            .px(12.0)
            .center_y()
            .radius(999.0)
            .fill(fill_1())
            .border(1.0, line())
            .hover_fill(fill_2())
            .disabled(!commands.available(state, stage_label(st)))
            .on_press_tx(commands.handler(stage_label(st)))
            .child(label(stage_label(st), META_STRONG, if active { text_1() } else { text_2() }));
        if active {
            btn = lit(btn.fill(contrast().alpha(0.09)));
        }
        stages = stages.child(btn);
    }

    tile(
        row()
            .key("idea-decision-bar")
            .w_full()
            .padding(12.0)
            .gap(10.0)
            .center_y()
            .flex_wrap()
            .radius(18.0),
    )
    .child(stages)
    .child(el().grow(1.0))
    .child({
        // "Anders entscheiden" is a menu on the web; here it unfolds its two choices in place.
        let more_open = state.ideas.decide_more;
        let mut actions = row()
            .gap(8.0)
            .center_y()
            .child(commands.button(state, "idea-decide-bauen", messages::desktop_idea_detail_start_as_project(), None))
            .child(round("idea-decide-more", messages::desktop_idea_detail_change_decision(), &icons::MORE, |s, _| {
                s.ideas.decide_more = !s.ideas.decide_more;
            }));
        if more_open {
            actions = actions
                .child(commands.button(state, "idea-decide-parken", messages::desktop_idea_detail_park(), None))
                .child(
                    row()
                        .key("idea-decide-verwerfen")
                        .role("button")
                        .label(messages::desktop_idea_detail_discard_action())
                        .focusable(true)
                        .press_on_return()
                        .h(32.0)
                        .px(13.0)
                        .center_y()
                        .radius(999.0)
                        .fill(glut().alpha(0.18))
                        .border(1.0, glut().alpha(0.5))
                        .hover_fill(glut().alpha(0.28))
                        .disabled(!commands.available(state, messages::desktop_idea_detail_discard_action()))
                        .on_press_tx(commands.handler(messages::desktop_idea_detail_discard_action()))
                        .child(label(messages::desktop_idea_detail_discard_action(), META_STRONG, glut_ink())),
                );
        }
        actions
    })
}

fn decision_record(state: &State, idea: &IdeaDetail) -> El {
    let num = idea.num;
    let commands = super::ideas::idea_actions(num, false);
    let edge_color = match idea.stage.as_str() {
        "bauen" => minze(),
        "geparkt" => bernstein(),
        _ => glut(),
    };
    let mut info = col().grow(1.0).min_w(0.0).gap(6.0).child(
        row()
            .gap(8.0)
            .center_y()
            .flex_wrap()
            .child(label(messages::desktop_idea_detail_decided_stage(stage_label(&idea.stage)), TITLE, text_1()))
            .children(idea.decision_reason.as_deref().map(|r| {
                super::lists::capsule(decision_reason_label(r), text_2())
            }))
            .children(idea.decided_at.as_deref().map(|d| {
                let by = idea
                    .decided_by_handle
                    .as_deref()
                    .map(|h| format!(" · @{h}"))
                    .unwrap_or_default();
                label(messages::desktop_idea_detail_decision_date(by, format_short_date(d)), META, text_3())
            })),
    );
    if let Some(failed) = &idea.decision_failed_assumption {
        info = info.child(
            label(messages::desktop_idea_detail_failed_assumption(failed), META, text_2()).wrap(),
        );
    }
    if let Some(learn) = &idea.decision_learning {
        info = info.child(label(messages::desktop_idea_detail_learned(learn), BODY, text_1()).wrap());
    }
    if let Some(trigger) = &idea.revisit_trigger {
        let on = idea
            .revisit_on
            .as_deref()
            .map(|d| messages::desktop_idea_detail_revisit_date(format_short_date(d)))
            .unwrap_or_default();
        info = info.child(label(messages::desktop_idea_detail_revisit_trigger(on, trigger), META, bernstein()).wrap());
    }

    let mut actions = row().gap(8.0).center_y();
    if idea.stage == "bauen" && idea.project.is_none() {
        let caption = messages::desktop_idea_detail_create_project();
        actions = actions.child(primary_btn(state, "idea-promote-project-btn", caption, 142.0,
            commands.handler(caption)).disabled(!commands.available(state, caption)));
    }
    actions = actions.child(commands.button(state, "idea-reopen-btn", messages::desktop_idea_detail_reopen(), None));

    tile(
        row()
            .key("idea-decision-record")
            .w_full()
            .padding(16.0)
            .gap(12.0)
            .items_start()
            .radius(18.0),
    )
    .child(el().w(3.0).h(52.0).radius(2.0).fill(edge_color))
    .child(info)
    .child(actions)
}

fn next_step_callout(
    state: &State,
    idea: &IdeaDetail,
    riskiest: Option<&crate::api::ideas::Assumption>,
) -> El {
    let running_exp = idea.experiments.iter().find(|e| e.state == "laeuft");
    let heading = if riskiest.is_some() { messages::desktop_idea_detail_riskiest_heading() } else { messages::desktop_idea_detail_next_step() };
    let language = crate::i18n::lang();
    let suggested = &idea.suggested_next_step;
    let localized = crate::api::ideas::recommendation_text(&suggested.label, language);
    let reason = crate::api::ideas::recommendation_text(&suggested.reason, language);
    let main_line = riskiest.map_or(localized, |assumption| assumption.statement.as_str());
    let sub_line = if riskiest.is_some() {
        messages::desktop_idea_detail_next_step_recommendation(reason, localized)
    } else {
        reason.to_owned()
    };

    let cta = if idea.suggested_next_step.playbook.is_none() && running_exp.is_some() {
        let exp = running_exp.unwrap();
        let actions = super::ideas::experiment_actions(&exp.id, idea.num);
        let review = messages::desktop_ideas_review_experiment();
        primary_btn(state, "idea-cta-conclude", messages::desktop_idea_detail_review_experiment(), 184.0, actions.handler(review))
            .disabled(!actions.available(state, review))
    } else {
        let pb = idea.suggested_next_step.playbook.clone();
        let caption = if language == crate::i18n::Lang::De && pb.is_some() {
            if localized == messages::web_ideas_next_market() {
                localized.to_owned()
            } else {
                messages::desktop_idea_detail_start_label(localized)
            }
        } else {
            messages::desktop_idea_detail_start_experiment().into()
        };
        let w = (caption.chars().count() as f32 * 8.4 + 40.0).clamp(160.0, 340.0);
        primary_btn(state, "idea-cta-start", &caption, w, move |s, tx| {
            s.open_start_experiment(pb.clone(), tx);
        })
    };

    tile(
        row()
            .key("idea-next-step")
            .w_full()
            .padding(16.0)
            .gap(14.0)
            .center_y()
            .flex_wrap()
            .radius(20.0),
    )
    .child(el().w(3.0).h(48.0).radius(2.0).fill(if riskiest.is_some() { glut() } else { strom() }))
    .child(
        col()
            .grow(1.0)
            .min_w(220.0)
            .gap(4.0)
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(label(heading, EYEBROW, text_3()))
                    .children(riskiest.map(|a| super::lists::capsule(assumption_kind_label(&a.kind), glut()))),
            )
            .child(label(main_line, TITLE, text_1()).wrap())
            .child(label(sub_line, META, text_2()).wrap()),
    )
    .child(cta)
}

fn brief_section(_idea: &IdeaDetail, draft: &DetailDraft) -> El {
    let mut card = tile(col().key("idea-brief").w_full().padding(16.0).gap(10.0).radius(20.0))
        .child(
            row()
                .w_full()
                .center_y()
                .child(label(messages::desktop_idea_detail_brief(), TITLE, text_1()).grow(1.0))
                .child(ghost(
                    "idea-brief-toggle",
                    if draft.brief_open { messages::desktop_idea_detail_collapse() } else { messages::desktop_idea_detail_fill_in() },
                    None,
                    |s, _| {
                        if let Some(d) = &mut s.ideas.detail_draft {
                            d.brief_open = !d.brief_open;
                        }
                    },
                )),
        );
    if !draft.brief_open {
        return card.child(
            label(
                messages::desktop_idea_detail_brief_hint(),
                META,
                text_3(),
            )
            .wrap(),
        );
    }

    card = card
        .child(label(messages::desktop_idea_detail_audience(), EYEBROW, text_3()))
        .child(
            super::idea_dialogs::multiline_input(&draft.brief_for_whom, "brief-for-whom", messages::desktop_idea_detail_audience(), messages::desktop_idea_detail_audience_placeholder(), 42.0)
                .on_edit(|s: &mut State| &mut s.ideas.detail_draft.as_mut().unwrap().brief_for_whom),
        )
        .child(label(messages::desktop_idea_detail_problem(), EYEBROW, text_3()))
        .child(
            super::idea_dialogs::multiline_input(&draft.brief_problem, "brief-problem", messages::desktop_idea_detail_problem(), messages::desktop_idea_detail_pain_point(), 42.0)
                .on_edit(|s: &mut State| &mut s.ideas.detail_draft.as_mut().unwrap().brief_problem),
        )
        .child(label(messages::desktop_idea_detail_workaround(), EYEBROW, text_3()))
        .child(
            super::idea_dialogs::multiline_input(&draft.brief_today, "brief-today", messages::desktop_idea_detail_workaround(), messages::desktop_idea_detail_workaround_placeholder(), 42.0)
                .on_edit(|s: &mut State| &mut s.ideas.detail_draft.as_mut().unwrap().brief_today),
        )
        .child(label(messages::desktop_idea_detail_solution_placeholder(), EYEBROW, text_3()))
        .child(
            super::idea_dialogs::multiline_input(&draft.brief_solution, "brief-solution", messages::desktop_idea_detail_solution(), messages::desktop_idea_detail_what_we_deliver(), 42.0)
                .on_edit(|s: &mut State| &mut s.ideas.detail_draft.as_mut().unwrap().brief_solution),
        )
        .child(label(messages::desktop_idea_detail_why_us_now(), EYEBROW, text_3()))
        .child(
            super::idea_dialogs::multiline_input(&draft.brief_why_now, "brief-why-now", messages::desktop_idea_detail_why_now(), messages::desktop_idea_detail_why_now_placeholder(), 42.0)
                .on_edit(|s: &mut State| &mut s.ideas.detail_draft.as_mut().unwrap().brief_why_now),
        )
        .child(row().w_full().justify_end().child(ghost(
            "brief-save",
            messages::desktop_idea_detail_save_brief(),
            None,
            |s, tx| s.save_idea_brief(tx),
        )));
    card
}

fn assumptions_section(state: &State, idea: &IdeaDetail, draft: &DetailDraft, left_w: f32) -> El {
    let (title, open) = fold_title(state, "idea-fold-assumptions", messages::desktop_idea_detail_assumptions(), Some(idea.assumptions.len()));
    let seg = row()
        .padding(2.0)
        .gap(2.0)
        .radius(999.0)
        .fill(shade(0.32))
        .border(1.0, line())
        .child(mode_pill("ass-mode-list", messages::desktop_idea_detail_list(), draft.assumption_mode == AssumptionMode::List, |s, _| {
            if let Some(d) = &mut s.ideas.detail_draft {
                d.assumption_mode = AssumptionMode::List;
            }
        }))
        .child(mode_pill("ass-mode-matrix", messages::desktop_idea_detail_matrix(), draft.assumption_mode == AssumptionMode::Matrix, |s, _| {
            if let Some(d) = &mut s.ideas.detail_draft {
                d.assumption_mode = AssumptionMode::Matrix;
            }
        }));

    let mut card = tile(col().key("idea-assumptions").w_full().padding(16.0).gap(12.0).radius(20.0))
        .child(
            row()
                .w_full()
                .center_y()
                .child(title)
                .children(open.then_some(seg)),
        );
    if !open {
        return card;
    }

    if draft.assumption_mode == AssumptionMode::Matrix {
        let points: Vec<MatrixPoint> = idea
            .assumptions
            .iter()
            .filter(|a| a.state == "offen" || a.state == "wird_geprueft")
            .map(|a| {
                let (color, fill) = if a.is_riskiest {
                    (glut(), wash(hex("#2d1514").alpha(0.92), glut()))
                } else if a.state == "wird_geprueft" {
                    (strom(), wash(hex("#101c38").alpha(0.92), strom()))
                } else if a.importance == "hoch" && a.uncertainty == "hoch" {
                    (bernstein(), wash(hex("#292011").alpha(0.92), bernstein()))
                } else {
                    (line_strong(), wash(hex("#15192b").alpha(0.92), contrast()))
                };
                MatrixPoint {
                    id: a.id.clone(),
                    badge: None,
                    label: a.statement.clone(),
                    sublabel: format!("{} · {}", assumption_kind_label(&a.kind), assumption_state_label(&a.state)),
                    x: if a.uncertainty == "hoch" { 2.0 } else { 1.0 },
                    y: if a.importance == "hoch" { 2.0 } else { 1.0 },
                    color,
                    fill,
                    strong: a.is_riskiest,
                    selected: draft.assumption_selected.as_deref() == Some(a.id.as_str()),
                }
            })
            .collect();
        if points.is_empty() {
            card = card.child(label(messages::desktop_idea_detail_empty_assumption_matrix(), META, text_3()).py(12.0));
        } else {
            let plot_w = (left_w - 76.0).clamp(360.0, 740.0);
            card = card.child(scatter_matrix(
                "assumptions-matrix",
                &points,
                MatrixSpec {
                    min_x: 1.0,
                    max_x: 2.0,
                    min_y: 1.0,
                    max_y: 2.0,
                    x_label: messages::desktop_idea_detail_uncertainty_heading(),
                    x_low: messages::labels_priority_low(),
                    x_high: messages::labels_priority_high(),
                    y_label: messages::desktop_idea_detail_important_heading(),
                    y_low: "1",
                    y_high: "2",
                    top_left: messages::desktop_idea_detail_important_confident(),
                    top_right: messages::desktop_idea_detail_test_first(),
                    bottom_left: messages::desktop_idea_detail_later(),
                    bottom_right: messages::desktop_idea_detail_observe(),
                    highlight_top_right: true,
                    height: 270.0,
                },
                plot_w,
                |s, id, _| {
                    if let Some(d) = &mut s.ideas.detail_draft {
                        d.assumption_selected = Some(id.to_owned());
                    }
                },
                Some(|s: &mut State, id: &str, x: i32, y: i32, tx: &mut Tx| {
                    s.submit_idea(
                        "assumption.update",
                        json!({
                            "id": id,
                            "uncertainty": if x >= 2 { "hoch" } else { "niedrig" },
                            "importance": if y >= 2 { "hoch" } else { "niedrig" },
                        }),
                        Some(messages::desktop_idea_detail_assumption_reranked().into()),
                        false,
                        IdeaAction::Generic,
                        tx,
                    );
                }),
                None::<fn(&mut State, Option<String>)>,
            ));
        }
    } else if idea.assumptions.is_empty() {
        card = card.child(
            label(
                messages::desktop_idea_detail_no_assumptions(),
                META,
                text_3(),
            )
            .wrap(),
        );
    } else {
        let mut list = col().w_full().gap(8.0);
        for a in &idea.assumptions {
            let aid = a.id.clone();
            let editing_this = draft
                .editing_assumption
                .as_ref()
                .filter(|e| e.id == a.id);
            if let Some(edit) = editing_this {
                let next_k = cycle_str(edit.kind, &["wollen", "zahlen", "bauen"]);
                let next_i = if edit.importance == "hoch" { "niedrig" } else { "hoch" };
                let next_u = if edit.uncertainty == "hoch" { "niedrig" } else { "hoch" };
                let next_s = cycle_str(edit.state, &["offen", "wird_geprueft", "bestaetigt", "widerlegt"]);
                list = list.child(
                    col()
                        .key(format!("ass-edit-{}", a.id))
                        .w_full()
                        .padding(12.0)
                        .gap(8.0)
                        .radius(14.0)
                        .fill(fill_2())
                        .border(1.0, strom().alpha(0.5))
                        .child(
                            input(&edit.statement, "ass-edit-statement", messages::desktop_idea_detail_assumption(), messages::desktop_idea_detail_assumption_prompt())
                                .on_edit(|s: &mut State| {
                                    &mut s.ideas.detail_draft.as_mut().unwrap().editing_assumption.as_mut().unwrap().statement
                                })
                                .on_submit(|s: &mut State, tx| s.save_editing_assumption(tx)),
                        )
                        .child(
                            row()
                                .w_full()
                                .gap(6.0)
                                .flex_wrap()
                                .center_y()
                                .child(ghost("ass-edit-kind", assumption_kind_label(edit.kind), None, move |s, _| {
                                    if let Some(e) = s.ideas.detail_draft.as_mut().and_then(|d| d.editing_assumption.as_mut()) {
                                        e.kind = next_k;
                                    }
                                }))
                                .child(ghost("ass-edit-imp", &messages::desktop_idea_detail_importance_score(edit.importance), None, move |s, _| {
                                    if let Some(e) = s.ideas.detail_draft.as_mut().and_then(|d| d.editing_assumption.as_mut()) {
                                        e.importance = next_i;
                                    }
                                }))
                                .child(ghost("ass-edit-unc", &messages::desktop_idea_detail_uncertainty_score(edit.uncertainty), None, move |s, _| {
                                    if let Some(e) = s.ideas.detail_draft.as_mut().and_then(|d| d.editing_assumption.as_mut()) {
                                        e.uncertainty = next_u;
                                    }
                                }))
                                .child(ghost("ass-edit-state", assumption_state_label(edit.state), None, move |s, _| {
                                    if let Some(e) = s.ideas.detail_draft.as_mut().and_then(|d| d.editing_assumption.as_mut()) {
                                        e.state = next_s;
                                    }
                                }))
                                .child(el().grow(1.0))
                                .child(ghost("ass-edit-cancel", messages::desktop_idea_detail_cancel(), None, |s, _| {
                                    if let Some(d) = &mut s.ideas.detail_draft {
                                        d.editing_assumption = None;
                                    }
                                }))
                                .child(ghost("ass-edit-save", messages::settings_save(), None, |s, tx| {
                                    s.save_editing_assumption(tx);
                                })),
                        ),
                );
                continue;
            }

            let next_state = cycle_str(&a.state, &["offen", "wird_geprueft", "bestaetigt", "widerlegt"]);
            let aid_state = aid.clone();
            let aid_del = aid.clone();
            let a_clone = a.clone();
            let mut row_el = col()
                .key(format!("assumption-{}", a.id))
                .w_full()
                .padding(12.0)
                .gap(8.0)
                .radius(14.0)
                .fill(fill_1())
                .border(
                    1.0,
                    if a.is_riskiest { glut().alpha(0.45) } else { line() },
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .items_start()
                        .child(label(&a.statement, BODY, text_1()).wrap().grow(1.0).min_w(0.0))
                        .child(ghost(
                            &format!("ass-state-{}", a.id),
                            assumption_state_label(&a.state),
                            None,
                            move |s, tx| {
                                s.submit_idea(
                                    "assumption.update",
                                    json!({ "id": aid_state, "state": next_state }),
                                    None,
                                    false,
                                    IdeaAction::Generic,
                                    tx,
                                );
                            },
                        ).h(26.0).px(10.0)),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .flex_wrap()
                        .child(label(assumption_kind_label(&a.kind), META, text_3()))
                        .child(label(messages::desktop_idea_detail_importance_suffix(&a.importance), META, text_3()))
                        .child(label(messages::desktop_idea_detail_uncertainty_suffix(&a.uncertainty), META, text_3()))
                        .children(a.is_riskiest.then(|| super::lists::capsule(messages::desktop_idea_detail_riskiest(), glut())))
                        .child(el().grow(1.0))
                        .child(ghost(&format!("ass-edit-btn-{}", a.id), messages::desktop_idea_detail_edit(), None, move |s, tx| {
                            if let Some(d) = &mut s.ideas.detail_draft {
                                let mut stmt = TextEdit::default();
                                stmt.text = a_clone.statement.clone();
                                d.editing_assumption = Some(AssumptionEditDraft {
                                    id: a_clone.id.clone(),
                                    baseline: stmt.text.clone(),
                                    statement: stmt,
                                    kind: match a_clone.kind.as_str() {
                                        "zahlen" => "zahlen",
                                        "bauen" => "bauen",
                                        _ => "wollen",
                                    },
                                    importance: if a_clone.importance == "niedrig" { "niedrig" } else { "hoch" },
                                    uncertainty: if a_clone.uncertainty == "niedrig" { "niedrig" } else { "hoch" },
                                    state: match a_clone.state.as_str() {
                                        "wird_geprueft" => "wird_geprueft",
                                        "bestaetigt" => "bestaetigt",
                                        "widerlegt" => "widerlegt",
                                        _ => "offen",
                                    },
                                });
                            }
                            tx.focus("ass-edit-statement", true);
                        }).h(24.0).px(9.0))
                        .child(round(&format!("ass-rm-{}", a.id), messages::desktop_idea_detail_remove_assumption(), &icons::TRASH, move |s, tx| {
                            s.submit_idea(
                                "assumption.remove",
                                json!({ "id": aid_del }),
                                Some(messages::desktop_idea_detail_assumption_removed().into()),
                                true,
                                IdeaAction::Generic,
                                tx,
                            );
                        })),
                );
            if a.is_riskiest {
                row_el = row_el.border_sides([1.0, 1.0, 1.0, 3.0], glut().alpha(0.65));
            }
            list = list.child(row_el);
        }
        card = card.child(list);
    }

    // Quick add assumption form
    let next_kind = cycle_str(draft.new_assumption_kind, &["wollen", "zahlen", "bauen"]);
    let next_imp = if draft.new_assumption_imp == "hoch" { "niedrig" } else { "hoch" };
    let next_unc = if draft.new_assumption_unc == "hoch" { "niedrig" } else { "hoch" };


    card = card.child(
        col()
            .w_full()
            .padding(12.0)
            .gap(8.0)
            .radius(14.0)
            .fill(fill_1())
            .child(
                input(
                    &draft.new_assumption,
                    "new-assumption-input",
                    messages::desktop_idea_detail_new_assumption(),
                    messages::desktop_idea_detail_new_assumption_prompt(),
                )
                .on_edit(|s: &mut State| &mut s.ideas.detail_draft.as_mut().unwrap().new_assumption)
                .on_submit(|s: &mut State, tx| s.add_assumption(tx)),
            )
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .flex_wrap()
                    .center_y()
                    .child(ghost("new-ass-kind", assumption_kind_label(draft.new_assumption_kind), None, move |s, _| {
                        if let Some(d) = &mut s.ideas.detail_draft {
                            d.new_assumption_kind = next_kind;
                        }
                    }))
                    .child(ghost("new-ass-imp", &messages::desktop_idea_detail_importance_score(draft.new_assumption_imp), None, move |s, _| {
                        if let Some(d) = &mut s.ideas.detail_draft {
                            d.new_assumption_imp = next_imp;
                        }
                    }))
                    .child(ghost("new-ass-unc", &messages::desktop_idea_detail_uncertainty_score(draft.new_assumption_unc), None, move |s, _| {
                        if let Some(d) = &mut s.ideas.detail_draft {
                            d.new_assumption_unc = next_unc;
                        }
                    }))
                    .child(el().grow(1.0))
                    .child(ghost("new-ass-submit", messages::desktop_idea_detail_add(), Some(&icons::PLUS), |s, tx| {
                        s.add_assumption(tx);
                    })),
            ),
    );
    card
}

fn experiments_section(state: &State, idea: &IdeaDetail) -> El {
    let (title, open) = fold_title(state, "idea-fold-experiments", messages::desktop_idea_detail_experiments(), Some(idea.experiments.len()));
    let mut card = tile(col().key("idea-experiments").w_full().padding(16.0).gap(12.0).radius(20.0))
        .child(
            row()
                .w_full()
                .center_y()
                .child(title)
                .children(open.then(|| ghost("idea-exp-new", messages::desktop_idea_detail_start_from_template(), Some(&icons::PLUS), |s, tx| {
                    s.open_start_experiment(None, tx);
                }))),
        );
    if !open {
        return card;
    }

    if idea.experiments.is_empty() {
        return card.child(
            label(
                messages::desktop_idea_detail_no_experiments(),
                META,
                text_3(),
            )
            .wrap(),
        );
    }

    for exp in &idea.experiments {
        let exp_id = exp.id.clone();
        let status_chip = if exp.state == "laeuft" {
            super::lists::capsule(
                if exp.is_overdue { messages::desktop_idea_detail_overdue() } else { messages::desktop_idea_detail_running() },
                if exp.is_overdue { glut() } else { strom() },
            )
        } else if let Some(out) = exp.outcome.as_deref() {
            let c = match out {
                "bestanden" => minze(),
                "durchgefallen" => glut(),
                _ => bernstein(),
            };
            super::lists::capsule(outcome_label(out), c)
        } else {
            super::lists::capsule(messages::labels_status_draft(), text_3())
        };

        let commands = super::ideas::experiment_actions(&exp_id, idea.num);
        let mut actions = row().gap(6.0).center_y();
        for (key, action, caption) in [
            ("start", messages::desktop_ideas_start(), messages::desktop_idea_detail_start()),
            ("edit", messages::desktop_idea_detail_edit(), messages::desktop_idea_detail_edit()),
            ("conclude", messages::desktop_ideas_review_experiment(), messages::desktop_idea_detail_review()),
        ] {
            if commands.available(state, action) {
                actions = actions.child(commands.named_button(state, &format!("idea-exp-{key}-{exp_id}"), action, caption, None).h(28.0));
            }
        }

        let mut box_el = col()
            .key(format!("idea-exp-{}", exp.id))
            .w_full()
            .padding(14.0)
            .gap(8.0)
            .radius(14.0)
            .fill(fill_1())
            .border(1.0, if exp.is_overdue { glut().alpha(0.45) } else { line() })
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_start()
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(4.0)
                            .child(
                                row()
                                    .gap(8.0)
                                    .center_y()
                                    .flex_wrap()
                                    .child(label(&exp.title, STRONG, text_1()))
                                    .child(status_chip),
                            )
                            .child(label(clean_math(&exp.hypothesis), META, text_2()).wrap()),
                    )
                    .child(actions),
            );

        let mut meta_line = row()
            .gap(8.0)
            .flex_wrap()
            .child(label(messages::desktop_idea_detail_threshold_label(clean_math(&exp.threshold)), META, text_3()));
        if let Some(init) = exp.initial_threshold.as_deref().filter(|i| *i != exp.threshold) {
            meta_line = meta_line.child(label(
                messages::desktop_idea_detail_threshold_changed_detail(clean_math(init)),
                META,
                bernstein(),
            ));
        }
        if let Some(due) = &exp.due_on {
            meta_line = meta_line.child(label(messages::desktop_idea_detail_deadline_suffix(format_short_date(due)), META, text_3()));
        }
        box_el = box_el.child(meta_line);

        if let Some(res) = &exp.result {
            let mut rbox = col()
                .w_full()
                .padding(10.0)
                .gap(4.0)
                .radius(10.0)
                .fill(fill_1())
                .child(label(messages::desktop_idea_detail_result_summary(res), META_STRONG, text_1()).wrap());
            if let Some(learn) = &exp.learning {
                rbox = rbox.child(label(learn, META, text_2()).wrap());
            }
            box_el = box_el.child(rbox);
        }

        if !exp.tasks.is_empty() {
            let mut tcol = col()
                .w_full()
                .pt(8.0)
                .gap(4.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], line())
                .child(label(messages::desktop_idea_detail_experiment_task_count(exp.tasks_done, exp.tasks_total), EYEBROW, text_3()));
            for t in &exp.tasks {
                let tnum = t.num;
                let fake_task = crate::api::Task {
                    status: t.status,
                    assignee_kind: t.assignee_kind.clone(),
                    ..Default::default()
                };
                tcol = tcol.child(
                    row()
                        .key(format!("exp-task-{tnum}"))
                        .role("button")
                        .label(&t.title)
                        .focusable(true)
                        .press_on_return()
                        .w_full()
                        .h(30.0)
                        .px(8.0)
                        .gap(8.0)
                        .center_y()
                        .radius(8.0)
                        .hover_fill(fill_2())
                        .open_reference(move |s: &mut State, tx| s.open_task(tnum, tx))
                        .child(ring(&fake_task, 14.0, false))
                        .child(
                            label(
                                &t.title,
                                META,
                                if t.status == crate::api::Status::Done { text_3() } else { text_1() },
                            )
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                        )
                        .child(label(format!("Z-{tnum}"), MONO, text_3())),
                );
            }
            box_el = box_el.child(tcol);
        }
        card = card.child(commands.menu(box_el.focusable(true)));
    }
    card
}

fn evidence_section(state: &State, idea: &IdeaDetail, draft: &DetailDraft) -> El {
    let (title, open) = fold_title(state, "idea-fold-evidence", messages::desktop_idea_detail_evidence(), Some(idea.evidence.len()));
    let mut card = tile(col().key("idea-evidence").w_full().padding(16.0).gap(12.0).radius(20.0))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(title)
                .children(open.then(|| ghost("idea-ev-toggle", messages::desktop_idea_detail_add_evidence(), Some(&icons::PLUS), |s, tx| {
                    if let Some(d) = &mut s.ideas.detail_draft {
                        if d.evidence_open {
                            d.close_evidence();
                        } else {
                            d.evidence_open = true;
                        }
                    }
                    tx.focus("evidence-text", true);
                }))),
        );
    if !open {
        return card;
    }

    if draft.evidence_open {
        let next_verdict = cycle_str(draft.ev_verdict, &["stuetzt", "widerspricht", "neutral"]);
        let next_kind = cycle_str(
            draft.ev_kind,
            &["gespraech", "zahl", "zusage", "wettbewerber", "demo", "sonstiges"],
        );



        let strength_seg = row()
            .padding(2.0)
            .gap(2.0)
            .radius(999.0)
            .fill(shade(0.32))
            .border(1.0, line())
            .child(mode_pill("ev-str-einsatz", messages::desktop_idea_detail_strong_commitment(), draft.ev_strength == "einsatz", |s, _| {
                if let Some(d) = &mut s.ideas.detail_draft {
                    d.ev_strength = "einsatz";
                }
            }))
            .child(mode_pill("ev-str-meinung", messages::desktop_idea_detail_weak_opinion(), draft.ev_strength == "meinung", |s, _| {
                if let Some(d) = &mut s.ideas.detail_draft {
                    d.ev_strength = "meinung";
                }
            }));

        let placeholder = if draft.ev_strength == "einsatz" {
            messages::desktop_idea_detail_commitment_placeholder()
        } else {
            messages::desktop_idea_detail_observation_placeholder()
        };

        let mut form = col()
            .key("evidence-form")
            .w_full()
            .padding(14.0)
            .gap(10.0)
            .radius(14.0)
            .fill(fill_1())
            .border(1.0, line_strong())
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .flex_wrap()
                    .center_y()
                    .child(strength_seg)
                    .child(ghost("ev-verdict-btn", evidence_verdict_label(draft.ev_verdict), None, move |s, _| {
                        if let Some(d) = &mut s.ideas.detail_draft {
                            d.ev_verdict = next_verdict;
                        }
                    }))
                    .child(ghost("ev-kind-btn", evidence_kind_label(draft.ev_kind), None, move |s, _| {
                        if let Some(d) = &mut s.ideas.detail_draft {
                            d.ev_kind = next_kind;
                        }
                    })),
            )
            .child(
                super::idea_dialogs::multiline_input(&draft.ev_text, "evidence-text", messages::desktop_idea_detail_observation(), placeholder, 60.0)
                    .on_edit(|s: &mut State| &mut s.ideas.detail_draft.as_mut().unwrap().ev_text),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(
                        input(&draft.ev_source, "evidence-source", messages::desktop_idea_detail_source(), messages::desktop_idea_detail_optional_source())
                            .grow(1.0)
                            .min_w(0.0)
                            .on_edit(|s: &mut State| &mut s.ideas.detail_draft.as_mut().unwrap().ev_source),
                    )
                    .child(
                        input(&draft.ev_value, "evidence-value", messages::desktop_idea_detail_amount(), messages::desktop_idea_detail_optional_amount())
                            .grow(1.0)
                            .min_w(0.0)
                            .on_edit(|s: &mut State| &mut s.ideas.detail_draft.as_mut().unwrap().ev_value),
                    )
                    .child(
                        input(&draft.ev_link, "evidence-link", messages::desktop_idea_detail_link(), messages::desktop_idea_detail_optional_link())
                            .grow(1.0)
                            .min_w(0.0)
                            .on_edit(|s: &mut State| &mut s.ideas.detail_draft.as_mut().unwrap().ev_link),
                    ),
            );

        if !idea.assumptions.is_empty() || !idea.experiments.is_empty() {
            let ass_ids: Vec<String> = idea.assumptions.iter().map(|a| a.id.clone()).collect();
            let exp_ids: Vec<String> = idea.experiments.iter().map(|e| e.id.clone()).collect();
            let ass_label = draft
                .ev_assumption
                .as_deref()
                .and_then(|id| idea.assumptions.iter().find(|a| a.id == id))
                .map(|a| messages::desktop_idea_detail_assumption_summary(a.statement.chars().take(28).collect::<String>()))
                .unwrap_or_else(|| messages::desktop_idea_detail_no_assumption().into());
            let exp_label = draft
                .ev_experiment
                .as_deref()
                .and_then(|id| idea.experiments.iter().find(|e| e.id == id))
                .map(|e| messages::desktop_idea_detail_experiment_summary(&e.title))
                .unwrap_or_else(|| messages::desktop_idea_detail_no_experiment().into());
            form = form.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .flex_wrap()
                    .child(ghost("ev-pick-ass", &ass_label, None, move |s, _| {
                        if let Some(d) = &mut s.ideas.detail_draft {
                            d.ev_assumption = cycle_opt(d.ev_assumption.as_deref(), &ass_ids);
                        }
                    }))
                    .child(ghost("ev-pick-exp", &exp_label, None, move |s, _| {
                        if let Some(d) = &mut s.ideas.detail_draft {
                            d.ev_experiment = cycle_opt(d.ev_experiment.as_deref(), &exp_ids);
                        }
                    })),
            );
        }

        form = form.child(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .center_y()
                .child(ghost("ev-cancel", messages::desktop_idea_detail_cancel(), None, |s, _| {
                    if let Some(d) = &mut s.ideas.detail_draft {
                        d.close_evidence();
                    }
                }))
                .child(primary(
                    state,
                    "ev-submit",
                    if draft.editing_evidence_id.is_some() { messages::desktop_idea_detail_update_evidence() } else { messages::desktop_idea_detail_save_evidence() },
                    164.0,
                    |s, tx| s.submit_evidence(tx),
                )),
        );
        card = card.child(form);
    }

    if idea.evidence.is_empty() {
        return card.child(
            label(
                messages::desktop_idea_detail_no_evidence(),
                META,
                text_3(),
            )
            .wrap(),
        );
    }

    for ev in &idea.evidence {
        let strong = ev.strength == "einsatz";
        let ev_id = ev.id.clone();
        let ev_clone = ev.clone();
        let verdict_color = match ev.verdict.as_str() {
            "stuetzt" => minze(),
            "widerspricht" => glut(),
            _ => text_2(),
        };
        let mut item = col()
            .key(format!("evidence-{}", ev.id))
            .w_full()
            .padding(13.0)
            .gap(6.0)
            .radius(14.0)
            .fill(if strong { fill_2() } else { fill_1() })
            .border(1.0, if strong { minze().alpha(0.35) } else { line_strong() });
        if !strong {
            item = item.border_dash(4.0, 4.0);
        }

        let mut head = row()
            .w_full()
            .gap(6.0)
            .center_y()
            .flex_wrap()
            .child(super::lists::capsule(evidence_strength_label(&ev.strength), if strong { minze() } else { text_3() }))
            .child(super::lists::capsule(evidence_verdict_label(&ev.verdict), verdict_color))
            .child(label(evidence_kind_label(&ev.kind), META, text_3()));
        if let Some(v) = &ev.value {
            head = head.child(label(v, MONO, text_1()));
        }
        head = head.child(el().grow(1.0));
        if ev.creator_kind.as_deref() == Some("agent") {
            head = head.child(
                row()
                    .gap(4.0)
                    .center_y()
                    .child(icon(&icons::SPARK, 11.0, strom()))
                    .child(label(ev.creator.as_deref().unwrap_or("agent"), MONO, text_3())),
            );
        }
        if let Some(d) = &ev.occurred_on {
            head = head.child(label(format_short_date(d), META, text_3()));
        }
        head = head
            .child(ghost(&format!("ev-edit-{}", ev.id), messages::desktop_idea_detail_edit(), None, move |s, tx| {
                s.open_edit_evidence(&ev_clone, tx);
            }).h(24.0).px(8.0))
            .child(round(&format!("ev-rm-{}", ev.id), messages::desktop_idea_detail_remove_evidence(), &icons::TRASH, move |s, tx| {
                s.submit_idea(
                    "evidence.remove",
                    json!({ "id": ev_id }),
                    Some(messages::desktop_idea_detail_evidence_removed().into()),
                    true,
                    IdeaAction::Generic,
                    tx,
                );
            }));

        item = item
            .child(head)
            .child(label(&ev.text, BODY, if strong { text_1() } else { text_2() }).wrap());

        if ev.source_label.is_some() || ev.link.is_some() || ev.assumption_statement.is_some() {
            let mut sub = row().w_full().gap(12.0).flex_wrap().center_y();
            if let Some(src) = &ev.source_label {
                sub = sub.child(label(messages::desktop_idea_detail_evidence_source(src), META, text_3()));
            }
            if let Some(astmt) = &ev.assumption_statement {
                sub = sub.child(label(messages::desktop_idea_detail_named_assumption_summary(astmt), META, text_3()).max_w(320.0).truncate());
            }
            if let Some(url) = ev.link.clone() {
                sub = sub.child(
                    row()
                        .role("button")
                        .label(messages::desktop_idea_detail_open_link())
                        .focusable(true)
                        .press_on_return()
                        .on_press_tx(move |s: &mut State, tx| s.open_url(&url, tx))
                        .child(label(messages::desktop_idea_detail_open_link_arrow(), META_STRONG, strom())),
                );
            }
            item = item.child(sub);
        }
        card = card.child(item);
    }
    card
}

fn notes_and_comments_section(state: &State, idea: &IdeaDetail, draft: &DetailDraft) -> El {
    let data = state.model.data.as_ref();
    let notes_dirty = draft.notes.text.trim() != idea.notes_md.as_deref().unwrap_or("");
    let (title, open) = fold_title(state, "idea-fold-notes", messages::desktop_idea_detail_discussion(), None);
    let card = tile(col().key("idea-notes").w_full().padding(16.0).gap(12.0).radius(20.0))
        .child(
            row()
                .w_full()
                .center_y()
                .child(title)
                .children((open && notes_dirty).then(|| {
                    ghost("idea-notes-save", messages::desktop_idea_detail_save_notes(), None, |s, tx| {
                        s.save_idea_notes(tx);
                    })
                })),
        );
    if !open {
        return card;
    }
    let mut card = card
        .child(
            super::idea_dialogs::multiline_input(
                &draft.notes,
                "idea-notes-input",
                messages::errors_field_idea_notes(),
                messages::desktop_idea_detail_notes_placeholder(),
                76.0,
            )
            .on_edit(|s: &mut State| &mut s.ideas.detail_draft.as_mut().unwrap().notes),
        );

    if !idea.comments.is_empty() {
        let mut list = col().w_full().gap(8.0);
        for c in &idea.comments {
            let author = c
                .author
                .as_deref()
                .and_then(|h| data.and_then(|d| d.actor(None, Some(h))));
            let is_agent = c.author_kind.as_deref() == Some("agent");
            let is_suggestion = c.kind == "suggestion" && c.resolved_at.is_none();
            let cid = c.id.clone();
            let cid_dismiss = c.id.clone();

            let mut item = col()
                .key(format!("idea-comment-{}", c.id))
                .w_full()
                .padding(12.0)
                .gap(6.0)
                .radius(14.0)
                .fill(fill_1())
                .border(1.0, if is_agent { strom().alpha(0.3) } else { line() })
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .children(author.map(|a| avatar(Some(a), 20.0)))
                        .child(label(
                            author.map(|a| a.display()).or(c.author.as_deref()).unwrap_or(messages::desktop_idea_detail_unknown()),
                            if is_agent { MONO } else { META_STRONG },
                            text_1(),
                        ))
                        .children(is_suggestion.then(|| super::lists::capsule(messages::desktop_idea_detail_suggestion(), bernstein())))
                        .child(el().grow(1.0))
                        .child(label(format_short_date(&c.created_at), META, text_3())),
                )
                .child(label(&c.body, META, text_2()).wrap());

            if is_suggestion {
                item = item.child(
                    row()
                        .gap(8.0)
                        .pt(4.0)
                        .child(primary_btn(state, &format!("idea-sug-apply-{}", c.id), messages::desktop_idea_detail_accept(), 124.0, move |s, tx| {
                            s.submit_idea(
                                "idea.suggestion.apply",
                                json!({ "id": cid }),
                                Some(messages::desktop_idea_detail_suggestion_accepted().into()),
                                true,
                                IdeaAction::Generic,
                                tx,
                            );
                        }))
                        .child(ghost(&format!("idea-sug-dismiss-{}", c.id), messages::desktop_idea_detail_discard(), None, move |s, tx| {
                            s.submit_idea(
                                "idea.suggestion.dismiss",
                                json!({ "id": cid_dismiss }),
                                Some(messages::desktop_idea_detail_suggestion_discarded().into()),
                                false,
                                IdeaAction::Generic,
                                tx,
                            );
                        })),
                );
            }
            list = list.child(item);
        }
        card = card.child(list);
    }

    card.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                input(&draft.comment, "idea-comment-input", messages::errors_field_comment(), messages::desktop_idea_detail_comment_placeholder())
                    .grow(1.0)
                    .min_w(0.0)
                    .on_edit(|s: &mut State| &mut s.ideas.detail_draft.as_mut().unwrap().comment)
                    .on_submit(|s: &mut State, tx| s.submit_idea_comment(tx)),
            )
            .child(ghost("idea-comment-send", messages::desktop_idea_detail_send(), None, |s, tx| {
                s.submit_idea_comment(tx);
            })),
    )
}

/// The verdict in words, the scorecard folded under it (web: "Urteil", "Bewerten").
fn verdict_section(state: &State, idea: &IdeaDetail) -> El {
    let high_conf_no_proof =
        idea.ratings.averages.sicherheit.unwrap_or(0.0) >= 4.0 && idea.evidence_summary.einsatz == 0;
    let vote_word = if idea.ratings.count == 1 { messages::desktop_idea_detail_one_vote() } else { messages::desktop_idea_detail_votes() };
    let (headline, detail) = crate::api::ideas::verdict(&idea.evidence_summary);

    let mut verdict_box = col()
        .key("idea-verdict")
        .w_full()
        .padding(12.0)
        .gap(3.0)
        .radius(14.0)
        .fill(if high_conf_no_proof { bernstein().alpha(0.13) } else { fill_1() })
        .border(1.0, if high_conf_no_proof { bernstein().alpha(0.4) } else { line() })
        .child(label(headline, META_STRONG, text_1()).wrap())
        .child(label(detail, META, if high_conf_no_proof { bernstein() } else { text_2() }).wrap());
    if high_conf_no_proof {
        verdict_box = verdict_box.child(
            label(messages::desktop_idea_detail_unsupported_confidence(), META, bernstein()).wrap(),
        );
    }

    let mut scores = col().w_full().gap(14.0);
    for (field, caption, avg) in [
        ("wert", messages::desktop_idea_detail_value(), idea.ratings.averages.wert),
        ("aufwand", messages::desktop_idea_detail_effort(), idea.ratings.averages.aufwand),
        ("sicherheit", messages::desktop_idea_detail_confidence(), idea.ratings.averages.sicherheit),
    ] {
        let mine = idea.ratings.my_rating.as_ref().map(|r| match field {
            "wert" => r.wert,
            "aufwand" => r.aufwand,
            _ => r.sicherheit,
        });
        let mut btns = row().w_full().gap(6.0);
        for n in 1u8..=5 {
            let active = mine == Some(n);
            btns = btns.child(
                el().key(format!("rate-{field}-{n}"))
                    .role("button")
                    .label(format!("{caption} {n}"))
                    .a11y_selected(active)
                    .focusable(true)
                    .press_on_return()
                    .grow(1.0)
                    .h(32.0)
                    .center()
                    .radius(10.0)
                    .fill(if active { strom().alpha(0.26) } else { fill_1() })
                    .border(1.0, if active { strom().alpha(0.6) } else { line() })
                    .hover_fill(fill_2())
                    .on_press_tx(move |s: &mut State, tx| s.set_idea_rating(field, n, tx))
                    .child(label(n.to_string(), MONO, if active { text_1() } else { text_2() })),
            );
        }
        scores = scores.child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(label(caption, META_STRONG, text_1()).grow(1.0))
                        .child(label(avg.map_or("–".into(), |v| format!("Ø {v:.1}")), MONO, text_2())),
                )
                .child(btns),
        );
    }

    tile(col().key("idea-ratings").w_full().padding(16.0).gap(8.0).radius(20.0))
        .child(label(messages::desktop_idea_detail_verdict(), TITLE, text_1()))
        .child(verdict_box)
        .child(super::ideas::fold(
            state,
            "idea-fold-ratings",
            row()
                .gap(6.0)
                .center_y()
                .child(label(messages::desktop_idea_detail_rate(), META_STRONG, text_1()))
                .child(label(format!("{} {vote_word}", idea.ratings.count), META, text_3())),
            scores,
        ))
}

fn tasks_section(idea: &IdeaDetail) -> El {
    let num = idea.num;
    let mut card = tile(col().key("idea-tasks").w_full().padding(16.0).gap(10.0).radius(20.0))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(label(messages::desktop_idea_detail_idea_task_count(idea.tasks.len()), TITLE, text_1()).grow(1.0))
                .child(ghost("idea-promote-task", messages::desktop_idea_detail_create_task(), None, move |s, tx| {
                    s.submit_idea(
                        "idea.promote",
                        json!({ "id": num, "to": "task" }),
                        Some(messages::desktop_idea_detail_idea_task_created(num)),
                        false,
                        IdeaAction::PromoteTask,
                        tx,
                    );
                })),
        );

    if idea.tasks.is_empty() {
        return card.child(
            label(
                messages::desktop_idea_detail_no_tasks(),
                META,
                text_3(),
            )
            .wrap(),
        );
    }

    for t in &idea.tasks {
        let tnum = t.num;
        let fake = crate::api::Task {
            status: t.status,
            assignee_kind: t.assignee_kind.clone(),
            ..Default::default()
        };
        card = card.child(
            row()
                .key(format!("idea-task-{tnum}"))
                .role("button")
                .label(&t.title)
                .focusable(true)
                .press_on_return()
                .w_full()
                .h(34.0)
                .px(8.0)
                .gap(8.0)
                .center_y()
                .radius(10.0)
                .hover_fill(fill_2())
                .open_reference(move |s: &mut State, tx| s.open_task(tnum, tx))
                .child(ring(&fake, 15.0, false))
                .child(label(&t.title, META, text_1()).grow(1.0).min_w(0.0).truncate())
                .child(label(format!("Z-{tnum} · {}", t.status.label()), MONO, text_3())),
        );
    }
    card
}



fn mode_pill(
    key: &str,
    caption: &str,
    active: bool,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let mut b = row()
        .key(key)
        .role("button")
        .label(caption)
        .a11y_selected(active)
        .focusable(true)
        .press_on_return()
        .h(26.0)
        .px(10.0)
        .center_y()
        .radius(999.0)
        .on_press_tx(press)
        .child(label(caption, META_STRONG, if active { text_1() } else { text_2() }));
    if active {
        b = lit(b.fill(contrast().alpha(0.08)));
    }
    b
}

fn cycle_str(cur: &str, list: &[&'static str]) -> &'static str {
    let idx = list.iter().position(|x| *x == cur).unwrap_or(0);
    list[(idx + 1) % list.len()]
}

fn cycle_opt(cur: Option<&str>, list: &[String]) -> Option<String> {
    if list.is_empty() {
        return None;
    }
    match cur {
        None => Some(list[0].clone()),
        Some(c) => {
            let idx = list.iter().position(|x| x == c);
            match idx {
                Some(i) if i + 1 < list.len() => Some(list[i + 1].clone()),
                _ => None,
            }
        }
    }
}
