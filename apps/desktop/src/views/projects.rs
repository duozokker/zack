use crate::i18n::messages;
use super::*;
use crate::{
    Submitted,
    api::{Edit, Project, Snapshot, Status, Task, projects::{ProjectEdit, ProjectPatch}},
};
use chrono::Utc;


const TIERS: [&str; 3] = ["firma", "produkt", "beratung"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Tasks,
    Timeline,
    Graph,
}

struct NewProject {
    id: crate::DraftId,
    name: TextEdit,
    tier: &'static str,
    parent: Option<(String, String)>,
}

struct Stand {
    baseline: String,
    id: crate::DraftId,
    input: TextEdit,
}

struct Details {
    id: crate::DraftId,
    original: Project,
    name: TextEdit,
    tier: &'static str,
    parent: Option<String>,
    parent_changed: bool,
    color: Option<String>,
    focus: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct DetailsRevision {
    id: crate::DraftId,
    name: String,
    tier: &'static str,
    parent: Option<String>,
    parent_changed: bool,
    color: Option<String>,
    focus: Option<String>,
}

impl Details {
    fn revision(&self) -> DetailsRevision {
        DetailsRevision {
            id: self.id,
            name: self.name.text.clone(),
            tier: self.tier,
            parent: self.parent.clone(),
            parent_changed: self.parent_changed,
            color: self.color.clone(),
            focus: self.focus.clone(),
        }
    }
}

enum Confirm {
    Archive {
        id: String,
        slug: String,
        name: String,
    },
}

#[derive(Default)]
pub struct Projects {
    pub(crate) loading_tasks: bool,
    pub tab: Tab,
    pub(crate) side: Option<&'static str>,
    create: Option<NewProject>,
    pub(crate) undo_move: bool,
    pub(super) moving: Option<super::project_placement::MoveForm>,
    pub(super) over: Option<(String, super::project_placement::Position)>,
    pub(super) menu: Option<String>,
    selected: Option<String>,
    stand: Option<Stand>,
    error: Option<String>,
    details: Option<Details>,
    confirm: Option<Confirm>,
    archive_open: bool,
    archived: Option<crate::api::Result<Vec<Project>>>,
}

pub(super) fn task_move_target(state: &State, task: &Task) -> Option<&'static str> {
    let data = state.model.data.as_ref()?;
    (state.model.screen == Screen::Project
        && state.projects.tab == Tab::Tasks
        && !data.me.agent()
        && state.model.current_project().is_some_and(|p| project_tier(p) == "produkt")
        && data.project(task).is_some_and(|p| project_tier(p) == "produkt")
        && task.status != Status::Trash)
        .then_some(if task.side.as_deref() == Some("sales") { "produkt" } else { "sales" })
}

pub enum Action {
    Created(String, crate::DraftId, String),
    Stand(crate::DraftId, String),
    Focus,
    Moved,
    Archive(String),
    Updated(DetailsRevision),
    Restored(String),
    TimelineAdded(u8),
    TimelineRemoved(String),
}

impl State {
    pub fn project_modal_open(&self) -> bool {
        self.projects.moving.is_some()
            || self.projects.details.is_some()
            || self.projects.confirm.is_some()
    }

    pub fn project_editor_open(&self) -> bool {
        self.projects.create.is_some() || self.projects.stand.is_some() || self.projects.details.is_some()
    }

    pub fn reset_project_view(&mut self) {
        self.projects.tab = Tab::Tasks;
        self.projects.side = None;
        self.timeline.reset_view();
    }

    pub fn project_page_escape(&mut self, tx: &mut Tx) {
        if self.projects.stand.as_ref().is_some_and(|form| crate::draft_changed(Some(form.input.text.as_str()), form.baseline.as_str()))
            || self.projects.create.as_ref().is_some_and(|form| !form.name.text.is_empty())
            || (self.projects.tab == Tab::Timeline && self.timeline_has_draft())
        {
            tx.blur();
        } else if !self.close_timeline_form(tx) && !self.close_project_form(tx) {
            tx.blur();
        }
    }

    pub fn close_project_forms(&mut self) {
        self.projects.moving = None;
        self.projects.create = None;
        self.projects.details = None;
        self.projects.confirm = None;
        self.projects.stand = None;
        self.projects.menu = None;
        self.projects.error = None;
    }

    pub fn new_project_from_rail(&mut self, tx: &mut Tx) {
        self.show(Screen::Projects, tx);
        self.new_project(tx);
    }

    pub fn new_project(&mut self, tx: &mut Tx) {
        self.projects.archive_open = false;
        let tier = self
            .projects
            .selected
            .as_ref()
            .and_then(|slug| {
                self.model
                    .data
                    .as_ref()?
                    .projects
                    .iter()
                    .find(|p| &p.slug == slug)
            })
            .map(project_tier)
            .unwrap_or("firma");
        self.project_create_form(tier, None, tx);
    }

    fn project_create_form(
        &mut self,
        tier: &'static str,
        parent: Option<(String, String)>,
        tx: &mut Tx,
    ) {
        self.projects.create = Some(NewProject {
            id: crate::DraftId::default(),
            name: TextEdit::default(),
            tier,
            parent,
        });
        self.projects.menu = None;
        self.projects.error = None;
        tx.focus("project-name", true);
    }

    fn create_project(&mut self, tx: &mut Tx) {
        let Some(form) = &self.projects.create else {
            return;
        };
        let name = form.name.text.trim();
        if name.is_empty() {
            self.close_project_form(tx);
            return;
        }
        let Some(data) = self.model.data.as_ref() else {
            return;
        };
        let slug =
            super::agents::slugify(name, |slug| data.projects.iter().any(|p| p.slug == slug));
        let edit = ProjectEdit::Create {
            slug: slug.clone(),
            name: name.into(),
            tier: form.tier.into(),
            parent: form.parent.as_ref().map(|(slug, _)| slug.clone()),
        };
        self.projects.error = None;
        self.submit(
            Edit::Project(edit),
            Submitted::Project(Action::Created(slug, form.id, form.name.text.clone())),
            tx,
        );
    }

    fn edit_stand(&mut self, tx: &mut Tx) {
        let mut stand = TextEdit::default();
        stand.text = self
            .model
            .current_project()
            .and_then(|p| p.status_text.clone())
            .unwrap_or_default();
        self.projects.stand = Some(Stand { id: crate::DraftId::default(), baseline: stand.text.clone(), input: stand });
        self.projects.error = None;
        tx.focus("project-stand-text", true);
    }

