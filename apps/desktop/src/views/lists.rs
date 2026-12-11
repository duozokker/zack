use crate::i18n::messages;
use super::*;
use crate::{
    Pick, Picker,
    api::{Edit, Priority, Status, Task},
};
use chrono::Utc;
use rune::ScrollSpec;
use std::f32::consts::PI;

pub fn view(state: &State, look: Look, window_width: f32) -> El {
    let screen = state.model.screen;
    let tasks = state.model.tasks();
    let data = state.model.data.as_ref();
    let header = match screen {
        Screen::Today => {
            let done = data.map_or(0, |d| d.done.len());
            let total = done + tasks.iter().filter(|t| t.status != crate::api::Status::Draft).count();
            let blocks = (total <= 16).then(|| {
                let mut blocks = row().gap(4.0).center_y();
                for _ in 0..done {
                    blocks = blocks.child(day_block(None));
                }
                for task in tasks
                    .iter()
                    .filter(|t| t.status != crate::api::Status::Draft)
                {
                    blocks = blocks.child(super::context::task(day_block(Some(task)), task));
                }
                blocks
            });
            let progress = row()
                .key("day-blocks")
                .gap(12.0)
                .center_y()
                .pb(4.0)
                .children(blocks)
                .child(
                    row()
                        .gap(4.0)
                        .child(label(done.to_string(), META_STRONG, text_1()))
                        .child(label(messages::desktop_lists_completed_total(total), META, text_2())),
                );
            // As on the web: one link swaps the day's tasks for the routines and back.
            let routines = state.heute_routines_shown();
            let switch = if routines {
                super::asse::text_link("heute-routinen", messages::desktop_lists_back_to_today(), |s, _| s.hide_heute_routines())
            } else {
                super::asse::text_link("heute-routinen", messages::desktop_lists_routines(), |s, tx| s.show_heute_routines(tx))
            };
            header(messages::nav_today(), Some(long_date(today_date())), Some(
                col().gap(8.0).items_end()
                    .child(row().gap(8.0).center_y()
                        .child(switch)
                        .children(super::time::today_time(state))
                        .child(super::capture::button()))
                    .child(progress),
            ))
        }
        Screen::Pinnwand => header(
            messages::nav_pinboard(),
            Some(messages::desktop_lists_pinboard_count(tasks.len() as i64)),
            None,
        ),
        Screen::Backlog => header(
            messages::labels_status_backlog(),
            Some(messages::desktop_lists_backlog_count(tasks.len())),
            None,
        ),
        Screen::Project => {
            let project = state.model.current_project();
            let name = project.map_or(messages::labels_field_project(), |p| p.name.as_str());
            let tier = project.and_then(|p| p.tier.as_deref()).map(|tier| match tier {
                "firma" => messages::labels_tier_company(),
                "beratung" => messages::labels_tier_consulting(),
                _ => messages::labels_side_product(),
            });
            header(
                name,
                Some(messages::desktop_lists_project_open_count(tasks.len(), tier.unwrap_or(messages::labels_field_project()))),
                Some(browser_button()),
            )
        }
        _ => header(
            messages::desktop_lists_all_tasks(),
            Some(messages::desktop_lists_open_in_team(if state.model.board {
                tasks.iter().filter(|task| crate::list_tools::BOARD.contains(&task.status)).count()
            } else { tasks.len() })),
            Some(
                row()
                    .gap(8.0)
                    .child(segmented(state)),
            ),
        ),
    };
    let mut column = col()
        .w_full()
        .max_w(if screen == Screen::Alle && (state.model.board || state.model.table || state.model.graph) { 1180.0 } else { COLUMN + 32.0 })
        .grow(1.0)
        .min_h(0.0)
        .child(header)
        .children((screen == Screen::Today).then(|| super::areas::setup_link(state)).flatten());
    if screen == Screen::Alle && !state.model.graph {
        column = column.child(filters(state));
    }
    let list = if state.heute_routines_shown() {
        super::pages::scroller("heute-routinen-scroll")
            .child(super::asse_routines::page_view(state, false))
    } else if screen == Screen::Alle && state.model.graph {
        super::pages::scroller("alle-graph-scroll").child(super::graph::view(state, data.unwrap()))
    } else if screen == Screen::Alle && state.model.board {
        col().w_full().grow(1.0).min_h(0.0).gap(8.0)
            .child(board(state, &tasks, look))
            .child(super::list_tools::board_done(state))
    } else if screen == Screen::Alle && state.model.table {
        let rail = if state.shell.compact { COMPACT_RAIL } else { RAIL };
        super::list_tools::table(state, &tasks, window_width - rail - 56.0)
    } else {
        list(state, &tasks, look)
    };
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(28.0)
        .items_center()
        .child(column.child(list))
}

