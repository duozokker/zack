use crate::i18n::{messages, short_weekday};
use super::*;
use super::time::{capacity_bar, modal_shell, quiet, task_choice_widget, time_section};
use crate::{
    State, Submitted,
    api::{Edit, time::*},
    time::{AddRowFormState, CalendarDrag, CalendarDragMode, EntrySeed, TimeSubmitted},
};
use rune::{Drag, Phase, ScrollSpec, Tx, col, el, row};

// ---------------------------------------------------------------------------
// WeekView & WeekGrid (`Week.tsx`)
// ---------------------------------------------------------------------------

pub fn week_view(state: &State) -> El {
    col()
        .w_full()
        .gap(14.0)
        .child(match &state.time.day_week {
            None => quiet(messages::desktop_time_week_loading()),
            Some(Err(err)) => label(err.one_line(), META, glut()).wrap().role("status"),
            Some(Ok(sheet)) => week_grid(state, sheet, false),
        })
}

pub fn week_grid(state: &State, sheet: &Timesheet, review: bool) -> El {
    let data = state.model.data.as_ref();
    let today = state.time_today();
    let me = data.map(|d| d.me.handle.as_str()).unwrap_or("");
    let owner = state.time_is_owner();
    let actor = state.time.week_actor.as_deref();
    let may_edit = !review
        && (actor.is_none() || actor == Some(me) || owner)
        && sheet.state != "approved";

    let mut rows = sheet.rows.clone();
    if !review {
        for extra in &state.time.extras {
            if !rows.iter().any(|r| {
                r.project.as_ref().map(|p| p.slug.as_str())
                    == extra.project.as_ref().map(|p| p.slug.as_str())
                    && r.task.as_ref().map(|t| t.num) == extra.task.as_ref().map(|t| t.num)
            }) {
                rows.push(extra.clone());
            }
        }
    }

    let badge_color = match sheet.state.as_str() {
        "approved" => minze(),
        "rejected" => bernstein(),
        _ => text_2(),
    };
    let status_pill = super::lists::capsule(week_state_label(&sheet.state), badge_color);
    let title = if review {
        messages::desktop_time_timesheet_for_week(week_number(&sheet.week))
    } else {
        messages::desktop_time_timesheet().into()
    };

    // Header row: label column + 7 days + Summe
    let mut header_row = row()
        .w_full()
        .pb(6.0)
        .gap(4.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], line())
        .child(label(messages::desktop_time_project_task(), META_STRONG, text_2()).grow(1.0).min_w(160.0));
    for (i, day) in sheet.days.iter().enumerate() {
        let is_today = day == &today;
        header_row = header_row.child(
            col()
                .w(62.0)
                .items_center()
                .child(label(
                    short_weekday(i.min(6)),
                    META_STRONG,
                    if is_today { strom() } else { text_2() },
                ))
                .child(label(short_ddmm(day), KEY, text_3())),
        );
    }
    header_row = header_row.child(
        row()
            .w(64.0)
            .justify_end()
            .child(label(messages::desktop_time_total(), META_STRONG, text_2())),
    );

    let mut table = col().key("week-grid").w_full().gap(2.0).child(header_row);

    for (row_idx, row_data) in rows.iter().enumerate() {
        let proj_name = row_data
            .project
            .as_ref()
            .map(|p| p.name.as_str())
            .unwrap_or(messages::desktop_time_no_project());
        let proj_hue = row_data
            .project
            .as_ref()
            .and_then(|rp| data?.projects.iter().find(|p| p.slug == rp.slug))
            .map(|p| project_hue(data, p))
            .unwrap_or_else(silber);
        let mut label_col = col().grow(1.0).min_w(160.0).gap(2.0).child(
            row()
                .gap(6.0)
                .center_y()
                .child(bead(proj_hue, 6.0))
                .child(label(proj_name, META_STRONG, text_1()).truncate().min_w(0.0)),
        );
        if let Some(task) = &row_data.task {
            label_col = label_col.child(
                label(&task.title, KEY, text_3())
                    .pl(12.0)
                    .truncate()
                    .min_w(0.0),
            );
        }

        let mut line_el = row()
            .key(format!("week-row-{}", row_data.row_key()))
            .w_full()
            .py(6.0)
            .gap(4.0)
            .center_y()
            .border_sides([0.0, 0.0, 1.0, 0.0], line())
            .child(label_col);

        let rkey = row_data.row_key();
        for (col_idx, day) in sheet.days.iter().enumerate() {
            let secs = row_data.seconds.get(col_idx).copied().unwrap_or(0);
            let editing_this = !review
                && state
                    .time
                    .cell_edit
                    .as_ref()
                    .is_some_and(|c| c.row_key == rkey && c.col == col_idx);
            let locked = state
                .time
                .settings
                .as_ref()
                .and_then(|s| s.locked_until.as_deref())
                .is_some_and(|l| day.as_str() <= l);
            let unavailable = !may_edit || locked || day.as_str() > today.as_str();
            let weekend_bg = if col_idx > 4 { fill_1() } else { Color::TRANSPARENT };

            let cell_el = if editing_this {
                let cell = state.time.cell_edit.as_ref().unwrap();
                col()
                    .w(62.0)
                    .gap(2.0)
                    .child(
                        input(&cell.input, "week-cell-input", messages::desktop_time_duration(), "0:00")
                            .w(62.0)
                            .h(34.0)
                            .px(6.0)
                            .py(6.0)
                            .on_edit(|s: &mut State| &mut s.time.cell_edit.as_mut().unwrap().input)
                            .on_submit(|s: &mut State, tx| s.time_commit_cell(false, tx)),
                    )
                    .children(cell.error.as_ref().map(|e| label(e, KEY, glut()).truncate()))
            } else {
                let text = if secs > 0 {
                    format_duration(secs, false)
                } else {
                    "–".into()
                };
                let mut btn = el()
                    .key(format!("week-cell-{row_idx}-{col_idx}"))
                    .role("button")
                    .label(format!("{proj_name} · {} · {text}", day_label(day, true)))
                    .focusable(!unavailable)
                    .press_on_return()
                    .w(62.0)
                    .h(34.0)
                    .center()
                    .radius(8.0)
                    .fill(weekend_bg)
                    .hover_fill(if unavailable { weekend_bg } else { fill_2() })
                    .focus_ring(2.0, 1.0, strom().alpha(0.7))
                    .child(label(
                        text,
                        MONO,
                        if secs > 0 { text_1() } else { text_3() },
                    ));
                if !unavailable {
                    btn = btn.on_press_tx(move |s: &mut State, tx| {
                        s.time_open_cell(row_idx, col_idx, tx);
                    });
                }
                btn
            };
            line_el = line_el.child(cell_el);
        }

        let row_sum: i64 = row_data.seconds.iter().sum();
        line_el = line_el.child(
            row()
                .w(64.0)
                .justify_end()
                .child(label(format_duration(row_sum, false), MONO, text_1())),
        );
        table = table.child(line_el);
    }

    // Footer totals row
    let mut foot = row()
        .w_full()
        .py(8.0)
        .px(4.0)
        .gap(4.0)
        .center_y()
        .radius(10.0)
        .fill(fill_1())
        .child(label(messages::desktop_time_grand_total(), META_STRONG, text_1()).grow(1.0).min_w(160.0));
    for total in &sheet.day_totals {
        foot = foot.child(
            el().w(62.0)
                .center()
                .child(label(format_duration(*total, false), MONO, text_1())),
        );
    }
    foot = foot.child(
        row()
            .w(64.0)
            .justify_end()
            .child(label(format_duration(sheet.total_seconds, false), MONO, text_1())),
    );
    table = table.child(foot);

    let mut grid_body = col().w_full().gap(10.0);
    if let Some(note) = sheet.approval.as_ref().and_then(|a| a.note.as_deref()) {
        if !note.is_empty() {
            grid_body = grid_body.child(label(note, META, bernstein()).wrap());
        }
    }
    grid_body = grid_body.child(table);
    if rows.is_empty() {
        grid_body = grid_body.child(quiet(messages::desktop_time_week_empty()));
    }
    if may_edit {
        let mut bar = row().w_full().flex_wrap().gap(8.0).center_y().child(ghost(
            "week-add-row",
            messages::desktop_time_add_row(),
            Some(&icons::PLUS),
            |s: &mut State, _| {
                s.time.add_row = Some(AddRowFormState {
                    project: None,
                    task: Default::default(),
                    error: None,
                });
            },
        ));
        if actor.is_none() || actor == Some(me) {
            bar = bar.child(ghost(
                "week-copy-menu",
                messages::desktop_time_copy_previous_week(),
                Some(&icons::COPY),
                |s: &mut State, _| s.time.copy_menu = !s.time.copy_menu,
            ));
            if state.time.copy_menu {
                bar = bar
                    .child(ghost("week-copy-rows", messages::desktop_time_rows_only(), None, |s: &mut State, tx| {
                        s.time_copy_last_week(false, tx);
                    }))
                    .child(ghost(
                        "week-copy-all",
                        messages::desktop_time_rows_and_time(),
                        None,
                        |s: &mut State, tx| s.time_copy_last_week(true, tx),
                    ));
            }
        }
        grid_body = grid_body.child(bar);
    }

    let capacity: i64 = sheet.target.as_ref().map(|t| t.iter().sum()).unwrap_or_else(|| sheet.capacity_seconds.iter().sum());
    let mut sum_body = col().w_full().gap(10.0);
    if sheet.target.is_some() {
        sum_body = sum_body.child(capacity_bar(sheet.total_seconds, capacity));
    } else {
        sum_body = sum_body.child(label(
            messages::desktop_time_hours_in_week(format_duration(sheet.total_seconds, false), week_number(&sheet.week)),
            STRONG,
            text_1(),
        ));
    }

    if !review
        && (actor.is_none() || actor == Some(me))
        && matches!(sheet.state.as_str(), "open" | "rejected")
    {
        let future = sheet.week.as_str() > monday(&today).as_str();
        sum_body = sum_body.child(
            row()
                .w_full()
                .flex_wrap()
                .gap(10.0)
                .center_y()
                .child(
                    label(
                        messages::desktop_time_submit_optional(),
                        META,
                        text_2(),
                    )
                    .grow(1.0)
                    .wrap(),
                )
                .child(
                    primary(
                        state,
                        "week-submit",
                        messages::desktop_time_submit_week(),
                        166.0,
                        State::time_submit_week,
                    )
                    .disabled(state.pending.is_some() || future),
                ),
        );
    } else if !review && owner && sheet.state == "approved" {
        let reopen_actor = sheet.actor.clone();
        let reopen_week = sheet.week.clone();
        sum_body = sum_body.child(
            row()
                .w_full()
                .justify_end()
                .child(ghost(
                    "week-reopen",
                    messages::desktop_time_reopen_week(),
                    None,
                    move |s: &mut State, tx| {
                        s.time_reopen_week(reopen_actor.clone(), reopen_week.clone(), tx);
                    },
                )),
        );
    }

    col()
        .w_full()
        .gap(14.0)
        .child(time_section(Some(&title), Some(status_pill), grid_body))
        .child(time_section(
            Some(messages::desktop_time_weekly_total()),
            Some(label(
                messages::desktop_time_hours_out_of(format_duration(capacity, false), format_duration(sheet.total_seconds, false)),
                MONO,
                text_2(),
            )),
            sum_body,
        ))
}

