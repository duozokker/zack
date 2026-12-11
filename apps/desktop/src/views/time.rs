use crate::i18n::{messages, short_weekday};
use super::*;
use crate::{
    State, Submitted,
    api::{
        Edit, InboxKind, Project, Task,
        time::*,
    },
    time::{
        BulkPopup, CopyDayState, EntryFormState, EntryMode, LineMatch, LineRow,
        PendingTimerAction, QuickStartForm, SplitFormState, Tab, TaskChoiceState, TaskChoiceValue,
        TimeSubmitted, TooLongDialog, ZeitCapsule, ZeitLayout,
    },
};
use rune::{ScrollSpec, TextEdit, Tx, col, el, row};

// ---------------------------------------------------------------------------
// Cross-app widgets: Rail timer, Heute TodayTime, TaskRow, TaskPanel,
// Team PersonTimer, Project ProjectTime, Inbox InboxTime
// ---------------------------------------------------------------------------

/// Always-visible timer control in the rail (follows `zeit-design.md`).
pub fn shell_timer(state: &State) -> El {
    // Reminder: inside working hours with nothing running, say since when and
    // offer the last thing tracked as one click.
    if let (None, Some((since, last))) = (state.time.timer.as_ref(), state.time_idle_since()) {
        let what = entry_label(&last).to_string();
        let last_id = last.id.clone();
        let reminder = messages::desktop_time_timer_idle_since(&since);
        return tile(
            row()
                .key("shell-timer-reminder")
                .w_full()
                .min_h(44.0)
                .pl(10.0)
                .pr(6.0)
                .gap(8.0)
                .center_y()
                .radius(14.0),
        )
        .child(bead(bernstein(), 6.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(
                    label(reminder, META, text_1())
                        .w_full()
                        .wrap()
                        .role("button")
                        .focusable(true)
                        .press_on_return()
                        .on_press_tx(State::time_open_quick_start),
                )
                .child(label(&what, KEY, text_3()).truncate()),
        )
        .child(round(
            "shell-timer-resume",
            &messages::desktop_time_start_named_timer(what),
            &icons::PLAY,
            move |s: &mut State, tx: &mut Tx| s.time_continue_entry(last_id.clone(), tx),
        ));
    }
    let Some(entry) = state.time.timer.as_ref() else {
        let today = state.time_today();
        let today_secs = state
            .time
            .today_week
            .as_ref()
            .and_then(|s| s.days.iter().position(|d| d == &today).and_then(|i| s.day_totals.get(i).copied()))
            .unwrap_or(0);
        let idle_label = if today_secs > 0 {
            messages::desktop_time_timer_today(format_duration(today_secs, false))
        } else {
            messages::desktop_time_start_timer().into()
        };
        return row()
            .key("shell-timer-start")
            .role("button")
            .label(&idle_label)
            .focusable(true)
            .press_on_return()
            .w_full()
            .h(34.0)
            .px(10.0)
            .gap(10.0)
            .center_y()
            .radius(12.0)
            .hover_fill(fill_1())
            .press_scale(0.98)
            .motion(rune::tok::motion::SNAPPY)
            .focus_ring(2.0, 1.0, strom().alpha(0.7))
            .on_press_tx(State::time_open_quick_start)
            .child(icon(&icons::CLOCK, 16.0, text_2()))
            .child(label(idle_label, BODY, text_2()).grow(1.0).truncate())
            .child(keycap(&crate::keys::hint("time.toggle")));
    };
    let secs = state.time_elapsed_seconds();
    let too_long = state.time_is_too_long();
    let digits = format_duration(secs, true);
    let title = entry
        .task
        .as_ref()
        .map(|t| t.title.clone())
        .or_else(|| entry.project.as_ref().map(|p| p.name.clone()))
        .unwrap_or_else(|| messages::desktop_time_timer_running().into());
    let task_num = entry.task.as_ref().map(|t| t.num);
    let target = row()
        .key("shell-timer-target")
        .role("button")
        .label(&title)
        .help(&title)
        .focusable(true)
        .press_on_return()
        .grow(1.0)
        .min_w(0.0)
        .h(28.0)
        .center_y()
        .on_press_tx(move |s: &mut State, tx| {
            if too_long {
                s.time_open_too_long(tx);
            } else if let Some(num) = task_num {
                s.open_task(num, tx);
            } else {
                s.time_open_screen(Tab::MeineZeit, None, None, tx);
            }
        })
        .child(label(&title, META, text_2()).truncate().min_w(0.0));
    tile(
        row()
            .key("shell-timer-running")
            .w_full()
            .min_h(44.0)
            .pl(10.0)
            .pr(6.0)
            .gap(8.0)
            .center_y()
            .radius(14.0),
    )
    .child(bead(if too_long { glut() } else { strom() }, 6.0))
    .child(label(digits, MONO, strom()))
    .child(target)
    .child(
        round(
            "shell-timer-stop",
            if too_long { messages::desktop_time_review_timer() } else { messages::desktop_time_stop_timer() },
            &icons::PAUSE,
            if too_long {
                State::time_open_too_long
            } else {
                State::time_stop_timer
            },
        )
        .disabled(state.pending.is_some()),
    )
}

/// Compact rail timer button (`ShellTimer collapsed`).
pub fn compact_timer(state: &State) -> Option<El> {
    if !state.time_on() {
        return None;
    }
    Some(compact_timer_on(state))
}

fn compact_timer_on(state: &State) -> El {
    if let Some(entry) = state.time.timer.as_ref() {
        let caption = messages::desktop_time_stop_named_timer(entry
                .task
                .as_ref()
                .map(|t| t.title.as_str())
                .or_else(|| entry.project.as_ref().map(|p| p.name.as_str()))
                .unwrap_or(messages::desktop_time_timer_running()));
        lit(round(
            "shell-timer-stop",
            &caption,
            &icons::PAUSE,
            State::time_stop_timer,
        ))
    } else {
        round(
            "shell-timer-start",
            messages::desktop_time_start_timer_shortcut(),
            &icons::CLOCK,
            State::time_open_quick_start,
        )
    }
}

/// Tracked hours today in the Heute header (`TodayTime` in `Timer.tsx`).
pub fn today_time(state: &State) -> Option<El> {
    if !state.time_on() {
        return None;
    }
    let sheet = state.time.today_week.as_ref()?;
    let today = state.time_today();
    let idx = sheet.days.iter().position(|d| d == &today)?;
    let secs = sheet.day_totals.get(idx).copied().unwrap_or(0);
    let cap = sheet.capacity_seconds.get(idx).copied().unwrap_or(0);
    let text = if state.time_has_personal_target() && cap > 0 {
        format!("{} / {}", format_duration(secs, false), format_duration(cap, false))
    } else {
        format_duration(secs, false)
    };
    Some(
        row()
            .key("today-time")
            .role("button")
            .label(messages::desktop_time_work_time_today())
            .help(messages::desktop_time_open_time_today())
            .focusable(true)
            .press_on_return()
            .h(26.0)
            .px(8.0)
            .gap(6.0)
            .center_y()
            .radius(999.0)
            .hover_fill(fill_1())
            .on_press_tx(|s: &mut State, tx| s.time_open_screen(Tab::MeineZeit, None, None, tx))
            .child(icon(&icons::CLOCK, 13.0, text_3()))
            .child(label(text, MONO, text_2())),
    )
}

/// Tracked duration and active timer indicators in a task row's meta line (`TaskRow.tsx`).
pub fn task_row_meta(state: &State, task: &Task, board: bool) -> Vec<El> {
    let mut items = Vec::new();
    if !state.time_on() {
        return items;
    }
    if task.tracked_seconds > 0 {
        items.push(label(format_duration(task.tracked_seconds, false), MONO, text_3()));
    }
    if !task.timing.is_empty() {
        let data = state.model.data.as_ref();
        for handle in &task.timing {
            let actor = data.and_then(|d| d.actor(None, Some(handle)));
            let tip = messages::desktop_time_running_named_timer(actor.map(|a| a.display()).unwrap_or(handle.as_str()));
            if board {
                items.push(label(tip, META, text_2()).w_full().wrap_anywhere());
                continue;
            }
            items.push(
                row()
                    .gap(4.0)
                    .center_y()
                    .help(tip)
                    .child(bead(strom(), 5.0))
                    .child(avatar(actor, 16.0)),
            );
        }
    }
    items
}

/// Compact start/stop timer button on a task row (`TaskTimerButton compact`).
pub fn task_row_timer_button(state: &State, task: &Task) -> Option<El> {
    if !state.time_on() {
        return None;
    }
    let mine = state
        .time
        .timer
        .as_ref()
        .and_then(|e| e.task.as_ref())
        .is_some_and(|t| t.num == task.num);
    if !mine
        && (task.project.is_none()
            || matches!(
                task.status,
                crate::api::Status::Draft | crate::api::Status::Trash | crate::api::Status::Done
            ))
    {
        return None;
    }
    let num = task.num;
    let label_str = if mine { messages::desktop_time_stop_timer() } else { messages::desktop_time_start_timer() };
    let glyph = if mine { &icons::PAUSE } else { &icons::CLOCK };
    let mut btn = round(
        &format!("task-timer-{num}"),
        label_str,
        glyph,
        move |s: &mut State, tx| {
            if mine {
                s.time_stop_timer(tx);
            } else {
                s.time_start_on_task(num, tx);
            }
        },
    )
    .disabled(state.pending.is_some());
    if mine {
        btn = lit(btn);
    }
    Some(btn)
}

/// Time section inside the TaskPanel (`TaskTime.tsx`).
pub fn task_panel_time(state: &State, task: &Task) -> Option<El> {
    if !state.time_on() {
        return None;
    }
    if matches!(
        task.status,
        crate::api::Status::Draft | crate::api::Status::Trash
    ) {
        return None;
    }
    let total_secs = task
        .time
        .as_ref()
        .map(|t| t.seconds)
        .unwrap_or(task.tracked_seconds);
    let mine = state
        .time
        .timer
        .as_ref()
        .and_then(|e| e.task.as_ref())
        .is_some_and(|t| t.num == task.num);
    let can_start = mine
        || (task.project.is_some()
            && !matches!(
                task.status,
                crate::api::Status::Draft | crate::api::Status::Trash | crate::api::Status::Done
            ));
    let num = task.num;
    let mut head = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(label(messages::nav_time(), TITLE, text_1()))
        .child(label(format_duration(total_secs, false), MONO, text_2()).grow(1.0));
    if can_start {
        let btn_label = if mine { messages::desktop_time_stop_timer() } else { messages::desktop_time_start_timer() };
        let glyph = if mine { &icons::PAUSE } else { &icons::CLOCK };
        let mut btn = ghost(
            "panel-timer-toggle",
            btn_label,
            Some(glyph),
            move |s: &mut State, tx| {
                if mine {
                    s.time_stop_timer(tx);
                } else {
                    s.time_start_on_task(num, tx);
                }
            },
        )
        .disabled(state.pending.is_some());
        if mine {
            btn = lit(btn);
        }
        head = head.child(btn);
    }
    let mut box_el = tile(
        col()
            .key("panel-time")
            .w_full()
            .padding(14.0)
            .gap(10.0)
            .radius(16.0),
    )
    .child(head);

    if let Some(summary) = &task.time {
        if !summary.by_actor.is_empty() {
            let data = state.model.data.as_ref();
            let mut by: Vec<(&String, &i64)> = summary.by_actor.iter().collect();
            by.sort_by(|a, b| b.1.cmp(a.1));
            let mut pills = row().w_full().flex_wrap().gap(6.0);
            for (handle, secs) in by {
                let name = data
                    .and_then(|d| d.actor(None, Some(handle)))
                    .map(|a| a.display())
                    .unwrap_or(handle.as_str());
                pills = pills.child(chip(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(label(name, META, text_2()))
                        .child(label(format_duration(*secs, false), MONO, text_1())),
                ));
            }
            box_el = box_el.child(pills);
        }
    }

    if let Some(entries) = state.time.task_entries.get(&task.num) {
        if !entries.is_empty() {
            let zone = state.time_zone();
            let mut list = col().w_full().gap(4.0);
            for entry in entries.iter().take(8) {
                let d_label = day_label(&local_date(&entry.started_at, zone), false);
                let dur = if entry.ended_at.is_some() {
                    format_duration(entry.seconds, false)
                } else {
                    messages::desktop_time_running().into()
                };
                list = list.child(
                    row()
                        .w_full()
                        .py(4.0)
                        .gap(8.0)
                        .center_y()
                        .border_sides([1.0, 0.0, 0.0, 0.0], line())
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .child(label(entry_label(entry), META, text_1()).truncate())
                                .child(
                                    label(format!("{d_label} · {}", entry.person.name), EYEBROW, text_3())
                                        .truncate(),
                                ),
                        )
                        .child(label(dur, MONO, text_2())),
                );
            }
            box_el = box_el.child(list);
        }
    }

    let pin_key = format!("{}:{}:", task.num, task.project.as_deref().unwrap_or(""));
    let pinned = state.time_is_pinned(&pin_key);
    let pin_cap = ZeitCapsule {
        key: pin_key,
        favourite_id: None,
        entry_id: None,
        task: Some(task.num),
        project: task.project.clone(),
        description: String::new(),
        label: task.title.clone(),
        project_name: task.project.as_deref().and_then(|slug| {
            state
                .model
                .data
                .as_ref()?
                .projects
                .iter()
                .find(|p| p.slug == slug)
                .map(|p| p.name.clone())
        }),
        client_name: task.project.as_deref().and_then(|slug| {
            state
                .model
                .data
                .as_ref()?
                .projects
                .iter()
                .find(|p| p.slug == slug)
                .and_then(|p| p.client.as_ref().map(|c| c.name.clone()))
        }),
        pinned,
    };
    let num = task.num;
    box_el = box_el.child(
        row()
            .gap(8.0)
            .flex_wrap()
            .child(ghost(
                "panel-time-log",
                messages::desktop_time_log_past_time(),
                Some(&icons::PLUS),
                // As on the web task sheet: the time line, prefilled with this task.
                move |s: &mut State, tx| s.time_open_line(Some(format!("Z-{num} ")), tx),
            ))
            .child(ghost(
                "panel-time-pin",
                if pinned { messages::desktop_time_unpin() } else { messages::desktop_time_pin() },
                None,
                move |s: &mut State, tx| s.time_toggle_pin(pin_cap.clone(), tx),
            )),
    );
    Some(box_el)
}

