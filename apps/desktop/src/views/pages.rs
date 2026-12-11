use crate::i18n::messages;
use super::*;
use crate::api::{Actor, Status, Task};
use rune::ScrollSpec;

pub(super) fn page(key: &str, max: f32, content: El) -> El {
    col()
        .key(key)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(28.0)
        .items_center()
        .child(col().w_full().max_w(max).grow(1.0).min_h(0.0).child(content))
}

pub(super) fn scroller(key: &str) -> El {
    col()
        .key(key)
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .pb(96.0)
        .scroll(ScrollSpec { stick_bottom: false })
}

pub fn team(state: &State, look: Look) -> El {
    let Some(data) = state.model.data.as_ref() else { return el() };
    let doing = data.tasks.iter().filter(|t| t.status == Status::Doing).count();
    let review = data.tasks.iter().filter(|t| t.status == Status::Review).count();
    let free = data.tasks.iter().filter(|t| matches!(t.status, Status::Todo | Status::Doing | Status::Review)
        && t.assignee.is_none() && t.assignee_id.is_none()).count();
    let lede = messages::desktop_lists_team_summary(doing, free, review);
    let people: Vec<&Actor> = data
        .actors
        .iter()
        .filter(|a| !a.agent() && a.disabled_at.is_none())
        .collect();
    let mut left = col().grow(1.0).w(0.0).min_w(0.0).gap(16.0);
    let mut right = col().grow(1.0).w(0.0).min_w(0.0).gap(16.0);
    for (index, person) in people.iter().enumerate() {
        let card = person_card(state, person, look);
        if index % 2 == 0 {
            left = left.child(card);
        } else {
            right = right.child(card);
        }
    }
    page(
        "team",
        1100.0,
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(header(messages::nav_team(), Some(lede), Some(browser_button())))
            .child(scroller("team-grid").gap(14.0)
                .children(state.area_on("runner").then(|| super::task_detail::run_section(state, state.active_runs.as_ref(), true)).flatten())
                .children(super::invites::section(state))
                .child(row().w_full().px(8.0).gap(16.0).items_start().child(left).child(right))),
    )
}

fn mine<'a, 'b>(
    tasks: &'a [Task],
    actor: &'b Actor,
) -> impl Iterator<Item = &'a Task> + use<'a, 'b> {
    tasks.iter().filter(move |t| {
        t.assignee_id.as_deref() == Some(actor.id.as_str())
            || t.assignee.as_deref() == Some(actor.handle.as_str())
    })
}

fn team_groups<'a>(tasks: &[&'a Task]) -> [(&'static str, Color, Vec<&'a Task>, usize); 4] {
    let pick = |test: fn(&Task) -> bool| tasks.iter().copied().filter(|task| test(task)).collect();
    [
        (
            messages::desktop_lists_now(),
            text_2(),
            pick(|t| t.status == Status::Doing && t.blocker.is_none()),
            4,
        ),
        (
            messages::desktop_lists_up_next(),
            text_2(),
            pick(|t| t.status == Status::Todo && t.blocker.is_none()),
            3,
        ),
        (
            messages::desktop_lists_blocked(),
            bernstein(),
            pick(|t| t.blocker.is_some()),
            3,
        ),
        (
            messages::labels_status_review(),
            glut(),
            pick(|t| t.status == Status::Review && t.blocker.is_none()),
            3,
        ),
    ]
}

pub(crate) fn person_rows<'a>(data: &'a crate::api::Snapshot, person: &Actor) -> Vec<&'a Task> {
    let tasks: Vec<_> = mine(&data.tasks, person).collect();
    let mut rows: Vec<_> = team_groups(&tasks)
        .into_iter()
        .flat_map(|(_, _, rows, limit)| rows.into_iter().take(limit))
        .collect();
    for agent in data
        .actors
        .iter()
        .filter(|a| a.agent() && a.owner_id.as_deref() == Some(person.id.as_str()))
    {
        rows.extend(mine(&data.tasks, agent).find(|task| task.status == Status::Doing));
    }
    rows
}