    fn save_stand(&mut self, tx: &mut Tx) {
        let Some((project, stand)) = self
            .model
            .current_project()
            .zip(self.projects.stand.as_ref())
        else {
            return;
        };
        let text = stand.input.text.trim();
        if text == project.status_text.as_deref().unwrap_or("") {
            self.close_project_form(tx);
            return;
        }
        if stand.input.text.encode_utf16().count() > 600 {
            self.projects.error = Some(messages::desktop_projects_status_max().into());
            return;
        }
        self.submit(
            Edit::Project(ProjectEdit::Status {
                slug: project.slug.clone(),
                text: text.into(),
            }),
            Submitted::Project(Action::Stand(stand.id, stand.input.text.clone())),
            tx,
        );
    }

    pub fn close_project_form(&mut self, tx: &mut Tx) -> bool {
        if self.projects.moving.take().is_some()
            || self.projects.confirm.take().is_some()
            || self.projects.details.take().is_some()
        {
            self.projects.error = None;
            tx.blur();
            return true;
        }
        if self.projects.stand.take().is_some() {
            self.projects.error = None;
            tx.focus("project-stand-edit", true);
            return true;
        }
        if let Some(form) = self.projects.create.take() {
            self.projects.error = None;
            let key = form
                .parent
                .map(|(slug, _)| format!("project-menu-{slug}"))
                .unwrap_or_else(|| format!("create-{}", form.tier));
            tx.focus(key, true);
            return true;
        }
        self.projects.menu.take().is_some()
    }

    pub fn project_edited(&mut self, action: Action, tx: &mut Tx) {
        match action {
            Action::Created(slug, id, name) => {
                if self.projects.create.as_ref().is_some_and(|form| {
                    form.id == id && form.name.text == name
                }) {
                    self.projects.create = None;
                    self.projects.selected = Some(slug.clone());
                    tx.focus(format!("project-open-{slug}"), true);
                }
            }
            Action::Stand(id, text) => {
                if self.projects.stand.as_ref().is_some_and(|form| {
                    form.id == id && form.input.text == text
                }) {
                    self.projects.stand = None;
                    tx.focus("project-stand-edit", true);
                }
            }
            Action::Focus | Action::Moved => {}
            Action::Updated(sent) => {
                if let Some(editor) = self
                    .projects
                    .details
                    .as_mut()
                    .filter(|editor| editor.id == sent.id)
                {
                    if editor.revision() == sent {
                        self.projects.details = None;
                        tx.blur();
                    } else {
                        // The saved baseline moved, but the user's newer input stays in the editor.
                        editor.original.name = sent.name.trim().to_owned();
                        editor.original.tier = Some(sent.tier.into());
                        editor.original.color = sent.color;
                        editor.original.focus = sent.focus;
                        if sent.parent_changed {
                            editor.original.parent_id = sent.parent.as_ref().and_then(|slug| {
                                self.model.data.as_ref()?.projects.iter()
                                    .find(|project| &project.slug == slug)
                                    .map(|project| project.id.clone())
                            });
                            editor.parent_changed = editor.parent != sent.parent;
                        }
                    }
                }
            }
            Action::Archive(_) => {
                self.projects.confirm = None;
                self.projects.menu = None;
                if self.model.screen == Screen::Project { self.show(Screen::Projects, tx); }
            }
            Action::Restored(_) => {
                self.projects.confirm = None;
            }
            Action::TimelineAdded(level) => {
                self.timeline.entry_added(level);
                tx.focus("timeline-title", true);
            }
            Action::TimelineRemoved(_) => {}
        }
        self.projects.error = None;
    }

    pub fn project_archive_open(&self) -> bool {
        self.model.screen == Screen::Projects && self.projects.archive_open
    }

    pub fn open_project_archive(&mut self) {
        self.projects.archive_open = true;
        self.refresh_project_archive();
    }

    pub fn refresh_project_archive(&mut self) {
        if self.project_archive_open() {
            self.load(crate::api::Page::ArchivedProjects);
        }
    }

    pub fn archived_projects_loaded(&mut self, result: crate::api::Result<crate::api::Loaded>) {
        self.projects.archived = match result {
            Ok(crate::api::Loaded::ArchivedProjects(projects)) => Some(Ok(projects)),
            Err(error) => Some(Err(error)),
            _ => None,
        };
    }

    /// Brings an archived project back into its area at once, as the web does; the notice
    /// offers the undo.
    fn restore_project(&mut self, slug: &str, name: &str, tx: &mut Tx) {
        if self.pending.is_some() {
            return;
        }
        self.submit(
            Edit::Project(ProjectEdit::Restore(slug.to_owned())),
            Submitted::Project(Action::Restored(name.to_owned())),
            tx,
        );
    }

    fn toggle_archive(&mut self, _: &mut Tx) {
        self.close_project_forms();
        self.projects.archive_open = !self.projects.archive_open;
        self.refresh_project_archive();
    }

    fn change_project(&mut self, slug: &str, tx: &mut Tx) {
        let Some(data) = self.model.data.as_ref() else { return };
        let Some(project) = data.projects.iter().find(|p| p.slug == slug) else { return };
        let parent = data.projects.iter().find(|p| Some(&p.id) == project.parent_id.as_ref());
        let mut name = TextEdit::default();
        name.text.clone_from(&project.name);
        self.projects.details = Some(Details {
            id: crate::DraftId::default(),
            original: project.clone(),
            name,
            tier: project_tier(project),
            focus: project.focus.clone(),
            color: project.color.clone(),
            parent: parent.map(|p| p.slug.clone()),
            parent_changed: false,
        });
        self.projects.error = None;
        tx.focus("edit-project-name", true);
    }

    fn save_details(&mut self, tx: &mut Tx) {
        let Some(details) = &self.projects.details else { return };
        if details.name.text.trim().is_empty() {
            self.projects.error = Some(messages::desktop_projects_name_required().into());
            return;
        }
        let original = &details.original;
        let name = details.name.text.trim();
        let patch = ProjectPatch {
            name: (name != original.name).then(|| name.to_owned()),
            tier: (details.tier != project_tier(original)).then(|| details.tier.into()),
            color: (details.color != original.color).then(|| details.color.clone()),
            focus: (details.focus != original.focus).then(|| details.focus.clone()),
            parent: details.parent_changed.then(|| details.parent.clone()),
            ..Default::default()
        };
        if patch.is_empty() {
            self.close_project_form(tx);
            return;
        }
        let edit = ProjectEdit::Details {
            slug: original.slug.clone(),
            patch,
        };
        let sent = details.revision();
        self.submit(
            Edit::Project(edit),
            Submitted::Project(Action::Updated(sent)),
            tx,
        );
    }

    fn confirm_project(&mut self, tx: &mut Tx) {
        let Some(confirm) = &self.projects.confirm else { return };
        let (edit, action) = match confirm {
            Confirm::Archive { id, slug, name } => {
                if !self.model.data.as_ref().is_some_and(|data| {
                    data.projects.iter().any(|project| &project.id == id && &project.slug == slug)
                }) {
                    return;
                }
                (ProjectEdit::Archive(slug.clone()), Action::Archive(name.clone()))
            }
        };
        self.submit(Edit::Project(edit), Submitted::Project(action), tx);
    }

