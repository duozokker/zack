use crate::i18n::messages;
use super::asse::*;
use super::*;
use crate::api::{
    Status,
    asse::{
        AsseEdit, AssePage, Routine, RoutineRun, format_day, format_schedule,
        routine_weight_label, skip_label,
    },
};
use serde_json::json;

impl State {
    pub(super) fn open_routine_form(
        &mut self,
        routine: Option<&Routine>,
        scoped_asset: Option<String>,
        tx: &mut Tx,
    ) {
        let mut title = TextEdit::default();
        let mut body = TextEdit::default();
        let mut time = TextEdit::default();
        let mut every_weeks = TextEdit::default();
        let mut weekdays = [true; 7];
        let default_assignee = self
            .model
            .data
            .as_ref()
            .map(|d| d.me.handle.clone())
            .unwrap_or_default();
        let (id, project, assignee, weight, asset_id) = match routine {
            Some(r) => {
                title.text = r.title.clone();
                body.text = r.body.clone();
                time.text = r.time.clone();
                every_weeks.text = r.every_weeks.max(1).to_string();
                weekdays = [false; 7];
                for &d in &r.weekdays {
                    if (1..=7).contains(&d) {
                        weekdays[(d - 1) as usize] = true;
                    }
                }
                (
                    Some(r.id.clone()),
                    r.project.clone(),
                    r.assignee.clone(),
                    r.weight.clone(),
                    r.asset_id.clone(),
                )
            }
            None => {
                time.text = "09:00".into();
                every_weeks.text = "1".into();
                let default_project = self
                    .model
                    .data
                    .as_ref()
                    .and_then(|d| d.projects.first().map(|p| p.slug.clone()))
                    .unwrap_or_default();
                (
                    None,
                    default_project,
                    default_assignee,
                    "easy".into(),
                    scoped_asset.clone(),
                )
            }
        };
        let form_id = self.asse.next_form_id();
        self.asse.routine_form = Some(RoutineForm {
            baseline: [&title, &body, &time, &every_weeks].map(|field| field.text.clone()),
            form_id,
            id,
            scoped_asset,
            title,
            body,
            project,
            assignee,
            weight,
            asset_id,
            time,
            every_weeks,
            weekdays,
            error: None,
        });
        if self.asse.levers.is_empty() && self.area_on("asse") {
            self.load(crate::api::Page::Asse(AssePage::List {
                kind: "hebel".into(),
                status: None,
                query: None,
            }));
        }
        tx.focus("asse-routine-title", true);
    }

    pub(super) fn save_routine_form(&mut self, tx: &mut Tx) {
        // With the Asse area off the lever is neither shown nor sent, so a routine keeps its own.
        let asse = self.area_on("asse");
        let Some(form) = &mut self.asse.routine_form else {
            return;
        };
        let chosen: Vec<u8> = form
            .weekdays
            .iter()
            .enumerate()
            .filter(|(_, on)| **on)
            .map(|(idx, _)| (idx + 1) as u8)
            .collect();
        if chosen.is_empty() {
            form.error = Some(messages::desktop_asse_weekday_required().into());
            return;
        }
        let title = form.title.text.trim().to_string();
        if title.is_empty() {
            form.error = Some(messages::desktop_asse_task_title_required().into());
            return;
        }
        if form.project.is_empty() {
            form.error = Some(messages::desktop_asse_project_required().into());
            return;
        }
        let time = form.time.text.trim().to_string();
        if !valid_hhmm(&time) {
            form.error = Some(messages::desktop_asse_clock_required().into());
            return;
        }
        let Ok(weeks) = form.every_weeks.text.trim().parse::<u8>() else {
            form.error = Some(messages::desktop_asse_week_interval_range().into());
            return;
        };
        if !(1..=52).contains(&weeks) {
            form.error = Some(messages::desktop_asse_week_interval_range().into());
            return;
        }
        let asset_id = form
            .scoped_asset
            .clone()
            .or_else(|| form.asset_id.clone());
        let mut payload = json!({
            "title": title,
            "body": form.body.text.trim(),
            "project": form.project,
            "assignee": form.assignee,
            "weight": form.weight,
            "time": time,
            "everyWeeks": weeks,
            "weekdays": chosen,
        });
        if asse {
            payload["assetId"] = json!(asset_id);
        }
        let edit = if let Some(id) = &form.id {
            payload["id"] = json!(id);
            AsseEdit::UpdateRoutine(payload)
        } else {
            AsseEdit::CreateRoutine(payload)
        };
        form.error = None;
        let rev = form.rev();
        let action = Action::RoutineSaved(rev, form.values().map(str::to_owned));
        self.submit_asse(edit, action, tx);
    }
}