/// Active timer banner inside a person card on the Team page (`PersonTimer` in `Timer.tsx`).
pub fn person_timer(state: &State, handle: &str) -> Option<El> {
    if !state.time_on() {
        return None;
    }
    let entry = state
        .time
        .active
        .iter()
        .find(|e| e.person.handle == handle)?;
    let zone = state.time_zone();
    let title = entry
        .task
        .as_ref()
        .map(|t| t.title.clone())
        .or_else(|| entry.project.as_ref().map(|p| p.name.clone()))
        .unwrap_or_else(|| messages::desktop_time_timer_running().into());
    let since = messages::desktop_time_since_time(clock_time(&entry.started_at, zone));
    let task_num = entry.task.as_ref().map(|t| t.num);
    let mut banner = row()
        .key(format!("person-timer-{handle}"))
        .w_full()
        .px(10.0)
        .py(7.0)
        .gap(8.0)
        .center_y()
        .radius(12.0)
        .fill(strom().alpha(0.12))
        .border(1.0, strom().alpha(0.25))
        .child(icon(&icons::CLOCK, 13.0, strom()))
        .child(label(&title, META_STRONG, strom()).grow(1.0).min_w(0.0).truncate())
        .child(label(since, META, text_2()));
    if let Some(num) = task_num {
        banner = banner
            .role("button")
            .label(&title)
            .focusable(true)
            .press_on_return()
            .on_press_tx(move |s: &mut State, tx| s.open_task(num, tx));
    }
    Some(banner)
}

/// Project time card on `Screen::Project` (`ProjectTime` in `TimeSettings.tsx`).
pub fn project_time(state: &State, project: &Project) -> Option<El> {
    if !state.time_on() {
        return None;
    }
    Some(project_time_on(state, project))
}

fn project_time_on(state: &State, project: &Project) -> El {
    let report = state.time.project_reports.get(&project.slug);
    let secs = report.map(|r| r.totals.seconds).unwrap_or(0);
    let hours_text = if let Some(budget) = project.budget_minutes {
        messages::desktop_time_hours_of_budget(format_duration(budget * 60, false), format_duration(secs, false))
    } else {
        messages::desktop_time_hours(format_duration(secs, false))
    };
    let slug = project.slug.clone();
    // One quiet row: hours (of budget), amount, client, settings; the bar only with a budget.
    let mut inner = col().w_full().gap(6.0).child(
        row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(icon(&icons::CLOCK, 14.0, text_3()))
            .child(label(hours_text, MONO, text_1()))
            .children(
                report
                    .and_then(|r| r.totals.amount_cents.map(|c| (c, r.totals.currency.as_deref())))
                    .map(|(cents, curr)| label(format_money(cents, curr), MONO, text_2())),
            )
            .children(project.client.as_ref().map(|c| label(&c.name, META, text_3()).truncate()))
            .child(el().grow(1.0))
            .child(ghost(
                "project-time-settings",
                messages::desktop_time_time_settings(),
                Some(&icons::SETTINGS),
                move |s: &mut State, tx| s.time_open_project_modal(&slug, tx),
            )),
    );
    if let Some(budget) = project.budget_minutes {
        inner = inner.child(capacity_bar(secs, budget * 60));
    }
    inner
        .label(messages::desktop_time_project_time())
    .key("project-time-card")
}

/// How time reaches the Inbox (web `inbox/cards/time.card.tsx`): a submitted
/// week is a card that waits for a decision; a returned week, a runaway timer,
/// a start reminder and a budget warning are Notiert rows that are never counted.
pub fn inbox_time(state: &State) -> Option<El> {
    if !state.time_on() {
        return None;
    }
    let data = state.model.data.as_ref()?;
    let weeks = state.time_inbox_weeks();
    let records: Vec<_> = data.inbox.iter().filter(|i| i.kind.is_time_record()).collect();
    if weeks.is_empty() && records.is_empty() {
        return None;
    }
    let mut list = col().key("inbox-time").w_full().px(16.0).py(14.0).gap(12.0);
    if let Some(item) = weeks.first() {
        list = list.child(week_to_approve(state, item, weeks.len() > 1));
    }
    if !records.is_empty() {
        let mut noted = col().key("inbox-time-noted").w_full().gap(0.0).child(label(messages::desktop_time_noted(), TITLE, text_1()).px(4.0).pb(4.0));
        for (index, item) in records.into_iter().enumerate() {
            if index > 0 {
                noted = noted.child(el().w_full().h(1.0).fill(line()));
            }
            noted = noted.child(time_record(state, item));
        }
        list = list.child(noted);
    }
    Some(list)
}

/// A submitted week: approve exactly the version shown, or reject it with a reason.
fn week_to_approve(state: &State, item: &crate::api::InboxItem, more: bool) -> El {
    let actor = item.week_actor.clone().unwrap_or_default();
    let week = item.week.clone().unwrap_or_default();
    let sheet = state.time_inbox_sheet();
    let busy = state.pending.is_some();
    let card = tile(col().key(format!("inbox-time-{}", item.id)).w_full().padding(22.0).gap(6.0).radius(24.0))
        .border(1.0, contrast().alpha(0.09))
        .child(label(messages::desktop_time_approve_week(), META, text_3()))
        .child(label(item.title.clone().unwrap_or_else(|| messages::desktop_time_timesheet().into()), TITLE, text_1()).wrap())
        .child(label(messages::desktop_time_week_submitted_by(&actor), META, text_2()).wrap())
        .children(sheet.map(|s| label(messages::desktop_time_hours_logged(format_duration(s.total_seconds, false)), BODY, text_1())))
        .child(label(messages::desktop_time_week_number(week_number(&week)), META, text_3()))
        .child(label(messages::desktop_time_review_hours(), BODY, text_2()).pt(8.0));
    let actions = match &state.time.inbox_week.note {
        None => {
            let open_week = week.clone();
            let open_actor = actor.clone();
            let mut actions = row().w_full().pt(12.0).flex_wrap().gap(6.0).justify_end().center_y();
            actions = actions.child(ghost("inbox-week-open", messages::desktop_time_open(), None, move |s: &mut State, tx| {
                s.time_open_screen(Tab::Team, Some(open_week.clone()), (!open_actor.is_empty()).then(|| open_actor.clone()), tx)
            }));
            if more {
                actions = actions.child(ghost("inbox-week-next", messages::desktop_time_next(), None, |s: &mut State, _| s.time_inbox_week_later()));
            }
            actions
                .child(ghost("inbox-week-reject", messages::desktop_time_reject(), None, |s: &mut State, tx| {
                    s.time.inbox_week.note = Some(TextEdit::default());
                    tx.focus("inbox-week-note", true);
                }))
                .child(
                    primary(state, "inbox-week-approve", messages::desktop_time_approve(), 120.0, |s: &mut State, tx| s.time_inbox_week_approve(tx))
                        .disabled(busy || sheet.is_none()),
                )
        }
        Some(note) => row()
            .w_full()
            .pt(12.0)
            .gap(8.0)
            .center_y()
            .child(
                input(note, "inbox-week-note", messages::desktop_time_reject_reason(), messages::desktop_time_reject())
                    .grow(1.0)
                    .max_len(crate::text_limits::TIME_REJECT_NOTE)
                    .on_edit(|s: &mut State| s.time.inbox_week.note.get_or_insert_with(TextEdit::default))
                    .on_submit(|s: &mut State, tx| s.time_inbox_week_reject(tx)),
            )
            .child(
                ghost("inbox-week-reject-send", messages::desktop_time_reject(), None, |s: &mut State, tx| s.time_inbox_week_reject(tx))
                    .disabled(busy || note.text.trim().is_empty()),
            ),
    };
    card.child(actions)
}