    pub fn project_edit_failed(&mut self, error: String) {
        self.projects.error = Some(error);
    }

    pub fn load_project_tasks(&mut self) {
        if let Some(project) = self.model.current_project() {
            self.projects.loading_tasks = true;
            self.load(crate::api::Page::ProjectTasks(project.slug.clone()));
        }
    }

    pub fn show_project_tab(&mut self, tab: Tab, tx: &mut Tx) {
        if self.projects.tab != tab {
            self.projects.tab = tab;
            match tab {
                Tab::Timeline => self.load_timeline(),
                Tab::Graph => self.load_graph(),
                Tab::Tasks => self.load_project_tasks(),
            }
            tx.scroll_to_instant("project-page-scroll", 0.0, 0.0);
        }
    }

    pub fn move_project_task(&mut self, num: u32, side: &'static str, focus: bool, tx: &mut Tx) {
        super::task_drag::land(self, vec![num], &super::task_drag::Target::Side(side), focus, tx);
    }

    pub(crate) fn active_project_side(&self) -> &'static str {
        self.projects.side.unwrap_or_else(|| {
            if self.model.current_project().and_then(|p| p.focus.as_deref()) == Some("sales") {
                "sales"
            } else {
                "produkt"
            }
        })
    }

    fn selected_project_task_index(
        &self, tasks: &[&Task], focused: Option<&str>, visible_side: Option<&str>,
    ) -> Option<usize> {
        let visible = |task: &Task| {
            visible_side.is_none_or(|side| task.side.as_deref().unwrap_or("produkt") == side)
        };
        tasks.iter().position(|task| visible(task) && focused == Some(task.row_key().as_str()))
            .or_else(|| tasks.get(self.model.selected).filter(|task| visible(task)).map(|_| self.model.selected))
    }

    pub fn move_selected_project_task(&mut self, side: &'static str, tx: &mut Tx) {
        let tasks = self.model.tasks();
        if let Some(task) = self.selected_project_task_index(&tasks, tx.focused(), Some(self.active_project_side()))
            .and_then(|i| tasks.get(i)).or_else(|| tasks.iter().find(|t| t.side.as_deref().unwrap_or("produkt") == self.active_project_side())) {
            let ids = super::task_drag::capture(self, task.num);
            super::task_drag::land(self, ids, &super::task_drag::Target::Side(side), true, tx);
        }
    }

    pub fn project_task_side_failed(&mut self, num: u32, side: &'static str, focus: bool, tx: &mut Tx) {
        if let Some(task) = self.model.tasks().into_iter().find(|task| task.num == num) {
            self.projects.side = Some(side);
            if focus {
                tx.focus_when_shown(task.row_key(), true);
            }
        }
        self.error = Some(messages::project_task_side_move_failed().into());
    }

    pub fn project_column(&mut self, side: &'static str, tx: &mut Tx) {
        self.projects.side = Some(side);
        let tasks = self.model.tasks();
        if let Some(index) = tasks
            .iter()
            .position(|t| t.side.as_deref().unwrap_or("produkt") == side)
        {
            let key = tasks[index].row_key();
            self.model.selected = index;
            tx.scroll_into_view(key.clone());
            tx.focus_when_shown(key, true);
        }
    }

    pub fn select_project_task(&mut self, delta: isize, tx: &mut Tx) {
        let focused = tx.focused().map(str::to_owned);
        tx.read_layout("project-side-tabs", move |state: &mut State, tabs, tx| {
            let tasks = state.model.tasks();
            let visible_side = tabs.map(|_| state.active_project_side());
            let current = state.selected_project_task_index(&tasks, focused.as_deref(), visible_side);
            let side = visible_side.or_else(|| current.map(|index| {
                tasks[index].side.as_deref().unwrap_or("produkt")
            }));
            let indices: Vec<_> = tasks.iter().enumerate()
                .filter(|(_, task)| side == Some(task.side.as_deref().unwrap_or("produkt")))
                .map(|(index, _)| index)
                .collect();
            if indices.is_empty() {
                return;
            }
            let next = current.and_then(|index| indices.iter().position(|i| *i == index))
                .map_or_else(
                    || if delta > 0 { 0 } else { indices.len() - 1 },
                    |index| index.saturating_add_signed(delta).min(indices.len() - 1),
                );
            let index = indices[next];
            let key = tasks[index].row_key();
            state.model.selected = index;
            tx.scroll_into_view(key.clone());
            tx.focus_when_shown(key, true);
        });
    }

    pub fn move_project_row(&mut self, delta: isize, tx: &mut Tx) {
        let Some(data) = &self.model.data else { return };
        let rows: Vec<_> = TIERS
            .into_iter()
            .flat_map(|tier| roots(data, tier))
            .flat_map(|project| std::iter::once(project).chain(children(data, project)))
            .collect();
        if rows.is_empty() {
            return;
        }
        let current = rows
            .iter()
            .position(|p| Some(&p.slug) == self.projects.selected.as_ref());
        let index = current.map_or_else(
            || if delta > 0 { 0 } else { rows.len() - 1 },
            |index| index.saturating_add_signed(delta).min(rows.len() - 1),
        );
        self.projects.selected = Some(rows[index].slug.clone());
        let key = format!("project-open-{}", rows[index].slug);
        tx.focus(&key, true);
        tx.scroll_into_view(key);
    }
}

fn project_tier(project: &Project) -> &'static str {
    match project.tier.as_deref() {
        Some("produkt") => "produkt",
        Some("beratung") => "beratung",
        _ => "firma",
    }
}

fn tier_caption(tier: &str) -> &'static str {
    match tier {
        "produkt" => messages::labels_side_product(),
        "beratung" => messages::labels_tier_consulting(),
        _ => messages::labels_tier_company(),
    }
}

pub(super) fn is_root(data: &Snapshot, project: &Project) -> bool {
    !data
        .projects
        .iter()
        .any(|parent| Some(&parent.id) == project.parent_id.as_ref())
}

fn roots<'a>(data: &'a Snapshot, tier: &'a str) -> impl Iterator<Item = &'a Project> {
    data.projects
        .iter()
        .filter(move |p| project_tier(p) == tier && is_root(data, p))
}

pub fn children<'a>(data: &'a Snapshot, project: &'a Project) -> impl Iterator<Item = &'a Project> {
    data.projects
        .iter()
        .filter(move |p| p.parent_id.as_ref() == Some(&project.id))
}