fn valid_hhmm(s: &str) -> bool {
    let Some((h, m)) = s.split_once(':') else {
        return false;
    };
    if h.len() != 2 || m.len() != 2 {
        return false;
    }
    matches!((h.parse::<u8>(), m.parse::<u8>()), (Ok(0..=23), Ok(0..=59)))
}

/// Every routine, under Heute.
pub fn page_view(state: &State, wide: bool) -> El {
    col().key("asse-routinen-page").w_full().gap(14.0).child(section_view(state, None, wide))
}

pub fn section_view(state: &State, asset_id: Option<&str>, wide: bool) -> El {
    let scoped = asset_id.map(str::to_string);
    let editing_id = state
        .asse
        .routine_form
        .as_ref()
        .filter(|f| f.scoped_asset.as_deref() == asset_id)
        .map(|f| f.id.as_deref().unwrap_or("new"));

    let new_btn = editing_id.is_none().then(|| {
        let target_asset = scoped.clone();
        if asset_id.is_some() {
            ghost(
                "asse-routine-new",
                messages::desktop_asse_new_routine(),
                Some(&icons::PLUS),
                move |s, tx| s.open_routine_form(None, target_asset.clone(), tx),
            )
        } else {
            primary(state, "asse-routine-new", messages::desktop_asse_new_routine(), 148.0, |s, tx| {
                s.open_routine_form(None, None, tx);
            })
        }
    });

    let mut root = col()
        .key(if asset_id.is_some() {
            "asse-detail-routines"
        } else {
            "asse-routines-section"
        })
        .w_full()
        .gap(12.0)
        .child(heading(messages::desktop_asse_routines(), new_btn));

    if editing_id == Some("new") {
        if let Some(form) = &state.asse.routine_form {
            root = root.child(routine_form_view(state, form));
        }
    }

    let source = if asset_id.is_some() {
        state.asse.detail_routines.as_ref()
    } else {
        state.asse.routines.as_ref()
    };

    let routines = match source {
        Some(Ok(list)) => list,
        Some(Err(_)) => {
            return root
                .child(
                    label(
                        messages::desktop_asse_routines_failed(),
                        BODY,
                        glut(),
                    )
                    .role("alert")
                    .wrap(),
                )
                .child(row().child(ghost("asse-routines-retry", messages::desktop_asse_retry(), None, move |s, _| {
                    s.load(crate::api::Page::Asse(AssePage::Routines(scoped.clone())));
                })));
        }
        None => {
            return root.child(label(messages::desktop_asse_routines_loading(), BODY, text_2()).role("status"));
        }
    };

    if routines.is_empty() && editing_id.is_none() {
        return root.child(empty_tile(
            "asse-routines-empty",
            messages::desktop_asse_routine_create_hint(),
            None,
        ));
    }

    let mut cards: Vec<El> = Vec::with_capacity(routines.len());
    for routine in routines {
        if editing_id == Some(routine.id.as_str()) {
            if let Some(form) = &state.asse.routine_form {
                cards.push(routine_form_view(state, form));
            }
            continue;
        }
        let history_open = state.asse.expanded_runs.contains(&routine.id);
        let commands = routine_actions(&routine.id, false);
        let mut actions = row().w_full().gap(6.0).pt(6.0).flex_wrap();
        for (key, title, icon) in [
            ("run", messages::desktop_asse_run_now(), Some(&icons::PLAY)),
            ("toggle", if routine.paused_at.is_some() { messages::desktop_asse_resume() } else { messages::desktop_asse_pause() }, None),
            ("edit", messages::desktop_asse_edit(), None),
        ] {
            actions = actions.child(commands.button(state, &format!("asse-routine-{key}-{}", routine.id), title, icon));
        }
        if routine.total > 0 {
            actions = actions.child(super::projects::selected_button(
                commands.button(state, &format!("asse-routine-runs-{}", routine.id), messages::desktop_asse_all_runs(), None), history_open,
            ));
        }

        let mut footer = col().w_full().gap(8.0).child(actions);
        if history_open {
            let hist_view = match state.asse.routine_runs.get(&routine.id) {
                Some(Ok(runs)) => run_list(runs),
                Some(Err(_)) => label(
                    messages::desktop_asse_runs_failed(),
                    META,
                    glut(),
                )
                .wrap(),
                None => label(messages::desktop_asse_runs_loading(), META, text_2()).role("status"),
            };
            footer = footer.child(hist_view);
        }
        cards.push(routine_card(routine, false, Some(footer)));
    }

    if asset_id.is_none() && wide && cards.len() > 1 {
        let mut left = col().grow(1.0).w(0.0).min_w(0.0).gap(12.0);
        let mut right = col().grow(1.0).w(0.0).min_w(0.0).gap(12.0);
        for (i, card) in cards.into_iter().enumerate() {
            if i % 2 == 0 {
                left = left.child(card);
            } else {
                right = right.child(card);
            }
        }
        root.child(row().w_full().gap(12.0).items_start().child(left).child(right))
    } else {
        let mut stack = col().w_full().gap(10.0);
        for card in cards {
            stack = stack.child(card);
        }
        root.child(stack)
    }
}