fn task_line(state: &State, person: &Actor, task: &Task, note: Option<(&str, Color)>) -> El {
    let data = state.model.data.as_ref();
    let opened = task.clone();
    let owner = person.id.clone();
    let mut title = row().gap(8.0).center_y().min_w(0.0).grow(1.0);
    if task.priority == crate::api::Priority::High {
        title = title.child(el().size(3.0, 16.0).radius(2.0).fill(glut()).shadow(0.0, 8.0, glut().alpha(0.6)));
    }
    title = title.child(label(&task.title, STRONG, text_1()).truncate().min_w(0.0));
    let mut line = col()
        .key(format!("team-{}", task.id))
        .role("button")
        .label(&task.title)
        .focusable(true)
        .press_on_return()
        .w_full()
        .py(6.0)
        .px(8.0)
        .gap(2.0)
        .radius(10.0)
        .hover_fill(fill_1())
        .a11y_selected(state.lists.selection.ids.contains(&task.num))
        .fill(if state.lists.selection.ids.contains(&task.num) {
            strom().alpha(0.13)
        } else {
            Color::TRANSPARENT
        })
        .on_press_tx(move |s: &mut State, tx| {
            s.lists.team_owner = Some(owner.clone());
            s.press_task(opened.clone(), tx)
        })
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(title)
                .children(data.and_then(|d| d.project(task)).map(|p| {
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(bead(project_hue(data, p), 6.0))
                        .child(label(&p.name, META, text_2()))
                })),
        );
    if let Some((note, color)) = note {
        line = line.child(label(note, META, color).truncate());
    }
    super::context::task(task_drag::source(line, state, task), task)
}

fn person_card(state: &State, person: &Actor, look: Look) -> El {
    let Some(data) = state.model.data.as_ref() else { return el() };
    let tasks: Vec<&Task> = mine(&data.tasks, person).collect();
    let open = tasks.iter().filter(|t| t.status != Status::Backlog).count();
    let backlog = tasks.len() - open;
    let mut card = tile(col().w_full().padding(18.0).gap(6.0).radius(22.0)).child(
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .pb(6.0)
            .child(avatar(Some(person), 40.0))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(label(&person.name, TITLE, text_1()))
                    .child(label(format!("@{}", person.handle), META, text_3())),
            )
            .child(chip(
                row()
                    .gap(4.0)
                    .child(label(messages::desktop_lists_open_count(open), META_STRONG, text_1()))
                    .child(label(messages::desktop_lists_team_backlog(backlog), META, text_2())),
            )),
    )
    .children(super::time::person_timer(state, &person.handle));
    let group = |title: &str, color: Color, list: Vec<&Task>, limit: usize, card: El| -> El {
        if list.is_empty() {
            return card;
        }
        let mut card = card.child(label(title, EYEBROW, color).pl(8.0).pt(8.0));
        for task in list.iter().take(limit) {
            let note = task.blocker.as_deref().map(|b| (b, bernstein()));
            card = card.child(task_line(state, person, task, note));
        }
        if list.len() > limit {
            card = card.child(label(messages::desktop_lists_more_people_tasks(list.len() - limit), META, text_3()).pl(8.0));
        }
        card
    };
    for (title, color, list, limit) in team_groups(&tasks) {
        card = group(title, color, list, limit, card);
    }
    if tasks.is_empty() {
        card = card.child(label(messages::desktop_lists_nothing_open(), META, text_3()).pl(8.0));
    }
    for agent in data.actors.iter().filter(|a| a.agent() && a.owner_id.as_deref() == Some(person.id.as_str())) {
        let work: Vec<&Task> = mine(&data.tasks, agent).collect();
        let current = work.iter().find(|t| t.status == Status::Doing);
        let mut nested = col()
            .w_full()
            .mt(10.0)
            .padding(12.0)
            .gap(6.0)
            .radius(16.0)
            .fill(shade(0.25))
            .border_sides([0.0, 0.0, 0.0, 2.0], hex(SCHIMMER[1]))
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .child(avatar(Some(agent), 24.0))
                    .child(label(&agent.handle, MONO.lh(18.0), text_1()).grow(1.0))
                    .child(chip(label(messages::desktop_lists_open_count(work.len()), META_STRONG, text_1()))),
            );
        nested = match current {
            Some(task) => nested.child(task_line(state, person, task, None)),
            None => nested.child(label(messages::desktop_lists_waiting_for_work(), META, text_2()).pl(34.0)),
        };
        let nested = task_drag::target(nested, state, task_drag::Target::person(agent));
        card = card.child(super::agents::context_menu(nested, agent));
    }
    let _ = look;
    let id = person.id.clone();
    let live_id = id.clone();
    let card = task_drag::target(card, state, task_drag::Target::person(person));
    super::context::with_checked_menu(
        card.key(format!("person-{id}")).focusable(true).label(person.display()),
        move |s| s.model.data.as_ref().is_some_and(|data| {
            data.actors.iter().any(|actor| actor.id == live_id && !actor.agent())
        }),
        move |_| super::context::references(id.clone(), "/team".into()).into(),
    )
}