/// Room under the last row so it rests above the floating "Neue Aufgabe" pill (52 pt tall,
/// 18 pt off the bottom) when the list is scrolled to its end.
const PILL_CLEARANCE: f32 = 104.0;

/// Rows fade into the background over the bottom 96 pt while more of the list hides below, so
/// text never runs into the pill; the top fades softly once rows scroll under the header.
pub(super) fn under_pill() -> rune::ScrollFade {
    // The pill covers the bottom ~70 pt of the 96: keep rows almost clear there, then ramp up.
    let end = rune::ScrollFade::strength(96.0).full_at(32.0).stops(&[(0.7, 0.08), (0.85, 0.45)]);
    rune::ScrollFade::strength(16.0).with_end(end)
}

fn list(state: &State, tasks: &[&Task], look: Look) -> El {
    let screen = state.model.screen;
    let mut list = col()
        .key(format!("{}-list", screen.key()))
        .role("list")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .gap(2.0)
        .pb(PILL_CLEARANCE)
        .scroll(ScrollSpec { stick_bottom: false })
        .scroll_fade(under_pill());
    if tasks.is_empty() {
        let caption = match screen {
            Screen::Pinnwand => messages::desktop_lists_empty_pinboard(),
            Screen::Alle if state.model.filter.active() => messages::desktop_lists_filtered_empty(),
            _ => messages::desktop_lists_all_done(),
        };
        list = list.child(empty(caption, "list-empty"));
        if screen == Screen::Backlog {
            list = list.child(super::list_tools::trash(state));
        }
        return list;
    }
    if screen == Screen::Alle {
        let keys = std::rc::Rc::new(tasks.iter().map(|task| (task.num, task.row_key())).collect::<Vec<_>>());
        let keys_for_label = keys.clone();
        let selected = keys.get(state.model.selected).map(|(_, key)| key.as_str());
        return list.child(col().key("all-task-rows").w_full().gap(2.0)
            .growth(rune::GrowthSpec::default())
            .virtual_selected_row(selected)
            .virtual_rows(keys.len(), 58.0,
                move |_: &State, index| keys_for_label[index].1.clone().into(),
                move |state: &State, index| {
                    let num = keys[index].0;
                    let data = state.model.data.as_ref().unwrap();
                    data.tasks.iter().chain(&state.model.all_done)
                        .find(|task| task.num == num)
                        .map_or_else(el, |task| task_row(state, task, index, look))
                },
            ));
    }
    let mut group = 0;
    for (index, task) in tasks.iter().enumerate() {
        let next = state.model.group(task);
        if next != group {
            group = next;
            let count = tasks.iter().filter(|t| state.model.group(t) == next).count();
            list = list.child(section(state.model.group_title(next), Some(count)));
        }
        list = list.child(task_row(state, task, index, look));
        if screen == Screen::Pinnwand {
            list = list.children(super::memo::player(state, task, "pinnwand").map(|player| row().pl(40.0).pb(8.0).child(player)));
        }
    }
    if screen == Screen::Backlog {
        list = list.child(super::list_tools::trash(state));
    }
    list
}