/// A Notiert row: the title, when it came, and its ways out (open, drop, keep).
fn time_record(state: &State, item: &crate::api::InboxItem) -> El {
    let meta = item.patch.clone().unwrap_or(serde_json::Value::Null);
    let text = |k: &str| meta.get(k).and_then(|v| v.as_str()).filter(|v| !v.is_empty()).map(str::to_string);
    let zone = state.time_zone().to_string();
    let busy = state.pending.is_some();
    let clear_id = item.id.clone();
    let read = move |key: &str| {
        let id = clear_id.clone();
        ghost(key, messages::desktop_time_read(), None, move |s: &mut State, tx| {
            s.submit(
                Edit::Time(TimeEdit::ClearInbox(id.clone())),
                Submitted::Time(TimeSubmitted::Decided(messages::desktop_time_read().into())),
                tx,
            );
        })
        .disabled(busy)
    };
    let open_key = format!("inbox-time-open-{}", item.id);
    let open_zeit = |week: Option<String>| {
        ghost(&open_key, messages::desktop_time_open(), None, move |s: &mut State, tx| s.time_open_screen(Tab::MeineZeit, week.clone(), None, tx))
    };
    let (title, actions): (String, Vec<El>) = match item.kind {
        InboxKind::TimeRejected => {
            let week = item.week.clone().unwrap_or_default();
            (
                item.title.clone().unwrap_or_else(|| messages::web_inbox_week_returned().into()),
                vec![open_zeit(Some(week)), read(&format!("inbox-time-read-{}", item.id))],
            )
        }
        InboxKind::TimeRunaway => {
            let end_at = text("suggestedEndAt");
            let end = end_at.as_deref().map(|e| clock_time(e, &zone));
            let elapsed = meta.get("elapsedMinutes").and_then(|v| v.as_i64()).filter(|m| *m > 0);
            let since = [
                text("startedAt").map(|s| messages::desktop_time_since_time(clock_time(&s, &zone))),
                elapsed.map(|m| messages::desktop_time_hours(format_duration(m * 60, false))),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            let name = text("taskTitle")
                .or_else(|| text("description"))
                .or_else(|| text("projectName"))
                .or_else(|| item.title.clone())
                .unwrap_or_else(|| messages::desktop_time_timer().into());
            let id = item.time_entry_id.clone();
            let mut actions = vec![open_zeit(None)];
            if let Some(entry) = id.clone() {
                let cut_label = end.as_deref().map_or_else(|| messages::desktop_time_timer_stopped().to_string(), messages::desktop_time_timer_stopped_at);
                actions.push(
                    ghost(
                        &format!("inbox-runaway-cut-{}", item.id),
                        &end.as_deref().map_or_else(|| messages::desktop_time_end().to_string(), messages::desktop_time_stop_at),
                        None,
                        move |s: &mut State, tx| {
                            s.time_resolve_record(Some(entry.clone()), "cut", end_at.clone(), cut_label.clone(), tx)
                        },
                    )
                    .disabled(busy),
                );
            }
            actions.push(
                ghost(&format!("inbox-runaway-keep-{}", item.id), messages::desktop_time_still_running(), None, move |s: &mut State, tx| {
                    s.time_resolve_record(id.clone(), "keep", None, messages::desktop_time_keep_timer_running().into(), tx)
                })
                .disabled(busy),
            );
            (if since.is_empty() { name } else { format!("{name} · {since}") }, actions)
        }
        InboxKind::TimeBudget => {
            let threshold = meta.get("threshold").and_then(|v| v.as_i64()).unwrap_or(0);
            let name = text("projectName").or_else(|| item.title.clone()).unwrap_or_else(|| messages::labels_field_project().into());
            let used = match (meta.get("usedValue").and_then(|v| v.as_f64()), meta.get("limitValue").and_then(|v| v.as_f64())) {
                (Some(used), Some(limit)) if text("unit").as_deref() == Some("money") => {
                    let cur = text("currency");
                    Some(messages::desktop_time_budget_used(format_money(limit as i64, cur.as_deref()), format_money(used as i64, cur.as_deref())))
                }
                (Some(used), Some(limit)) => Some(messages::desktop_time_budget_hours_used(format_decimal_hours(limit as i64), format_decimal_hours(used as i64))),
                _ => None,
            };
            let mut actions = Vec::new();
            if let Some(slug) = text("projectSlug") {
                actions.push(ghost(&open_key, messages::desktop_time_open(), None, move |s: &mut State, tx| s.show_project(&slug, tx)));
            }
            actions.push(read(&format!("inbox-time-read-{}", item.id)));
            let title = [Some(format!("{name} · {threshold} %")), used].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            (title, actions)
        }
        _ => (
            item.title.clone().unwrap_or_else(|| messages::desktop_time_ask_start_timer().into()),
            vec![open_zeit(None), read(&format!("inbox-time-read-{}", item.id))],
        ),
    };
    row()
        .key(format!("inbox-time-{}", item.id))
        .w_full()
        .flex_wrap()
        .gap(10.0)
        .px(4.0)
        .py(8.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(180.0)
                .child(label(title, BODY, text_1()).wrap())
                .children(super::ago(item.created_at.as_deref()).map(|at| label(at, META, text_2()))),
        )
        .child(row().gap(4.0).children(actions))
}

// ---------------------------------------------------------------------------
// Shared time UI primitives (`ui.tsx`, `TaskChoice.tsx`, `EntryForm.tsx`)
// ---------------------------------------------------------------------------

pub fn time_section(title: Option<&str>, action: Option<El>, content: El) -> El {
    let mut card = tile(col().w_full().padding(18.0).gap(12.0).radius(18.0));
    if title.is_some() || action.is_some() {
        let mut head = row().w_full().gap(10.0).center_y();
        if let Some(t) = title {
            head = head.child(label(t, TITLE, text_1()).grow(1.0).truncate());
        } else {
            head = head.child(el().grow(1.0));
        }
        if let Some(a) = action {
            head = head.child(a);
        }
        card = card.child(head);
    }
    card.child(content)
}

pub fn capacity_bar(seconds: i64, capacity: i64) -> El {
    let ratio = if capacity > 0 {
        ((seconds as f32) / (capacity as f32)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let rem = (1.0 - ratio).max(0.0);
    let mut bar = row()
        .w_full()
        .h(6.0)
        .radius(999.0)
        .fill(contrast().alpha(0.12));
    if ratio > 0.0 {
        bar = bar.child(el().h(6.0).grow(ratio).radius(999.0).fill(strom()));
    }
    if rem > 0.0 {
        bar = bar.child(el().h(6.0).grow(rem));
    }
    bar
}

pub fn quiet(msg: &str) -> El {
    label(msg, META, text_2()).py(10.0).wrap()
}

pub fn checkbox(
    key: &str,
    caption: &str,
    checked: bool,
    on_toggle: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("checkbox")
        .label(caption)
        .a11y_selected(checked)
        .focusable(true)
        .press_on_return()
        .h(32.0)
        .px(6.0)
        .gap(8.0)
        .center_y()
        .radius(8.0)
        .hover_fill(fill_1())
        .focus_ring(2.0, 1.0, strom().alpha(0.7))
        .on_press_tx(on_toggle)
        .child(
            el().size(18.0, 18.0)
                .radius(5.0)
                .center()
                .fill(if checked { strom() } else { shade(0.35) })
                .border(1.0, if checked { strom() } else { line_strong() })
                .children(checked.then(|| icon(&icons::CHECK, 12.0, on_chrome()))),
        )
        .child(label(caption, META, text_1()))
}

pub fn period_nav(
    title: &str,
    on_back: impl Fn(&mut State, &mut Tx) + 'static,
    on_next: impl Fn(&mut State, &mut Tx) + 'static,
    on_today: Option<(&'static str, fn(&mut State, &mut Tx))>,
) -> El {
    let mut bar = row()
        .gap(6.0)
        .center_y()
        .child(ghost("period-back", "‹", None, on_back).label(messages::desktop_time_back()))
        .child(label(title, META_STRONG, text_1()).px(6.0))
        .child(ghost("period-next", "›", None, on_next).label(messages::desktop_time_next()));
    if let Some((today_label, handler)) = on_today {
        bar = bar.child(ghost("period-today", today_label, None, handler));
    }
    bar
}

pub fn range_picker(
    prefix: &str,
    preset: RangePreset,
    from_edit: &TextEdit,
    to_edit: &TextEdit,
    today: &str,
    on_preset: fn(&mut State, RangePreset),
    edit_from: fn(&mut State) -> &mut TextEdit,
    edit_to: fn(&mut State) -> &mut TextEdit,
    on_apply_custom: fn(&mut State, &mut Tx),
) -> El {
    let mut presets_row = row().flex_wrap().gap(4.0).center_y();
    for p in RangePreset::ALL {
        let active = p == preset;
        let mut btn = ghost(
            &format!("{prefix}-preset-{}", p.key()),
            p.label(),
            None,
            move |s: &mut State, _| on_preset(s, p),
        );
        if active {
            btn = lit(btn);
        }
        presets_row = presets_row.child(btn);
    }
    if preset == RangePreset::Custom {
        presets_row = presets_row
            .child(
                input(from_edit, &format!("{prefix}-from"), messages::desktop_time_from(), messages::desktop_time_iso_date_placeholder())
                    .w(130.0)
                    .h(34.0)
                    .py(6.0)
                    .on_edit(edit_from)
                    .on_submit(on_apply_custom),
            )
            .child(
                input(to_edit, &format!("{prefix}-to"), messages::desktop_time_to(), messages::desktop_time_iso_date_placeholder())
                    .w(130.0)
                    .h(34.0)
                    .py(6.0)
                    .on_edit(edit_to)
                    .on_submit(on_apply_custom),
            )
            .child(ghost(
                &format!("{prefix}-apply"),
                messages::desktop_time_apply(),
                None,
                on_apply_custom,
            ));
    } else {
        let (from, to) = preset.bounds(today);
        presets_row = presets_row.child(
            label(
                format!("{} – {}", day_label(&from, false), day_label(&to, false)),
                META,
                text_3(),
            )
            .pl(6.0),
        );
    }
    presets_row
}

pub fn task_choice_options(
    state: &State,
    tc: &TaskChoiceState,
    project_filter: Option<&str>,
) -> Vec<TaskChoiceValue> {
    let q = tc.query.text.trim();
    if q.is_empty() {
        // Show quick recent/open tasks when empty and open so picking is effortless
        if let Some(data) = state.model.data.as_ref() {
            return data
                .tasks
                .iter()
                .filter(|t| {
                    project_filter.is_none_or(|slug| t.project.as_deref() == Some(slug))
                        && !matches!(t.status, crate::api::Status::Draft | crate::api::Status::Trash)
                })
                .take(6)
                .map(|t| TaskChoiceValue {
                    project: t.project.clone(),
                    task: Some(t.num),
                    label: t.title.clone(),
                })
                .collect();
        }
        return Vec::new();
    }
    if let Some(rest) = q.strip_prefix('#') {
        let needle = rest.to_lowercase();
        return state
            .model
            .data
            .as_ref()
            .map(|d| {
                d.projects
                    .iter()
                    .filter(|p| {
                        project_filter.is_none_or(|slug| p.slug == slug)
                            && (p.name.to_lowercase().contains(&needle)
                                || p.slug.to_lowercase().contains(&needle))
                    })
                    .take(6)
                    .map(|p| TaskChoiceValue {
                        project: Some(p.slug.clone()),
                        task: None,
                        label: p.name.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default();
    }
    let needle = q.to_lowercase();
    let mut out: Vec<TaskChoiceValue> = state
        .model
        .data
        .as_ref()
        .map(|d| {
            d.tasks
                .iter()
                .filter(|t| {
                    project_filter.is_none_or(|slug| t.project.as_deref() == Some(slug))
                        && (t.title.to_lowercase().contains(&needle)
                            || t.reference().to_lowercase() == needle
                            || t.num.to_string() == needle)
                })
                .take(6)
                .map(|t| TaskChoiceValue {
                    project: t.project.clone(),
                    task: Some(t.num),
                    label: t.title.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    for hit in &tc.hits {
        if !out.iter().any(|c| c.task == Some(hit.num)) {
            out.push(TaskChoiceValue {
                project: None,
                task: Some(hit.num),
                label: hit.title.clone(),
            });
        }
    }
    out.truncate(6);
    out
}

pub fn task_choice_widget(
    state: &State,
    tc: &TaskChoiceState,
    key_prefix: &str,
    placeholder: &str,
    project_filter: Option<&str>,
    edit_query: fn(&mut State) -> &mut TextEdit,
    on_pick: impl Fn(&mut State, Option<TaskChoiceValue>, &mut Tx) + Clone + 'static,
) -> El {
    let data = state.model.data.as_ref();
    if let Some(val) = &tc.value {
        let on_clear = on_pick.clone();
        let proj = val
            .project
            .as_deref()
            .and_then(|slug| data?.projects.iter().find(|p| p.slug == slug));
        return well(
            row()
                .w_full()
                .min_h(42.0)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .radius(12.0),
        )
        .children(proj.map(|p| bead(project_hue(data, p), 7.0)))
        .children(val.task.map(|n| label(format!("Z-{n}"), MONO, text_3())))
        .child(label(&val.label, BODY, text_1()).grow(1.0).min_w(0.0).truncate())
        .child(ghost(
            &format!("{key_prefix}-clear"),
            messages::desktop_time_change(),
            None,
            move |s: &mut State, tx| on_clear(s, None, tx),
        ));
    }
    let options = task_choice_options(state, tc, project_filter);
    let first_opt = options.first().cloned();
    let on_enter = on_pick.clone();
    let mut wrap = col().w_full().gap(4.0).child(
        input(&tc.query, &format!("{key_prefix}-input"), placeholder, placeholder)
            .on_edit(edit_query)
            .on_submit(move |s: &mut State, tx| {
                if let Some(opt) = first_opt.clone() {
                    on_enter(s, Some(opt), tx);
                }
            }),
    );
    if !options.is_empty() && (!tc.query.text.trim().is_empty() || key_prefix == "timer-choice") {
        let mut list = col()
            .w_full()
            .padding(4.0)
            .gap(2.0)
            .radius(12.0)
            .fill(sheet_fill().alpha(0.92))
            .border(1.0, line_strong());
        for (i, opt) in options.into_iter().enumerate() {
            let pick_cb = on_pick.clone();
            let chosen = opt.clone();
            let proj = opt
                .project
                .as_deref()
                .and_then(|slug| data?.projects.iter().find(|p| p.slug == slug));
            list = list.child(
                row()
                    .key(format!("{key_prefix}-opt-{i}"))
                    .role("option")
                    .label(&opt.label)
                    .focusable(true)
                    .press_on_return()
                    .w_full()
                    .h(34.0)
                    .px(10.0)
                    .gap(8.0)
                    .center_y()
                    .radius(9.0)
                    .hover_fill(fill_2())
                    .on_press_tx(move |s: &mut State, tx| pick_cb(s, Some(chosen.clone()), tx))
                    .children(opt.task.map(|n| label(format!("Z-{n}"), MONO, text_3())))
                    .children(
                        opt.task
                            .is_none()
                            .then(|| proj.map(|p| bead(project_hue(data, p), 7.0)))
                            .flatten(),
                    )
                    .child(label(&opt.label, META, text_1()).grow(1.0).truncate()),
            );
        }
        wrap = wrap.child(list);
    }
    wrap
}

// ---------------------------------------------------------------------------
// EntryForm (`EntryForm.tsx`) — shared across inline Day add/edit & modal
// ---------------------------------------------------------------------------

fn entry_form_mut(s: &mut State, which: u8) -> &mut EntryFormState {
    match which {
        0 => s.time.inline_add.as_mut().unwrap(),
        1 => s.time.inline_edit.as_mut().unwrap(),
        _ => s.time.modal_entry.as_mut().unwrap(),
    }
}

pub fn entry_form_view(state: &State, form: &EntryFormState, which: u8) -> El {
    let running = form.editing.as_ref().is_some_and(|e| e.ended_at.is_none());
    let data = state.model.data.as_ref();
    let effective_billable = form.billable.unwrap_or_else(|| {
        form.project
            .as_deref()
            .and_then(|slug| data?.projects.iter().find(|p| p.slug == slug))
            .map(|p| p.billable)
            .unwrap_or(false)
    });

    let mut box_el = col().w_full().gap(12.0);
    if form.editing.is_none() {
        let mut dur_btn = ghost("entry-mode-duration", messages::desktop_time_duration(), None, move |s: &mut State, _| {
            entry_form_mut(s, which).mode = EntryMode::Duration;
        });
        let mut int_btn = ghost("entry-mode-interval", messages::desktop_time_time_range(), None, move |s: &mut State, _| {
            entry_form_mut(s, which).mode = EntryMode::Interval;
        });
        if form.mode == EntryMode::Duration {
            dur_btn = lit(dur_btn);
        } else {
            int_btn = lit(int_btn);
        }
        box_el = box_el.child(row().gap(6.0).child(dur_btn).child(int_btn));
    }

    let time_row = match form.mode {
        EntryMode::Duration => row()
            .w_full()
            .gap(10.0)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .child(label(messages::desktop_time_date(), META, text_2()))
                    .child(
                        input(&form.day, "entry-form-day", messages::desktop_time_date(), messages::desktop_time_iso_date_placeholder())
                            .on_edit(move |s: &mut State| &mut entry_form_mut(s, which).day),
                    ),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .child(label(messages::desktop_time_duration(), META, text_2()))
                    .child(
                        input(&form.duration, "entry-form-duration", messages::desktop_time_duration(), messages::desktop_time_duration_example())
                            .on_edit(move |s: &mut State| &mut entry_form_mut(s, which).duration)
                            .on_submit(move |s: &mut State, tx| s.time_submit_entry_form(which, tx)),
                    ),
            ),
        EntryMode::Interval => {
            let mut r = row().w_full().gap(10.0).child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .child(label(messages::desktop_time_from(), META, text_2()))
                    .child(
                        input(&form.start, "entry-form-start", messages::desktop_time_from(), "JJJJ-MM-TTTHH:MM")
                            .on_edit(move |s: &mut State| &mut entry_form_mut(s, which).start),
                    ),
            );
            if !running {
                r = r.child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(label(messages::desktop_time_to(), META, text_2()))
                        .child(
                            input(&form.end, "entry-form-end", messages::desktop_time_to(), "JJJJ-MM-TTTHH:MM")
                                .on_edit(move |s: &mut State| &mut entry_form_mut(s, which).end)
                                .on_submit(move |s: &mut State, tx| {
                                    s.time_submit_entry_form(which, tx)
                                }),
                        ),
                );
            }
            r
        }
    };
    box_el = box_el.child(time_row);

    // Project selector pills
    let mut proj_row = row().w_full().flex_wrap().gap(5.0);
    let mut none_btn = ghost("entry-proj-none", messages::desktop_time_no_project(), None, move |s: &mut State, _| {
        let f = entry_form_mut(s, which);
        f.project = None;
        f.task.clear();
        f.billable = None;
    });
    if form.project.is_none() {
        none_btn = lit(none_btn);
    }
    proj_row = proj_row.child(none_btn);
    if let Some(data) = data {
        for p in &data.projects {
            let slug = p.slug.clone();
            let active = form.project.as_deref() == Some(slug.as_str());
            let mut btn = ghost(
                &format!("entry-proj-{slug}"),
                &p.name,
                None,
                move |s: &mut State, _| {
                    let f = entry_form_mut(s, which);
                    f.project = Some(slug.clone());
                    f.task.clear();
                    f.billable = None;
                },
            );
            if active {
                btn = lit(btn);
            }
            proj_row = proj_row.child(btn);
        }
    }
    box_el = box_el.child(
        col()
            .w_full()
            .gap(4.0)
            .child(label(messages::labels_field_project(), META, text_2()))
            .child(proj_row),
    );

    // Task selector
    let task_edit_fn: fn(&mut State) -> &mut TextEdit = match which {
        0 => |s: &mut State| &mut s.time.inline_add.as_mut().unwrap().task.query,
        1 => |s: &mut State| &mut s.time.inline_edit.as_mut().unwrap().task.query,
        _ => |s: &mut State| &mut s.time.modal_entry.as_mut().unwrap().task.query,
    };
    box_el = box_el.child(
        col()
            .w_full()
            .gap(4.0)
            .child(label(messages::desktop_time_task(), META, text_2()))
            .child(task_choice_widget(
                state,
                &form.task,
                "entry-task",
                messages::desktop_time_search_task(),
                form.project.as_deref(),
                task_edit_fn,
                move |s: &mut State, chosen, _| {
                    let f = entry_form_mut(s, which);
                    if let Some(c) = chosen {
                        if let Some(p) = c.project.clone() {
                            if f.project.as_deref() != Some(p.as_str()) {
                                f.project = Some(p);
                                f.billable = None;
                            }
                        }
                        f.task.value = Some(c);
                        f.task.query.clear();
                        f.task.hits.clear();
                    } else {
                        f.task.clear();
                    }
                },
            )),
    );

    // Description
    box_el = box_el.child(
        col()
            .w_full()
            .gap(4.0)
            .child(label(messages::errors_field_timeline_body(), META, text_2()))
            .child(
                input(&form.description, "entry-form-desc", messages::errors_field_timeline_body(), messages::desktop_time_description_prompt())
                    .max_len(crate::text_limits::TIME_DESCRIPTION)
                    .on_edit(move |s: &mut State| &mut entry_form_mut(s, which).description)
                    .on_submit(move |s: &mut State, tx| s.time_submit_entry_form(which, tx)),
            ),
    );

    if let Some(err) = &form.error {
        box_el = box_el.child(label(err, META, glut()).wrap().role("status"));
    }

    let submit_caption = if form.editing.is_some() {
        messages::settings_save()
    } else {
        messages::desktop_time_log_time()
    };
    let submit_fn: fn(&mut State, &mut Tx) = match which {
        0 => |s, tx| s.time_submit_entry_form(0, tx),
        1 => |s, tx| s.time_submit_entry_form(1, tx),
        _ => |s, tx| s.time_submit_entry_form(2, tx),
    };
    box_el = box_el.child(
        row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(checkbox(
                "entry-form-billable",
                messages::desktop_time_billable(),
                effective_billable,
                move |s: &mut State, _| {
                    entry_form_mut(s, which).billable = Some(!effective_billable);
                },
            ))
            .child(el().grow(1.0))
            .child(ghost("entry-form-cancel", messages::desktop_time_cancel(), None, move |s: &mut State, tx| {
                match which {
                    0 => s.time.inline_add = None,
                    1 => s.time.inline_edit = None,
                    _ => s.time.modal_entry = None,
                }
                tx.blur();
            }))
            .child(
                primary(state, "entry-form-submit", submit_caption, 140.0, submit_fn)
                    .disabled(state.pending.is_some()),
            ),
    );
    box_el
}

// ---------------------------------------------------------------------------
// EntryLine (`EntryLine` in `Day.tsx`) — used in Day, Calendar, Drill, Finding
// ---------------------------------------------------------------------------

struct EntryAction {
    key: &'static str,
    title: &'static str,
    icon: Option<&'static Icon>,
    enabled: bool,
    run: Box<dyn Fn(&mut State, &mut Tx)>,
}

fn entry_actions(
    state: &State,
    entry: &TimeEntry,
    editable: bool,
    inline_editable: bool,
) -> Vec<EntryAction> {
    let pin_key = format!(
        "{}:{}:{}",
        entry
            .task
            .as_ref()
            .map(|t| t.num.to_string())
            .unwrap_or_default(),
        entry
            .project
            .as_ref()
            .map(|p| p.slug.as_str())
            .unwrap_or(""),
        entry.description.trim()
    );
    let pinned = state.time_is_pinned(&pin_key);
    let pin_cap = ZeitCapsule {
        key: pin_key,
        favourite_id: None,
        entry_id: Some(entry.id.clone()),
        task: entry.task.as_ref().map(|t| t.num),
        project: entry.project.as_ref().map(|p| p.slug.clone()),
        description: entry.description.clone(),
        label: entry_label(entry).to_string(),
        project_name: entry.project.as_ref().map(|p| p.name.clone()),
        client_name: entry.client.as_ref().map(|c| c.name.clone()),
        pinned,
    };
    let finished = entry.ended_at.is_some();
    let cont = entry.id.clone();
    let edit = entry.clone();
    let split = entry.clone();
    let copy = entry.clone();
    let del = entry.id.clone();
    vec![
        EntryAction {
            key: "continue",
            title: messages::desktop_time_resume(),
            icon: Some(&icons::PLAY),
            enabled: finished,
            run: Box::new(move |s, tx| {
                s.time.entry_menu = None;
                s.time_continue_entry(cont.clone(), tx);
            }),
        },
        EntryAction {
            key: "pin",
            title: if pinned { messages::desktop_time_unpin() } else { messages::desktop_time_pin() },
            icon: None,
            enabled: true,
            run: Box::new(move |s, tx| {
                s.time.entry_menu = None;
                s.time_toggle_pin(pin_cap.clone(), tx);
            }),
        },
        EntryAction {
            key: "btn-edit",
            title: messages::desktop_time_edit(),
            icon: None,
            enabled: editable,
            run: Box::new(move |s, tx| {
                if inline_editable {
                    s.time_open_inline_edit(edit.clone(), tx)
                } else {
                    s.time_open_modal_edit(edit.clone(), tx)
                }
            }),
        },
        EntryAction {
            key: "split",
            title: messages::desktop_time_split(),
            icon: None,
            enabled: editable && finished,
            run: Box::new(move |s, tx| s.time_open_split(split.clone(), tx)),
        },
        EntryAction {
            key: "copy",
            title: messages::desktop_time_copy_to_another_day(),
            icon: Some(&icons::COPY),
            enabled: finished,
            run: Box::new(move |s, tx| s.time_open_copy_day(copy.clone(), tx)),
        },
        EntryAction {
            key: "delete",
            title: messages::desktop_time_delete(),
            icon: Some(&icons::TRASH),
            enabled: editable,
            run: Box::new(move |s, tx| s.time_delete_entry(del.clone(), tx)),
        },
    ]
}

pub fn entry_line(
    state: &State,
    entry: &TimeEntry,
    findings: &[&Finding],
    lock_reason: Option<String>,
    can_edit: bool,
    inline_editable: bool,
) -> El {
    entry_line_on_day(state, entry, None, findings, lock_reason, can_edit, inline_editable)
}

/// An entry row; with `clip`, times and duration show only the part on that day,
/// while edits still get the whole entry.
pub fn entry_line_on_day(
    state: &State,
    entry: &TimeEntry,
    clip: Option<&crate::api::time::DayClip>,
    findings: &[&Finding],
    lock_reason: Option<String>,
    can_edit: bool,
    inline_editable: bool,
) -> El {
    let zone = state.time_zone();
    if inline_editable
        && state
            .time
            .inline_edit
            .as_ref()
            .and_then(|f| f.editing.as_ref())
            .is_some_and(|e| e.id == entry.id)
    {
        return col()
            .key(format!("entry-{}", entry.id))
            .w_full()
            .py(10.0)
            .child(entry_form_view(state, state.time.inline_edit.as_ref().unwrap(), 1));
    }

    let editable = can_edit && lock_reason.is_none();
    let label_text = entry_label(entry).to_string();
    let project_name = entry
        .project
        .as_ref()
        .map(|p| p.name.as_str())
        .unwrap_or(messages::desktop_time_no_project());
    let data = state.model.data.as_ref();
    let proj_hue = entry
        .project
        .as_ref()
        .and_then(|ep| data?.projects.iter().find(|p| p.slug == ep.slug))
        .map(|p| project_hue(data, p))
        .unwrap_or_else(silber);

    let title_el = if editable {
        let e_clone = entry.clone();
        row()
            .key(format!("entry-edit-{}", entry.id))
            .role("button")
            .label(&label_text)
            .help(messages::desktop_time_edit_entry())
            .focusable(true)
            .press_on_return()
            .min_w(0.0)
            .on_press_tx(move |s: &mut State, tx| {
                if inline_editable {
                    s.time_open_inline_edit(e_clone.clone(), tx);
                } else {
                    s.time_open_modal_edit(e_clone.clone(), tx);
                }
            })
            .child(label(&label_text, TITLE, text_1()).truncate().min_w(0.0))
    } else {
        label(&label_text, TITLE, text_1()).truncate().min_w(0.0)
    };

    let mut meta = row().w_full().flex_wrap().gap(8.0).center_y();
    if label_text != project_name {
        meta = meta.child(
            row()
                .gap(5.0)
                .center_y()
                .child(bead(proj_hue, 6.0))
                .child(label(project_name, META, text_2())),
        );
    }
    if let Some(task) = &entry.task {
        let num = task.num;
        meta = meta.child(
            row()
                .key(format!("entry-task-{}-{num}", entry.id))
                .role("button")
                .label(format!("Z-{num}"))
                .focusable(true)
                .press_on_return()
                .on_press_tx(move |s: &mut State, tx| s.open_task(num, tx))
                .child(label(format!("Z-{num}"), MONO, strom())),
        );
    }
    let (shown_start, shown_end) = match clip {
        Some(c) => (c.start.as_str(), c.end.as_deref()),
        None => (entry.started_at.as_str(), entry.ended_at.as_deref()),
    };
    let range_str = format!(
        "{}–{}",
        clock_time(shown_start, zone),
        shown_end
            .map(|e| clock_time(e, zone))
            .unwrap_or_else(|| messages::desktop_time_running_lower().into()),
    );
    meta = meta.child(label(range_str, MONO, text_2()));
    if clip.is_some_and(|c| c.started_before) {
        let since_day = local_date(&entry.started_at, zone);
        let since = if clip.is_some_and(|c| plus_days(&since_day, 1) == local_date(&c.start, zone)) {
            "gestern".to_string()
        } else {
            weekday_name_accusative(&since_day).to_string()
        };
        meta = meta.child(label(
            messages::desktop_time_entry_since(since, clock_time(&entry.started_at, zone)),
            META,
            text_3(),
        ));
    }
    if entry.billable {
        meta = meta.child(label(messages::desktop_time_billable(), META, text_3()));
    }

    let dur_text = match clip {
        Some(c) if c.end.is_some() => format_duration(c.seconds, false),
        None if entry.ended_at.is_some() => format_duration(entry.seconds, false),
        _ => messages::desktop_time_running().into(),
    };
    let menu_open = state.time.entry_menu.as_deref() == Some(entry.id.as_str());
    let menu_id = entry.id.clone();
    let is_selected = state.time.selected_ids.contains(&entry.id);
    let is_focused = state.time.focused_row.as_deref() == Some(entry.id.as_str());
    let show_check = state.time.select_mode || !state.time.selected_ids.is_empty();
    let sel_id = entry.id.clone();

    let mut head_row = row().w_full().gap(12.0).items_start();
    if show_check && editable {
        head_row = head_row.child(checkbox(
            &format!("entry-sel-{}", entry.id),
            "",
            is_selected,
            move |s: &mut State, _| s.time_toggle_bulk_select(sel_id.clone()),
        ));
    }
    head_row = head_row
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(title_el)
                .child(meta),
        )
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(label(dur_text, MONO, text_1()))
                .child(round(
                    &format!("entry-menu-{}", entry.id),
                    messages::desktop_time_entry_actions(),
                    &icons::MORE,
                    move |s: &mut State, _| {
                        if s.time.entry_menu.as_deref() == Some(menu_id.as_str()) {
                            s.time.entry_menu = None;
                        } else {
                            s.time.entry_menu = Some(menu_id.clone());
                        }
                    },
                )),
        );

    let mut item = col()
        .key(format!("entry-{}", entry.id))
        .w_full()
        .py(10.0)
        .px(if is_focused || is_selected { 8.0 } else { 0.0 })
        .radius(if is_focused || is_selected { 12.0 } else { 0.0 })
        .gap(6.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], line())
        .child(head_row);
    if is_selected {
        item = item.fill(strom().alpha(0.09));
    } else if is_focused {
        item = item.fill(fill_1());
    }

    let menu_entry = entry.clone();
    item = super::context::with_menu(item, move |s| {
        entry_actions(s, &menu_entry, editable, inline_editable)
            .into_iter().filter(|action| action.enabled)
            .map(|action| super::context::Item::new(action.title, move |s, tx| (action.run)(s,tx)))
            .collect()
    });
    if menu_open {
        let mut actions = row().w_full().flex_wrap().gap(6.0).pt(2.0);
        for action in entry_actions(state, entry, editable, inline_editable) {
            actions = actions.child(ghost(&format!("entry-{}-{}", action.key, entry.id),
                action.title, action.icon, action.run).disabled(!action.enabled));
        }
        item = item.child(actions);
    }

    let warnings: Vec<&&Finding> = findings
        .iter()
        .filter(|f| f.severity != "info" || f.kind == "agent_written")
        .take(3)
        .collect();
    if lock_reason.is_some() || !warnings.is_empty() {
        let mut notes = row().w_full().flex_wrap().gap(10.0);
        if let Some(reason) = lock_reason {
            notes = notes.child(label(reason, META, text_3()));
        }
        for w in warnings {
            let color = if w.kind == "agent_written" {
                text_3()
            } else {
                bernstein()
            };
            notes = notes.child(label(finding_text(w), META, color));
        }
        item = item.child(notes);
    }

    item
}

// ---------------------------------------------------------------------------
// Main `Screen::Zeit` view & Day tab (`Day.tsx`, `zeit.tsx`)
// ---------------------------------------------------------------------------

pub fn view(state: &State, look: Look) -> El {
    let owner = state.time_is_owner();
    let actions = Some(row().gap(8.0).center_y().child(round(
        "zeit-settings-btn",
        messages::desktop_time_time_settings(),
        &icons::SETTINGS,
        State::time_open_settings,
    )));

    let mut tabs = row().key("zeit-tabs").role("tablist").gap(6.0).pb(12.0).flex_wrap();
    for tab in Tab::visible(owner) {
        let active = state.time.tab == tab;
        let mut btn = ghost(
            &format!("zeit-tab-{}", tab.key()),
            tab.label(),
            None,
            move |s: &mut State, _| s.time_set_tab(tab),
        )
        .role("tab")
        .a11y_selected(active);
        if active {
            btn = lit(btn);
        }
        tabs = tabs.child(btn);
    }

    let (max_w, body) = match state.time.tab {
        Tab::MeineZeit => {
            let w = if state.time.layout == ZeitLayout::Liste {
                760.0
            } else {
                1120.0
            };
            (w, meine_zeit_view(state))
        }
        Tab::Team => (1080.0, super::time_admin::team_view(state)),
        Tab::Abrechnung => (1080.0, super::time_admin::billing_view(state)),
        Tab::Auswertung => (1120.0, super::time_admin::report_view(state)),
    };

    let _ = look;
    // One page width for every tab, so the title and the tab row never move when
    // switching; only the content below takes its own width, under the same left edge.
    super::pages::page(
        "zeit-page",
        ZEIT_PAGE_W,
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(header(messages::nav_time(), None, actions))
            .child(tabs)
            .child(
                super::pages::scroller("zeit-scroll")
                    .on_layout(|s: &mut State, rect| s.time.page_viewport = rect)
                    .gap(14.0)
                    .child(col().key("zeit-body").w_full().max_w(max_w).gap(14.0).child(body)),
            ),
    )
}

/// The Zeit page's width: the widest tab's. The header sits at the same place on all tabs.
const ZEIT_PAGE_W: f32 = 1120.0;

fn meine_zeit_view(state: &State) -> El {
    let mut content = col().w_full().gap(14.0);

    // 1. Running card (when a timer runs) OR Die Zeile + Zuletzt
    if let Some(running) = &state.time.timer {
        content = content.child(running_card(state, running));
        if state.time.line_open_while_running {
            content = content.child(die_zeile_block(state));
        }
    } else {
        content = content.child(die_zeile_block(state));
    }

    // 2. Hand-in tile above Die Woche
    if let Some(tile_el) = hand_in_tile(state) {
        content = content.child(tile_el);
    }

    // 3. Die Woche (KW strip + 7 day cells + Liste · Raster · Kalender switch)
    content = content.child(week_strip_card(state));

    // 4. Active layout below Die Woche
    match state.time.layout {
        ZeitLayout::Liste => {
            content = content.child(der_tag_section(state));
            if !state.time.selected_ids.is_empty() {
                content = content.child(bulk_float_bar(state));
            }
        }
        ZeitLayout::Raster => {
            content = content.child(super::time_grid::week_view(state));
        }
        ZeitLayout::Kalender => {
            content = content.child(super::time_grid::calendar_view(state));
        }
    }

    content
}

fn running_card(state: &State, entry: &TimeEntry) -> El {
    let secs = state.time_elapsed_seconds();
    let too_long = state.time_is_too_long();
    let digits = format_duration(secs, true);
    let title = entry_label(entry).to_string();
    let project_name = entry.project.as_ref().map(|p| p.name.clone());
    let hue = entry
        .project
        .as_ref()
        .and_then(|ep| {
            state
                .model
                .data
                .as_ref()?
                .projects
                .iter()
                .find(|p| p.slug == ep.slug)
                .map(|p| project_hue(state.model.data.as_ref(), p))
        })
        .unwrap_or_else(strom);

    let mut card = tile(
        col()
            .key("zeit-running-card")
            .w_full()
            .padding(16.0)
            .gap(10.0)
            .radius(18.0),
    )
    .border(
        1.0,
        if too_long {
            glut().alpha(0.5)
        } else {
            strom().alpha(0.35)
        },
    )
    .child(
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(bead(if too_long { glut() } else { hue }, 9.0))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(label(title, TITLE, text_1()).truncate())
                    .children(project_name.map(|p| label(p, META, text_2()).truncate())),
            )
            .child(label(digits, TITLE, strom()))
            .child(ghost(
                "zeit-running-switch",
                messages::desktop_time_switch(),
                None,
                |s: &mut State, tx| {
                    s.time.line_open_while_running = !s.time.line_open_while_running;
                    if s.time.line_open_while_running {
                        tx.focus("zeit-line", true);
                    }
                },
            ))
            .child(
                primary(
                    state,
                    "zeit-running-stop",
                    if too_long { messages::desktop_time_review() } else { messages::desktop_time_stop() },
                    110.0,
                    if too_long {
                        State::time_open_too_long
                    } else {
                        State::time_stop_timer
                    },
                )
                .disabled(state.pending.is_some()),
            ),
    );
    if too_long {
        card = card.child(label(runaway_line(state, entry), META, glut()).wrap());
    }
    card
}

fn die_zeile_block(state: &State) -> El {
    let raw = state.time.line.text.trim();
    let parsed = state.time_parse_line(raw);
    let capsules = state.time_recent_capsules();
    let recent_projects = state.time_recent_projects();
    let switching = state.time.timer.is_some();

    let mut box_el = tile(
        col()
            .key("zeit-die-zeile")
            .w_full()
            .padding(16.0)
            .gap(10.0)
            .radius(18.0),
    )
    .child(
        input(
            &state.time.line,
            "zeit-line",
            messages::desktop_time_work_prompt(),
            &if switching {
                messages::desktop_time_switch_examples().to_string()
            } else if let Some((since, _)) = state.time_idle_since() {
                messages::desktop_time_timer_idle_prompt(since)
            } else {
                messages::desktop_time_work_prompt_examples().to_string()
            },
        )
        .w_full()
        .on_edit(|s: &mut State| {
            s.time.recent_selected = None;
            &mut s.time.line
        })
        .on_submit(|s: &mut State, tx| s.time_submit_line(false, tx)),
    );

    // The parse and rows follow the active line; while Shift+T is open they belong to it.
    if !raw.is_empty() && state.time.quick_start.is_none() {
        box_el = box_el.children(line_preview_and_rows(state, parsed.as_ref(), "zeit"));
    }
    if raw.is_empty() {
        // Before typing: Zuletzt (pinned first + recents, keys 1-6)
        if !capsules.is_empty() {
            let mut cap_row = row().key("zeit-zuletzt").w_full().flex_wrap().gap(6.0);
            for (idx, cap) in capsules.into_iter().enumerate() {
                let active = state.time.recent_selected == Some(idx);
                let start_cap = cap.clone();
                let pin_cap = cap.clone();
                let title = match &cap.client_name {
                    Some(c) => format!("{} · {c}", cap.label),
                    None => cap.label.clone(),
                };
                let mut pill = row()
                    .key(format!("zeit-cap-{idx}"))
                    .h(28.0)
                    .pl(8.0)
                    .pr(6.0)
                    .gap(6.0)
                    .center_y()
                    .radius(999.0)
                    .fill(if active { strom().alpha(0.16) } else { fill_1() })
                    .border(1.0, if active { strom().alpha(0.45) } else { line() })
                    .child(label(format!("{}", idx + 1), KEY, text_3()))
                    .children(cap.pinned.then(|| icon(&icons::PIN, 11.0, strom())))
                    .child(
                        row()
                            .role("button")
                            .label(&cap.label)
                            .focusable(true)
                            .press_on_return()
                            .gap(6.0)
                            .center_y()
                            .on_press_tx(move |s: &mut State, tx| s.time_start_capsule(&start_cap, tx))
                            .child(label(title, META, text_1()).truncate().max_w(210.0)),
                    )
                    .child(
                        row()
                            .key(format!("zeit-cap-pin-{idx}"))
                            .role("button")
                            .label(if cap.pinned { messages::desktop_time_unpin() } else { messages::desktop_time_pin() })
                            .help(if cap.pinned { messages::desktop_time_unpin_recent() } else { messages::desktop_time_pin_recent() })
                            .px(4.0)
                            .radius(999.0)
                            .hover_fill(fill_2())
                            .on_press_tx(move |s: &mut State, tx| s.time_toggle_pin(pin_cap.clone(), tx))
                            .child(if cap.pinned {
                                icon(&icons::CLOSE, 10.0, text_3())
                            } else {
                                icon(&icons::PIN, 10.0, text_3())
                            }),
                    );
                if active {
                    pill = lit(pill);
                }
                cap_row = cap_row.child(pill);
            }
            box_el = box_el.child(cap_row);
        }

        // Recently used projects with client projects recognisable by client name
        if !recent_projects.is_empty() {
            let mut proj_row = row().key("zeit-recent-projects").w_full().flex_wrap().gap(6.0);
            for (slug, name, client_name) in recent_projects {
                let caption = match &client_name {
                    Some(c) => format!("{name} · {c}"),
                    None => name.clone(),
                };
                let s_click = slug.clone();
                proj_row = proj_row.child(
                    row()
                        .key(format!("zeit-proj-cap-{slug}"))
                        .role("button")
                        .label(&caption)
                        .focusable(true)
                        .press_on_return()
                        .h(26.0)
                        .px(10.0)
                        .gap(6.0)
                        .center_y()
                        .radius(999.0)
                        .fill(fill_1())
                        .border(1.0, line())
                        .hover_fill(fill_2())
                        .on_press_tx(move |s: &mut State, tx| s.time_start_project(s_click.clone(), tx))
                        .child(bead(
                            if client_name.is_some() { strom() } else { text_3() },
                            5.0,
                        ))
                        .child(label(caption, KEY, text_2()).truncate().max_w(240.0)),
                );
            }
            box_el = box_el.child(proj_row);
        }
    }

    box_el
}

/// Under the line while typing: what Enter does (the server's reading once it
/// is here, the instant local reading until then) and up to five rows that
/// match tasks, projects and clients by plain words.
fn line_preview_and_rows(
    state: &State,
    local: Option<&crate::api::time::ParsedZeitLine>,
    prefix: &str,
) -> Vec<El> {
    let mut out = Vec::new();
    let server = state.time_current_parse();
    let summary = server
        .map(|p| (p.summary.clone(), p.action.is_some()))
        .or_else(|| local.map(|p| (p.summary.clone(), true)));
    let rows = state.time_line_rows();
    let highlighted = state.time.match_selected;
    // Enter waits for the server's reading of this text for this day, and a write
    // without a reply is unknown until the reload; say so instead of the preview.
    let status = if state.time.write_unknown.is_some() {
        Some(messages::desktop_time_checking_saved().to_string())
    } else if state.time.line_waiting.is_some() || state.time.line_sent.is_some() {
        Some(messages::desktop_time_saving().to_string())
    } else {
        None
    };
    if let Some(text) = status {
        out.push(
            row()
                .key(format!("{prefix}-line-status"))
                .w_full()
                .gap(8.0)
                .center_y()
                .role("status")
                .child(bead(bernstein(), 6.0))
                .child(label(text, META, text_2()).grow(1.0).truncate()),
        );
    } else if let Some((text, ready)) = summary {
        out.push(
            row()
                .key(format!("{prefix}-line-preview"))
                .w_full()
                .gap(8.0)
                .center_y()
                .child(bead(if ready { strom() } else { bernstein() }, 6.0))
                .child(
                    label(text, META, if ready { text_2() } else { bernstein() })
                        .grow(1.0)
                        .truncate(),
                )
                .children((ready && highlighted.is_none()).then(|| keycap("↵"))),
        );
    }
    if rows.is_empty() {
        return out;
    }
    let mut list = col().key(format!("{prefix}-line-matches")).w_full().gap(2.0);
    for (idx, line_row) in rows.into_iter().enumerate() {
        let (title, detail, kind) = match &line_row {
            LineRow::Choice { kind, label: l, detail, .. } => (
                l.clone(),
                detail.clone(),
                match kind.as_str() {
                    "project" => messages::labels_field_project(),
                    "task" => messages::desktop_time_task(),
                    _ => messages::desktop_time_recent(),
                },
            ),
            LineRow::Local(LineMatch::Project { name, client_name, .. }) => {
                (name.clone(), client_name.clone().unwrap_or_default(), messages::labels_field_project())
            }
            LineRow::Local(LineMatch::Task { num, title, project_name, client_name, .. }) => (
                title.clone(),
                [Some(format!("Z-{num}")), project_name.clone(), client_name.clone()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · "),
                messages::desktop_time_task(),
            ),
        };
        let active = highlighted == Some(idx);
        let pick = line_row.clone();
        let mut item = row()
            .key(format!("{prefix}-match-{idx}"))
            .role("button")
            .label(&title)
            .a11y_selected(active)
            .focusable(true)
            .press_on_return()
            .w_full()
            .px(10.0)
            .py(6.0)
            .gap(8.0)
            .center_y()
            .radius(10.0)
            .hover_fill(fill_1())
            .on_press_tx(move |s: &mut State, tx| s.time_start_line_row(pick.clone(), tx))
            .child(icon(&icons::PLAY, 12.0, if active { strom() } else { text_3() }))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(label(title, META, text_1()).truncate())
                    .children((!detail.is_empty()).then(|| label(detail, KEY, text_3()).truncate())),
            )
            .child(label(kind, KEY, text_3()))
            .children(active.then(|| keycap("↵")));
        if active {
            item = item.fill(strom().alpha(0.12));
        }
        list = list.child(item);
    }
    out.push(list.into());
    out
}

fn hand_in_tile(state: &State) -> Option<El> {
    // As on the web (`HandIn` in time/Mine.tsx): the last open week with time offers
    // itself; one click hands it in. Never gated by a target; empty workdays are one
    // quiet line.
    let week = state.time_hand_in_week();
    let sheet = state.time_hand_in_sheet()?;
    if !(sheet.state == "open" || sheet.state == "rejected") || sheet.total_seconds == 0 {
        return None;
    }
    if week >= monday(&state.time_today()) {
        return None;
    }
    let today = state.time_today();
    let empty: Vec<String> = sheet
        .days
        .iter()
        .enumerate()
        .filter(|(i, day)| {
            sheet.capacity_seconds.get(*i).copied().unwrap_or(0) > 0
                && sheet.day_totals.get(*i).copied().unwrap_or(0) == 0
                && **day < today
        })
        .map(|(_, day)| day.clone())
        .collect();
    let label_text = messages::desktop_time_week_number(week_number(&week));
    let mut text_row = row()
        .grow(1.0)
        .min_w(0.0)
        .gap(0.0)
        .center_y()
        .child(label(label_text, STRONG, text_1()))
        .child(label(messages::desktop_time_hours_suffix(format_duration(sheet.total_seconds, false)), MONO, text_2()));
    if let Some(first) = empty.first().cloned() {
        let caption = if empty.len() == 1 {
            messages::desktop_time_weekday_empty(weekday_name_accusative(&first))
        } else {
            messages::desktop_time_empty_days(empty.len() as i64)
        };
        let show_week = week.clone();
        text_row = text_row.child(
            ghost("zeit-hand-in-empty", &caption, None, move |s: &mut State, tx| {
                s.time_set_week(show_week.clone());
                s.time_select_day(first.clone());
                s.time.layout = ZeitLayout::Liste;
                tx.focus("zeit-line", true);
            })
            .ml(8.0),
        );
    }
    Some(
        tile(
            row()
                .key("zeit-hand-in")
                .role("group")
                .label(messages::desktop_time_submit_week())
                .w_full()
                .flex_wrap()
                .px(16.0)
                .py(12.0)
                .gap(10.0)
                .center_y()
                .radius(16.0),
        )
        .child(text_row)
        .child(
            primary(state, "zeit-submit-week", messages::desktop_time_submit_week(), 156.0, State::time_hand_in)
                .disabled(state.pending.is_some()),
        ),
    )
}

fn week_strip_card(state: &State) -> El {
    let week = &state.time.week;
    let today = state.time_today();
    let kw = iso_week_number(week);
    let w_back = plus_days(week, -7);
    let w_next = plus_days(week, 7);
    let grid = state.time.day_week.as_ref().and_then(|r| r.as_ref().ok());
    let total_secs = grid.map(|g| g.total_seconds).unwrap_or(0);
    // Targets only for a person who set target hours (`time.week.target`, null by default).
    let target_secs: Option<i64> = match grid {
        Some(g) => g.target.as_ref().map(|t| t.iter().sum()),
        None => state.time_has_personal_target().then_some(0),
    };
    let has_target = target_secs.is_some();
    let cap_secs: i64 = target_secs.unwrap_or(0);

    // Balance from `time.balance` when target hours are set
    let person_bal = state
        .time
        .balance
        .as_ref()
        .and_then(|b| b.people.first());
    let saldo_opt = has_target.then(|| {
        let saldo = person_bal
            .filter(|p| p.target != Some(false))
            .map(|p| p.balance_seconds)
            .unwrap_or(total_secs - cap_secs);
        let text = if saldo >= 0 {
            messages::desktop_time_balance_positive(format_duration(saldo, false))
        } else {
            messages::desktop_time_balance_negative(format_duration(-saldo, false))
        };
        (text, saldo >= 0)
    });

    let nav = period_nav(
        &messages::desktop_time_week_number(kw),
        move |s: &mut State, _| s.time_set_week(w_back.clone()),
        move |s: &mut State, _| s.time_set_week(w_next.clone()),
        (week != &monday(&today) || state.time.selected_day != today).then_some((
            messages::nav_today(),
            (|s: &mut State, _| {
                let t = s.time_today();
                s.time_select_day(t);
            }) as fn(&mut State, &mut Tx),
        )),
    );

    // Segmented layout switch: Liste · Raster · Kalender
    let mut seg = row()
        .key("zeit-layout-switch")
        .gap(2.0)
        .padding(3.0)
        .radius(12.0)
        .fill(fill_1())
        .border(1.0, line());
    for l in ZeitLayout::ALL {
        let active = state.time.layout == l;
        let mut btn = row()
            .key(format!("zeit-layout-{}", l.key()))
            .role("tab")
            .label(l.label())
            .a11y_selected(active)
            .focusable(true)
            .press_on_return()
            .h(26.0)
            .px(10.0)
            .center_y()
            .radius(9.0)
            .on_press_tx(move |s: &mut State, _| s.time_set_layout(l))
            .child(label(l.label(), META, if active { text_1() } else { text_2() }));
        if active {
            btn = lit(btn.fill(fill_2()));
        }
        seg = seg.child(btn);
    }

    let totals_label = if has_target && cap_secs > 0 {
        messages::desktop_time_budget_used(format_duration(cap_secs, false), format_duration(total_secs, false))
    } else {
        messages::desktop_time_hours(format_duration(total_secs, false))
    };

    let header_row = row()
        .w_full()
        .flex_wrap()
        .gap(10.0)
        .center_y()
        .child(nav)
        .child(el().grow(1.0))
        .child(label(totals_label, MONO, text_1()))
        .children(saldo_opt.map(|(text, pos)| {
            label(text, MONO, if pos { strom() } else { text_2() })
        }))
        .child(ghost(
            "zeit-absence-toggle",
            messages::desktop_time_absence(),
            None,
            |s: &mut State, _| s.time_toggle_absence_panel(),
        ))
        .child(seg);

    // Seven day cells (Mo–So): plain sums by default; holiday/absence names; target bar ONLY if target set
    let mut cells = row().key("zeit-week-cells").w_full().gap(6.0);
    for idx in 0..7usize {
        let day = plus_days(week, idx as i64);
        let logged = grid
            .and_then(|g| g.day_totals.get(idx).copied())
            .unwrap_or(0);
        let cap = grid
            .and_then(|g| g.target.as_ref())
            .and_then(|t| t.get(idx).copied())
            .unwrap_or(0);
        let holiday = state.time.holidays.iter().find(|h| h.date == day);
        let absence = state
            .time
            .absences
            .iter()
            .find(|a| day >= a.from_date && day <= a.to_date);
        let is_selected = state.time.selected_day == day;
        let is_today = day == today;
        let is_missing_past =
            has_target && cap > 0 && logged == 0 && holiday.is_none() && absence.is_none() && day < today;
        let day_num = day.get(8..10).unwrap_or("").trim_start_matches('0');
        let click_day = day.clone();

        let mut cell = col()
            .key(format!("week-day-cell-{idx}"))
            .role("button")
            .label(messages::desktop_time_weekday_cell(day_num, short_weekday(idx)))
            .focusable(true)
            .press_on_return()
            .grow(1.0)
            .min_w(0.0)
            .px(8.0)
            .py(8.0)
            .gap(5.0)
            .radius(12.0)
            .fill(if is_selected {
                strom().alpha(0.14)
            } else {
                fill_1()
            })
            .border(
                1.0,
                if is_selected {
                    strom().alpha(0.5)
                } else if is_missing_past {
                    glut().alpha(0.45)
                } else {
                    line()
                },
            )
            .hover_fill(fill_2())
            .on_press_tx(move |s: &mut State, _| s.time_select_day(click_day.clone()))
            .child(
                row()
                    .w_full()
                    .gap(4.0)
                    .center_y()
                    .child(label(
                        format!("{} {day_num}", short_weekday(idx)),
                        EYEBROW,
                        if is_today { strom() } else { text_2() },
                    ))
                    .child(el().grow(1.0))
                    .children(is_missing_past.then(|| bead(glut(), 6.0))),
            );
        if let Some(h) = holiday {
            cell = cell.child(label(h.display_name(crate::i18n::lang()), KEY, text_3()).wrap().min_w(0.0));
        } else if let Some(a) = absence {
            cell = cell.child(label(absence_kind_label(&a.kind), KEY, strom()).truncate());
        } else if has_target && cap > 0 {
            cell = cell.child(capacity_bar(logged, cap));
        }
        cell = cell.child(label(
            if logged > 0 {
                format_duration(logged, false)
            } else {
                "–".into()
            },
            MONO,
            if logged > 0 { text_1() } else { text_3() },
        ));
        if is_selected {
            cell = lit(cell);
        }
        cells = cells.child(cell);
    }

    let mut card = tile(
        col()
            .key("zeit-week-strip")
            .w_full()
            .padding(16.0)
            .gap(12.0)
            .radius(18.0),
    )
    .child(header_row)
    .child(cells);

    if state.time.absence_open {
        card = card.child(absence_inline_panel(state));
    }

    card
}

fn absence_inline_panel(state: &State) -> El {
    let mut kinds = row().gap(4.0).flex_wrap();
    for (k, lbl) in [("vacation", messages::desktop_time_holiday()), ("sick", messages::desktop_time_sick()), ("other", messages::desktop_time_other())] {
        let active = state.time.absence_kind == k;
        let key_str = k.to_string();
        let mut btn = ghost(&format!("abs-kind-{k}"), lbl, None, move |s: &mut State, _| {
            s.time.absence_kind = key_str.clone();
        });
        if active {
            btn = lit(btn);
        }
        kinds = kinds.child(btn);
    }

    let mut panel = col()
        .key("zeit-absence-panel")
        .w_full()
        .pt(10.0)
        .gap(8.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], line())
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gap(8.0)
                .center_y()
                .child(label(messages::desktop_time_add_absence(), META_STRONG, text_1()))
                .child(kinds),
        )
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gap(8.0)
                .center_y()
                .child(
                    input(&state.time.absence_from, "abs-from", messages::desktop_time_from(), messages::desktop_time_iso_date_placeholder())
                        .w(128.0)
                        .on_edit(|s: &mut State| &mut s.time.absence_from),
                )
                .child(
                    input(&state.time.absence_to, "abs-to", messages::desktop_time_to(), messages::desktop_time_iso_date_placeholder())
                        .w(128.0)
                        .on_edit(|s: &mut State| &mut s.time.absence_to),
                )
                .child(checkbox(
                    "abs-half",
                    messages::desktop_time_half_day(),
                    state.time.absence_half_day,
                    |s: &mut State, _| s.time.absence_half_day = !s.time.absence_half_day,
                ))
                .child(
                    input(&state.time.absence_note, "abs-note", messages::desktop_time_note(), messages::desktop_time_note_optional())
                        .grow(1.0)
                        .min_w(120.0)
                        .on_edit(|s: &mut State| &mut s.time.absence_note)
                        .on_submit(State::time_submit_absence),
                )
                .child(primary(
                    state,
                    "abs-save",
                    messages::desktop_time_log_absence(),
                    112.0,
                    State::time_submit_absence,
                )),
        );
    if let Some(err) = &state.time.absence_error {
        panel = panel.child(label(err, META, glut()).wrap());
    }
    if !state.time.absences.is_empty() {
        for abs in &state.time.absences {
            let del_id = abs.id.clone();
            let range = if abs.from_date == abs.to_date {
                day_label(&abs.from_date, false)
            } else {
                format!(
                    "{} – {}",
                    day_label(&abs.from_date, false),
                    day_label(&abs.to_date, false)
                )
            };
            panel = panel.child(
                row()
                    .key(format!("abs-row-{}", abs.id))
                    .w_full()
                    .py(4.0)
                    .gap(8.0)
                    .center_y()
                    .child(label(absence_kind_label(&abs.kind), META_STRONG, strom()))
                    .child(label(range, META, text_1()))
                    .children(abs.note.as_deref().map(|n| label(n, KEY, text_3()).truncate()))
                    .child(el().grow(1.0))
                    .child(ghost(
                        &format!("abs-del-{}", abs.id),
                        messages::desktop_time_remove(),
                        None,
                        move |s: &mut State, tx| s.time_delete_absence(del_id.clone(), tx),
                    )),
            );
        }
    }
    panel
}

fn der_tag_section(state: &State) -> El {
    let zone = state.time_zone();
    let today = state.time_today();
    let selected_day = &state.time.selected_day;
    let heading = day_heading_label(selected_day, &today);

    match &state.time.day_entries {
        None => time_section(Some(&heading), None, quiet(messages::desktop_time_loading())),
        Some(Err(err)) => time_section(
            Some(&heading),
            None,
            label(err.one_line(), META, glut()).wrap().role("status"),
        ),
        Some(Ok(page)) => {
            let audit = state.time.day_audit.as_ref().and_then(|r| r.as_ref().ok());
            let grid = state.time.day_week.as_ref().and_then(|r| r.as_ref().ok());
            let approved_weeks: Vec<String> = grid
                .filter(|g| g.state == "approved")
                .map(|_| vec![state.time.week.clone()])
                .unwrap_or_default();

            let _ = page;
            // Every entry that touches the day, clipped to it (as the web's day list).
            let rows = state.time_day_rows();
            let day_secs: i64 = rows.iter().map(|(_, clip)| clip.seconds).sum();

            // Only what fits (`time_fitting_suggestions`): never over tracked time.
            let day_suggestions: Vec<DaySuggestion> = state.time_fitting_suggestions();
            let right = row()
                .gap(10.0)
                .center_y()
                .children((day_suggestions.len() > 1).then(|| {
                    ghost(
                        "zeit-accept-all-suggestions",
                        &messages::desktop_time_accept_all_suggestions(day_suggestions.len()),
                        None,
                        State::time_accept_all_suggestions,
                    )
                    .disabled(!state.time_day_batch_ready())
                }))
                .child(label(format_duration(day_secs, false), MONO, text_1()))
                .child(ghost(
                    "zeit-select-toggle",
                    if state.time.select_mode { messages::settings_areas_done() } else { messages::desktop_time_select() },
                    None,
                    |s: &mut State, _| {
                        s.time.select_mode = !s.time.select_mode;
                        if !s.time.select_mode {
                            s.time.selected_ids.clear();
                            s.time.bulk_popup = None;
                        }
                    },
                ));

            let mut body = if rows.is_empty() {
                let is_past_workday = selected_day < &today;
                let mut empty = col()
                    .w_full()
                    .gap(10.0)
                    .child(quiet(messages::desktop_time_nothing_logged()));
                let mut actions_row = row().gap(8.0).flex_wrap();
                // That one weekday last week (`time.list`, finished only), as the web's EmptyDay.
                let last_week = state.time_last_week_entries().filter(|e| !e.is_empty());
                if is_past_workday && let Some(last_week) = last_week {
                    let wd = weekday_name_accusative(selected_day);
                    let sum: i64 = last_week.iter().map(|e| e.seconds).sum();
                    actions_row = actions_row.child(
                        ghost(
                            "zeit-copy-last-weekday",
                            &messages::desktop_time_copy_last_weekday(format_duration(sum, false), wd),
                            Some(&icons::COPY),
                            State::time_copy_day_from_last_week,
                        )
                        .disabled(!state.time_day_batch_ready()),
                    );
                }
                if is_past_workday {
                    empty = empty.child(actions_row);
                    if let Some(last_week) = last_week {
                        let mut names: Vec<&str> = Vec::new();
                        for entry in last_week {
                            let name = entry_label(entry);
                            if !names.contains(&name) {
                                names.push(name);
                            }
                        }
                        names.truncate(4);
                        empty = empty.child(label(names.join(", "), META, text_3()).wrap());
                    }
                }
                empty
            } else {
                let gaps = day_clip_gaps(&rows, zone);
                let mut list = col().w_full();
                for (entry, clip) in &rows {
                    let entry_findings: Vec<&Finding> = audit
                        .map(|a| {
                            a.findings
                                .iter()
                                .filter(|f| f.entries.contains(&entry.id))
                                .collect()
                        })
                        .unwrap_or_default();
                    let lock = freeze_reason(
                        entry,
                        state.time.settings.as_ref(),
                        zone,
                        &approved_weeks,
                    );
                    list = list.child(entry_line_on_day(
                        state,
                        entry,
                        Some(clip),
                        &entry_findings,
                        lock,
                        true,
                        true,
                    ));
                    if let Some(gap) = gaps.iter().find(|g| g.prev_entry_id == entry.id) {
                        let gap_before = gap.clone();
                        let gap_fill = gap.clone();
                        list = list.child(
                            row()
                                .key(format!("zeit-gap-{}", entry.id))
                                .w_full()
                                .px(12.0)
                                .py(8.0)
                                .my(4.0)
                                .gap(10.0)
                                .center_y()
                                .radius(12.0)
                                .fill(contrast().alpha(0.025))
                                .border(1.0, line())
                                .child(
                                    label(
                                        messages::desktop_time_gap_range(&gap.end_hm, &gap.start_hm),
                                        META,
                                        text_2(),
                                    )
                                    .grow(1.0),
                                )
                                .child(ghost(
                                    &format!("gap-same-{}", entry.id),
                                    messages::desktop_time_same_as_before(),
                                    None,
                                    move |s: &mut State, tx| s.time_fill_gap_as_before(&gap_before, tx),
                                ))
                                .child(ghost(
                                    &format!("gap-fill-{}", entry.id),
                                    messages::desktop_time_fill(),
                                    None,
                                    move |s: &mut State, tx| s.time_fill_gap_in_line(&gap_fill, tx),
                                )),
                        );
                    }
                }
                list
            };

            // Suggested entries (`time.suggest_day`) as dashed-feel rows with [Übernehmen] / [Verwerfen]
            for (idx, sug) in day_suggestions.into_iter().enumerate() {
                let accept_sug = sug.clone();
                let dism_date = selected_day.clone();
                let dism_fp = sug.fingerprint.clone();
                let span = format!(
                    "{}–{}",
                    local_clock(&sug.started_at, zone),
                    local_clock(&sug.ended_at, zone),
                );
                let description = sug.saved_description(state.workspace_language());
                let title = if sug.title.is_empty() { description.as_ref() } else { &sug.title };
                body = body.child(
                    row()
                        .key(format!("zeit-suggestion-{idx}"))
                        .w_full()
                        .px(12.0)
                        .py(9.0)
                        .mt(6.0)
                        .gap(10.0)
                        .center_y()
                        .radius(12.0)
                        .fill(strom().alpha(0.06))
                        .border(1.0, strom().alpha(0.32))
                        .child(label(span, MONO, text_3()))
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(2.0)
                                .child(label(messages::desktop_time_suggestion_named(title), META_STRONG, text_1()).truncate())
                                .children((description != title).then(|| label(description.as_ref(), KEY, text_2()).wrap()))
                                .child(label(&sug.evidence, KEY, text_3()).truncate()),
                        )
                        .child(label(format_duration(sug.seconds, false), MONO, text_2()))
                        .child(ghost(
                            &format!("sug-accept-{idx}"),
                            messages::desktop_time_accept(),
                            None,
                            move |s: &mut State, tx| s.time_accept_suggestion(accept_sug.clone(), tx),
                        )
                        .disabled(!state.time_day_batch_ready()))
                        .child(ghost(
                            &format!("sug-dismiss-{idx}"),
                            messages::desktop_time_discard(),
                            None,
                            move |s: &mut State, tx| {
                                s.time_dismiss_suggestion(dism_date.clone(), dism_fp.clone(), tx);
                            },
                        )),
                );
            }

            time_section(Some(&heading), Some(right), body)
        }
    }
}

fn bulk_float_bar(state: &State) -> El {
    let count = state.time.selected_ids.len();
    let mut bar = col().key("zeit-bulk-bar").w_full().gap(8.0);

    if let Some(popup) = state.time.bulk_popup {
        match popup {
            BulkPopup::Project => {
                let mut projs = row().w_full().flex_wrap().gap(6.0);
                if let Some(data) = &state.model.data {
                    for p in &data.projects {
                        let slug = p.slug.clone();
                        projs = projs.child(ghost(
                            &format!("bulk-proj-{}", p.slug),
                            &p.name,
                            None,
                            move |s: &mut State, tx| s.time_bulk_set_project(Some(slug.clone()), tx),
                        ));
                    }
                }
                bar = bar.child(tile(col().w_full().padding(12.0).gap(8.0).radius(14.0)).child(projs));
            }
            BulkPopup::Description => {
                bar = bar.child(
                    tile(row().w_full().padding(12.0).gap(8.0).center_y().radius(14.0))
                        .child(
                            input(
                                &state.time.bulk_text,
                                "bulk-desc-input",
                                messages::errors_field_timeline_body(),
                                messages::desktop_time_bulk_description(),
                            )
                            .grow(1.0)
                            .on_edit(|s: &mut State| &mut s.time.bulk_text)
                            .on_submit(State::time_bulk_set_description),
                        )
                        .child(primary(
                            state,
                            "bulk-desc-apply",
                            messages::desktop_time_accept(),
                            120.0,
                            State::time_bulk_set_description,
                        )),
                );
            }
        }
    }

    bar.child(
        tile(
            row()
                .w_full()
                .px(14.0)
                .py(10.0)
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .radius(16.0),
        )
        .border(1.0, strom().alpha(0.4))
        .child(label(messages::desktop_time_selection_count(count), META_STRONG, text_1()))
        .child(ghost("bulk-project", messages::labels_field_project(), None, |s: &mut State, _| {
            s.time.bulk_popup = Some(BulkPopup::Project);
        }))
        .child(ghost("bulk-billable", messages::desktop_time_billable(), None, |s: &mut State, tx| {
            s.time_bulk_set_billable(true, tx);
        }))
        .child(ghost("bulk-text", messages::desktop_time_text(), None, |s: &mut State, tx| {
            s.time.bulk_popup = Some(BulkPopup::Description);
            tx.focus("bulk-desc-input", true);
        }))
        .child(ghost(
            "bulk-delete",
            messages::desktop_time_delete(),
            Some(&icons::TRASH),
            State::time_bulk_delete,
        ))
        .child(el().grow(1.0))
        .child(round("bulk-clear", messages::desktop_time_clear_selection(), &icons::CLOSE, |s: &mut State, _| {
            s.time.selected_ids.clear();
            s.time.select_mode = false;
            s.time.bulk_popup = None;
        })),
    )
}

// ---------------------------------------------------------------------------
// Modal dialogs & overlays for all time workflows
// ---------------------------------------------------------------------------

pub fn modal_shell(
    key: &str,
    title: &str,
    max_w: f32,
    look: Look,
    close: fn(&mut State, &mut Tx),
    body: El,
) -> El {
    let surface = key.to_owned();
    modal_shell_with_drop(key, title, max_w, look, close, body, super::file_drop::Place::Refuse,
        move |s, tx| {
            if s.time_modal_draft(&surface) { tx.blur(); } else { close(s, tx); }
        },
    )
}

pub(super) fn modal_shell_with_drop(
    key: &str,
    title: &str,
    max_w: f32,
    look: Look,
    close: fn(&mut State, &mut Tx),
    body: El,
    drop: super::file_drop::Place,
    dismiss: impl Fn(&mut State, &mut Tx) + Clone + 'static,
) -> El {
    let sheet = theme::sheet(
        col()
            .key(key)
            .role("dialog")
            .label(title)
            .w(max_w)
            .max_h(680.0)
            .min_h(0.0)
            .padding(20.0)
            .gap(14.0)
            .radius(24.0),
        look.blur,
    )
    .child(
        row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(label(title, PANEL, text_1()).grow(1.0).truncate())
            .child(round(&format!("{key}-close"), messages::common_close(), &icons::CLOSE, close)),
    )
    .child(
        col()
            .w_full()
            .min_h(0.0)
            .shrink()
            .scroll(ScrollSpec { stick_bottom: false })
            .child(body),
    );
    sheets::dismissible_scrim(&format!("{key}-overlay"), dismiss)
        .child(
            col()
                .pin(Some(16.0), Some(24.0), Some(16.0), Some(24.0))
                .center()
                .child(sheets::rise(drop.target(sheet), look, 16.0)),
        )
}

pub fn overlays(state: &State, look: Look) -> Vec<El> {
    let mut out = Vec::new();
    if let Some(dlg) = &state.time.ran_too_long {
        out.push(too_long_modal(state, dlg, look));
    }
    if let Some(form) = &state.time.copy_day {
        out.push(copy_day_modal(state, form, look));
    }
    if let Some(form) = &state.time.quick_start {
        out.push(quick_start_modal(state, form, look));
    }
    if let Some(form) = &state.time.stop_desc {
        out.push(stop_desc_modal(state, form, look));
    }
    if let Some(form) = &state.time.modal_entry {
        let title = if form.editing.is_some() {
            messages::desktop_time_edit_time_entry()
        } else {
            messages::desktop_time_log_past_time()
        };
        out.push(modal_shell(
            "time-entry-modal",
            title,
            560.0,
            look,
            |s, tx| {
                s.time.modal_entry = None;
                tx.blur();
            },
            entry_form_view(state, form, 2),
        ));
    }
    if let Some(form) = &state.time.split_form {
        out.push(split_modal(state, form, look));
    }
    if let Some(form) = &state.time.add_row {
        out.push(super::time_grid::add_row_modal(state, form, look));
    }
    if let Some(id) = &state.time.calendar_entry {
        if let Some(entry) = state
            .time
            .day_entries
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|p| p.entries.iter().find(|e| &e.id == id))
        {
            let lock = freeze_reason(entry, state.time.settings.as_ref(), state.time_zone(), &[]);
            out.push(modal_shell(
                "calendar-entry-modal",
                messages::desktop_time_time_entry(),
                520.0,
                look,
                |s, tx| {
                    s.time.calendar_entry = None;
                    tx.blur();
                },
                entry_line(state, entry, &[], lock, true, false),
            ));
        }
    }
    if let Some(drill) = &state.time.report.drill {
        out.push(super::time_admin::report_drill_modal(state, drill, look));
    }
    if let Some(review) = &state.time.team.review {
        out.push(super::time_admin::week_review_modal(state, review, look));
    }
    if let Some(finding) = &state.time.team.finding {
        out.push(super::time_admin::finding_detail_modal(state, finding, look));
    }
    if let Some(conf) = &state.time.billing.confirmation {
        out.push(super::time_admin::invoice_confirm_modal(state, conf, look));
    }
    if let Some(id) = &state.time.billing.checked_entry {
        if let Some(entry) = state
            .time
            .billing
            .open_page
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|p| p.entries.iter().find(|e| &e.id == id))
        {
            let lock = freeze_reason(entry, state.time.settings.as_ref(), state.time_zone(), &[]);
            out.push(modal_shell(
                "billing-check-modal",
                messages::desktop_time_review_work(),
                540.0,
                look,
                |s, tx| {
                    s.time.billing.checked_entry = None;
                    tx.blur();
                },
                entry_line(state, entry, &[], lock, true, false),
            ));
        }
    }
    if let Some(r) = &state.time.billing.uninvoice_ref {
        out.push(super::time_admin::uninvoice_confirm_modal(state, r, look));
    }
    if let Some(dlg) = &state.time.settings_dialog {
        out.push(super::time_admin::settings_modal(state, dlg, look));
    }
    if let Some(form) = &state.time.project_time_form {
        out.push(super::time_admin::project_time_modal(state, form, look));
    }
    out
}

