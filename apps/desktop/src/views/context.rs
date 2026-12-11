use crate::i18n::messages;
use super::*;
use crate::{
    Submitted,
    api::{Edit, Status, Task},
};
use rune::{Key, KeyEvent, PointerPress};
use std::rc::Rc;

type Run = Rc<dyn Fn(&mut State, &mut Tx)>;

pub(super) struct Item {
    id: Option<String>,
    title: String,
    shortcut: Option<String>,
    alias: Option<&'static str>,
    danger: bool,
    disabled: bool,
    run: Run,
}

impl Item {
    pub fn new(title: impl Into<String>, run: impl Fn(&mut State, &mut Tx) + 'static) -> Self {
        Self {
            id: None,
            title: title.into(),
            shortcut: None,
            alias: None,
            danger: false,
            disabled: false,
            run: Rc::new(run),
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn identified(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    fn key(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.title)
    }

    pub fn shortcut(mut self, id: &str) -> Self {
        self.shortcut = Some(crate::keys::hint(id));
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

#[derive(Clone)]
pub(super) struct Actions {
    build: Rc<dyn Fn(&State) -> Vec<Item>>,
}

impl Actions {
    pub fn new(build: impl Fn(&State) -> Vec<Item> + 'static) -> Self {
        Self { build: Rc::new(build) }
    }

    pub fn handler(&self, id: impl Into<String>) -> impl Fn(&mut State, &mut Tx) + 'static {
        let actions = self.clone();
        let id = id.into();
        move |s, tx| {
            let items = (actions.build)(s);
            if let Some(item) = items.iter().find(|i| !i.disabled && i.key() == id) {
                (item.run)(s, tx);
            } else if items.is_empty() {
                missing(s);
            }
        }
    }

    pub fn menu(&self, element: El) -> El {
        let actions = self.clone();
        with_menu(element, move |s| {
            (actions.build)(s)
                .into_iter()
                .filter(|item| !item.disabled)
                .map(|mut item| {
                    item.run = Rc::new(actions.handler(item.key().to_owned()));
                    item
                })
                .collect()
        })
    }

    pub fn available(&self, state: &State, id: &str) -> bool {
        (self.build)(state).iter().any(|i| !i.disabled && i.key() == id)
    }

    pub fn buttons(&self, state: &State) -> Vec<El> {
        (self.build)(state).into_iter().map(|item| {
            ghost(item.key(), &item.title, None, self.handler(item.key())).disabled(item.disabled)
        }).collect()
    }

    pub fn button(&self, state: &State, key: &str, title: &str, icon: Option<&'static Icon>) -> El {
        self.named_button(state, key, title, title, icon)
    }

    pub fn named_button(
        &self,
        state: &State,
        key: &str,
        id: &str,
        caption: &str,
        icon: Option<&'static Icon>,
    ) -> El {
        ghost(key, caption, icon, self.handler(id)).disabled(!self.available(state, id))
    }
}

pub struct Context {
    items: Vec<Item>,
    position: PointerPress,
    anchor: String,
    scope: Option<String>,
    previous_focus: Option<String>,
    selected: usize,
    requested: Option<usize>,
    typed: String,
    typed_at: f64,
}

pub(super) fn with_menu(element: El, items: impl Fn(&State) -> Vec<Item> + 'static) -> El {
    let origin = Rc::new(std::cell::RefCell::new(String::new()));
    let bound = origin.clone();
    element.bind_path(move |path, bind| {
        // Rune anchors by key. Include the full row path so identical keys in two sheets stay distinct.
        let key = format!("context-origin-{}", path.replace('%', "%25").replace('/', "%2F"));
        bind.child(el().key(&key).absolute(0., 0.).size(0., 0.));
        *bound.borrow_mut() = key;
    }).on_secondary_press_local(move |state: &mut State, press, tx| {
        show(state, press.window(), items(state), origin.borrow().clone(), tx);
    })
}

fn missing(state: &mut State) {
    state.error = Some(messages::desktop_task_detail_entry_gone().into());
}

pub(super) fn reference(element: El, open: impl Fn(&mut State, &mut Tx) + Clone + 'static) -> El {
    with_menu(element, move |_| vec![Item::new(messages::capture_open(), open.clone()).shortcut("list.open")])
}

pub(super) trait OpenReference {
    fn open_reference(self, open: impl Fn(&mut State, &mut Tx) + Clone + 'static) -> El;
}

impl OpenReference for El {
    fn open_reference(self, open: impl Fn(&mut State, &mut Tx) + Clone + 'static) -> El {
        reference(self.on_press_tx(open.clone()), open)
    }
}

pub(super) fn with_checked_menu(
    element: El,
    valid: impl Fn(&State) -> bool + 'static,
    items: impl Fn(&State) -> Vec<Item> + 'static,
) -> El {
    let valid = Rc::new(valid);
    with_menu(element, move |state| {
        if !valid(state) {
            return Vec::new();
        }
        items(state)
            .into_iter()
            .map(|mut item| {
                let valid = valid.clone();
                let run = item.run;
                item.run = Rc::new(move |state, tx| {
                    if valid(state) {
                        run(state, tx);
                    } else {
                        missing(state);
                    }
                });
                item
            })
            .collect()
    })
}

fn show(state: &mut State, position: PointerPress, items: Vec<Item>, anchor: String, tx: &mut Tx) {
    if items.is_empty() {
        return;
    }
    state.context = Some(Context {
        items,
        position,
        anchor,
        scope: state.menu_scope.borrow().clone(),
        previous_focus: tx.focused().map(str::to_owned),
        selected: 0,
        requested: None,
        typed: String::new(),
        typed_at: 0.0,
    });
    tx.focus("context-0", true);
}

fn close(state: &mut State, tx: &mut Tx) {
    if let Some(menu) = state.context.take() {
        if let Some(focus) = menu.previous_focus {
            tx.focus(focus, true);
        } else {
            tx.blur();
        }
    }
}

fn pick(state: &mut State, index: usize) {
    if let Some(menu) = &mut state.context {
        menu.requested = Some(index);
    }
}

pub fn key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(menu) = &mut state.context else {
        return false;
    };
    let count = menu.items.len();
    match &event.key {
        Key::Escape => close(state, tx),
        Key::Enter if !tx.key_repeat() => {
            let selected = menu.selected;
            pick(state, selected);
        }
        Key::Up | Key::Down | Key::Tab | Key::Home | Key::End => {
            menu.selected = match event.key {
                Key::Home => 0,
                Key::End => count - 1,
                Key::Up => (menu.selected + count - 1) % count,
                Key::Tab if event.mods.shift => (menu.selected + count - 1) % count,
                _ => (menu.selected + 1) % count,
            };
            tx.focus(format!("context-{}", menu.selected), true);
            tx.scroll_into_view(format!("context-{}", menu.selected));
        }
        Key::Text(text) if !event.mods.ctrl && !event.mods.cmd && !event.mods.alt => {
            let letter = text.to_lowercase();
            if tx.clock() - menu.typed_at > 0.65 {
                menu.typed.clear();
            }
            menu.typed_at = tx.clock();
            menu.typed.push_str(&letter);
            let search = |prefix: &str| {
                (1..=count)
                    .map(|offset| (menu.selected + offset) % count)
                    .find(|&index| menu.items[index].title.to_lowercase().starts_with(prefix))
            };
            if let Some(index) = search(&menu.typed).or_else(|| search(&letter)) {
                if !menu.items[index]
                    .title
                    .to_lowercase()
                    .starts_with(&menu.typed)
                {
                    menu.typed = letter;
                }
                menu.selected = index;
                tx.focus(format!("context-{index}"), true);
                tx.scroll_into_view(format!("context-{index}"));
            }
        }
        _ => {}
    }
    true
}

pub(super) fn view(state: &State, cx: &mut Cx<State>, scope: Option<&str>) -> Option<El> {
    let menu = state.context.as_ref()?;
    // Rune settles layout reads against this commit before firing mount handlers. A click
    // or Enter racing a refresh therefore checks the new row tree before it can dispatch.
    let present = menu.scope.as_deref() == scope && match scope {
        Some(scope) => cx.layout_in_with(scope, &menu.anchor, |_| ()).is_some(),
        None => cx.layout_with(&menu.anchor, |_| ()).is_some(),
    };
    if !present || menu.requested.is_some() {
        return Some(el().key("finish-context-menu").on_mount(move |s: &mut State, tx| {
            let action = s.context.as_ref().and_then(|m| m.items.get(m.requested?)).map(|item| item.run.clone());
            close(s, tx);
            if let Some(run) = action {
                if present {
                    run(s, tx);
                } else {
                    missing(s);
                }
            }
        }));
    }
    let (width, height) = cx.window_size();
    let width_menu = 240.0_f32.min((width - 16.0).max(0.0));
    // Keep agent actions inside the list below the fixed page heading.
    let top = if scope.is_none() && cx.layout_in_with("agents-list", &menu.anchor, |_| ()).is_some() {
        cx.window_layout("agents-list").map_or(8.0, |[_, y, _, _]| y + 8.0)
    } else {
        8.0
    };
    let height_menu = (menu.items.len() as f32 * 33.0 + 14.0).min((height - top - 8.0).max(0.0));
    let x = menu
        .position
        .x
        .clamp(8.0, (width - width_menu - 8.0).max(8.0));
    let y = if menu.position.y + height_menu > height - 8.0 {
        menu.position.y - height_menu
    } else {
        menu.position.y
    }
    .clamp(top, (height - height_menu - 8.0).max(top));
    let popup = col()
        .key("context-menu")
        .role("menu")
        .label(messages::desktop_task_detail_context_menu())
        .absolute(x, y)
        .size(width_menu, height_menu)
        .padding(7.0)
        .radius(14.0)
        .fill(popover())
        .border(1.0, line_strong())
        .shadow(8.0, 24.0, shade(0.65))
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .children(menu.items.iter().enumerate().map(|(index, item)| {
            row()
                .key(format!("context-{index}"))
                .role("menuitem")
                .label(&item.title)
                .focusable(true)
                .w_full()
                .h(33.0)
                .min_h(33.0)
                .center_y()
                .px(9.0)
                .radius(7.0)
                .hover_fill(fill_2())
                .fill(if menu.selected == index {
                    fill_2()
                } else {
                    Color::TRANSPARENT
                })
                .on_press_tx(move |state, _| pick(state, index))
                .child(
                    label(
                        &item.title,
                        META_STRONG,
                        if item.danger { glut() } else { text_1() },
                    )
                    .truncate()
                    .grow(1.0),
                )
                .children(
                    item.shortcut
                        .as_ref()
                        .map(|hint| label(hint, META, text_3())),
                )
        }));
    let layer = el().key("context-layer").anchored_backdrop(&menu.anchor);
    Some(
        layer
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .child(
                el().key("context-outside")
                    .w_full()
                    .h_full()
                    .on_press_tx(close)
                    .on_secondary_press_local(|state, _, tx| close(state, tx)),
            )
            .child(popup),
    )
}

pub(super) fn link_items(path: String) -> [Item; 2] {
    let copy_path = path.clone();
    [
        Item::new(messages::desktop_task_detail_copy_link(), move |state, tx| {
            if let Some(origin) = state.origin() {
                tx.copy(format!("{origin}{copy_path}"));
            }
        }),
        Item::new(messages::desktop_task_detail_open_browser(), move |state, tx| {
            if let Some(origin) = state.origin() {
                state.open_url(&format!("{origin}{path}"), tx);
            }
        }),
    ]
}

pub(super) fn references(id: String, path: String) -> [Item; 3] {
    let [copy, open] = link_items(path);
    [
        copy,
        Item::new(messages::desktop_task_detail_copy_id(), move |_, tx| tx.copy(id.clone())),
        open,
    ]
}

fn status(title: &str, task: &Task, next: Status) -> Item {
    let task = task.clone();
    Item::new(title, move |s, tx| s.task_status(task.clone(), next, tx))
}

pub(super) fn task(element: El, task: &Task) -> El {
    let num = task.num;
    task_number(element, num)
}

fn task_by_number(state: &State, num: u32) -> Option<&Task> {
    let data = state.model.data.as_ref()?;
    data.tasks
        .iter()
        .chain(&data.done)
        .chain(&state.model.all_done)
        .chain(
            state
                .lists
                .trash
                .as_ref()
                .and_then(|trash| trash.as_ref().ok())
                .into_iter()
                .flatten(),
        )
        .find(|t| t.num == num)
}

pub(super) fn task_number(element: El, num: u32) -> El {
    with_menu(element, move |state| {
        task_menu(state, num, task_by_number(state, num))
    })
}

fn selected_actions(num: u32) -> Actions {
    Actions::new(move |state| {
        let Some(task) = task_by_number(state, num) else {
            return Vec::new();
        };
        if task.status == Status::Trash {
            return [
                ("task.backlog", Status::Backlog, messages::web_views_restore()),
                ("task.today", Status::Todo, messages::web_views_to_today()),
            ].into_iter().map(|(id, status, label)| {
                let task = task.clone();
                Item::new(label, move |s, tx| {
                    let edit = s.selection_edit(&s.selected_targets(num), Edit::Restore(task.clone(), String::new(), status));
                    s.submit(edit, Submitted::Restored, tx);
                }).identified(id).shortcut(id)
            }).collect();
        }
        let selected: Vec<_> = state.selection_rows().into_iter()
            .filter(|t| state.lists.selection.ids.contains(&t.num)).collect();
        let drafts = selected.iter().all(|t| t.status == Status::Draft);
        let mut items = Vec::new();
        if drafts {
            for (id, approve, label) in [("task.assign", true, messages::web_tasks_approve()), ("task.done", false, messages::web_tasks_discard())] {
                let task = task.clone();
                items.push(Item::new(label, move |s,tx| {
                    let edit = if approve { Edit::Approve(task.clone()) } else { Edit::Reject(task.clone()) };
                    s.submit(s.selection_edit(&s.selected_targets(num), edit), Submitted::None, tx);
                }).identified(id).shortcut(id));
            }
        }
        for (id, next, label) in [
            ("task.done", Status::Done, messages::labels_status_done()),
            ("task.start", Status::Doing, messages::web_tasks_start()),
            ("task.today", Status::Todo, messages::labels_status_todo()),
            (
                "task.backlog",
                Status::Backlog,
                messages::web_tasks_to_backlog(),
            ),
            (
                "list.deleteSelection",
                Status::Trash,
                messages::web_tasks_to_trash(),
            ),
        ] {
            let task = task.clone();
            let enabled = selected.iter().any(|t| t.offers_status(next));
            let mut item = Item::new(label, move |s, tx| {
                let edit = s.selection_edit(&s.selected_targets(num), Edit::Status(task.clone(), next, None));
                s.submit(edit, Submitted::None, tx)
            }).identified(id).shortcut(id).disabled(!enabled);
            if next == Status::Trash && !selected.is_empty() && selected.iter().all(|t| t.status == Status::Backlog) {
                item.alias = Some("task.drop");
            }
            items.push(item);
        }
        for (id, pick, label) in [
            (
                "task.plan",
                crate::Pick::Plan(task.clone()),
                messages::web_tasks_plan_day(),
            ),
            (
                "task.assign",
                crate::Pick::Assign(task.clone()),
                messages::web_tasks_assign_ellipsis(),
            ),
            (
                "task.project",
                crate::Pick::Project(task.clone()),
                messages::capture_choose_project(),
            ),
            (
                "side",
                crate::Pick::PanelSide(task.clone()),
                messages::capture_choose_side(),
            ),
        ] {
            if drafts { continue; }
            if id == "task.plan" && !selected.iter().copied().any(crate::plan::plannable) {
                continue;
            }
            if id == "side" && !selected.iter().any(|t| state.model.data.as_ref()
                .and_then(|d| d.project(t)).is_some_and(|p| p.tier.as_deref() == Some("produkt"))) {
                continue;
            }
            items.push(
                Item::new(label, move |s, _| {
                    s.picker = Some(crate::Picker {
                        pick: crate::Pick::Selection(Box::new(pick.clone()), s.selected_targets(num)),
                        selected: 0,
                    })
                })
                .identified(id),
            );
        }
        items
    })
}

pub(crate) fn selection_shortcut(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(&num) = state.lists.selection.ids.first() else { return false };
    let actions = selected_actions(num);
    for item in (actions.build)(state) {
        let id = item.key();
        let triggered = id != "side" && crate::keys::hit(state, event, tx, id)
            || item.alias.is_some_and(|alias| crate::keys::hit(state, event, tx, alias));
        if triggered {
            if !item.disabled { (item.run)(state, tx); }
            return true;
        }
    }
    false
}

pub(super) fn selection_bar(state: &State) -> Option<El> {
    let order = state.selection_order();
    let mut selected = order
        .iter()
        .filter(|id| state.lists.selection.ids.contains(id));
    let num = *selected.next()?;
    let count = 1 + selected.count();
    let bar = floating_overlay(
        row()
            .key("selection-bar")
            .gap(10.0)
            .center_y()
            .px(14.0)
            .py(7.0)
            .radius(15.0),
    )
    .child(label(
        messages::task_selection_count(count),
        META_STRONG,
        text_1(),
    ))
    .child(ghost(
        "selection-actions",
        messages::web_tasks_actions(),
        None,
        move |s, tx| {
            let items = (selected_actions(num).build)(s).into_iter().filter(|item| !item.disabled).collect();
            let point = tx
                .press_point()
                .map(|p| p.window())
                .unwrap_or(PointerPress { x: 48.0, y: 72.0 });
            show(s, point, items, "selection-actions".into(), tx);
        },
    ))
    .child(ghost(
        "selection-clear",
        messages::task_selection_clear(),
        None,
        |s, _| s.lists.selection = Default::default(),
    ));
    Some(
        row()
            .pin(Some(0.0), None, Some(0.0), Some(80.0))
            .justify_center()
            .child(bar),
    )
}

pub(super) fn task_menu(state: &State, num: u32, task: Option<&Task>) -> Vec<Item> {
    if state.lists.selection.ids.len() > 1 && state.lists.selection.ids.contains(&num) {
        return (selected_actions(num).build)(state).into_iter().filter(|item| !item.disabled).collect();
    }
    let mut items = vec![Item::new(messages::desktop_task_detail_open_task(), move |s, tx| {
        s.open_task(num, tx)
    })];
    let mut destructive = None;
    if let Some(task) = task.filter(|_| state.pending.is_none()) {
        if let Some(side) = super::projects::task_move_target(state, task) {
            let caption = if side == "sales" {
                crate::i18n::messages::project_task_side_move_sales()
            } else {
                crate::i18n::messages::project_task_side_move_product()
            };
            items.push(Item::new(caption, move |s, tx| {
                s.move_project_task(num, side, true, tx);
            }));
        }
        match task.status {
            Status::Draft => {
                items.push(status(messages::desktop_task_detail_approve(), task, Status::Todo));
                destructive = Some(status(messages::desktop_task_detail_discard_draft(), task, Status::Done).danger());
            }
            Status::Trash => {
                let task = task.clone();
                items.push(Item::new(messages::desktop_task_detail_restore(), move |s, tx| {
                    s.lists.trash_open = true;
                    s.lists.restore = Some((task.clone(), TextEdit::default()));
                    tx.focus("restore-reason", true);
                }));
            }
            Status::Done => items.push(status(messages::desktop_task_detail_reopen(), task, Status::Todo)),
            _ => {
                items.push(status(
                    if task.status == Status::Review {
                        messages::desktop_task_detail_approve()
                    } else {
                        messages::desktop_task_detail_complete_task()
                    },
                    task,
                    Status::Done,
                ));
                if task.status == Status::Doing {
                    items.push(status(messages::desktop_task_detail_pause(), task, Status::Todo));
                } else if task.status == Status::Backlog {
                    items.push(status(messages::desktop_task_detail_start(), task, Status::Doing));
                    items.push(status(messages::desktop_task_detail_move_to_today(), task, Status::Todo));
                    if task.due_on.is_none() {
                        items.push(Item::new(messages::desktop_task_detail_extend_seven_days(), move |s, tx| {
                            if let Some(task) = task_by_number(s, num).cloned() {
                                s.extend_task(task, tx);
                            }
                        }));
                    }
                } else {
                    if task.offers_status(Status::Doing) { items.push(status(messages::desktop_task_detail_start(), task, Status::Doing)); }
                    items.push(status(messages::desktop_task_detail_move_to_backlog(), task, Status::Backlog));
                }
                if crate::plan::plannable(task) {
                    let (caption, day) = crate::plan::quick(super::today_date());
                    if task.planned_on.as_deref() != Some(day.as_str()) {
                        let planned = task.clone();
                        items.push(Item::new(caption, move |s, tx| s.plan_task(planned.clone(), Some(day.clone()), tx)));
                    }
                    let picked = task.clone();
                    items.push(Item::new(messages::desktop_task_detail_plan_day_menu(), move |s, _| s.open_plan_picker(picked.clone())));
                }
                if task.assignee.is_none() && task.assignee_id.is_none() {
                    let task = task.clone();
                    items.push(Item::new(messages::desktop_task_detail_claim(), move |s, tx| {
                        s.submit(Edit::Claim(task.clone()), Submitted::None, tx)
                    }));
                }
                destructive = Some(status(messages::desktop_task_detail_move_to_trash(), task, Status::Trash).danger());
            }
        }
    }
    items.extend(references(format!("Z-{num}"), format!("/alle?t={num}")));
    items.extend(destructive);
    if let Some(task) = task {
        // A status-sensitive action must still belong to the same live task and state.
        let id = Rc::new(task.id.clone());
        let status = task.status;
        for item in &mut items {
            let id = id.clone();
            let run = item.run.clone();
            item.run = Rc::new(move |state, tx| {
                if task_by_number(state, num)
                    .is_some_and(|task| task.id == *id && task.status == status)
                {
                    run(state, tx);
                }
            });
        }
    }
    items
}

#[cfg(test)]
#[test]
fn inbox_menu_action_survives_front_card_refresh_without_acting_on_the_new_card() {
    use crate::{api::Api, mock::Mock, state::Screen};
    let mut state = State::new();
    let mut mock = Mock::new();
    state.model.data = mock.snapshot().ok();
    state.mock = Some(mock);
    state.model.show(Screen::Inbox);
    let id = state.card().unwrap().id.clone();
    let items = super::inbox::context_items(&state, &id);
    // The card's first option, drawn for this card only.
    let first = state.card_options(state.card().unwrap())[0].label.clone();
    let later = items.iter().position(|item| item.title == first).unwrap();
    let mut tx = Tx::default();
    let position = state
        .model
        .data
        .as_ref()
        .unwrap()
        .inbox
        .iter()
        .position(|card| card.id == id)
        .unwrap();
    state.model.data.as_mut().unwrap().inbox.remove(position);
    let replacement = state.card().unwrap().id.clone();
    assert_ne!(replacement, id);
    (items[later].run)(&mut state, &mut tx);
    assert_eq!(state.card().unwrap().id, replacement);
    assert!(state.model.skipped.is_empty());
    assert!(state.undo.is_none());
}

#[cfg(test)]
fn scene_runtime(scene: fn(&mut State)) -> rune::Runtime<State> {
    use crate::{api::Api, mock::Mock};
    let mut state = State::new();
    let mut mock = Mock::new();
    state.model.replace(mock.snapshot().unwrap());
    state.mock = Some(mock);
    scene(&mut state);
    let mut rt = rune::Runtime::new(state, super::root, (1280., 1800.), rune::Env::new(true, 1.));
    rt.frame(0.);
    rt
}

#[cfg(test)]
fn press_focused(rt: &mut rune::Runtime<State>, target: &str, key: Key) {
    rt.update(|_, tx| tx.focus(target, true));
    rt.frame(0.);
    rt.key(KeyEvent { key, mods: Default::default() });
    rt.frame(0.);
}

#[test]
fn inbox_proposal_keyboard_menu_contains_only_its_decisions() {
    let mut rt = scene_runtime(super::meetings::scenes::card_opened);
    press_focused(&mut rt, "proposal-p-messplan", Key::ContextMenu);
    let items = &rt.state.context.as_ref().unwrap().items;
    assert_eq!(
        items.iter().map(|item| item.title.as_str()).collect::<Vec<_>>(),
        [messages::desktop_meetings_accept(), messages::desktop_meetings_discard()],
    );
}

#[test]
fn keyboard_menu_respects_meeting_permissions_and_restores_focus() {
    let mut rt = scene_runtime(super::meetings::scenes::list);
    for (target, orphan) in [("meeting-row-m-weekly", false), ("meeting-row-m-verwaist", true)] {
        press_focused(&mut rt, target, Key::ContextMenu);
        let items = &rt.state.context.as_ref().unwrap().items;
        assert_eq!(items.len() == 1, orphan);
        assert_eq!(items.iter().any(|i| i.title == messages::capture_open()), !orphan);
        let (last, rest) = items.split_last().unwrap();
        assert_eq!(last.title, messages::desktop_meetings_delete());
        assert!(last.danger && rest.iter().all(|i| !i.danger));
        rt.update(|s, tx| { key(s, &KeyEvent { key: Key::Escape, mods: Default::default() }, tx); });
        rt.frame(0.);
        assert!(rt.state.context.is_none());
        rt.update(|_, tx| assert_eq!(tx.focused(), Some(target)));
    }
}

#[test]
fn losing_the_row_or_its_sheet_dismisses_the_menu_before_enter() {
    for sheet in [false, true] {
        let mut rt = scene_runtime(if sheet { super::keys::scenes::bundle } else { super::meetings::scenes::list });
        let row = if sheet { "key-sheet-row-LANTERN_REGION" } else { "meeting-row-m-weekly" };
        press_focused(&mut rt, row, Key::ContextMenu);
        assert!(rt.state.context.is_some());
        rt.update(|s, _| {
            if sheet {
                s.keys.open = None;
            } else {
                s.meetings.list.as_mut().unwrap().as_mut().unwrap().retain(|m| m.id != "m-weekly");
            }
        });
        rt.frame(0.);
        assert!(rt.find("context-menu").is_none() && rt.state.context.is_none());
        let enter = KeyEvent { key: Key::Enter, mods: Default::default() };
        rt.update(|s, tx| assert!(!key(s, &enter, tx)));
        assert!(rt.state.keys.open.is_none() && rt.state.meetings.open.is_none());
    }
}

#[test]
fn collection_sheet_menu_accepts_keyboard_focus() {
    let mut rt = scene_runtime(super::keys::scenes::bundle);
    press_focused(&mut rt, "key-sheet-row-LANTERN_REGION", Key::ContextMenu);
    assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("context-0") && !e.inert));
    rt.update(|_, tx| assert_eq!(tx.focused(), Some("context-0")));
    rt.click("context-0");
    assert!(rt.find("key-open-bundle").is_some());
}

#[test]
fn project_row_and_context_menu_render_the_same_commands() {
    let mut rt = scene_runtime(|s| s.show(crate::state::Screen::Projects, &mut Tx::default()));
    rt.click("project-menu-farnquadrat");
    let row: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| e.path.contains("/project-row-commands/") && e.role == "button")
        .filter_map(|e| e.label)
        .collect();
    press_focused(&mut rt, "project-open-farnquadrat", Key::ContextMenu);
    let menu: Vec<_> = rt
        .state
        .context
        .as_ref()
        .unwrap()
        .items
        .iter()
        .map(|i| i.title.clone())
        .collect();
    assert!(row.iter().any(|label| label == messages::desktop_projects_edit()));
    assert!(row.iter().any(|label| label == messages::web_projects_move()));
    assert_eq!(row, menu);
}