fn meta_line(state: &State, task: &Task, board: bool) -> El {
    let data = state.model.data.as_ref();
    let mut meta = row().gap(6.0).center_y().min_w(0.0);
    if board { meta = meta.flex_wrap(); }
    if task.voice_file_id.is_some() {
        meta = meta.child(icon(&icons::MIC, 13.0, text_3()).label(messages::desktop_lists_voice_note()));
    }
    if let Some(run) = state.active_runs.as_ref().and_then(|runs| runs.as_ref().ok())
        .and_then(|runs| runs.iter().find(|run| run.task == task.num && run.active)) {
        let agent = label(messages::desktop_lists_working_on_it(&run.handle), META, hex(SCHIMMER[0]));
        meta = meta.child(if board { agent.w_full().wrap_anywhere() } else { agent.truncate() });
    }
    if let Some(project) = data.and_then(|d| d.project(task)) {
        let dot = bead(project_hue(data, project), 6.0);
        let name = label(&project.name, META, text_3());
        meta = if board {
            meta.child(row().w_full().gap(6.0).center_y().child(dot)
                .child(name.w(0.0).grow(1.0).min_w(0.0).wrap_anywhere()))
        } else {
            meta.child(dot).child(name)
        };
    }
    meta = meta.children(super::time::task_row_meta(state, task, board));
    if task.side.as_deref() == Some("sales") {
        meta = meta.child(label(messages::labels_side_sales(), EYEBROW, text_2()).pl(2.0));
    }
    if board { return meta; }
    let note = task
        .blocker
        .as_ref()
        .map(|b| (b.as_str(), bernstein()))
        .or_else(|| {
            (state.model.screen == Screen::Backlog || state.model.screen == Screen::Pinnwand)
                .then(|| task.preview.as_deref().filter(|p| !p.trim().is_empty()))
                .flatten()
                .map(|p| (p, text_3()))
        });
    if let Some((note, color)) = note {
        let text = label(note.lines().next().unwrap_or_default(), META, color).pl(4.0).min_w(0.0);
        meta = meta.child(text.truncate());
    }
    meta
}