fn open_count(data: &Snapshot, project: &Project, side: Option<&str>) -> usize {
    if let Some(open) = &project.open {
        return match side {
            Some("sales") => open.sales,
            Some("produkt") => open.produkt,
            _ => open.total,
        };
    }
    data.tasks
        .iter()
        .filter(|task| {
            data.project(task).is_some_and(|p| p.id == project.id)
                && side.is_none_or(|side| task.side.as_deref() == Some(side))
                && matches!(
                    task.status,
                    Status::Backlog | Status::Todo | Status::Doing | Status::Review
                )
        })
        .count()
}

fn age_days(project: &Project) -> Option<i64> {
    project
        .status_at
        .as_deref()
        .and_then(crate::api::parse_time)
        .map(|at| (Utc::now() - at).num_days().max(0))
}

fn project_row(state: &State, data: &Snapshot, project: &Project, nested: bool) -> El {
    let count = open_count(data, project, None);
    let menu_open = state.projects.menu.as_ref() == Some(&project.slug);
    let slug = project.slug.clone();
    let commands = project_actions(project);
    let menu_slug = slug.clone();
    let focused = slug.clone();
    let selected = state.projects.selected.as_ref() == Some(&slug);
    let mut button = row()
        .key(format!("project-open-{slug}"))
        .role("button")
        .label(&project.name)
        .focusable(true)
        .press_on_return()
        .grow(1.0)
        .min_w(0.0)
        .px(10.0)
        .py(7.0)
        .gap(8.0)
        .radius(12.0)
        .center_y()
        .hover_fill(fill_1())
        .a11y_selected(selected)
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .on_focus_change(move |s: &mut State, focus, _| {
            if focus {
                s.projects.selected = Some(focused.clone());
            }
        })
        .on_press_tx(commands.handler(messages::desktop_projects_open_project()))
        .child(bead(project_hue(Some(data), project), 8.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(label(&project.name, STRONG, text_1()).wrap())
                .child(
                    label(
                        project
                            .status_text
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(messages::desktop_projects_no_status()),
                        META,
                        if age_days(project).is_some_and(|d| d < 7) {
                            text_2()
                        } else {
                            text_3()
                        },
                    )
                    .wrap()
                    .max_lines(2),
                ),
        )
        .child(label(
            if count == 0 {
                messages::desktop_projects_nothing_open().into()
            } else {
                messages::desktop_projects_open_count(count)
            },
            META,
            text_2(),
        ));
    if selected {
        button = lit(button);
    }
    button = super::project_placement::row(button, state, &slug);
    let mut row_item = col()
        .w_full()
        .gap(4.0)
        .pl(if nested { 22.0 } else { 0.0 })
        .child(
            row().w_full().center_y().gap(6.0).child(button).child(
                ghost(
                    &format!("project-menu-{slug}"),
                    "···",
                    None,
                    move |s, _| {
                        s.projects.menu = (!menu_open).then(|| menu_slug.clone());
                    },
                )
                .label(messages::desktop_projects_project_actions())
                .help(messages::desktop_projects_project_actions()),
            ),
        );
    if menu_open {
        row_item = row_item.child(row().key("project-row-commands").gap(7.0).pl(14.0).flex_wrap().children(commands.buttons(state)));
    }
    commands.menu(row_item.key(format!("project-actions-{slug}")))
}

fn new_project_row(state: &State, form: &NewProject) -> El {
    overlay_sheet(col().key("project-create-form").w_full().padding(10.0).gap(6.0).radius(14.0))
        .child(
            label(
                form.parent.as_ref().map_or_else(
                    || messages::desktop_projects_create_in_tier(tier_caption(form.tier)),
                    |(_, name)| messages::desktop_projects_subproject_of(name),
                ),
                META_STRONG,
                text_2(),
            )
            .wrap(),
        )
        .child(
            input(
                &form.name,
                "project-name",
                messages::settings_name(),
                if form.parent.is_some() {
                    messages::desktop_projects_child_name()
                } else {
                    messages::desktop_projects_project_name()
                },
            )
            .max_len(crate::text_limits::PROJECT_NAME)
            .on_edit(|s: &mut State| &mut s.projects.create.as_mut().unwrap().name)
            .on_submit(State::create_project),
        )
        .children(
            state
                .projects
                .error
                .as_ref()
                .map(|text| label(text, META, glut()).wrap().role("status")),
        )
        .child(
            row()
                .w_full()
                .justify_end()
                .gap(6.0)
                .child(ghost("project-cancel", messages::desktop_projects_cancel(), None, |s, tx| {
                    s.close_project_form(tx);
                }))
                .child(
                    ghost("create-project", messages::desktop_projects_create(), None, State::create_project)
                        .disabled(state.pending.is_some()),
                ),
        )
}

pub fn index(state: &State, _look: Look) -> El {
    if state.projects.archive_open { return archive(state); }
    let data = state.model.data.as_ref().unwrap();
    let mut list = super::pages::scroller("projects-list").gap(20.0);
    for tier in TIERS {
        let caption = if tier == "produkt" { messages::labels_tier_products() } else { tier_caption(tier) };
        let roots: Vec<_> = roots(data, tier).collect();
        let count = roots
            .iter()
            .map(|p| 1 + children(data, p).count())
            .sum::<usize>();
        let mut group = col().w_full().gap(4.0).child(section(caption, Some(count)));
        for project in roots {
            group = group.child(project_row(state, data, project, false));
            for child in children(data, project) {
                group = group.child(project_row(state, data, child, true));
            }
            if let Some(form) = state.projects.create.as_ref().filter(|form| {
                form.parent
                    .as_ref()
                    .is_some_and(|(slug, _)| slug == &project.slug)
            }) {
                group = group.child(col().w_full().pl(22.0).child(new_project_row(state, form)));
            }
        }
        group = group.child(
            match state
                .projects
                .create
                .as_ref()
                .filter(|form| form.tier == tier && form.parent.is_none())
            {
                Some(form) => new_project_row(state, form),
                None => row().pl(8.0).child(ghost(
                    &format!("create-{tier}"),
                    &messages::desktop_projects_create_in_tier(tier_caption(tier)),
                    Some(&icons::PLUS),
                    move |s, tx| s.project_create_form(tier, None, tx),
                )),
            },
        );
        list = list.child(group);
    }
    let missing = data
        .projects
        .iter()
        .filter(|p| age_days(p).is_none_or(|days| days >= 30))
        .count();
    let count = data.projects.len();
    let mut hint = messages::desktop_projects_count(count as i64);
    if missing > 0 {
        hint.push_str(&messages::desktop_projects_missing_status(missing));
    }
    super::pages::page(
        "projects",
        COLUMN + 32.0,
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(header(
                messages::nav_projects(),
                Some(hint),
                Some(row().gap(7.0).child(ghost("project-archive-view", messages::desktop_projects_archive_title(), None, State::toggle_archive)).child(
                    ghost(
                        "new-project",
                        messages::desktop_projects_new_project(),
                        Some(&icons::PLUS),
                        State::new_project,
                    )
                    .help(crate::keys::hint("project.new")),
                )),
            ))
            .child(list),
    )
}

fn stand(state: &State, data: &Snapshot, project: &Project) -> El {
    let has_status = project
        .status_text
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let mut card = tile(
        col()
            .key("project-stand")
            .w_full()
            .padding(14.0)
            .gap(8.0)
            .radius(18.0),
    )
    .child(
        row()
            .w_full()
            .center_y()
            .gap(6.0)
            .child(bead(project_hue(Some(data), project), 7.0))
            .child(label(messages::desktop_projects_status(), TITLE, text_1()).grow(1.0))
            .children(state.projects.stand.is_none().then(|| {
                ghost(
                    "project-stand-edit",
                    if has_status {
                        messages::desktop_projects_refresh()
                    } else {
                        messages::desktop_projects_set_status()
                    },
                    None,
                    State::edit_stand,
                )
            })),
    );
    if let Some(form) = &state.projects.stand {
        let edit = &form.input;
        let count = edit.text.encode_utf16().count();
        let field = well(
            text_input(edit, BODY)
                .key("project-stand-text")
                .label(messages::desktop_projects_project_status())
                .w_full()
                .min_h(76.0)
                .padding(10.0)
                .radius(12.0)
                .color(text_1())
                .return_inserts_newline(true)
                .on_edit(|s: &mut State| &mut s.projects.stand.as_mut().unwrap().input)
                .on_input_key(|s: &mut State, event, tx| {
                    if event.key == rune::Key::Enter && !event.mods.shift {
                        s.save_stand(tx);
                        true
                    } else {
                        false
                    }
                }),
        )
        .placeholder(
            messages::desktop_projects_status_prompt(),
            text_3(),
        );
        return card
            .child(rune::auto_grow(field, 3, 7))
            .children(
                state
                    .projects
                    .error
                    .as_ref()
                    .map(|e| label(e, META, glut()).wrap().role("status")),
            )
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(label(
                        format!("{count}/600"),
                        META,
                        if count > 600 { glut() } else { text_3() },
                    ))
                    .child(
                        label(messages::desktop_projects_editor_help(), META, text_3())
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    )
                    .child(ghost("stand-cancel", messages::desktop_projects_cancel(), None, |s, tx| {
                        s.close_project_form(tx);
                    }))
                    .child(
                        ghost("stand-save", messages::settings_save(), None, State::save_stand)
                            .disabled(state.pending.is_some() || count > 600),
                    ),
            );
    }
    if let Some(text) = project.status_text.as_deref().filter(|_| has_status) {
        let date = ago(project.status_at.as_deref()).unwrap_or_default();
        let by = data.actor(project.status_by.as_deref(), None);
        let mut meta = Vec::new();
        if let Some(actor) = by {
            meta.push(actor.display().to_owned());
        }
        if !date.is_empty() {
            meta.push(date);
        }
        if let Some(days) = age_days(project).filter(|days| *days >= 30) {
            meta.push(messages::desktop_projects_stale_status(days as i64));
        }
        card = card
            .child(
                label(
                    text,
                    LEDE,
                    if age_days(project).is_some_and(|days| days < 7) {
                        text_1()
                    } else {
                        text_2()
                    },
                )
                .wrap(),
            )
            .child(label(meta.join(" · "), META, text_3()).wrap());
    } else {
        card = card.child(
            label(
                messages::desktop_projects_no_status_hint(),
                BODY,
                text_2(),
            )
            .wrap(),
        );
    }
    card
}