#[test]
fn routine_history_button_and_menu_invoke_the_same_live_action() {
    let mut rt = scene_runtime(super::asse::scene_routinen);
    press_focused(&mut rt, "asse-routine-runs-r-1", Key::Enter);
    assert!(rt.state.asse.expanded_runs.contains("r-1"));
    press_focused(&mut rt, "asse-routine-r-1", Key::ContextMenu);
    rt.update(|s, _| {
        let index = s.context.as_ref().unwrap().items.iter().position(|i| i.title == messages::desktop_asse_all_runs()).unwrap();
        pick(s, index);
    });
    rt.frame(0.);
    assert!(!rt.state.asse.expanded_runs.contains("r-1"));
}

#[test]
fn removed_meeting_task_cannot_be_opened_from_a_stale_menu() {
    let mut rt = scene_runtime(super::meetings::scenes::one);
    let task = rt.state.meetings.one.as_ref().unwrap().as_ref().unwrap().tasks[0].num;
    press_focused(&mut rt, &format!("meeting-task-{task}"), Key::ContextMenu);
    assert!(rt.state.context.is_some());
    rt.update(|s, _| {
        let m = s.meetings.one.as_mut().unwrap().as_mut().unwrap();
        m.tasks.clear();
        m.mentioned.clear();
        m.follow_ups = None;
        pick(s, 0);
    });
    rt.frame(0.);
    assert!(rt.state.context.is_none() && rt.state.panel.is_none());
    assert_eq!(rt.state.error.as_deref(), Some(messages::desktop_task_detail_entry_gone()));
}