pub fn task_row(state: &State, task: &Task, index: usize, look: Look) -> El {
    let screen = state.model.screen;
    let selected = state.lists.selection.marked(task.num, state.model.selected == index);
    let finishing = state.finishing(&task.id);
    let draft = task.status == Status::Draft;
    let urgent = task.priority == Priority::High && !finishing;
    let mut item = row()
        .key(task.row_key())
        .role("listitem")
        .label(&task.title)
        .focusable(true)
        .press_on_return()
        .focus_ring(2.0, 1.0, strom().alpha(0.7))
        .a11y_selected(selected)
        .w_full()
        .h(56.0)
        .pl(16.0)
        .pr(14.0)
        .gap(14.0)
        .center_y()
        .radius(14.0)
        .fill(if selected { contrast().alpha(0.06) } else { Color::TRANSPARENT })
        .hover_fill(fill_1())
        .motion(rune::tok::motion::SNAPPY);
    if selected {
        item = lit(item);
    }
    if urgent {
        // The ember edge and a warm wash mark what burns.
        item = item
            .linear_gradient(
                PI / 2.0,
                [
                    (0.0, glut().alpha(0.13)),
                    (0.55, glut().alpha(0.035)),
                    (1.0, Color::TRANSPARENT),
                ],
            )
            .child(
                el().absolute(-1.0, 13.0)
                    .size(3.0, 30.0)
                    .radius(2.0)
                    .apply(|e| if plain() {
                        e.fill(glut())
                    } else {
                        e.linear_gradient(PI, [(0.0, hex("#ffd0b0")), (0.45, glut()), (1.0, hex("#ff3d6e"))])
                            .shadow(0.0, 10.0, glut().alpha(0.7))
                    }),
            );
    }
    if finishing && !look.reduced {
        item = item.transition(Transition::asymmetric(
            Transition::identity(),
            Transition::opacity().combined(Transition::scale(0.98)),
        ));
    }
    let check_task = task.clone();
    let mut check = el()
        .key(format!("check-{}", task.id))
        .size(26.0, 26.0)
        .center()
        .radius(999.0)
        .child(
            ring(task, 18.0, finishing)
                .motion(rune::Spring::new(0.32, 0.35))
                .scale(if finishing { 1.12 } else { 1.0 }),
        );
    if !draft && screen != Screen::Pinnwand {
        check = check
            .role("button")
            .label(messages::desktop_lists_complete())
            .help(messages::desktop_lists_complete())
            .focusable(true)
            .press_on_return()
            .hover_fill(fill_2())
            .press_scale(0.9)
            .on_press_tx(move |state: &mut State, tx| state.finish_by_click(check_task.clone(), tx));
    }
    item = item.child(check);
    let title_color = if draft || finishing { text_2() } else { text_1() };
    let mut title = rune::text(&task.title).font(TITLE).color(title_color);
    if finishing {
        title = title.strike(0, task.title.len(), Some(text_2()));
    }
    let mut heading = row().gap(6.0).center_y().min_w(0.0).child(title.min_w(0.0).truncate());
    if task.by_agent() {
        heading = heading.child(icon(&icons::SPARK, 11.0, hex(SCHIMMER[0])).label(messages::labels_weight_easy_hint()));
    }
    item = item.child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(heading)
            .child(meta_line(state, task, false)),
    );
    let mut right = row().gap(12.0).center_y();
    if draft {
        right = right.child(capsule(messages::labels_status_draft(), text_2()));
    }
    if task.status == Status::Review {
        right = right.child(capsule(messages::desktop_lists_approval(), glut()));
    }
    if screen == Screen::Backlog {
        if let Some(expiry) = task.expires_at {
            let days = ((expiry - Utc::now()).num_seconds().max(0) + 86_399) / 86_400;
            let caption = match days {
                0 => messages::desktop_lists_expired().to_string(),
                1 => messages::desktop_lists_expires_today().into(),
                n => messages::desktop_lists_days_left(n as i64),
            };
            right = right.child(label(caption, META, if days <= 1 { glut() } else { text_3() }));
        }
    }
    if let Some((due, today)) = task.due_on.as_deref().and_then(due_label) {
        right = right.child(if today {
            capsule(&due, text_1())
        } else {
            label(due, META, text_3())
        });
    }
    if matches!(screen, Screen::Project | Screen::Alle) {
        let data = state.model.data.as_ref();
        right = right.child(avatar(
            data.and_then(|d| d.actor(task.assignee_id.as_deref(), task.assignee.as_deref())),
            22.0,
        ));
    }
    right = right.child(weight_bars(task.weight.as_deref(), text_3()));
    if !finishing {
        right = right.children(super::time::task_row_timer_button(state, task));
    }
    if screen == Screen::Pinnwand {
        let claim = task.clone();
        right = right.child(ghost(
            &format!("claim-{}", task.id),
            messages::desktop_lists_claim(),
            Some(&icons::USER),
            move |state: &mut State, tx| state.submit(Edit::Claim(claim.clone()), crate::Submitted::None, tx),
        ));
    }
    if screen == Screen::Backlog {
        right = right.child(super::list_tools::backlog_actions(task));
    }
    item = item.child(right);
    let opened = task.clone();
    let item = item.on_press_tx(move |state: &mut State, tx| {
        state.press_task(opened.clone(), tx);
    });
    super::context::task(super::task_drag::source(item, state, task), task)
}

pub fn capsule(caption: &str, color: Color) -> El {
    el().h(22.0)
        .px(9.0)
        .center()
        .radius(999.0)
        .fill(contrast().alpha(0.08))
        .border(1.0, contrast().alpha(0.1))
        .child(label(caption, EYEBROW, color))
}

