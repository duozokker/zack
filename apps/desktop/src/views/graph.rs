use crate::i18n::messages;
use super::*;
use crate::{
    Submitted,
    api::{Edit, Link, Loaded, Page, Result, Snapshot, Status, Task, graph::GraphEdit},
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const NODE_W: f32 = 182.0;
const NODE_H: f32 = 86.0;
const X_STEP: f32 = NODE_W + 62.0;
const Y_STEP: f32 = NODE_H + 20.0;
const MARGIN: f32 = 18.0;

#[derive(Default)]
pub struct Graph {
    requested: Option<Option<String>>,
    links: Option<Result<Vec<Link>>>,
    selected: Option<u32>,
    editor: Option<Editor>,
    zoom: i8,
    error: Option<String>,
}

struct Editor {
    id: crate::DraftId,
    from: Option<u32>,
    query: TextEdit,
    kind: &'static str,
}

impl State {
    pub fn graph_active(&self) -> bool {
        (self.model.screen == Screen::Alle && self.model.graph)
            || (self.model.screen == Screen::Project
                && self.projects.tab == super::projects::Tab::Graph)
    }

    pub fn show_alle_graph(&mut self, tx: &mut Tx) {
        self.alle_view('r', tx);
    }

    pub fn load_graph(&mut self) {
        let scope = (self.model.screen == Screen::Project)
            .then(|| self.model.project.clone())
            .flatten();
        if self.graph.requested.as_ref() != Some(&scope) {
            self.graph.requested = Some(scope.clone());
            self.graph.links = None;
            self.graph.selected = None;
            self.graph.editor = None;
        }
        self.load(Page::Graph(scope));
    }

    pub fn graph_loaded(&mut self, scope: Option<String>, result: Result<Loaded>) {
        if self.graph.requested.as_ref() != Some(&scope) {
            return;
        }
        match result {
            Ok(Loaded::Graph(links)) => self.graph.links = Some(Ok(links)),
            Err(error) => self.graph.links = Some(Err(error)),
            _ => {}
        }
    }

    fn link_picker(&mut self, from: Option<u32>, tx: &mut Tx) {
        self.graph.editor = Some(Editor {
            id: crate::DraftId::default(),
            from,
            query: TextEdit::default(),
            kind: "relates",
        });
        self.graph.error = None;
        tx.focus("graph-link-search", true);
    }

    pub fn graph_picker_open(&self) -> bool {
        self.graph.editor.is_some()
    }

    pub fn close_graph_editor(&mut self, tx: &mut Tx) -> bool {
        if self.graph.editor.take().is_none() {
            return false;
        }
        self.graph.error = None;
        tx.focus("graph-new-link", true);
        true
    }

    fn graph_write(&mut self, link: Link, remove: bool, tx: &mut Tx) {
        self.graph.error = None;
        let message = if remove {
            messages::desktop_graph_link_removed(link.from, link.to)
        } else if link.kind == "blocks" {
            messages::desktop_graph_blocks_task(link.from, link.to)
        } else {
            messages::desktop_graph_linked_tasks(link.from, link.to)
        };
        let editor = if remove { None } else { self.graph.editor.as_ref().map(|editor| editor.id) };
        self.submit(
            Edit::Graph(GraphEdit { link, remove }),
            Submitted::Graph(message, editor),
            tx,
        );
    }

    pub fn graph_write_failed(&mut self, id: Option<crate::DraftId>, message: &str) -> bool {
        if self.graph.editor.as_ref().is_some_and(|editor| Some(editor.id) == id) {
            self.graph.error = Some(message.to_owned());
            return true;
        }
        false
    }

    fn graph_zoom(&mut self, delta: i8, tx: &mut Tx) {
        self.graph.zoom = self.graph.zoom.saturating_add(delta).clamp(-3, 3);
        if delta == 0 {
            self.graph.zoom = 0;
            tx.scroll_to_instant("graph-canvas", 0.0, 0.0);
        }
    }
}

fn task_info(data: &Snapshot, num: u32) -> Option<&Task> {
    data.tasks.iter().find(|task| task.num == num)
}

/// Put the linked components above the loose tasks. Each component starts at a
/// node without an incoming edge, or at its lowest number if it is cyclic.
fn positions(links: &[Link], loose: impl IntoIterator<Item = u32>) -> BTreeMap<u32, [f32; 2]> {
    let mut adjacency: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    let mut incoming = BTreeSet::new();
    for link in links {
        adjacency.entry(link.from).or_default().push(link.to);
        adjacency.entry(link.to).or_default().push(link.from);
        incoming.insert(link.to);
    }
    let order: Vec<_> = adjacency
        .keys()
        .copied()
        .filter(|node| !incoming.contains(node))
        .chain(
            adjacency
                .keys()
                .copied()
                .filter(|node| incoming.contains(node)),
        )
        .collect();
    let mut positions = BTreeMap::new();
    let mut next_row = 0;
    for start in order {
        if positions.contains_key(&start) {
            continue;
        }
        let mut pending = VecDeque::from([(start, 0usize)]);
        let mut heights = [0usize; 3];
        while let Some((node, depth)) = pending.pop_front() {
            if positions.contains_key(&node) {
                continue;
            }
            let col = depth.min(2);
            positions.insert(
                node,
                [
                    MARGIN + col as f32 * X_STEP,
                    MARGIN + (next_row + heights[col]) as f32 * Y_STEP,
                ],
            );
            heights[col] += 1;
            pending.extend(adjacency[&node].iter().map(|to| (*to, depth + 1)));
        }
        next_row += heights.into_iter().max().unwrap_or_default();
    }
    let mut i = 0;
    for num in loose {
        if let std::collections::btree_map::Entry::Vacant(entry) = positions.entry(num) {
            entry.insert([
                MARGIN + (i % 3) as f32 * X_STEP,
                MARGIN + (next_row + i / 3) as f32 * Y_STEP + 12.0,
            ]);
            i += 1;
        }
    }
    positions
}

fn edges(
    links: &[Link],
    by_num: &BTreeMap<u32, [f32; 2]>,
    zoom: f32,
    selected: Option<u32>,
) -> rune::Shape {
    let mut shape = rune::Shape::new();
    for link in links {
        let [fx, fy] = by_num[&link.from];
        let [tx, ty] = by_num[&link.to];
        let (start, end, dir) = if fx < tx {
            (
                [(fx + NODE_W) * zoom, (fy + NODE_H / 2.0) * zoom],
                [tx * zoom, (ty + NODE_H / 2.0) * zoom],
                1.0,
            )
        } else if fx > tx {
            (
                [fx * zoom, (fy + NODE_H / 2.0) * zoom],
                [(tx + NODE_W) * zoom, (ty + NODE_H / 2.0) * zoom],
                -1.0,
            )
        } else {
            (
                [(fx + NODE_W) * zoom, (fy + NODE_H / 2.0) * zoom],
                [(tx + NODE_W) * zoom, (ty + NODE_H / 2.0) * zoom],
                -1.0,
            )
        };
        let blocked = link.kind == "blocks";
        let active = selected.is_some_and(|node| node == link.from || node == link.to);
        let color =
            if blocked { bernstein() } else { text_2() }.alpha(if active || selected.is_none() {
                0.85
            } else {
                0.35
            });
        let bend = if fx == tx {
            24.0 * zoom
        } else {
            (end[0] - start[0]) / 2.0
        };
        let control = if fx == tx {
            end[0] + bend
        } else {
            end[0] - bend
        };
        let path = rune::Path::new().move_to(start).cubic_to(
            [start[0] + bend, start[1]],
            [control, end[1]],
            end,
        );
        shape = shape.stroke_path(
            &path,
            if blocked { 2.5 } else { 1.15 },
            rune::LineCap::Round,
            color,
        );
        if blocked {
            let wing = end[0] - dir * 7.0 * zoom;
            shape = shape.stroke(
                [
                    [wing, end[1] - 4.0 * zoom],
                    end,
                    [wing, end[1] + 4.0 * zoom],
                ],
                2.2,
                color,
            );
        }
    }
    shape
}

fn node(state: &State, data: &Snapshot, num: u32, at: [f32; 2], zoom: f32) -> El {
    let task = task_info(data, num);
    let status = task.map(|t| t.status.label()).unwrap_or(messages::desktop_graph_task());
    let title = task.map(|t| t.title.as_str()).unwrap_or(messages::desktop_graph_task());
    let selected = state.graph.selected == Some(num);
    let text_style = rune::TextStyle::new(14.0 * zoom, 550.0).lh(17.0 * zoom);
    let mut node = tile(
        col()
            .key(format!("graph-node-{num}"))
            .absolute(at[0] * zoom, at[1] * zoom)
            .size(NODE_W * zoom, NODE_H * zoom)
            .padding(7.0 * zoom)
            .gap(3.0 * zoom)
            .radius(13.0),
    );
    if selected {
        node = lit(node).border(1.0, strom().alpha(0.7));
    }
    let node = node.child(
        col()
            .key(format!("graph-open-{num}"))
            .role("button")
            .label(title)
            .focusable(true)
            .press_on_return()
            .focus_ring(2.0, 2.0, strom().alpha(0.7))
            .radius(6.0)
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(2.0)
            .hover_fill(fill_1())
            .on_press_tx(move |s: &mut State, tx| {
                s.graph.selected = Some(num);
                s.open_task(num, tx);
            })
            .child(
                label(
                    format!("Z-{num} · {status}"),
                    rune::TextStyle::new(10.0 * zoom, 450.0).mono(),
                    text_2(),
                )
                .truncate(),
            )
            .child(
                label(title, text_style, text_1())
                    .w_full()
                    .min_w(0.0)
                    .wrap()
                    .max_lines(2),
            ),
    )
    .child(
        row().w_full().justify_end().child(
            el().key(format!("graph-select-{num}"))
                .role("button")
                .label(messages::desktop_graph_links())
                .help(messages::desktop_graph_task_links())
                .a11y_selected(selected)
                .focusable(true)
                .press_on_return()
                .focus_ring(2.0, 2.0, strom().alpha(0.7))
                .size(25.0 * zoom, 18.0 * zoom)
                .radius(6.0)
                .center()
                .hover_fill(fill_2())
                .on_press_tx(move |s: &mut State, tx| {
                    s.graph.selected = (!selected).then_some(num);
                    if !selected {
                        tx.focus("graph-new-link", true);
                    }
                })
                .child(icon(
                    &icons::LINK,
                    13.0 * zoom,
                    if selected { strom() } else { text_2() },
                )),
        ),
    );
    super::context::task_number(node, num)
}

fn details(state: &State, data: &Snapshot, links: &[Link], num: u32) -> El {
    let title = task_info(data, num)
        .map(|t| t.title.as_str())
        .unwrap_or(messages::desktop_graph_task());
    let mut panel = tile(
        col()
            .key("graph-links")
            .w_full()
            .padding(12.0)
            .gap(8.0)
            .radius(16.0),
    )
    .child(label(format!("Z-{num} · {title}"), TITLE, text_1()).wrap())
    .child(row().child(ghost(
        "graph-new-link",
        messages::desktop_graph_link_with(),
        Some(&icons::LINK),
        move |s, tx| s.link_picker(Some(num), tx),
    )));
    for link in links
        .iter()
        .filter(|link| link.from == num || link.to == num)
    {
        let other = if link.from == num { link.to } else { link.from };
        let relation = if link.kind != "blocks" {
            messages::desktop_graph_linked()
        } else if link.from == num {
            messages::desktop_graph_blocked()
        } else {
            messages::desktop_graph_blocked_by()
        };
        let other_title = task_info(data, other)
            .map(|t| t.title.as_str())
            .unwrap_or(messages::desktop_graph_task());
        let target = link.clone();
        let key = format!("graph-unlink-{}-{}-{}", link.from, link.to, link.kind);
        panel = panel.child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    label(
                        format!("{relation} · Z-{other} · {other_title}"),
                        META,
                        text_2(),
                    )
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
                )
                .child(
                    round(
                        &key,
                        messages::desktop_graph_remove_link(),
                        &icons::TRASH,
                        move |s, tx| s.graph_write(target.clone(), true, tx),
                    )
                    .disabled(state.pending.is_some()),
                ),
        );
    }
    panel
}