pub fn add_row_modal(state: &State, form: &AddRowFormState, look: Look) -> El {
    let data = state.model.data.as_ref();
    let mut proj_row = row().w_full().flex_wrap().gap(5.0);
    if let Some(data) = data {
        for p in &data.projects {
            let slug = p.slug.clone();
            let active = form.project.as_deref() == Some(slug.as_str());
            let mut btn = ghost(
                &format!("addrow-proj-{slug}"),
                &p.name,
                None,
                move |s: &mut State, _| {
                    if let Some(f) = s.time.add_row.as_mut() {
                        f.project = Some(slug.clone());
                        f.task.clear();
                        f.error = None;
                    }
                },
            );
            if active {
                btn = lit(btn);
            }
            proj_row = proj_row.child(btn);
        }
    }
    let body = col()
        .w_full()
        .gap(12.0)
        .child(label(messages::labels_field_project(), META, text_2()))
        .child(proj_row)
        .child(task_choice_widget(
            state,
            &form.task,
            "addrow-task",
            messages::desktop_time_search_task_optional(),
            form.project.as_deref(),
            |s: &mut State| &mut s.time.add_row.as_mut().unwrap().task.query,
            |s: &mut State, chosen, _| {
                if let Some(f) = s.time.add_row.as_mut() {
                    if let Some(c) = chosen {
                        if let Some(p) = c.project.clone() {
                            f.project = Some(p);
                        }
                        f.task.value = Some(c);
                        f.task.query.clear();
                        f.task.hits.clear();
                    } else {
                        f.task.clear();
                    }
                }
            },
        ))
        .children(
            form.error
                .as_ref()
                .map(|err| label(err, META, glut()).wrap().role("status")),
        )
        .child(row().w_full().justify_end().child(primary(
            state,
            "addrow-submit",
            messages::desktop_time_add_row(),
            156.0,
            State::time_add_week_row,
        )));
    modal_shell(
        "add-row-modal",
        messages::desktop_time_add_row(),
        520.0,
        look,
        |s, tx| {
            s.time.add_row = None;
            tx.blur();
        },
        body,
    )
}