#[cfg(test)]
mod selection_tests {
    use super::*;
    #[test]
    fn drafts_cannot_start_but_their_startable_neighbor_can() {
        use crate::api::Api;
        let mut mock = crate::mock::Mock::new();
        let mut state = State::new();
        state.model.screen = Screen::Alle;
        state.model.data = mock.snapshot().ok();
        let rows = state.selection_rows();
        let draft = (*rows.iter().find(|t| t.status == Status::Draft).unwrap()).clone();
        let ready = (*rows.iter().find(|t| t.status == Status::Todo).unwrap()).clone();
        state.lists.selection.ids.insert(draft.num);
        let menu = |s: &State| (selected_actions(draft.num).build)(s).into_iter().filter(|item| !item.disabled).map(|item| item.key().to_owned()).collect::<Vec<_>>();
        assert!(!menu(&state).iter().any(|key| key == "task.start"));
        state.lists.selection.ids.insert(ready.num);
        assert!(menu(&state).iter().any(|key| key == "task.start"));
        let edit = state.selection_edit(&[draft.num,ready.num],Edit::Status(ready.clone(),Status::Doing,None));
        let result=mock.edit(edit).unwrap();
        assert_eq!(result.changed,[ready.num]);
        assert!(result.notice.unwrap().contains(&draft.reference()));
    }

}