pub fn routine_card(routine: &Routine, compact: bool, extra: Option<El>) -> El {
    let is_agent = routine.assignee_kind == "agent";
    let badge = if routine.paused_at.is_some() {
        Some(chip(label(messages::desktop_asse_paused(), META, text_2())))
    } else if is_agent {
        Some(agent_mark(&format!("@{}", routine.assignee)))
    } else {
        None
    };

    let mut card = tile(
        col()
            .key(format!("asse-routine-{}", routine.id))
            .w_full()
            .padding(16.0)
            .gap(8.0)
            .radius(20.0),
    )
    .child(
        row()
            .w_full()
            .gap(10.0)
            .items_start()
            .child(
                el().size(35.0, 35.0)
                    .radius(11.0)
                    .fill(fill_1())
                    .center()
                    .child(icon(&icons::CLOCK, 18.0, text_2())),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(label(&routine.title, TITLE, text_1()).wrap())
                    .child(label(format_schedule(routine), META, text_2()).wrap()),
            )
            .children(badge),
    );

    if routine.agent_written {
        card = card.child(label(messages::desktop_asse_drafts_hint(), META, text_2()).wrap());
    }
    if !is_agent && !compact {
        card = card.child(
            label(
                format!("@{} · {}", routine.assignee, routine_weight_label(&routine.weight)),
                META,
                text_2(),
            )
            .wrap(),
        );
    }

    let stats = if routine.total > 0 {
        let mut line = row()
            .w_full()
            .gap(10.0)
            .flex_wrap()
            .child(label(
                messages::desktop_asse_completed_routines(routine.completed, routine.total),
                META_STRONG,
                text_1(),
            ));
        if let Some(since) = &routine.since {
            line = line.child(label(messages::desktop_asse_since_routine(format_day(since)), META, text_3()));
        }
        line
    } else {
        row().child(label(messages::desktop_asse_first_run_pending(), META, text_3()))
    };
    card = card.child(stats);

    let limit = if compact { 2 } else { 4 };
    if !routine.recent.is_empty() {
        let slice = &routine.recent[..routine.recent.len().min(limit)];
        card = card.child(run_list(slice));
    }

    routine_actions(&routine.id, compact).menu(card.children(extra).focusable(true))
}