fn segmented(state: &State) -> El {
    let option = |key: &str, caption: &str, glyph: &'static rune::Icon, board: bool| {
        let table = key == "view-table";
        let active = !state.model.graph && state.model.table == table && state.model.board == board;
        let mut button = row()
            .key(key)
            .role("button")
            .label(caption)
            .a11y_selected(active)
            .focusable(true)
            .press_on_return()
            .h(28.0)
            .px(10.0)
            .gap(6.0)
            .center_y()
            .radius(999.0)
            .hover_fill(fill_1())
            .on_press_tx(move |state: &mut State, _| {
                state.model.graph = false;
                state.model.board = board;
                state.model.table = table;
                state.model.clamp_selection();
                state.refresh_list_data();
            })
            .child(icon(glyph, 14.0, if active { text_1() } else { text_3() }))
            .child(label(caption, META_STRONG, if active { text_1() } else { text_2() }));
        if active {
            button = lit(button.fill(contrast().alpha(0.06)));
        }
        button
    };
    row()
        .padding(2.0)
        .gap(2.0)
        .radius(999.0)
        .fill(shade(0.3))
        .border(1.0, line())
        .child(option("view-list", messages::desktop_lists_list(), &icons::ALL, false))
        .child(option("view-board", messages::desktop_lists_board(), &icons::BOARD, true))
        .child(option("view-table", messages::desktop_lists_table(), &icons::ALL, false))
        .child(super::projects::selected_button(ghost("view-graph", messages::desktop_lists_graph(), Some(&icons::LINK),
            State::show_alle_graph).h(28.0).px(10.0).help(crate::keys::hint("alle.graph")), state.model.graph))
}

fn filters(state: &State) -> El {
    let f = &state.model.filter;
    let data = state.model.data.as_ref();
    let person = f.person.as_ref().map(|handle| {
        data.and_then(|d| d.actor(None, Some(handle)))
            .map_or(handle.clone(), |a| a.display().to_string())
    });
    let project = f.project.as_ref().map(|slug| {
        data.and_then(|d| d.projects.iter().find(|p| &p.slug == slug))
            .map_or(slug.clone(), |p| p.name.clone())
    });
    let weight = f.weight.map(|w| crate::api::weight_label(Some(w)).to_string());
    let priority = f.priority.map(|p| p.label().to_string());
    let tag = f.tag.as_ref().map(|t| format!("#{t}"));
    let tier = f.tier.as_deref().map(|tier| match tier {
        "firma" => messages::labels_tier_company().into(), "produkt" => messages::labels_side_product().into(), _ => messages::labels_tier_consulting().into(),
    });
    let status = if f.show_done { Some(messages::nav_all().into()) } else { f.status.map(|status| status.label().into()) };
    let mut bar = row().w_full().px(16.0).pb(14.0).gap(8.0).center_y().flex_wrap();
    for (key, caption, value, pick) in [
        ("filter-person", messages::desktop_lists_person(), person, Pick::FilterPerson),
        ("filter-project", messages::labels_field_project(), project, Pick::FilterProject),
        ("filter-weight", messages::labels_field_weight(), weight, Pick::FilterWeight),
        ("filter-priority", messages::desktop_lists_priority(), priority, Pick::FilterPriority),
        ("filter-tag", messages::desktop_lists_day(), tag, Pick::FilterTag),
        ("filter-status", messages::desktop_lists_status(), status, Pick::FilterStatus),
        ("filter-tier", messages::desktop_lists_tier(), tier, Pick::FilterTier),
    ] {
        if (state.model.board && matches!(pick, Pick::FilterStatus)) || (f.project.is_some() && matches!(pick, Pick::FilterTier)) {
            continue;
        }
        let set = value.is_some();
        let mut chip = row()
            .key(key)
            .role("button")
            .label(caption)
            .focusable(true)
            .press_on_return()
            .h(30.0)
            .px(12.0)
            .gap(6.0)
            .center_y()
            .radius(999.0)
            .fill(if set { strom().alpha(0.16) } else { fill_1() })
            .border(1.0, if set { strom().alpha(0.5) } else { line() })
            .hover_border(line_strong())
            .press_scale(0.965)
            .focus_ring(2.0, 2.0, strom().alpha(0.7))
            .on_press_tx(move |state: &mut State, _| {
                state.picker = Some(Picker { pick: pick.clone(), selected: 0 })
            })
            .child(label(caption, META, text_3()));
        if let Some(value) = value {
            chip = chip.child(label(value, META_STRONG, text_1()));
        }
        bar = bar.child(chip.child(icon(&icons::CHEVRON, 12.0, text_3())));
    }
    if f.active() {
        bar = bar.child(ghost("filter-reset", messages::desktop_lists_reset(), None, |state: &mut State, _| {
            state.model.filter = Default::default()
        }));
    }
    bar
}