// ---------------------------------------------------------------------------
// CalendarView (`Calendar.tsx`) — 7-day timeline with overlap lanes & drag
// ---------------------------------------------------------------------------

const PX_PER_MINUTE: f32 = 0.85;
const HOUR_HEIGHT: f32 = 60.0 * PX_PER_MINUTE;

fn ms_to_px(ms: i64) -> f32 {
    (ms as f32 / 60_000.0) * PX_PER_MINUTE
}

fn px_to_ms(px: f32) -> i64 {
    ((px / PX_PER_MINUTE) * 60_000.0).round() as i64
}

pub fn calendar_view(state: &State) -> El {
    let week = &state.time.week;
    let today = state.time_today();
    let zone = state.time_zone();
    let data = state.model.data.as_ref();

    let entries = state
        .time
        .day_entries
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .map(|p| &p.entries[..])
        .unwrap_or(&[]);
    let dates: Vec<String> = (0..7).map(|i| plus_days(week, i)).collect();
    let now_ms = calendar_cutoff(state, state.shell.clock);
    let days = calendar_layout(entries, &dates, zone, now_ms);

    // Column headers (Mon-Sun)
    let mut col_heads = row()
        .w_full()
        .pl(52.0)
        .pb(6.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], line());
    for (idx, d) in days.iter().enumerate() {
        let is_today = d.date == today;
        let date_click = d.date.clone();
        let morning = iso_time_with_clock(&d.date, "09:00", zone)
            .ok().and_then(|iso| crate::api::parse_time(&iso)).map(|t| t.timestamp_millis());
        col_heads = col_heads.child(
            col()
                .key(format!("cal-add-{}", d.date))
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .py(4.0)
                .items_center()
                .border_sides([0.0, 0.0, 0.0, 1.0], line())
                .role("button")
                .label(messages::desktop_time_log_time_on_day(day_label(&d.date, true)))
                .help(messages::desktop_time_log_time_on_day_help())
                .focusable(true)
                .press_on_return()
                .hover_fill(fill_1())
                .on_press_tx(move |s: &mut State, tx| {
                    if let Some(start) = morning {
                        open_calendar_hour(s, &date_click, start, tx);
                    }
                })
                .child(label(
                    format!("{} {}", short_weekday(idx.min(6)), short_ddmm(&d.date)),
                    META_STRONG,
                    if is_today { strom() } else { text_2() },
                )),
        );
    }

    // Working-day window starting at 07:00 (or earlier if an entry starts before 07:00) through 22:00
    let start_hour: usize = days
        .iter()
        .flat_map(|d| d.blocks.iter().map(move |b| ((b.start_ms - d.start_ms).max(0) / 3_600_000) as usize))
        .min()
        .map(|h| h.min(7))
        .unwrap_or(7);
    let end_hour: usize = 22;
    let span_hours = end_hour.saturating_sub(start_hour).max(1);
    let total_height = span_hours as f32 * HOUR_HEIGHT;
    let mut ruler = el().w(52.0).min_w(52.0).h(total_height);
    for h in start_hour..end_hour {
        let y = (h - start_hour) as f32 * HOUR_HEIGHT + if h == start_hour { 2.0 } else { -7.0 };
        ruler = ruler.child(
            el().absolute(6.0, y)
                .child(label(format!("{h:02}:00"), KEY, text_3())),
        );
    }

    let mut grid_cols = row().key("cal-columns").grow(1.0).min_w(0.0).h(total_height)
        .on_layout(|s: &mut State, bounds| s.time.calendar_bounds = bounds);
    for (day_idx, day) in days.iter().enumerate() {
        let mut day_col = el()
            .key(format!("cal-day-{}", day.date))
            .grow(1.0)
            .w(0.0)
            .min_w(0.0)
            .h(total_height)
            .border_sides([0.0, 0.0, 0.0, 1.0], line());

        // Hour grid lines (clickable 1-hour slots to add entries at that time)
        for h in start_hour..end_hour {
            let slot_date = day.date.clone();
            let slot_start = day.start_ms + h as i64 * 3_600_000;
            day_col = day_col.child(
                el().pin(Some(0.0), Some((h - start_hour) as f32 * HOUR_HEIGHT), Some(0.0), None)
                    .h(HOUR_HEIGHT)
                    .border_sides([1.0, 0.0, 0.0, 0.0], line())
                    .hover_fill(contrast().alpha(0.03))
                    .on_drag(range_drag(slot_date.clone(), day_idx, day.start_ms, start_hour, end_hour))
                    .on_press_tx(move |s: &mut State, tx| {
                        open_calendar_hour(s, &slot_date, slot_start, tx);
                    }),
            );
        }

        let origin = day.start_ms + start_hour as i64 * 3_600_000;
        let future_top = ms_to_px(now_ms - origin).max(0.0);
        if future_top < total_height {
            let date = day.date.clone();
            day_col = day_col.child(
                el().key(format!("cal-future-{}", day.date))
                    .pin(Some(0.0), Some(future_top), Some(0.0), Some(0.0))
                    .fill(fill_1())
                    .border_sides([1.0, 0.0, 0.0, 0.0], line())
                    .role("button")
                    .cursor(rune::Cursor::NotAllowed)
                    .label(only_until_now())
                    .help(only_until_now())
                    .tab_always(true)
                    .focusable(true)
                    .press_on_return()
                    .on_drag(range_drag(date.clone(), day_idx, day.start_ms, start_hour, end_hour))
                    .on_press_tx(move |s: &mut State, tx| {
                        let now = calendar_cutoff(s, tx.clock());
                        // A minute may have elapsed since this shaded region was drawn.
                        let point = tx.press_point().map(|p| {
                            origin + px_to_ms(p.window_y - s.time.calendar_bounds[1])
                        }).unwrap_or(now);
                        let start = if point >= now {
                            point
                        } else {
                            origin + (point - origin).div_euclid(3_600_000) * 3_600_000
                        };
                        open_calendar_range(s, &date, start, start + 3_600_000, now, tx);
                    }),
            );
        }

        // Render entry blocks positioned by start/end
        for block in &day.blocks {
            let entry = &block.entry;
            let origin_ms = day.start_ms + start_hour as i64 * 3_600_000;
            let top = ms_to_px(block.start_ms - origin_ms).max(0.0);
            let height = ms_to_px(block.end_ms - block.start_ms).max(20.0);
            let overlap = block.lanes > 1;
            let hue = entry
                .project
                .as_ref()
                .and_then(|ep| data?.projects.iter().find(|p| p.slug == ep.slug))
                .map(|p| project_hue(data, p))
                .unwrap_or_else(strom);
            let border_color = if overlap { bernstein() } else { strom() };
            let locked = freeze_reason(entry, state.time.settings.as_ref(), zone, &[]).is_some();
            let can_drag = entry.ended_at.is_some()
                && !locked
                && !entry.week.as_ref().is_some_and(|w| w.state == "submitted");

            let click_id = entry.id.clone();
            let open_entry = move |s: &mut State| s.time.calendar_entry = Some(click_id.clone());

            let time_text = format!(
                "{}–{}",
                clock_time(&entry.started_at, zone),
                entry
                    .ended_at
                    .as_deref()
                    .map(|e| clock_time(e, zone))
                    .unwrap_or_else(|| messages::desktop_time_running_lower().into()),
            );

            let mut card = col()
                .key(format!("cal-block-{}", entry.id))
                .role("button")
                .label(format!("{} · {time_text}", entry_label(entry)))
                .help(format!(
                    "{}{}",
                    entry_label(entry),
                    if overlap { messages::desktop_time_overlap_suffix() } else { "" }
                ))
                .focusable(true)
                .press_on_return()
                .grow(1.0)
                .min_w(0.0)
                .h(height)
                .px(6.0)
                .py(3.0)
                .radius(8.0)
                .fill(hue.alpha(0.22))
                .border_sides([0.0, 0.0, 0.0, 2.0], border_color)
                .hover_fill(hue.alpha(0.32))
                .on_press(open_entry.clone())
                .child(label(entry_label(entry), KEY, text_1()).truncate())
                .children((height >= 32.0).then(|| label(time_text, KEY, text_2()).truncate()));

            if can_drag {
                let e = entry.clone();
                card = card.on_drag(move |s: &mut State, drag, tx| {
                    handle_calendar_drag(s, drag, CalendarDragMode::Move, &e, day_idx, tx);
                });
                for (mode, edge, top, bottom, endpoint, clipped) in [
                    (CalendarDragMode::Start, "start", Some(0.0), None, Some(entry.started_at.as_str()), block.start_ms),
                    (CalendarDragMode::End, "end", None, Some(0.0), entry.ended_at.as_deref(), block.end_ms),
                ] {
                    if endpoint.and_then(crate::api::parse_time).map(|t| t.timestamp_millis()) != Some(clipped) {
                        continue;
                    }
                    let e = entry.clone();
                    card = card.child(el().key(format!("cal-resize-{edge}-{}", entry.id))
                        .pin(Some(0.0), top, Some(0.0), bottom).h(6.0).cursor(rune::Cursor::ResizeNs)
                        .on_press(open_entry.clone())
                        .on_drag(move |s: &mut State, drag, tx| {
                            handle_calendar_drag(s, drag, mode, &e, day_idx, tx);
                        }));
                }
            }

            let mut lane_row = row()
                .pin(Some(2.0), Some(top), Some(2.0), None)
                .h(height)
                .gap(2.0);
            if block.lane > 0 {
                lane_row = lane_row.child(el().grow(block.lane as f32));
            }
            lane_row = lane_row.child(card);
            let trailing = block.lanes.saturating_sub(block.lane + 1);
            if trailing > 0 {
                lane_row = lane_row.child(el().grow(trailing as f32));
            }
            day_col = day_col.child(lane_row);
        }

        // Show the empty-week example only after its whole interval has elapsed.
        let hint_start = day.start_ms + 10 * 3_600_000;
        let hint_day = if dates.contains(&today) { &today } else { week };
        if entries.is_empty() && &day.date == hint_day && hint_start + 3_600_000 <= now_ms {
            let g_date = day.date.clone();
            day_col = day_col.child(
                row()
                    .key("cal-ghost-block")
                    .role("button")
                    .label(messages::desktop_time_drag_here())
                    .focusable(true)
                    .press_on_return()
                    .pin(Some(4.0), Some((10usize.saturating_sub(start_hour)) as f32 * HOUR_HEIGHT), Some(4.0), None)
                    .h(HOUR_HEIGHT)
                    .px(8.0)
                    .center_y()
                    .radius(8.0)
                    .border(1.0, strom().alpha(0.45))
                    .fill(strom().alpha(0.06))
                    .hover_fill(strom().alpha(0.14))
                    .on_drag(range_drag(g_date.clone(), day_idx, day.start_ms, start_hour, end_hour))
                    .on_press_tx(move |s: &mut State, tx| {
                        open_calendar_hour(s, &g_date, hint_start, tx);
                    })
                    .child(label(messages::desktop_time_drag_here(), KEY, text_2())),
            );
        }

        if let Some(d) = state.time.calendar_drag.as_ref().filter(|d| d.day == day_idx) {
            let origin = day.start_ms + start_hour as i64 * 3_600_000;
            let interval = format!(
                "{}–{}",
                clock_time(&ms_to_iso(d.start_ms), zone),
                clock_time(&ms_to_iso(d.end_ms), zone),
            );
            day_col = day_col.child(
                col().key("cal-drag-preview")
                    .pin(Some(2.0), Some(ms_to_px(d.start_ms - origin).max(0.0)), Some(2.0), None)
                    .h(ms_to_px(d.end_ms.min(day.end_ms) - d.start_ms.max(origin)).max(20.0))
                    .radius(8.0)
                    .fill(fill_2())
                    .border(2.0, strom())
                    .child(label(interval, KEY, text_1()).wrap()),
            );
        }

        grid_cols = grid_cols.child(day_col);
    }

    let scroll_area = col()
        .key("calendar-scroll")
        .on_layout(|s: &mut State, rect| s.time.calendar_viewport = rect)
        .w_full()
        .h(540.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(row().w_full().child(ruler).child(grid_cols));

    let mut page = col().w_full().gap(10.0);
    if !state.time.calendar_hint_dismissed {
        page = page.child(
            row()
                .key("calendar-hint")
                .w_full()
                .px(12.0)
                .py(7.0)
                .gap(8.0)
                .center_y()
                .radius(10.0)
                .fill(fill_1())
                .border(1.0, line())
                .child(
                    label(
                        messages::desktop_time_calendar_help(),
                        KEY,
                        text_2(),
                    )
                    .grow(1.0)
                    .wrap(),
                )
                .child(ghost("cal-hint-close", messages::desktop_time_dismiss_help(), None, |s: &mut State, _| {
                    s.time.calendar_hint_dismissed = true;
                })),
        );
    }
    if let Some(Err(err)) = &state.time.day_entries {
        page = page.child(label(err.one_line(), META, glut()).wrap().role("status"));
    }
    page.child(
        tile(col().w_full().radius(18.0))
            .child(col_heads)
            .child(scroll_area),
    )
}