fn routine_actions(id: &str, compact: bool) -> super::context::Actions {
    let id = id.to_owned();
    super::context::Actions::new(move |state| {
        let Some(routine) = routine_by_id(state, &id, compact) else {
            return vec![];
        };
        let paused = routine.paused_at.is_some();
        let mut items = Vec::new();
        if state.pending.is_none() {
            let run = id.clone();
            items.push(super::context::Item::new(
                messages::desktop_asse_run_now(),
                move |s, tx| s.submit_asse(AsseEdit::RunRoutine(run.clone()), Action::RoutineRan, tx),
            ));
            let toggle = id.clone();
            items.push(super::context::Item::new(
                if paused {
                    messages::desktop_asse_resume()
                } else {
                    messages::desktop_asse_pause()
                },
                move |s, tx| {
                    let edit = if paused {
                        AsseEdit::ResumeRoutine(toggle.clone())
                    } else {
                        AsseEdit::PauseRoutine(toggle.clone())
                    };
                    s.submit_asse(edit, Action::RoutineToggled, tx);
                },
            ));
        }
        let edit = routine.clone();
        let scope = state.asse.detail_id.clone();
        items.push(super::context::Item::new(messages::desktop_asse_edit(), move |s, tx| {
            if compact { s.show_heute_routines(tx); }
            s.open_routine_form(Some(&edit), scope.clone(), tx);
        }));
        if routine.total > 0 {
            let id = id.clone();
            items.push(super::context::Item::new(
                messages::desktop_asse_all_runs(),
                move |s, tx| {
                    if compact {
                        s.show_heute_routines(tx);
                    }
                    if !s.asse.expanded_runs.remove(&id) {
                        s.asse.expanded_runs.insert(id.clone());
                        s.load(crate::api::Page::Asse(AssePage::RoutineRuns(id.clone())));
                    }
                },
            ));
        }
        let remove = routine.clone();
        items.push(super::context::Item::new(messages::desktop_asse_remove(), move |s,tx| {
            if let Some(form) = s.asse.routine_form.as_ref().filter(|f| f.id.as_ref() == Some(&remove.id)) {
                s.submit_asse(AsseEdit::RemoveRoutine(remove.id.clone()), Action::RoutineRemoved { form: form.rev() }, tx);
            } else {
                if compact { s.show_heute_routines(tx); }
                s.open_routine_form(Some(&remove), s.asse.detail_id.clone(), tx);
                tx.focus_when_shown("asse-routine-remove", true);
            }
        }).disabled(state.pending.is_some()).danger());
        items
    })
}

fn routine_by_id<'a>(s: &'a State, id: &str, compact: bool) -> Option<&'a Routine> {
    let list = if compact {
        &s.asse.overview.as_ref()?.as_ref().ok()?.routines
    } else if s.asse.detail_id.is_some() {
        s.asse.detail_routines.as_ref()?.as_ref().ok()?
    } else {
        s.asse.routines.as_ref()?.as_ref().ok()?
    };
    list.iter().find(|r| r.id == id)
}