pub(super) fn selected_button(button: El, active: bool) -> El {
    button
        .a11y_selected(active)
        .fill(if active {
            strom().alpha(0.16)
        } else {
            fill_1()
        })
        .border(1.0, if active { strom().alpha(0.55) } else { line() })
}

fn focus_switch(state: &State, project: &Project) -> El {
    let mut group = row()
        .gap(4.0)
        .center_y()
        .child(label(messages::desktop_projects_focus(), META, text_2()).pr(4.0));
    for (side, caption) in [("sales", messages::labels_side_sales()), ("produkt", messages::labels_side_product())] {
        let active = project.focus.as_deref() == Some(side);
        let slug = project.slug.clone();
        group = group.child(selected_button(
            ghost(
                &format!("project-focus-{side}"),
                caption,
                None,
                move |s, tx| {
                    s.submit(
                        Edit::Project(ProjectEdit::Focus {
                            slug: slug.clone(),
                            focus: (!active).then(|| side.into()),
                        }),
                        Submitted::Project(Action::Focus),
                        tx,
                    );
                },
            )
            .disabled(state.pending.is_some()),
            active,
        ));
    }
    group
}

fn project_task_groups(
    state: &State,
    data: &Snapshot,
    project: &Project,
    all: &[&Task],
    side: Option<&'static str>,
    look: Look,
) -> El {
    let mut content = col().w_full().min_w(0.0).gap(4.0);
    let mut shown = false;
    for (index, group) in std::iter::once(project)
        .chain(children(data, project))
        .enumerate()
    {
        let mut tasks = all.iter().enumerate().filter_map(|(index, task)| {
            if !data.project(task).is_some_and(|p| p.id == group.id) {
                return None;
            }
            let own_side = task.side.as_deref().unwrap_or("produkt");
            if side.is_none() || side == Some(own_side) {
                return Some((index, task, false));
            }
            if !side.is_some_and(|side| task_drag::side_slot(state, task.num, side)) {
                return None;
            }
            Some((index, task, true))
        }).peekable();
        if tasks.peek().is_none() {
            continue;
        }
        shown = true;
        if index > 0 {
            content = content.child(section(&group.name, Some(tasks.clone().filter(|(_, _, slot)| !slot).count())));
        }
        for (index, task, slot) in tasks {
            let item = if slot {
                el().key(format!("side-drop-slot-{}", task.num)).w_full().h(56.0)
                    .radius(14.0).fill(strom().alpha(0.12)).border(1.0, strom().alpha(0.35))
                    .transition(Transition::none())
            } else {
                super::lists::task_row(state, task, index, look)
            };
            content = content.child(item);
        }
    }
    if !shown {
        content = content.child(empty(
            if side.is_some() {
                messages::desktop_projects_nothing_open_sentence()
            } else {
                messages::desktop_projects_no_open_tasks()
            },
            &format!("project-empty-{}", side.unwrap_or("tasks")),
        ));
    }
    if let Some(side) = side {
        let caption = if side == "sales" { messages::labels_side_sales() } else { messages::labels_side_product() };
        content = content.child(row().child(ghost(
            &format!("project-add-{side}"),
            &messages::desktop_projects_new_task_for(caption),
            Some(&icons::PLUS),
            move |s, tx| s.open_composer_with_side(Some(side), tx),
        )));
    }
    content
}