fn only_until_now() -> &'static str {
    messages::desktop_time_log_until_now()
}

fn until_now(day_start: i64, start: i64, end: i64, now: i64) -> Option<(i64, i64)> {
    if start >= now || day_start >= now {
        return None;
    }
    let end = end.min(now);
    Some((start.min(end - QUARTER_MS).max(day_start), end))
}

fn calendar_cutoff(s: &State, clock: f64) -> i64 {
    let now = s.time_now_at(clock);
    now - now.rem_euclid(60_000)
}

fn open_calendar_hour(s: &mut State, date: &str, start: i64, tx: &mut Tx) {
    open_calendar_range(s, date, start, start + 3_600_000, calendar_cutoff(s, tx.clock()), tx);
}

fn open_calendar_range(s: &mut State, date: &str, start: i64, end: i64, now: i64, tx: &mut Tx) {
    let zone = s.time_zone();
    let Some((start, end)) = until_now(midnight_ms(date, zone), start, end, now) else {
        s.notice(only_until_now(), false);
        return;
    };
    let seed = EntrySeed {
        date: Some(date.into()),
        start: Some(local_input(&ms_to_iso(start), zone)),
        end: Some(local_input(&ms_to_iso(end), zone)),
        ..Default::default()
    };
    s.time_open_log_modal(seed, tx);
}