fn run_list(runs: &[RoutineRun]) -> El {
    let mut list = col().w_full().gap(2.0);
    for run in runs {
        let done = run.task_status == Some(Status::Done);
        let date_str = format_day(run.scheduled_on.as_deref().unwrap_or(&run.at));
        let detail = if let (Some(num), Some(status)) = (run.task, run.task_status) {
            row()
                .key(format!("asse-run-task-{}-{num}", run.id))
                .role("button")
                .label(format!("Z-{num} · {}", status.label()))
                .focusable(true)
                .press_on_return()
                .px(4.0)
                .py(1.0)
                .radius(6.0)
                .hover_fill(fill_2())
                .focus_ring(2.0, 1.0, strom().alpha(0.7))
                .open_reference(move |s: &mut State, tx| s.open_task(num, tx))
                .child(label(
                    format!("Z-{num} · {}", status.label()),
                    META_STRONG,
                    strom(),
                ))
        } else if let Some(skipped) = &run.skipped {
            label(skip_label(skipped), META, text_2()).wrap()
        } else {
            el()
        };

        let mut info = col().grow(1.0).min_w(0.0).gap(3.0).child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(label(date_str, META, text_3()))
                .child(detail),
        );
        if let Some(ev) = run.evidence.as_deref().filter(|s| !s.is_empty()) {
            info = info.child(label(ev, META, text_2()).w_full().wrap());
        }

        list = list.child(
            row()
                .key(format!("asse-run-{}", run.id))
                .w_full()
                .pt(7.0)
                .pb(4.0)
                .gap(8.0)
                .items_start()
                .border_sides([1.0, 0.0, 0.0, 0.0], line())
                .child(
                    el().pt(2.0).child(icon(
                        if done { &icons::CHECK } else { &icons::CLOCK },
                        14.0,
                        if done { minze() } else { text_2() },
                    )),
                )
                .child(info),
        );
    }
    list
}