/// "Läuft seit gestern 16:10 · 25:28 Std." for a timer that ran too long.
pub fn runaway_line(state: &State, entry: &TimeEntry) -> String {
    let zone = state.time_zone();
    let start_day = local_date(&entry.started_at, zone);
    let start_clock = local_clock(&entry.started_at, zone);
    let today = state.time_today();
    let day_tag = if start_day == plus_days(&today, -1) {
        messages::desktop_time_yesterday_at(start_clock)
    } else if start_day == today {
        messages::desktop_time_today_at(start_clock)
    } else {
        format!("{} {start_clock}", short_ddmm(&start_day))
    };
    messages::desktop_time_running_for_since(format_duration(state.time_elapsed_seconds(), false), day_tag)
}

fn too_long_modal(state: &State, dlg: &TooLongDialog, look: Look) -> El {
    let end_label = messages::desktop_time_stop_at(dlg.end_hm.text.trim());
    let body = col()
        .w_full()
        .gap(12.0)
        .child(
            label(runaway_line(state, &dlg.entry), BODY, text_1()).wrap(),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(label(messages::desktop_time_end_time(), META, text_2()))
                .child(
                    input(&dlg.end_hm, "too-long-end-hm", messages::desktop_time_clock(), "18:00")
                        .w(110.0)
                        .on_edit(|s: &mut State| &mut s.time.ran_too_long.as_mut().unwrap().end_hm)
                        .on_submit(State::time_too_long_stop_at),
                ),
        )
        .children(
            dlg.error
                .as_ref()
                .map(|err| label(err, META, glut()).wrap().role("status")),
        )
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gap(8.0)
                .center_y()
                .child(primary(
                    state,
                    "too-long-stop-at",
                    &end_label,
                    168.0,
                    State::time_too_long_stop_at,
                ))
                .child(ghost("too-long-keep", messages::desktop_time_confirm_still_running(), None, |s: &mut State, tx| {
                    s.time_too_long_keep(tx);
                }))
                .child(ghost(
                    "too-long-discard",
                    messages::desktop_time_discard(),
                    Some(&icons::TRASH),
                    State::time_too_long_discard,
                )),
        );
    modal_shell(
        "too-long-dialog",
        messages::desktop_time_timer_running_long(),
        500.0,
        look,
        // Closing decides nothing: the timer keeps running and the card keeps asking.
        |s, tx| {
            s.time.ran_too_long = None;
            tx.blur();
        },
        body,
    )
}