pub fn view(state: &State, look: Look, window_width: f32) -> El {
    let Some(data) = state.model.data.as_ref() else {
        return el();
    };
    let Some(project) = state.model.current_project() else {
        return col()
            .w_full()
            .items_center()
            .gap(8.0)
            .child(empty(
                messages::desktop_projects_project_missing(),
                "project-unavailable",
            ))
            .child(ghost("projects-back", messages::desktop_projects_all_projects(), None, |s, tx| {
                s.show(Screen::Projects, tx)
            }));
    };
    let product = project_tier(project) == "produkt";
    let count = open_count(data, project, None)
        + children(data, project)
            .map(|p| open_count(data, p, None))
            .sum::<usize>();
    let caption = if count == 0 {
        messages::desktop_projects_nothing_open().into()
    } else {
        messages::desktop_projects_open_count(count)
    };
    let mut crumbs = row().w_full().gap(6.0).px(12.0).child(ghost(
        "projects-back",
        tier_caption(project_tier(project)),
        None,
        |s, tx| s.show(Screen::Projects, tx),
    ));
    if let Some(parent) = data
        .projects
        .iter()
        .find(|p| Some(&p.id) == project.parent_id.as_ref())
    {
        let slug = parent.slug.clone();
        crumbs = crumbs.child(ghost(
            "project-parent",
            &parent.name,
            Some(&icons::CHEVRON),
            move |s, tx| s.show_project(&slug, tx),
        ));
    }
    let mut tabs = row().key("project-tabs").role("tablist").gap(5.0);
    for (tab, text, key) in [
        (Tab::Tasks, messages::desktop_projects_tasks(), "project-tab-tasks"),
        (Tab::Timeline, messages::desktop_projects_timeline(), "project-tab-timeline"),
        (Tab::Graph, messages::desktop_projects_graph(), "project-tab-graph"),
    ] {
        tabs = tabs.child(selected_button(
            ghost(key, text, None, move |s, tx| s.show_project_tab(tab, tx)).role("tab"),
            state.projects.tab == tab,
        ));
    }
    let body = match state.projects.tab {
        Tab::Timeline => super::timeline::view(state, data),
        Tab::Graph => super::graph::view(state, data),
        Tab::Tasks if product => {
            let all = state.model.tasks();
            let narrow = window_width < RAIL + 712.0;
            let active = state.active_project_side();
            let mut columns = row()
                .key("product-columns")
                .w_full()
                .gap(16.0)
                .items_stretch();
            let mut side_tabs = row().key("project-side-tabs").role("tablist")
                .label(messages::project_task_side_sides()).gap(5.0);
            for (side, caption) in [
                ("sales", messages::project_task_side_sales()),
                ("produkt", messages::project_task_side_product()),
            ] {
                if narrow {
                    let tab = selected_button(
                        ghost(&format!("project-side-tab-{side}"), caption, None, move |s, tx| {
                            s.project_column(side, tx);
                        }).role("tab"),
                        active == side,
                    );
                    side_tabs = side_tabs.child(task_drag::target(tab, state, task_drag::Target::Side(side)));
                    if active != side {
                        continue;
                    }
                }
                let count = open_count(data, project, Some(side))
                    + children(data, project)
                        .map(|p| open_count(data, p, Some(side)))
                        .sum::<usize>();
                let mut title = row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(label(caption, TITLE, text_1()))
                    .child(label(count.to_string(), META, text_3()));
                if project.focus.as_deref() == Some(side) {
                    title = title.child(chip(label(messages::desktop_projects_focus(), META, strom())));
                }
                let column = col()
                        .key(format!("project-side-{side}"))
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(5.0)
                        .radius(14.0)
                        .child(title)
                        .child(project_task_groups(
                            state,
                            data,
                            project,
                            &all,
                            Some(side),
                            look,
                        ));
                columns = columns.child(task_drag::target(column, state, task_drag::Target::Side(side)));
            }
            if narrow { col().gap(8.0).child(side_tabs).child(columns) } else { columns }
        }
        Tab::Tasks => project_task_groups(state, data, project, &state.model.tasks(), None, look),
    };
    let mut surface = super::pages::scroller("project-page-scroll");
    if state.projects.tab == Tab::Tasks {
        surface = surface.scroll_fade(super::lists::under_pill());
    }
    super::pages::page(
        "project-page",
        if product { 1100.0 } else { COLUMN + 32.0 },
        surface
            .gap(12.0)
            .child(crumbs)
            .child(context_menu(header(
                &project.name, Some(caption),
                Some(row().gap(7.0).child(ghost("project-header-edit", messages::desktop_projects_edit(), None, {
                    project_actions(project).handler("project-edit")
                })).child(browser_button())),
            ), project))
            .children(product.then(|| focus_switch(state, project)))
            .child(stand(state, data, project))
            .children(project_origin_ideas(state, &project.slug))
            .children(super::asse::project_assets_view(state, &project.slug))
            .children(super::time::project_time(state, project))
            .child(tabs)
            .child(body),
    )
}

pub(super) fn context_menu(element: El, project: &Project) -> El {
    project_actions(project).menu(element)
}

fn project_actions(project: &Project) -> super::context::Actions {
    use super::context::{Actions, Item, references};
    let project_id = project.id.clone();
    Actions::new(move |state| {
        let Some(project) = state
            .model
            .data
            .as_ref()
            .and_then(|d| d.projects.iter().find(|p| p.id == project_id))
        else {
            return vec![];
        };
        let slug = project.slug.clone();
        let mut items = vec![Item::new(
            messages::desktop_projects_open_project(),
            move |s, tx| s.show_project(&slug, tx),
        )];
        let edit = project.slug.clone();
        items.push(
            Item::new(messages::desktop_projects_edit(), move |s, tx| {
                s.change_project(&edit, tx)
            })
            .identified("project-edit"),
        );
        if state.pending.is_none() {
            let slug = project.slug.clone();
            items.push(
                Item::new(messages::web_projects_move(), move |s, tx| {
                    super::project_placement::open(s, &slug, tx)
                })
                .identified("project-move"),
            );
            let slug = project.slug.clone();
            items.push(Item::new(
                messages::desktop_projects_edit_status(),
                move |s, tx| {
                    s.show_project(&slug, tx);
                    s.edit_stand(tx);
                },
            ));
            if project.parent_id.is_none() {
                let parent = (project.slug.clone(), project.name.clone());
                let tier = project_tier(project);
                items.push(
                    Item::new(messages::desktop_projects_add_child_action(), move |s, tx| {
                        s.show(Screen::Projects, tx);
                        s.projects.archive_open = false;
                        s.project_create_form(tier, Some(parent.clone()), tx);
                    })
                    .identified(format!("project-child-{}", project.slug)),
                );
            }
        }
        items.extend(references(
            project.id.clone(),
            format!("/projekte/{}", project.slug),
        ));
        if state.pending.is_none() {
            let (id, slug, name) = (project.id.clone(), project.slug.clone(), project.name.clone());
            items.push(
                Item::new(messages::desktop_projects_archive_action(), move |s, tx| {
                    s.projects.confirm = Some(Confirm::Archive {
                        id: id.clone(),
                        slug: slug.clone(),
                        name: name.clone(),
                    });
                    tx.focus("project-confirm-cancel", true);
                })
                .identified(format!("project-archive-{}", project.slug))
                .danger(),
            );
        }
        items
    })
}