fn range_drag(
    date: String,
    day: usize,
    day_start: i64,
    first: usize,
    last: usize,
) -> impl Fn(&mut State, &mut Drag, &mut Tx) {
    move |s, drag, tx| {
        let origin = day_start + first as i64 * 3_600_000;
        let now = calendar_cutoff(s, tx.clock());
        if drag.phase == Phase::Down {
            // Keep the original anchor and the cutoff it was pressed against in grid points.
            let anchor = drag.window_point()[1] - s.time.calendar_bounds[1];
            drag.set_data_xy([anchor, ms_to_px(now - origin)]);
        }
        if !track_pointer(s, drag) {
            return;
        }
        let [anchor_px, cutoff_at_press] = drag.data_xy();
        let anchor = px_to_ms(anchor_px);
        if anchor_px >= cutoff_at_press || origin + anchor >= now {
            if drag.phase == Phase::Up && drag.dx.hypot(drag.dy) >= 4.0 {
                s.notice(only_until_now(), false);
            }
            return;
        }
        if drag.dy.abs() < 4.0 {
            return;
        }
        let (a, b) = draw_range(
            anchor,
            anchor + px_to_ms(drag.dy),
            (last - first) as i64 * 3_600_000,
        );
        let start = (origin + a).min(now - 1);
        let end = origin + b;
        match drag.phase {
            Phase::Move => {
                s.time.calendar_drag = until_now(day_start, start, end, now)
                    .map(|(start_ms, end_ms)| CalendarDrag { day, start_ms, end_ms });
            }
            Phase::Up => open_calendar_range(s, &date, start, end, now, tx),
            Phase::Down => {}
        }
    }
}

fn track_pointer(state: &mut State, drag: &Drag) -> bool {
    state.time.calendar_drag = None;
    let active = match drag.phase {
        Phase::Down => {
            state.time.calendar_pointer_down = true;
            false
        }
        Phase::Move => state.time.calendar_pointer_down,
        Phase::Up => std::mem::take(&mut state.time.calendar_pointer_down) && !drag.cancelled(),
    };
    let [x, y] = drag.window_point();
    active && [state.time.calendar_bounds, state.time.calendar_viewport, state.time.page_viewport]
        .into_iter()
        .all(|[left, top, w, h]| x >= left && x < left + w && y >= top && y < top + h)
}

fn day_under_pointer([left, _, width, _]: [f32; 4], x: f32) -> usize {
    (((x - left) * 7.0 / width) as usize).min(6)
}

fn draw_range(anchor: i64, point: i64, limit: i64) -> (i64, i64) {
    let a = snap_calendar(anchor.min(point)).clamp(0, limit - QUARTER_MS);
    (
        a,
        snap_calendar(anchor.max(point)).clamp(a + QUARTER_MS, limit),
    )
}

fn move_until_now(start: i64, length: i64, now: i64) -> (i64, i64) {
    let end = (start + length).min(now);
    (end - length, end)
}