fn copy_day_modal(state: &State, form: &CopyDayState, look: Look) -> El {
    let body = col()
        .w_full()
        .gap(12.0)
        .child(label(
            messages::desktop_time_copy_entry(entry_label(&form.entry)),
            META,
            text_2(),
        ))
        .child(
            input(&form.date, "copy-day-date", messages::desktop_time_date(), messages::desktop_time_iso_date_placeholder())
                .on_edit(|s: &mut State| &mut s.time.copy_day.as_mut().unwrap().date)
                .on_submit(State::time_submit_copy_day),
        )
        .children(
            form.error
                .as_ref()
                .map(|err| label(err, META, glut()).wrap().role("status")),
        )
        .child(row().w_full().justify_end().child(primary(
            state,
            "copy-day-submit",
            messages::desktop_time_copy(),
            120.0,
            State::time_submit_copy_day,
        )));
    modal_shell(
        "copy-day-modal",
        messages::desktop_time_copy_to_another_day(),
        440.0,
        look,
        |s, tx| {
            s.time.copy_day = None;
            tx.blur();
        },
        body,
    )
}

fn quick_start_modal(state: &State, form: &QuickStartForm, look: Look) -> El {
    let raw = form.line.text.trim();
    let parsed = state.time_parse_line(raw);
    let capsules = state.time_recent_capsules();
    let recent_projects = state.time_recent_projects();

    let mut body = col()
        .w_full()
        .gap(12.0)
        .child(
            input(
                &form.line,
                "quick-line-input",
                messages::desktop_time_work_prompt(),
                messages::desktop_time_work_examples(),
            )
            .on_edit(|s: &mut State| &mut s.time.quick_start.as_mut().unwrap().line)
            .on_submit(|s: &mut State, tx| s.time_submit_line(true, tx)),
        );
    body = body.children(line_preview_and_rows(state, parsed.as_ref(), "quick"));
    if raw.is_empty() {
        if !capsules.is_empty() {
            let mut caps = row().w_full().flex_wrap().gap(6.0);
            for (idx, cap) in capsules.into_iter().enumerate() {
                let start_cap = cap.clone();
                let title = match &cap.client_name {
                    Some(c) => format!("{} · {c}", cap.label),
                    None => cap.label.clone(),
                };
                caps = caps.child(ghost(
                    &format!("quick-cap-{idx}"),
                    &title,
                    cap.pinned.then_some(&icons::PIN),
                    move |s: &mut State, tx| s.time_start_capsule(&start_cap, tx),
                ));
            }
            body = body.child(caps);
        }
        if !recent_projects.is_empty() {
            let mut projs = row().w_full().flex_wrap().gap(6.0);
            for (slug, name, client_name) in recent_projects {
                let caption = match &client_name {
                    Some(c) => format!("{name} · {c}"),
                    None => name.clone(),
                };
                let s_click = slug.clone();
                projs = projs.child(ghost(
                    &format!("quick-proj-{slug}"),
                    &caption,
                    None,
                    move |s: &mut State, tx| s.time_start_project(s_click.clone(), tx),
                ));
            }
            body = body.child(projs);
        }
    }

    modal_shell(
        "quick-start",
        messages::desktop_time_work_prompt(),
        540.0,
        look,
        |s, tx| {
            s.time.quick_start = None;
            tx.blur();
        },
        body,
    )
}