fn archive(state: &State) -> El {
    use super::context::{Item, references, with_checked_menu};
    let mut list = super::pages::scroller("project-archive-list").gap(8.0);
    match state.projects.archived.as_ref() {
        Some(Ok(projects)) if !projects.is_empty() => {
            for project in projects {
                let restore = {
                    let (slug, name) = (project.slug.clone(), project.name.clone());
                    move |state: &mut State, tx: &mut Tx| state.restore_project(&slug, &name, tx)
                };
                let mut meta = tier_caption(project_tier(project)).to_owned();
                if let Some(age) = super::ago(project.archived_at.as_deref()) {
                    meta.push_str(&messages::desktop_projects_archived_at(age));
                }
                let button = ghost(&format!("restore-project-{}", project.slug), messages::desktop_projects_restore(), None, restore.clone())
                    .disabled(state.pending.is_some());
                let row = tile(row().w_full().padding(10.0).gap(8.0).radius(12.0).center_y())
                    .child(col().grow(1.0).min_w(0.0).gap(2.0)
                        .child(label(&project.name, STRONG, text_1()))
                        .child(label(meta, META, text_3())))
                    .child(button);
                let id = project.id.clone();
                let path = format!("/projekte/{}", project.slug);
                let live_id = id.clone();
                list = list.child(with_checked_menu(
                    row,
                    move |s| {
                        s.projects
                            .archived
                            .as_ref()
                            .and_then(|p| p.as_ref().ok())
                            .is_some_and(|rows| rows.iter().any(|row| row.id == live_id))
                    },
                    move |_| {
                        let mut items = vec![Item::new(messages::desktop_projects_restore(), restore.clone())];
                        items.extend(references(id.clone(), path.clone()));
                        items
                    },
                ));
            }
        }
        Some(Ok(_)) => list = list.child(empty(messages::desktop_projects_no_archive(), "project-archive-empty")),
        Some(Err(e)) => list = list.child(label(e.one_line(), BODY, glut()).wrap()),
        None => list = list.child(label(messages::desktop_projects_loading(), BODY, text_2())),
    }
    super::pages::page("project-archive", COLUMN + 32.0,
        col().w_full().grow(1.0).min_h(0.0)
            .child(header(messages::desktop_projects_project_archive(), None, Some(ghost("project-archive-back", messages::desktop_projects_active_projects(), None, State::toggle_archive))))
            .child(list))
}

pub(super) fn project_dialog(content: El, caption: &str, key: &str, look: Look) -> El {
    let details = key == "project-details-dialog";
    let dismiss = move |s: &mut State, tx: &mut Tx| {
        if details
            && s.projects.details.as_ref().is_some_and(|form| {
                form.name.text != form.original.name || form.tier != project_tier(&form.original)
                    || form.color != form.original.color || form.focus != form.original.focus
                    || form.parent_changed
            })
        {
            tx.blur();
        } else {
            s.close_project_form(tx);
        }
    };
    super::file_drop::Place::Refuse.target(
        overlay_fade(el().key(format!("{key}-overlay"))).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center().modal_trap()
    )
        .on_escape(dismiss)
        .child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(shade(0.55)).on_press_tx(dismiss))
        .child(super::sheets::rise(overlay_sheet(col().key(key).role("dialog").label(caption).w(570.0)
            .max_h(520.0).gap(12.0).padding(20.0).radius(18.0))
            .child(label(caption, TITLE, text_1()))
            .child(content), look, 16.0))
}