fn board(state: &State, tasks: &[&Task], look: Look) -> El {
    let columns = [
        (Status::Backlog, messages::labels_status_backlog()),
        (Status::Todo, messages::labels_status_todo()),
        (Status::Doing, messages::labels_status_doing()),
        (Status::Review, messages::desktop_lists_approval()),
    ];
    let data = state.model.data.as_ref();
    let mut board = row()
        .key("alle-board")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(8.0)
        .gap(12.0)
        .items_start();
    for (status, title) in columns {
        let cards: Vec<_> = tasks.iter().filter(|t| t.status == status).collect();
        let mut column = col()
            .key(format!("board-column-{status:?}"))
            .grow(1.0)
            .w(0.0)
            .min_w(0.0)
            .h_full()
            .gap(8.0)
            // No pill over the board: the columns only soften their edges.
            .pb(16.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .scroll_fade(rune::ScrollFade::strength(16.0))
            .child(
                row()
                    .h(28.0)
                    .px(6.0)
                    .gap(8.0)
                    .center_y()
                    .child(label(title, META_STRONG, text_2()))
                    .child(label(cards.len().to_string(), META, text_3())),
            );
        for task in cards {
            let opened = (*task).clone();
            let mut card = tile(
                col()
                    .key(format!("board-{}", task.id))
                    .role("button")
                    .label(&task.title)
                    .a11y_selected(state.lists.selection.marked(task.num, state.lists.board_selected == Some(task.num)))
                    .focusable(true)
                    .press_on_return()
                    .w_full()
                    .padding(12.0)
                    .gap(8.0)
                    .radius(14.0),
            )
            .hover_border(line_strong())
            .press_scale(0.98)
            .motion(rune::tok::motion::SNAPPY)
            .on_press_tx(move |state: &mut State, tx| {
                state.press_task(opened.clone(), tx);
            })
            .child(
                row()
                    .gap(8.0)
                    .items_start()
                    .child(ring(task, 14.0, false).mt(2.0))
                    .child(label(&task.title, META_STRONG, text_1()).wrap_anywhere().grow(1.0).min_w(0.0)),
            )
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(meta_line(state, task, true).w(0.0).grow(1.0))
                    .child(avatar(
                        data.and_then(|d| d.actor(task.assignee_id.as_deref(), task.assignee.as_deref())),
                        20.0,
                    )),
            );
            if let Some(reason) = task.blocker.as_deref() {
                card = card.child(label(reason, META, bernstein()).w_full().wrap());
            }
            if state.lists.selection.marked(task.num, state.lists.board_selected == Some(task.num)) {
                card = lit(card);
            }
            if task.priority == Priority::High {
                card = card.border(1.0, glut().alpha(0.45));
            }
            let card = super::task_drag::source(card, state, task);
            column = column.child(super::context::task(card, task));
        }
        board = board.child(super::list_tools::target(column, state, status));
    }
    let _ = look;
    board
}