fn stop_desc_modal(state: &State, form: &crate::time::StopDescForm, look: Look) -> El {
    let (title, btn_label, entry_name) = match &form.action {
        PendingTimerAction::Switch { entry, .. } => (
            messages::desktop_time_switch_timer(),
            messages::desktop_time_switch_timer(),
            entry_label(entry).to_string(),
        ),
        PendingTimerAction::Stop { entry } => (
            messages::desktop_time_stop_timer(),
            messages::desktop_time_stop_timer(),
            entry_label(entry).to_string(),
        ),
    };
    let body = col()
        .w_full()
        .gap(12.0)
        .child(label(messages::desktop_time_entry_description(entry_name), META, text_2()))
        .child(
            input(
                &form.description,
                "stop-desc-input",
                messages::errors_field_timeline_body(),
                messages::desktop_time_description_prompt(),
            )
            .max_len(crate::text_limits::TIME_DESCRIPTION)
            .on_edit(|s: &mut State| &mut s.time.stop_desc.as_mut().unwrap().description)
            .on_submit(State::time_submit_stop_desc),
        )
        .children(
            form.error
                .as_ref()
                .map(|err| label(err, META, glut()).wrap().role("status")),
        )
        .child(
            row().w_full().justify_end().child(
                primary(
                    state,
                    "stop-desc-submit",
                    btn_label,
                    156.0,
                    State::time_submit_stop_desc,
                )
                .disabled(state.pending.is_some()),
            ),
        );
    modal_shell(
        "stop-desc",
        title,
        480.0,
        look,
        |s, tx| {
            s.time.stop_desc = None;
            tx.blur();
        },
        body,
    )
}