pub fn view(state: &State, data: &Snapshot) -> El {
    let scope = if state.model.screen == Screen::Project {
        state.model.project.as_deref()
    } else {
        None
    };
    let mut root = col().key("task-graph").w_full().min_h(0.0).gap(8.0);
    let empty_state = |body: El| {
        body.child(empty(
            if scope.is_some() {
                messages::desktop_graph_empty_project()
            } else {
                messages::desktop_graph_no_links()
            },
            "graph-empty",
        ))
        .child(row().justify_center().child(ghost(
            "graph-new-link",
            messages::desktop_graph_create_link(),
            Some(&icons::LINK),
            |s, tx| s.link_picker(None, tx),
        )))
    };
    let links = match &state.graph.links {
        Some(Ok(links)) if !links.is_empty() => links,
        Some(Ok(_)) => return empty_state(root),
        Some(Err(error)) => {
            return root
                .child(label(error.one_line(), META, glut()).wrap())
                .child(
                    row().child(ghost("graph-retry", messages::desktop_graph_retry(), None, |s, _| {
                        s.load_graph()
                    })),
                );
        }
        None => return root.child(label(messages::desktop_graph_loading(), META, text_2())),
    };
    let zoom = 1.15_f32.powi(i32::from(state.graph.zoom));
    let loose = data
        .tasks
        .iter()
        .filter(|task| {
            scope.is_some()
                && task.project.as_deref() == scope
                && !matches!(task.status, Status::Done | Status::Trash)
        })
        .map(|t| t.num);
    let positions = positions(links, loose);
    let width = positions
        .values()
        .map(|at| at[0] + NODE_W + MARGIN + 12.0)
        .fold(0.0, f32::max)
        * zoom;
    let height = positions
        .values()
        .map(|at| at[1] + NODE_H + MARGIN)
        .fold(0.0, f32::max)
        * zoom;
    let mut drawing = col().key("graph-drawing").size(width, height).child(
        rune::canvas(edges(links, &positions, zoom, state.graph.selected))
            .absolute(0.0, 0.0)
            .size(width, height)
            .label(messages::desktop_graph_links_between_tasks()),
    );
    for (num, at) in positions {
        drawing = drawing.child(node(state, data, num, at, zoom));
    }
    let bar = row()
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .center_y()
        .child(
            ghost("graph-zoom-out", "−", None, |s, tx| s.graph_zoom(-1, tx))
                .label(messages::desktop_graph_zoom_out())
                .disabled(state.graph.zoom == -3),
        )
        .child(
            ghost(
                "graph-zoom-reset",
                &format!("{} %", (zoom * 100.0).round()),
                None,
                |s, tx| s.graph_zoom(0, tx),
            )
            .label(messages::desktop_graph_reset_zoom()),
        )
        .child(
            ghost("graph-zoom-in", "+", None, |s, tx| s.graph_zoom(1, tx))
                .label(messages::desktop_graph_zoom_in())
                .disabled(state.graph.zoom == 3),
        )
        .child(bead(bernstein(), 6.0))
        .child(label(messages::desktop_graph_blocked(), META, text_2()))
        .child(el().grow(1.0))
        .children(state.graph.selected.is_none().then(|| {
            ghost(
                "graph-new-link",
                messages::desktop_graph_create_link(),
                Some(&icons::LINK),
                |s, tx| s.link_picker(None, tx),
            )
        }));
    root = root
        .child(bar)
        .children(
            state
                .graph
                .selected
                .map(|num| details(state, data, links, num)),
        )
        .child(
            well(
                col()
                    .key("graph-canvas")
                    .w_full()
                    .h(420.0)
                    .shrink()
                    .min_h(180.0)
                    .radius(18.0)
                    .scroll_xy(),
            )
            .child(drawing),
        );
    root
}