pub(super) fn editor(state: &State, look: Look) -> Option<El> {
    if state.projects.moving.is_some() {
        return super::project_placement::dialog(state, look);
    }
    if let Some(confirm) = &state.projects.confirm {
        let Confirm::Archive { name, .. } = confirm;
        let caption = messages::desktop_projects_archive_project();
        let content = col().w_full().gap(14.0)
            .child(label(messages::common_quoted(name), BODY, text_2()).wrap())
            .children(state.projects.error.as_ref().map(|error| label(error, META, glut()).wrap().role("status")))
            .child(row().w_full().justify_end().gap(6.0)
                .child(ghost("project-confirm-cancel", messages::desktop_projects_cancel(), None, |s, tx| { s.close_project_form(tx); }))
                .child(ghost("project-confirm", messages::desktop_projects_archive(), None, State::confirm_project)
                    .disabled(state.pending.is_some())
                    .border(1.0, glut().alpha(0.65))));
        return Some(project_dialog(content, caption, "project-action-dialog", look));
    }
    let details = state.projects.details.as_ref()?;
    let data = state.model.data.as_ref()?;
    let project = data.projects.iter().find(|p| p.id == details.original.id)?;
    let mut fields = col().w_full().gap(7.0).min_h(0.0)
        .scroll(rune::ScrollSpec { stick_bottom: false })
        .child(label(messages::settings_name(), META_STRONG, text_2()))
        .child(input(&details.name, "edit-project-name", messages::desktop_projects_project_name_short(), "").max_len(crate::text_limits::PROJECT_NAME)
            .on_edit(|s: &mut State| &mut s.projects.details.as_mut().unwrap().name))
        .child(label(messages::desktop_projects_area(), META_STRONG, text_2()))
        .child(row().gap(6.0).children(TIERS.map(|tier| {
            selected_button(ghost(&format!("edit-tier-{tier}"), tier_caption(tier), None, move |s, _| {
                let details = s.projects.details.as_mut().unwrap();
                details.tier = tier;
                if tier != "produkt" { details.focus = None; }
            }), details.tier == tier)
        })))
        .child(label(messages::desktop_projects_color(), META_STRONG, text_2()))
        .child(row().gap(6.0).flex_wrap().children([
            (messages::desktop_projects_automatic(), None), (messages::desktop_projects_purple(), Some("#a78bfa")), (messages::desktop_projects_blue(), Some("#6f9dff")),
            (messages::desktop_projects_pink(), Some("#ff8fb1")), (messages::desktop_projects_lime(), Some("#c8e870")), (messages::desktop_projects_teal(), Some("#5fd4f5")),
            (messages::desktop_projects_mint(), Some("#62e6b4")),
        ].map(|(name, color)| {
            selected_button(ghost(&format!("edit-color-{}", color.unwrap_or("automatic").trim_start_matches('#')), name, None, move |s, _| {
                s.projects.details.as_mut().unwrap().color = color.map(str::to_owned);
            }), details.color.as_deref() == color)
        })));
    if details.tier == "produkt" {
        fields = fields.child(label(messages::desktop_projects_focus(), META_STRONG, text_2()))
            .child(row().gap(6.0).children([(messages::desktop_projects_no_focus(), None), (messages::labels_side_sales(), Some("sales")), (messages::labels_side_product(), Some("produkt"))]
                .map(|(name, focus)| selected_button(ghost(&format!("edit-focus-{}", focus.unwrap_or("none")), name, None, move |s, _| {
                    s.projects.details.as_mut().unwrap().focus = focus.map(str::to_owned);
                }), details.focus.as_deref() == focus))));
    }
    if children(data, project).next().is_none() {
        let mut parents = row().gap(6.0).flex_wrap().child(selected_button(
            ghost("edit-parent-none", messages::desktop_projects_none(), None, |s, _| {
                let details = s.projects.details.as_mut().unwrap();
                details.parent = None;
                details.parent_changed = true;
            }),
            details.parent.is_none() && (details.parent_changed || details.original.parent_id.is_none()),
        ));
        for parent in data.projects.iter().filter(|p| p.parent_id.is_none() && p.id != project.id) {
            let slug = parent.slug.clone();
            parents = parents.child(selected_button(
                ghost(&format!("edit-parent-{slug}"), &parent.name, None, move |s, _| {
                    let details = s.projects.details.as_mut().unwrap();
                    details.parent = Some(slug.clone());
                    details.parent_changed = true;
                }),
                details.parent.as_ref() == Some(&parent.slug),
            ));
        }
        fields = fields.child(label(messages::desktop_projects_parent(), META_STRONG, text_2()))
            .children((!details.parent_changed && details.original.parent_id.is_some() && details.parent.is_none())
                .then(|| label(messages::desktop_projects_parent_archived(), META, text_3()).wrap()))
            .child(parents);
    }
    let content = col().w_full().min_h(0.0).gap(12.0).child(fields)
        .children(state.projects.error.as_ref().map(|error| label(error, META, glut()).wrap().role("status")))
        .child(row().w_full().justify_end().gap(6.0)
            .child(ghost("project-details-cancel", messages::desktop_projects_cancel(), None, |s, tx| { s.close_project_form(tx); }))
            .child(ghost("project-details-save", messages::settings_save(), None, State::save_details).disabled(state.pending.is_some())));
    Some(project_dialog(content, messages::desktop_projects_edit_details(), "project-details-dialog", look))
}

#[cfg(test)]
#[test]
fn project_save_acknowledgment_only_closes_the_submitted_draft() {
    use crate::{api::Api, mock::Mock};

    let mut state = State::new();
    state.model.data = Mock::new().snapshot().ok();
    let mut tx = Tx::default();
    state.change_project("farnquadrat", &mut tx);
    let editor = state.projects.details.as_mut().unwrap();
    editor.name.text = "Gespeichert".into();
    let sent = editor.revision();
    editor.name.text = "Weitergeschrieben".into();
    state.project_edited(Action::Updated(sent), &mut tx);
    let editor = state.projects.details.as_ref().unwrap();
    assert_eq!(editor.name.text, "Weitergeschrieben");
    assert_eq!(editor.original.name, "Gespeichert");

    let sent = editor.revision();
    state.change_project("farnquadrat", &mut tx);
    let reopened = state.projects.details.as_ref().unwrap().revision();
    state.project_edited(Action::Updated(sent), &mut tx);
    assert!(state.projects.details.as_ref().is_some_and(|editor| editor.revision() == reopened));
    state.project_edited(Action::Updated(reopened), &mut tx);
    assert!(state.projects.details.is_none());
}

#[cfg(test)]
#[test]
fn project_create_and_status_acknowledgments_keep_newer_drafts() {
    use crate::{api::Api, mock::Mock};

    let mut state = State::new();
    state.model.data = Mock::new().snapshot().ok();
    let mut tx = Tx::default();
    state.project_create_form("firma", None, &mut tx);
    state.projects.create.as_mut().unwrap().name.text = "Gesendet".into();
    let form = state.projects.create.as_ref().unwrap();
    let action = Action::Created("gesendet".into(), form.id, form.name.text.clone());
    state.projects.create.as_mut().unwrap().name.text = "Neuer Entwurf".into();
    state.project_edited(action, &mut tx);
    let creation_preserved = state.projects.create.as_ref().is_some_and(|form| {
        form.name.text == "Neuer Entwurf"
    });

    state.model.show_project("farnquadrat");
    state.edit_stand(&mut tx);
    state.projects.stand.as_mut().unwrap().input.text = "Gesendet".into();
    let form = state.projects.stand.as_ref().unwrap();
    let action = Action::Stand(form.id, form.input.text.clone());
    state.edit_stand(&mut tx);
    state.projects.stand.as_mut().unwrap().input.text = "Gesendet".into();
    state.project_edited(action, &mut tx);
    assert!(creation_preserved && state.projects.stand.is_some());
}

/// Where the project came from, if it began as an idea: one line each, as on the web.
fn project_origin_ideas(state: &State, slug: &str) -> Option<El> {
    if !state.ideas_on() {
        return None;
    }
    let ideas = state.ideas.project_ideas.get(slug)?;
    if ideas.is_empty() {
        return None;
    }
    let mut lines = col().w_full().px(4.0).gap(2.0);
    use super::ideas::IdeaButton;
    for idea in ideas {
        let num = idea.num;
        lines = lines.child(
            row()
                .key(format!("project-idea-{num}"))
                .role("link")
                .label(messages::desktop_projects_from_idea_named(num, &idea.title))
                .focusable(true)
                .press_on_return()
                .min_w(0.0)
                .py(2.0)
                .gap(6.0)
                .radius(6.0)
                .center_y()
                .focus_ring(2.0, 2.0, strom().alpha(0.7))
                .idea_reference(num)
                .child(label(messages::desktop_projects_from_idea(), META, text_3()))
                .child(label(format!("I-{num}"), MONO, text_3()))
                .child(label(&idea.title, META, text_2()).max_w(320.0).min_w(0.0).truncate()),
        );
    }
    Some(lines)
}