fn routine_form_view(state: &State, form: &RoutineForm) -> El {
    let data = state.model.data.as_ref();
    let project_name = data
        .and_then(|d| d.projects.iter().find(|p| p.slug == form.project))
        .map(|p| p.name.as_str())
        .unwrap_or(messages::desktop_asse_choose_project());
    let assignee_name = data
        .and_then(|d| d.actors.iter().find(|a| a.handle == form.assignee))
        .map(|a| {
            if a.agent() {
                messages::desktop_asse_agent_name(&a.name)
            } else {
                a.name.clone()
            }
        })
        .unwrap_or_else(|| form.assignee.clone());
    let lever_name = form
        .asset_id
        .as_deref()
        .and_then(|id| {
            state
                .asse
                .levers
                .iter()
                .find(|l| l.id == id)
                .map(|l| l.title.as_str())
                .or_else(|| {
                    state
                        .asse
                        .map
                        .as_ref()
                        .and_then(|r| r.as_ref().ok())
                        .and_then(|m| {
                            m.nodes
                                .iter()
                                .find(|n| n.id.strip_prefix("asset:") == Some(id))
                                .map(|n| n.title.as_str())
                        })
                })
        })
        .unwrap_or(messages::desktop_asse_no_lever());

    let mut card = tile(
        col()
            .key("asse-routine-form")
            .w_full()
            .padding(16.0)
            .gap(12.0)
            .radius(20.0),
    )
    .child(
        col()
            .w_full()
            .gap(4.0)
            .child(label(messages::desktop_asse_task_title(), META_STRONG, text_2()))
            .child(
                input(
                    &form.title,
                    "asse-routine-title",
                    messages::desktop_asse_task_title(),
                    messages::desktop_asse_routine_prompt(),
                )
                .on_edit(|s: &mut State| &mut s.asse.routine_form.as_mut().unwrap().title),
            ),
    )
    .child(
        col()
            .w_full()
            .gap(4.0)
            .child(label(messages::errors_field_timeline_body(), META_STRONG, text_2()))
            .child(
                super::compose_fields::multiline(
                    &form.body,
                    "asse-routine-body",
                    messages::desktop_asse_routine_description(),
                    76.0,
                )
                .on_edit(|s: &mut State| &mut s.asse.routine_form.as_mut().unwrap().body),
            ),
    )
    .child(
        row()
            .w_full()
            .gap(10.0)
            .child(
                col()
                    .grow(1.0)
                    .w(0.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .child(label(messages::labels_field_project(), META_STRONG, text_2()))
                    .child(select_field(
                        "asse-routine-project",
                        messages::labels_field_project(),
                        project_name,
                        AssePick::RoutineProject,
                    )),
            )
            .child(
                col()
                    .grow(1.0)
                    .w(0.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .child(label(messages::desktop_asse_assignee(), META_STRONG, text_2()))
                    .child(select_field(
                        "asse-routine-assignee",
                        messages::desktop_asse_assignee(),
                        &assignee_name,
                        AssePick::RoutineAssignee,
                    )),
            ),
    );

    let mut row2 = row()
        .w_full()
        .gap(10.0)
        .child(
            col()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .gap(4.0)
                .child(label(messages::labels_field_weight(), META_STRONG, text_2()))
                .child(select_field(
                    "asse-routine-weight",
                    messages::labels_field_weight(),
                    routine_weight_label(&form.weight),
                    AssePick::RoutineWeight,
                )),
        );
    if form.scoped_asset.is_none() && state.area_on("asse") {
        row2 = row2.child(
            col()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .gap(4.0)
                .child(label(messages::desktop_asse_lever(), META_STRONG, text_2()))
                .child(select_field(
                    "asse-routine-lever",
                    messages::desktop_asse_lever(),
                    lever_name,
                    AssePick::RoutineLever,
                )),
        );
    }
    card = card.child(row2).child(
        row()
            .w_full()
            .gap(10.0)
            .child(
                col()
                    .grow(1.0)
                    .w(0.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .child(label(messages::desktop_asse_berlin_time(), META_STRONG, text_2()))
                    .child(
                        input(&form.time, "asse-routine-time", messages::desktop_asse_berlin_time(), "09:00")
                            .max_len(5)
                            .on_edit(|s: &mut State| &mut s.asse.routine_form.as_mut().unwrap().time),
                    ),
            )
            .child(
                col()
                    .grow(1.0)
                    .w(0.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .child(label(messages::desktop_asse_week_interval(), META_STRONG, text_2()))
                    .child(
                        input(
                            &form.every_weeks,
                            "asse-routine-weeks",
                            messages::desktop_asse_week_interval(),
                            "1",
                        )
                        .max_len(2)
                        .on_edit(|s: &mut State| {
                            &mut s.asse.routine_form.as_mut().unwrap().every_weeks
                        }),
                    ),
            ),
    );

    let mut days = row().w_full().gap(5.0).flex_wrap();
    for idx in 0..7 {
        let day_name = crate::i18n::short_weekday(idx);
        let active = form.weekdays[idx];
        days = days.child(super::projects::selected_button(
            ghost(
                &format!("asse-routine-day-{idx}"),
                day_name,
                None,
                move |s, _| {
                    if let Some(f) = &mut s.asse.routine_form {
                        f.weekdays[idx] = !f.weekdays[idx];
                    }
                },
            ),
            active,
        ));
    }
    card = card.child(
        col()
            .w_full()
            .gap(5.0)
            .child(label(messages::desktop_asse_weekdays(), META_STRONG, text_2()))
            .child(days),
    );

    if let Some(err) = &form.error {
        card = card.child(label(err, META, glut()).wrap().role("status"));
    }

    let mut actions = row().w_full().gap(8.0).center_y();
    if let Some(id) = form.id.clone() {
        actions = actions.child(
            row()
                .key("asse-routine-remove")
                .role("button")
                .label(messages::desktop_asse_remove())
                .focusable(true)
                .press_on_return()
                .h(36.0)
                .px(12.0)
                .center_y()
                .radius(999.0)
                .hover_fill(glut().alpha(0.14))
                .disabled(!routine_actions(&id,false).available(state, messages::desktop_asse_remove()))
                .on_press_tx(routine_actions(&id,false).handler(messages::desktop_asse_remove()))
                .child(label(messages::desktop_asse_remove(), META_STRONG, glut())),
        );
    }
    actions = actions
        .child(el().grow(1.0))
        .child(ghost("asse-routine-cancel", messages::desktop_asse_cancel(), None, |s, tx| {
            s.asse.routine_form = None;
            tx.blur();
        }))
        .child(
            primary(state, "asse-routine-save", messages::settings_save(), 112.0, State::save_routine_form)
                .disabled(state.pending.is_some()),
        );
    card.child(actions)
}