fn resize(
    mode: CalendarDragMode,
    start: i64,
    end: i64,
    offset: i64,
    first: i64,
    last: i64,
) -> (i64, i64) {
    match mode {
        CalendarDragMode::Start => (
            snap_calendar(start + offset)
                .max(first)
                .min(end - QUARTER_MS),
            end,
        ),
        CalendarDragMode::End => (
            start,
            snap_calendar(end + offset)
                .max(start + QUARTER_MS)
                .min(last),
        ),
        CalendarDragMode::Move => unreachable!(),
    }
}

fn handle_calendar_drag(
    state: &mut State,
    drag: &Drag,
    mode: CalendarDragMode,
    entry: &TimeEntry,
    origin: usize,
    tx: &mut Tx,
) {
    if !track_pointer(state, drag) {
        return;
    }
    let movement = if mode == CalendarDragMode::Move { drag.dx.hypot(drag.dy) } else { drag.dy.abs() };
    let click_slop = if drag.touch() { 8.0 } else { 4.0 };
    if movement <= click_slop {
        return;
    }
    let Some(start) = crate::api::parse_time(&entry.started_at).map(|t| t.timestamp_millis())
    else {
        return;
    };
    let Some(end) = entry
        .ended_at
        .as_deref()
        .and_then(crate::api::parse_time)
        .map(|t| t.timestamp_millis())
    else {
        return;
    };
    let zone = state.time_zone();
    let now = calendar_cutoff(state, tx.clock());
    let day = if mode == CalendarDragMode::Move {
        let day = day_under_pointer(state.time.calendar_bounds, drag.window_point()[0]);
        let today = local_date(&ms_to_iso(now), zone);
        let Some(eligible) = (0..=day).rev().find(|&i| plus_days(&state.time.week, i as i64) <= today) else {
            return;
        };
        eligible
    } else {
        origin
    };
    let date = plus_days(&state.time.week, day as i64);
    let first = midnight_ms(&date, zone);
    let last = midnight_ms(&plus_days(&date, 1), zone);
    let offset = px_to_ms(drag.dy);
    let (a, b) = if mode == CalendarDragMode::Move {
        let mut anchor = start;
        if day != origin {
            let start_date = plus_days(&local_date(&entry.started_at, zone), day as i64 - origin as i64);
            let local = local_input(&entry.started_at, zone);
            let parse = |value: &str, later| {
                date_time_iso(value, zone, later, true)
                    .ok()
                    .and_then(|iso| crate::api::parse_time(&iso))
                    .map(|t| t.timestamp_millis())
            };
            let later = parse(&local, false).is_some_and(|t| start - t >= 60_000);
            let Some(moved) = parse(
                &format!("{start_date}T{}", clock_time(&entry.started_at, zone)),
                later,
            ) else {
                return;
            };
            anchor = moved + start.rem_euclid(60_000);
        }
        let length = end - start;
        let a = if drag.dy.abs() < 4.0 {
            anchor
        } else {
            let origin_day = midnight_ms(&plus_days(&state.time.week, origin as i64), zone);
            // Bound the start for the first segment, or the grabbed point for a continuation.
            let grab = if start < origin_day {
                (origin_day - start + px_to_ms(drag.start_y)).clamp(0, length - 1)
            } else {
                0
            };
            let earliest = (first - grab + QUARTER_MS - 1).div_euclid(QUARTER_MS) * QUARTER_MS;
            let latest = (last - grab - 1).div_euclid(QUARTER_MS) * QUARTER_MS;
            snap_calendar(anchor + offset).clamp(earliest, latest)
        };
        move_until_now(a, length, now)
    } else {
        resize(mode, start, end, offset, first, last.min(now))
    };
    if state
        .time
        .settings
        .as_ref()
        .and_then(|s| s.locked_until.as_ref())
        .is_some_and(|l| local_date(&ms_to_iso(a), zone) <= *l)
    {
        return;
    }
    match drag.phase {
        Phase::Move => {
            state.time.calendar_drag = Some(CalendarDrag {
                day,
                start_ms: a,
                end_ms: b,
            })
        }
        Phase::Up if (a, b) != (start, end) => state.submit(
            Edit::Time(TimeEdit::Update {
                id: entry.id.clone(),
                project: None,
                task: None,
                description: None,
                billable: None,
                start: Some(ms_to_iso(a)),
                end: Some(ms_to_iso(b)),
            }),
            Submitted::Time(TimeSubmitted::UpdateEntry),
            tx,
        ),
        _ => {}
    }
}

#[cfg(test)]
mod gesture_tests {
    use super::*;

    #[test]
    fn calendar_range_stops_at_now_and_rejects_future_starts() {
        let q = QUARTER_MS;
        assert_eq!(until_now(0, 4*q, 8*q, 9*q), Some((4*q, 8*q)));
        assert_eq!(until_now(0, 4*q, 8*q, 6*q), Some((4*q, 6*q)));
        assert_eq!(until_now(0, 6*q, 8*q, 6*q+60_000), Some((5*q+60_000, 6*q+60_000)));
        assert_eq!(until_now(0, 8*q, 10*q, 6*q), None);
        assert_eq!(until_now(8*q, 8*q, 10*q, 6*q), None);
    }

    #[test]
    fn moves_keep_duration_and_resizes_keep_start_at_the_cutoff() {
        let q = QUARTER_MS;
        let now = 12 * q + 60_000;
        assert_eq!(move_until_now(20 * q, 4 * q, now), (now - 4 * q, now));
        assert_eq!(resize(CalendarDragMode::End, 4*q, 8*q, 8*q, 0, now), (4*q, now));
        assert_eq!(resize(CalendarDragMode::End, now-60_000, now, q, 0, now), (now-60_000, now));
    }

    #[test]
    fn hit_tests_the_pointer_against_the_rendered_columns() {
        for width in [552.0, 932.0, 1400.0] {
            for day in 0..7 {
                for fraction in [0.01, 0.5, 0.99] {
                    let x = 89.0 + width * (day as f32 + fraction) / 7.0;
                    assert_eq!(day_under_pointer([89.0, 0.0, width, 800.0], x), day);
                }
            }
        }
    }

    #[test]
    fn only_the_dragged_endpoint_changes() {
        let q = QUARTER_MS;
        assert_eq!(
            resize(CalendarDragMode::Start, 4 * q, 10 * q, q, 0, 96 * q),
            (5 * q, 10 * q)
        );
        assert_eq!(
            resize(CalendarDragMode::End, 4 * q, 10 * q, q, 0, 96 * q),
            (4 * q, 11 * q)
        );
    }