fn choices<'a>(state: &'a State, editor: &Editor) -> impl Iterator<Item = &'a Task> {
    let needle = editor.query.text.trim().to_lowercase();
    let from = editor.from;
    let project = (state.model.screen == Screen::Project)
        .then(|| state.model.project.as_deref())
        .flatten();
    let origin_in_project = from
        .and_then(|num| {
            state
                .model
                .data
                .as_ref()
                .and_then(|data| task_info(data, num))
        })
        .is_some_and(|task| task.project.as_deref() == project);
    state
        .model
        .data
        .iter()
        .flat_map(|data| &data.tasks)
        .filter(move |task| {
            !matches!(task.status, Status::Done | Status::Trash)
                && Some(task.num) != from
                && (origin_in_project || project.is_none() || task.project.as_deref() == project)
                && (task.title.to_lowercase().contains(&needle)
                    || task.reference().to_lowercase().contains(&needle))
        })
        .take(28)
}

impl State {
    fn choose_graph_task(&mut self, to: u32, tx: &mut Tx) {
        let Some(editor) = &mut self.graph.editor else {
            return;
        };
        if let Some(from) = editor.from {
            let kind = editor.kind.into();
            self.graph_write(Link { from, to, kind }, false, tx);
        } else {
            editor.from = Some(to);
            editor.query.clear();
            self.graph.selected = Some(to);
            tx.focus("graph-link-search", true);
        }
    }