fn split_modal(state: &State, form: &SplitFormState, look: Look) -> El {
    let body = col()
        .w_full()
        .gap(12.0)
        .child(label(messages::desktop_time_split_at(), META, text_2()))
        .child(
            input(
                &form.at,
                "split-at-input",
                messages::desktop_time_split_at(),
                "JJJJ-MM-TTTHH:MM",
            )
            .on_edit(|s: &mut State| &mut s.time.split_form.as_mut().unwrap().at)
            .on_submit(State::time_submit_split),
        )
        .children(
            form.error
                .as_ref()
                .map(|err| label(err, META, glut()).wrap().role("status")),
        )
        .child(
            row().w_full().justify_end().child(
                primary(
                    state,
                    "split-submit",
                    messages::desktop_time_split_entry(),
                    150.0,
                    State::time_submit_split,
                )
                .disabled(state.pending.is_some()),
            ),
        );
    modal_shell(
        "split-entry",
        messages::desktop_time_split_time_entry(),
        440.0,
        look,
        |s, tx| {
            s.time.split_form = None;
            tx.blur();
        },
        body,
    )
}

// ---------------------------------------------------------------------------
// Headless scenes for `smoke.py` and visual checks
// ---------------------------------------------------------------------------

pub fn scene_day(state: &mut State) {
    state.time.layout = ZeitLayout::Liste;
    state.time_open_screen(Tab::MeineZeit, None, None, &mut Tx::default());
}
pub fn scene_week(state: &mut State) {
    state.time.layout = ZeitLayout::Raster;
    state.time_open_screen(Tab::MeineZeit, None, None, &mut Tx::default());
}
pub fn scene_calendar(state: &mut State) {
    state.time.layout = ZeitLayout::Kalender;
    state.time_open_screen(Tab::MeineZeit, None, None, &mut Tx::default());
}
pub fn scene_report(state: &mut State) {
    state.time_open_screen(Tab::Auswertung, None, None, &mut Tx::default());
}
pub fn scene_team(state: &mut State) {
    state.time_open_screen(Tab::Team, None, None, &mut Tx::default());
}
pub fn scene_billing(state: &mut State) {
    state.time_open_screen(Tab::Abrechnung, None, None, &mut Tx::default());
}
pub fn scene_settings(state: &mut State) {
    state.time.layout = ZeitLayout::Liste;
    state.time_open_screen(Tab::MeineZeit, None, None, &mut Tx::default());
    state.time_open_settings(&mut Tx::default());
}
pub fn scene_timer(state: &mut State) {
    state.time.layout = ZeitLayout::Liste;
    state.time_start_on_task(48, &mut Tx::default());
    state.time_open_screen(Tab::MeineZeit, None, None, &mut Tx::default());
}
pub fn scene_empty(state: &mut State) {
    if let Some(mock) = state.mock.as_mut() {
        mock.time.entries.clear();
        mock.time.weeks.clear();
        mock.time.clients.clear();
    }
    state.time.layout = ZeitLayout::Liste;
    state.time_open_screen(Tab::MeineZeit, None, None, &mut Tx::default());
}
pub fn scene_error(state: &mut State) {
    state.time.layout = ZeitLayout::Liste;
    state.time_open_screen(Tab::MeineZeit, None, None, &mut Tx::default());
    state.time.day_entries = Some(Err(crate::api::ApiError::offline()));
}
pub fn scene_member(state: &mut State) {
    if let Some(data) = state.model.data.as_mut() {
        data.me.role = "member".into();
    }
    state.time.layout = ZeitLayout::Liste;
    state.time_open_screen(Tab::MeineZeit, None, None, &mut Tx::default());
}
pub fn scene_inbox(state: &mut State) {
    let week = plus_days(&monday(&state.time_today()), -7);
    if let Some(data) = state.model.data.as_mut() {
        data.inbox.insert(
            0,
            crate::api::InboxItem {
                id: "inbox-tw-jonas".into(),
                kind: InboxKind::TimeSubmitted,
                task: None,
                comment_id: None,
                from: Some("jonas".into()),
                from_kind: Some("human".into()),
                comment: None,
                patch: None,
                created_at: None,
                also: Vec::new(),
                title: Some(messages::desktop_time_mock_approve_jonas().into()),
                time_week_id: Some("tw-jonas-prev".into()),
                week: Some(week),
                week_actor: Some("jonas".into()),
                time_entry_id: None,
                request: None,
                ..Default::default()
            },
        );
        // The records under it: Notiert rows, never counted.
        let now = chrono::Utc::now();
        let record = |id: &str, kind: InboxKind, title: &str, patch: serde_json::Value| crate::api::InboxItem {
            id: id.into(),
            kind,
            task: None,
            comment_id: None,
            from: None,
            from_kind: None,
            comment: None,
            patch: Some(patch),
            created_at: Some((now - chrono::Duration::minutes(40)).to_rfc3339()),
            also: Vec::new(),
            title: Some(title.into()),
            time_week_id: None,
            week: None,
            week_actor: None,
            time_entry_id: None,
            request: None,
            ..Default::default()
        };
        let mut runaway = record(
            "inbox-runaway",
            InboxKind::TimeRunaway,
            messages::desktop_time_mock_runaway(),
            serde_json::json!({
                "taskTitle": messages::desktop_time_mock_proposal(),
                "startedAt": (now - chrono::Duration::hours(11)).to_rfc3339(),
                "elapsedMinutes": 660,
                "suggestedEndAt": (now - chrono::Duration::hours(3)).to_rfc3339(),
            }),
        );
        runaway.time_entry_id = Some("te-runaway".into());
        data.inbox.push(runaway);
        data.inbox.push(record(
            "inbox-budget",
            InboxKind::TimeBudget,
            messages::desktop_time_mock_project_budget(),
            serde_json::json!({
                "projectName": "Farnquadrat", // i18n-ignore: fictional project name
                "projectSlug": "farnquadrat",
                "threshold": 80,
                "unit": "hours",
                "usedValue": 115_200,
                "limitValue": 144_000,
            }),
        ));
    }
    state.time_load_inbox_week();
    state.show(Screen::Inbox, &mut Tx::default());
}

/// The time area switched off: no rail entry, timer, commands or help rows.
pub fn scene_off(state: &mut State) {
    if let Some(data) = state.model.data.as_mut() {
        for area in data.areas.iter_mut().filter(|area| area.id == "time") {
            area.enabled = false;
        }
    }
    state.time_snapshot();
    state.show(Screen::Today, &mut Tx::default());
}