    #[test]
    fn drawing_backwards_and_forwards_seeds_the_same_interval() {
        let q = QUARTER_MS;
        assert_eq!(draw_range(12 * q, 5 * q, 96 * q), (5 * q, 12 * q));
        assert_eq!(draw_range(5 * q, 12 * q, 96 * q), (5 * q, 12 * q));
        assert_eq!(draw_range(5 * q, 5 * q, 96 * q), (5 * q, 6 * q));
    }
}

#[cfg(test)]
mod calendar_input_tests {
    use super::*;
    use crate::api::Api;
    use rune::{Cx, Env, Key, KeyEvent, Runtime};

    const WEEK: &str = "2026-03-02";

    fn instant(day: i64, time: &str) -> i64 {
        let iso = iso_time_with_clock(&plus_days(WEEK, day), time, DEFAULT_ZONE).unwrap();
        crate::api::parse_time(&iso).unwrap().timestamp_millis()
    }

    fn calendar(start: i64, end: i64, now: i64) -> Runtime<State> {
        let mut state = State::new();
        let mut mock = crate::mock::Mock::new();
        state.model.data = mock.snapshot().ok();
        let mut entry = mock
            .time
            .entries
            .iter()
            .find(|e| e.id == "te-3")
            .unwrap()
            .clone();
        entry.started_at = ms_to_iso(start);
        entry.ended_at = Some(ms_to_iso(end));
        entry.week = None;
        mock.time.entries = vec![entry.clone()];
        state.mock = Some(mock);
        state.time.week = WEEK.into();
        state.time.calendar_hint_dismissed = true;
        state.time.clock = Some(crate::time::TimerClock {
            server_ms: now,
            received_clock: 0.0,
        });
        state.time.day_entries = Some(Ok(TimeListPage {
            entries: vec![entry],
            before: None,
        }));
        let size = match crate::i18n::lang() {
            crate::i18n::Lang::En => (900.0, 700.0),
            crate::i18n::Lang::De => (1280.0, 800.0),
        };
        state.time.page_viewport = [0.0, 0.0, size.0, size.1];
        let mut rt = Runtime::new(
            state,
            |s, _: &mut Cx<State>| calendar_view(s),
            size,
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(0.0);
        rt
    }

    fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap()
            .rect
    }

    fn center(rt: &Runtime<State>, key: &str) -> (f32, f32) {
        let [x, y, w, h] = rect(rt, key);
        (x + w / 2.0, y + h / 2.0)
    }

    fn daytime() -> Runtime<State> {
        calendar(
            instant(1, "09:07"),
            instant(1, "10:30"),
            instant(2, "14:23") + 48_000,
        )
    }