    fn choose_first_graph_task(&mut self, tx: &mut Tx) {
        if let Some(num) = self
            .graph
            .editor
            .as_ref()
            .and_then(|editor| choices(self, editor).next().map(|t| t.num))
        {
            self.choose_graph_task(num, tx);
        }
    }
}

pub fn editor(state: &State, look: Look) -> Option<El> {
    let editor = state.graph.editor.as_ref()?;
    let title = if editor.from.is_some() {
        messages::desktop_graph_link_with()
    } else {
        messages::desktop_graph_choose_task()
    };
    let mut tasks = col()
        .key("graph-link-results")
        .w_full()
        .gap(4.0)
        .max_h(280.0)
        .min_h(0.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    let mut found = false;
    for task in choices(state, editor) {
        found = true;
        let num = task.num;
        let caption = format!("Z-{num} · {}", task.title);
        tasks = tasks.child(
            row()
                .key(format!("graph-link-choice-{num}"))
                .role("button")
                .label(&caption)
                .focusable(true)
                .press_on_return()
                .radius(10.0)
                .padding(8.0)
                .w_full()
                .focus_ring(2.0, 2.0, strom().alpha(0.7))
                .hover_fill(fill_2())
                .child(label(caption, META, text_1()).w_full().wrap())
                .on_press_tx(move |s: &mut State, tx| s.choose_graph_task(num, tx))
                .disabled(state.pending.is_some()),
        );
    }
    if !found {
        tasks = tasks.child(label(messages::desktop_graph_no_match(), META, text_2()));
    }
    let mut options = row().gap(6.0);
    for (kind, caption) in [("relates", messages::desktop_graph_linked()), ("blocks", messages::desktop_graph_blocked())] {
        options = options.child(projects::selected_button(
            ghost(&format!("graph-kind-{kind}"), caption, None, move |s, _| {
                if let Some(editor) = &mut s.graph.editor {
                    editor.kind = kind;
                }
            }),
            editor.kind == kind,
        ));
    }
    let sheet = theme::overlay_sheet(
        col()
            .key("graph-link-editor")
            .w_full()
            .max_w(510.0)
            .min_h(0.0)
            .shrink()
            .padding(18.0)
            .gap(10.0)
            .radius(22.0)
            .role("dialog")
            .label(title),
    )
    .child(label(title, PANEL, text_1()).wrap())
    .children(
        editor
            .from
            .map(|from| label(messages::desktop_graph_from_task(from), META, text_2())),
    )
    .children(editor.from.is_some().then_some(options))
    .child(
        input(
            &editor.query,
            "graph-link-search",
            messages::desktop_graph_search_tasks(),
            messages::desktop_graph_search_prompt(),
        )
        .on_edit(|s: &mut State| &mut s.graph.editor.as_mut().unwrap().query)
        .on_submit(State::choose_first_graph_task),
    )
    .child(tasks)
    .children(
        state
            .graph
            .error
            .as_ref()
            .map(|e| label(e, META, glut()).wrap().role("status")),
    )
    .child(row().w_full().justify_end().child(ghost(
        "graph-link-cancel",
        messages::desktop_graph_cancel(),
        None,
        |s, tx| {
            s.close_graph_editor(tx);
        },
    )));
    Some(
        super::sheets::dismissible_scrim("graph-link-overlay", |s: &mut State, tx| {
                if s.graph.editor.as_ref().is_some_and(|form| !form.query.text.is_empty()) {
                    tx.blur();
                } else {
                    s.close_graph_editor(tx);
                }
            }).child(
            col()
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .padding(16.0)
                .center()
                .child(super::sheets::rise(sheet, look, 16.0)),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped_link_requires_an_endpoint_in_the_project() {
        let task = |num, project: &str| Task {
            num,
            project: Some(project.into()),
            ..Task::default()
        };
        let mut state = State::new();
        state.model.show_project("inside");
        state.model.data = Some(Snapshot {
            tasks: vec![task(1, "outside"), task(2, "outside"), task(3, "inside")],
            ..Snapshot::default()
        });
        let mut editor = Editor {
            id: crate::DraftId::default(),
            from: Some(1),
            query: TextEdit::default(),
            kind: "relates",
        };
        assert_eq!(
            choices(&state, &editor).map(|t| t.num).collect::<Vec<_>>(),
            vec![3]
        );
        editor.from = Some(3);
        assert_eq!(
            choices(&state, &editor).map(|t| t.num).collect::<Vec<_>>(),
            vec![1, 2]
        );
    }

    #[test]
    fn cycles_and_disconnected_tasks_each_get_a_distinct_position() {
        let edge = |from, to| Link {
            from,
            to,
            kind: "relates".into(),
        };
        let positions = positions(&[edge(1, 2), edge(2, 1), edge(4, 5)], [1, 6, 8]);
        assert_eq!(positions.len(), 6);
        for (num, position) in &positions {
            assert!(
                positions
                    .iter()
                    .all(|(other, other_position)| num == other || position != other_position)
            );
        }
    }
}