    #[test]
    fn tab_and_enter_on_future_region_explain_cutoff() {
        let mut rt = daytime();
        rt.set_full_keyboard_access(false);
        let key = "cal-future-2026-03-04";
        for _ in 0..30 {
            rt.key(KeyEvent {
                key: Key::Tab,
                mods: Default::default(),
            });
            rt.frame(0.0);
            if rt
                .elements()
                .iter()
                .any(|e| e.focused && e.key.as_deref() == Some(key))
            {
                break;
            }
        }
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.focused && e.key.as_deref() == Some(key))
        );
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Default::default(),
        });
        rt.frame(0.01);
        assert_eq!(
            rt.state.activity.notice.as_ref().map(|n| n.0.as_str()),
            Some(only_until_now())
        );
        assert!(rt.state.time.modal_entry.is_none());
    }

    #[test]
    fn click_on_either_edge_opens_the_entry() {
        for edge in ["start", "end"] {
            let mut rt = daytime();
            let (x, y) = center(&rt, &format!("cal-resize-{edge}-te-3"));
            rt.pointer_down(x, y);
            rt.frame(0.01);
            rt.pointer_up(x, y);
            rt.frame(0.01);
            assert_eq!(
                rt.state.time.calendar_entry.as_deref(),
                Some("te-3"),
                "{edge}"
            );
        }
    }

    #[test]
    fn resize_slop_separates_click_from_write() {
        for (touch, dy, click) in [
            (false, 4.0, true),
            (false, 5.0, false),
            (true, 5.0, true),
            (true, 9.0, false),
        ] {
            let mut rt = daytime();
            let [left, top, width, _] = rect(&rt, "cal-resize-start-te-3");
            let (x, y) = (left + width / 2.0, top + 0.5);
            if touch {
                use rune::TouchPhase;
                rt.touch(1, TouchPhase::Started, x, y, 0.0);
                rt.frame(0.01);
                rt.touch(1, TouchPhase::Moved, x, y + dy, 0.01);
                rt.frame(0.01);
                rt.touch(1, TouchPhase::Ended, x, y + dy, 0.02);
            } else {
                rt.pointer_down(x, y);
                rt.frame(0.01);
                rt.pointer_move(x, y + dy);
                rt.frame(0.01);
                rt.pointer_up(x, y + dy);
            }
            rt.frame(0.01);
            assert_eq!(rt.state.time.calendar_entry.is_some(), click);
            assert_eq!(
                rt.state.mock.as_ref().unwrap().time.entries[0].started_at,
                ms_to_iso(instant(1, if click { "09:07" } else { "09:15" }))
            );
        }
    }

    #[test]
    fn drag_leaves_and_reenters_scrolled_grid_then_releases_over_ruler() {
        let mut rt = daytime();
        let [left, top, _, _] = rect(&rt, "cal-columns");
        rt.wheel(left + 30.0, top + 50.0, -50.0);
        for _ in 0..15 {
            rt.frame(0.04);
        }
        assert!(rect(&rt, "cal-columns")[1] < top);
        let (x, y) = center(&rt, "cal-block-te-3");
        rt.pointer_down(x, y);
        rt.frame(0.01);
        for (px, py, visible) in [
            (x + 10.0, y, true),
            (x, top - 1.0, false),
            (x, y + 15.0, true),
            (left - 10.0, y, false),
        ] {
            rt.pointer_move(px, py);
            rt.frame(0.01);
            assert_eq!(rt.state.time.calendar_drag.is_some(), visible);
        }
        rt.pointer_up(left - 10.0, y);
        rt.frame(0.01);
        assert!(rt.state.undo.is_none());
    }

    #[test]
    fn drag_started_in_future_explains_the_cutoff_on_release() {
        let mut rt = calendar(
            instant(1, "09:00"),
            instant(1, "10:00"),
            instant(2, "07:10"),
        );
        let [left, top, _, _] = rect(&rt, "cal-future-2026-03-04");
        let (x, y) = (left + 10.0, top + PX_PER_MINUTE);
        rt.pointer_down(x, y);
        rt.frame(0.01);
        rt.pointer_move(x + 25.0, y);
        rt.frame(0.1);
        rt.pointer_up(x + 25.0, y);
        rt.frame(0.01);
        assert!(rt.state.time.modal_entry.is_none());
        assert_eq!(
            rt.state.activity.notice.as_ref().map(|n| n.0.as_str()),
            Some(only_until_now())
        );
    }

    #[test]
    fn elapsed_part_of_idle_future_overlay_opens_with_fresh_workspace_time() {
        let mut rt = calendar(
            instant(1, "09:00"),
            instant(1, "10:00"),
            instant(2, "07:10"),
        );
        let [x, y, _, _] = rect(&rt, "cal-future-2026-03-04");
        rt.frame(180.0);
        rt.pointer_down(x + 10.0, y + PX_PER_MINUTE);
        rt.frame(0.01);
        rt.pointer_up(x + 10.0, y + PX_PER_MINUTE);
        rt.frame(0.01);
        let form = rt
            .state
            .time
            .modal_entry
            .as_ref()
            .expect("07:11 is now in the past");
        assert_eq!(form.end.text, "2026-03-04T07:13");
    }

    #[test]
    fn move_preview_and_release_share_whole_minute_cutoff() {
        let mut rt = daytime();
        let (x, y) = center(&rt, "cal-block-te-3");
        let width = rect(&rt, "cal-columns")[2] / 7.0;
        rt.pointer_down(x, y);
        rt.frame(0.01);
        rt.pointer_move(x + width, y + 6.0 * HOUR_HEIGHT);
        rt.frame(0.01);
        assert_eq!(
            rt.state.time.calendar_drag.as_ref().unwrap().end_ms,
            instant(2, "14:23")
        );
        rt.frame(60.0);
        rt.pointer_up(x + width, y + 6.0 * HOUR_HEIGHT);
        rt.frame(0.01);
        let entries = &rt.state.mock.as_ref().unwrap().time.entries;
        assert_eq!(entries[0].ended_at, Some(ms_to_iso(instant(2, "14:24"))));
    }

    #[test]
    fn horizontal_resize_and_return_to_original_height_leave_unsnapped_start_alone() {
        for detour in [0.0, 25.0] {
            let mut rt = daytime();
            let (x, y) = center(&rt, "cal-resize-start-te-3");
            rt.pointer_down(x, y);
            rt.frame(0.01);
            rt.pointer_move(x + 12.0, y + detour);
            rt.frame(0.01);
            rt.pointer_move(x + 12.0, y);
            rt.frame(0.01);
            rt.pointer_up(x + 12.0, y);
            rt.frame(0.01);
            assert_eq!(
                rt.state.mock.as_ref().unwrap().time.entries[0].started_at,
                ms_to_iso(instant(1, "09:07"))
            );
            assert!(rt.state.undo.is_none());
        }
    }

    #[test]
    fn calendar_moves_respect_segment_bounds_and_cutoff() {
        #[rustfmt::skip]
        let cases = [
            // Start day/time, end on Tuesday, grab on Tuesday, drop day/time, expected start and end.
            (1, "00:00", "08:00", "04:00", 2, "01:00", (2, "00:00"), (2, "08:00")),
            (1, "09:00", "10:30", "09:30", 2, "14:00", (2, "13:30"), (2, "15:00")),
            (0, "23:00", "03:00", "01:00", 1, "03:00", (1, "01:00"), (1, "05:00")),
            (0, "23:00", "03:00", "00:10", 1, "00:01", (0, "23:00"), (1, "03:00")),
            (0, "23:00", "03:00", "01:00", 2, "01:00", (1, "23:00"), (2, "03:00")),
            (1, "09:00", "10:30", "09:30", 3, "14:00", (3, "12:53"), (3, "14:23")),
        ];
        for (start_day, start_clock, end_clock, grab, day, drop_clock, from, to) in cases {
            let start = instant(start_day, start_clock);
            let mut rt = calendar(start, instant(1, end_clock), instant(3, "14:23") + 48_000);
            if start_day == 0 {
                for (edge, day) in [("start", WEEK), ("end", "2026-03-03")] {
                    let key = format!("cal-resize-{edge}-te-3");
                    let handles: Vec<_> = rt
                        .elements()
                        .into_iter()
                        .filter(|e| e.key.as_deref() == Some(&key))
                        .collect();
                    assert_eq!(handles.len(), 1);
                    assert!(handles[0].path.contains(&format!("cal-day-{day}/")));
                }
            }
            let segment = rt
                .elements()
                .into_iter()
                .find(|e| {
                    e.key.as_deref() == Some("cal-block-te-3")
                        && e.path.contains("cal-day-2026-03-03/")
                })
                .unwrap()
                .rect;
            let x = segment[0] + segment[2] / 2.0;
            let y = segment[1] + ms_to_px(instant(1, grab) - start.max(instant(1, "00:00")));
            let target_x = x + (day - 1) as f32 * rect(&rt, "cal-columns")[2] / 7.0;
            let target_y = y + ms_to_px(instant(1, drop_clock) - instant(1, grab));
            rt.pointer_down(x, y);
            rt.frame(0.01);
            rt.pointer_move(target_x, target_y);
            rt.frame(0.01);
            let expected = (instant(from.0, from.1), instant(to.0, to.1));
            let preview = rt.state.time.calendar_drag.as_ref().unwrap();
            assert_eq!(
                (preview.start_ms, preview.end_ms),
                expected,
                "{grab} to {drop_clock}"
            );
            rt.pointer_up(target_x, target_y);
            rt.frame(0.01);
            let entry = &rt.state.mock.as_ref().unwrap().time.entries[0];
            assert_eq!(entry.started_at, ms_to_iso(expected.0));
            assert_eq!(entry.ended_at, Some(ms_to_iso(expected.1)));
        }
    }
}
