//! Sort, group, filter and saved views, the order inside a list, and where a dragged issue lands.
use super::*;
use crate::actions::{On, Row};
use chrono::Datelike;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::Path;
use std::sync::Arc;

/// What a list is divided by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Group {
    #[default]
    Status,
    Person,
    Project,
    Priority,
    Milestone,
    None,
}
impl Group {
    pub const ALL: [Group; 6] = [
        Group::Status,
        Group::Person,
        Group::Project,
        Group::Priority,
        Group::Milestone,
        Group::None,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Group::Status => "Status",
            Group::Person => "Person",
            Group::Project => "Project",
            Group::Priority => "Priority",
            Group::Milestone => "Milestone",
            Group::None => "None",
        }
    }
    /// Its row, and its name in the file on this device.
    fn row(self) -> &'static str {
        match self {
            Group::Status => "list.group.status",
            Group::Person => "list.group.person",
            Group::Project => "list.group.project",
            Group::Priority => "list.group.priority",
            Group::Milestone => "list.group.milestone",
            Group::None => "list.group.none",
        }
    }
}
/// What comes first inside a group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Priority,
    Due,
    Newest,
    Changed,
}
impl Sort {
    pub const ALL: [Sort; 4] = [Sort::Priority, Sort::Due, Sort::Newest, Sort::Changed];
    pub fn name(self) -> &'static str {
        match self {
            Sort::Priority => "Priority",
            Sort::Due => "Due date",
            Sort::Newest => "Newest",
            Sort::Changed => "Recently changed",
        }
    }
    fn row(self) -> &'static str {
        match self {
            Sort::Priority => "list.sort.priority",
            Sort::Due => "list.sort.due",
            Sort::Newest => "list.sort.newest",
            Sort::Changed => "list.sort.changed",
        }
    }
}

/// One group of a list, one column of a board. An empty `id` holds the issues without a value.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Status(St),
    Person(String),
    Project(String),
    Priority(u8),
    Milestone(String),
    All,
}
impl Part {
    /// Names it in the keys of its elements.
    pub fn key(&self) -> String {
        match self {
            Part::Status(st) => format!("{st:?}"),
            Part::Person(id) => format!("person-{id}"),
            Part::Project(id) => format!("project-{id}"),
            Part::Priority(p) => format!("priority-{p}"),
            Part::Milestone(id) => format!("milestone-{id}"),
            Part::All => "all".into(),
        }
    }
}

/// Days the server cannot save in a view, because they move on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Soon {
    Week,
    Overdue,
}
impl Soon {
    pub fn name(self) -> &'static str {
        match self {
            Soon::Week => "Due this week",
            Soon::Overdue => "Overdue",
        }
    }
}

/// Where a dragged issue can land outside its list.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Project(String),
    Side(Side),
}
/// What the pointer holds the issues over.
#[derive(Clone, Debug, PartialEq)]
pub enum Over {
    /// An issue, and whether it is its lower half.
    Issue(String, bool),
    Part(Part),
    Place(Place),
}
/// What a drop does right now. Without one the drop is impossible.
#[derive(Clone, Debug)]
pub struct Aim {
    pub over: Over,
    /// The group that takes them, when it is another one.
    pub into: Option<Part>,
    /// The thin line: at this issue, and whether below it.
    pub line: Option<(String, bool)>,
    pub act: Act,
}

/// The issues of the current screen by their place in [`Db::issues`], in the order they are drawn.
#[derive(Debug, Default)]
pub struct Arranged {
    pub parts: Vec<(Part, Vec<usize>)>,
    /// The server knows the order set by hand and what is archived.
    placed: bool,
}

/// Everything the arrangement depends on. As long as it is equal, nothing is sorted again.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    data: (u64, usize, i32),
    screen: (Screen, Option<String>, Side, bool),
    filter: (Filter, Option<Soon>),
    how: (Group, Sort),
}

/// Every action of this part. `Act::Lists` carries it.
#[derive(Clone, Debug)]
pub enum Do {
    Group(Group),
    Sort(Sort),
    Fold(Part),
    /// The whole filter, with the days that are only here.
    Filter(Filter, Option<Soon>),
    /// Issues, in this order, behind another one of their priority, or before all of them.
    Place(Vec<String>, Option<String>),
    Nobody(Vec<String>),
    Milestone(Vec<String>, String),
    Side(Vec<String>, Side),
    /// Ask for the name of a new view, or of this one.
    Name(Option<String>),
    Named,
    Update(String),
    Private(String, bool),
    Archive(String),
    /// The list of archived issues.
    Archived,
    Restore(Remote, String),
    /// What the bar of a selection has no room for, from this button on.
    Rest(usize),
}

/// What this part remembers while the window is open.
#[derive(Clone, Debug, Default)]
pub struct Local {
    how: HashMap<String, (Group, Sort)>,
    /// My Issues has a filter of its own.
    mine: Filter,
    mine_soon: Option<Soon>,
    soon: Option<Soon>,
    folded: HashSet<Part>,
    /// The issues in the hand, and where they would land.
    pub held: Vec<String>,
    pub aim: Option<Aim>,
    /// The view that is getting a name. The inner `None` is a new one.
    pub naming: Option<Option<String>>,
    pub name: TextEdit,
    /// The question for the archived issues, while that list is open.
    archived: Option<Token>,
    restored: HashSet<String>,
    seen: RefCell<Option<(Seen, Arc<Arranged>)>>,
}

/// An archived issue as its list shows it.
#[derive(Clone, Debug)]
pub struct Gone {
    pub remote: Remote,
    pub number: String,
    pub title: String,
    pub project: String,
}

/// Up to 100 answers come at once.
const PAGE: u32 = 100;

fn row(id: &'static str, name: &str, group: u8, act: Act) -> Row {
    Row {
        id,
        name: name.into(),
        words: &[],
        keys: None,
        group,
        danger: false,
        act,
        more: vec![],
    }
}

/// The rows for right-click, Cmd K and keys.
pub fn rows(s: &State, on: &On) -> Vec<Row> {
    match on {
        On::Issues(ids) if s.is_list() => [
            (false, "issue.up", "Move up", "alt+up"),
            (true, "issue.down", "Move down", "alt+down"),
        ]
        .into_iter()
        .filter_map(|(down, id, name, keys)| {
            Some(Row {
                keys: Some(keys),
                ..row(id, name, 1, s.step(ids, down)?)
            })
        })
        .collect(),
        On::View(id) => s.view_rows(id),
        On::Nothing => s.list_rows(),
        _ => vec![],
    }
}

/// Orders decimals the way `total_cmp` does, as a number that can stand in a key.
fn bits(x: f64) -> i64 {
    let b = x.to_bits() as i64;
    b ^ (((b >> 63) as u64) >> 1) as i64
}
/// "Z-12" is 12. What has no number yet is newer than everything that has one.
fn number(i: &Issue) -> i64 {
    i.id.strip_prefix("Z-")
        .and_then(|n| n.parse().ok())
        .unwrap_or(i64::MAX)
}
/// The place in the one line of all issues. Nobody moved it as long as it is zero, then the number counts.
fn seat(i: &Issue) -> f64 {
    if i.draft {
        f64::NEG_INFINITY
    } else if i.position != 0.0 {
        i.position
    } else {
        match number(i) {
            i64::MAX => f64::INFINITY,
            n => n as f64,
        }
    }
}
fn key(i: &Issue, sort: Sort, prio: u8, changed: i64) -> [i64; 4] {
    let (a, b, c) = (-i64::from(prio), bits(seat(i)), number(i));
    match sort {
        Sort::Priority => [a, b, c, 0],
        Sort::Due => [i.due.as_ref().map_or(i64::MAX, |d| d.day.into()), a, b, c],
        Sort::Newest => [-number(i), a, b, 0],
        Sort::Changed => [-changed, a, b, c],
    }
}
/// The order of the server: priority, place, number.
pub(crate) fn rank(i: &Issue) -> [i64; 4] {
    key(i, Sort::Priority, i.prio, 0)
}
/// The next place behind `above`, or the first of all. Places are positions with their numbers.
fn below(all: impl Iterator<Item = (f64, i64)>, above: Option<(f64, i64)>) -> Option<f64> {
    let rank = |x: &(f64, i64)| (bits(x.0), x.1);
    let above = above.as_ref().map(rank);
    all.filter(|x| above.is_none_or(|a| rank(x) > a))
        .min_by_key(rank)
        .map(|x| x.0)
}
/// Where a move that is still on its way puts an issue. The server gets the neighbour and gives the
/// position, so until then this device works one out. `None` without a move or a neighbour.
pub(crate) fn moved(rows: &[crate::store::Row], id: &str, patch: &Value) -> Option<f64> {
    let after = patch["after"].as_str();
    if after.is_none() && patch["first"] != true {
        return None;
    }
    // One line for the whole workspace, whatever the priority.
    let near = || rows.iter().filter(move |r| r.kind == "issue" && r.id != id);
    let place = |r: &crate::store::Row| {
        let at = &r.data["position"];
        let at = at.as_f64().or_else(|| at.as_str()?.parse().ok())?;
        Some((at, r.data["number"].as_i64().unwrap_or(i64::MAX)))
    };
    let above = match after {
        Some(a) => Some(place(near().find(|r| r.id == a)?)?),
        None => None,
    };
    between(
        above.map(|x| x.0),
        below(near().filter_map(place), above),
        1,
    )?
    .pop()
}
/// Room for `n` issues between two neighbours, never on zero, which means "nobody moved it".
fn between(above: Option<f64>, below: Option<f64>, n: usize) -> Option<Vec<f64>> {
    let below = below.filter(|b| b.is_finite());
    let (first, step) = match (above, below) {
        (Some(a), _) if !a.is_finite() => return None,
        (Some(a), Some(b)) => {
            let step = (b - a) / (n + 1) as f64;
            (a + step, step)
        }
        (Some(a), None) => (a + 1.0, 1.0),
        (None, Some(b)) => (b - n as f64, 1.0),
        (None, None) => return None,
    };
    let mut all: Vec<f64> = (0..n).map(|k| first + step * k as f64).collect();
    if all.contains(&0.0) {
        all.iter_mut().for_each(|x| *x += step / 4.0);
    }
    Some(all)
}

impl State {
    /// The buttons for a selection, the most used first: key, name, action. The same rows the
    /// right-click offers.
    pub fn bar(&self) -> Vec<(String, &'static str, Act)> {
        let own = [
            ("Status", Prop::Status),
            ("Assign", Prop::Who),
            ("Priority", Prop::Priority),
            ("Project", Prop::Project),
        ];
        let own = own.map(|(name, p)| (format!("bulk-{p:?}"), name, Act::BulkMenu(p)));
        let on = On::Issues(self.sel.iter().cloned().collect());
        let more = crate::actions::rows(self, &on).into_iter().filter_map(|r| {
            let name = match r.id {
                "issue.labels" => "Label",
                "issue.due" => "Due date",
                "issue.archive" => "Archive",
                _ => return None,
            };
            Some((format!("bulk-{}", r.id), name, r.act))
        });
        own.into_iter().chain(more).collect()
    }
    pub(super) fn lists(&mut self, act: Do) {
        match act {
            Do::Rest(n) => {
                let rest = self.bar().into_iter().skip(n);
                let item = |(_, name, act): (String, &str, Act)| MenuItem {
                    glyph: Glyph::None,
                    text: name.into(),
                    on: false,
                    act,
                };
                let items = rest.map(item).collect();
                self.menu("", "bulk-more", items);
            }
            Do::Group(g) => self.set_how(|how| how.0 = g),
            Do::Sort(x) => self.set_how(|how| how.1 = x),
            Do::Fold(Part::Status(st)) => self.fold_group(st),
            Do::Fold(part) => {
                if !self.lists.folded.remove(&part) {
                    self.lists.folded.insert(part);
                }
            }
            Do::Filter(f, soon) => self.sift(f, soon),
            Do::Place(ids, after) => {
                // A move names its neighbour, and the server has to know both.
                let new = |id: &String| self.live.is_some() && self.remote(id).is_none();
                if ids.iter().chain(&after).any(new) {
                    return self.say("Not saved yet. Try again in a moment", ToastAct::None);
                }
                let Some(seats) = self.seats(&ids, after.as_deref()) else {
                    return;
                };
                let at: HashMap<&String, f64> = ids.iter().zip(seats).collect();
                let to = |i: &Issue| at.get(&i.id).copied().unwrap_or(i.position);
                // Each one goes behind the one before it.
                let ahead = std::iter::once(after.as_ref()).chain(ids.iter().map(Some));
                let wire: HashMap<&String, Value> = ids
                    .iter()
                    .zip(ahead)
                    .map(|(id, ahead)| {
                        let patch = match ahead {
                            Some(a) => json!({"after": self.remote(a).map(|r| r.id)}),
                            None => json!({"first": true}),
                        };
                        (id, patch)
                    })
                    .collect();
                let picked = std::mem::take(&mut self.sel);
                self.patch_each(
                    &ids,
                    "moved",
                    "changed the order",
                    |i| wire.get(&i.id).cloned().unwrap_or_default(),
                    |i| i.position = to(i),
                );
                // The next step moves the same ones.
                self.sel = picked;
            }
            Do::Nobody(ids) => self.patch_each(
                &ids,
                "assigned to nobody",
                "changed assignee to nobody",
                |_| json!({"assignee": null}),
                |i| i.who.clear(),
            ),
            Do::Milestone(ids, m) => {
                let name = self.milestone(&m).map(|m| m.name.clone());
                let verb = name.as_ref().map_or_else(
                    || "taken off the milestone".into(),
                    |n| format!("moved to {n}"),
                );
                let note = format!("changed milestone to {}", name.as_deref().unwrap_or("none"));
                let to = if m.is_empty() { Value::Null } else { json!(m) };
                self.patch_each(
                    &ids,
                    &verb,
                    &note,
                    |_| json!({"milestone": to}),
                    |i| i.milestone.clone_from(&m),
                );
            }
            Do::Side(ids, side) => {
                let (name, wire) = match side {
                    Side::Sales => ("Sales", "sales"),
                    Side::Product => ("Product", "produkt"),
                };
                self.patch_each(
                    &ids,
                    &format!("moved to {name}"),
                    &format!("changed side to {name}"),
                    |_| json!({"side": wire}),
                    |i| (i.side, i.sided) = (side, true),
                );
            }
            Do::Name(view) => {
                self.ov = None;
                let name = match &view {
                    Some(id) => self.saved(id).map(|v| v.name.clone()),
                    None if !self.can_save_view() => return self.save_view(),
                    None => Some(self.view_words(&self.filter)),
                };
                let Some(name) = name else { return };
                if view.is_none() || self.screen != Screen::Views {
                    self.screen = Screen::Issues;
                    self.proj = None;
                }
                let end = name.len();
                self.lists.name = TextEdit::new(name);
                self.lists.name.set_selection(0, end);
                self.lists.naming = Some(view);
                self.focus = Some("view-name");
            }
            Do::Named => {
                let name = self.lists.name.text.trim().to_string();
                if name.is_empty() {
                    return;
                }
                match self.lists.naming.clone() {
                    Some(Some(id)) => {
                        self.lists.naming = None;
                        if self.saved(&id).is_some_and(|v| v.name != name) {
                            let msg = format!("View renamed to “{name}”");
                            self.edit_view(&id, msg, json!({"name": name}), |v| {
                                v.name.clone_from(&name);
                            });
                        }
                    }
                    _ => self.save_view(),
                }
            }
            Do::Update(id) => {
                let Some(name) = self.saved(&id).map(|v| v.name.clone()) else {
                    return;
                };
                if !self.can_save_view() {
                    return self.save_view();
                }
                let (filter, board) = (self.filter.clone(), self.board);
                let whole = sync::view_input(&name, &filter, board, &self.db);
                let input = json!({"filter": whole["filter"], "layout": whole["layout"]});
                self.edit_view(&id, format!("View updated: “{name}”"), input, |v| {
                    v.filter = filter.clone();
                    v.board = board;
                    v.caption.clear();
                });
            }
            Do::Private(id, on) => {
                let Some(v) = self.saved(&id) else { return };
                let who = if on { "Only you see" } else { "Everyone sees" };
                let msg = format!("{who} “{}”", v.name);
                let to = if on { "private" } else { "workspace" };
                self.edit_view(&id, msg, json!({"visibility": to}), |v| v.private = on);
            }
            Do::Archive(id) => {
                let Some(v) = self.saved(&id) else { return };
                let msg = format!("View archived: “{}”", v.name);
                self.edit_view(&id, msg, json!({"archived": true}), |_| {});
            }
            Do::Archived => {
                self.apply(Act::Go(Screen::Issues));
                let ask = json!({"archived": true, "limit": PAGE});
                self.lists.archived = Some(self.ask("issue.list", ask));
                self.lists.restored.clear();
            }
            Do::Restore(remote, number) => {
                self.lists.restored.insert(remote.id.clone());
                self.change(format!("{number} restored"), |_| {});
                let input = json!({"patch": {"archived": false}});
                self.send("issue.update", Some(remote), input);
            }
        }
    }

    // ── What is shown, and in which order ──────────────────────────────────

    /// The filter of this screen, with the days only this device knows.
    pub fn sieve(&self) -> (&Filter, Option<Soon>) {
        if self.screen == Screen::My {
            (&self.lists.mine, self.lists.mine_soon)
        } else {
            (&self.filter, self.lists.soon)
        }
    }
    fn sift(&mut self, f: Filter, soon: Option<Soon>) {
        self.lists.naming = None;
        if self.screen == Screen::My {
            (self.lists.mine, self.lists.mine_soon) = (f, soon);
        } else {
            if f.is_empty() && self.view != "Active" {
                self.view = "All".into();
            }
            (self.filter, self.lists.soon) = (f, soon);
        }
        self.cur = self.first();
    }
    /// The days of this week, Monday to Sunday.
    fn week(&self) -> RangeInclusive<i32> {
        let gone = chrono::Local::now().weekday().num_days_from_monday() as i32;
        let monday = self.db.timeline.today - gone;
        monday..=monday + 6
    }
    /// Where the issues of this screen stand in [`Db::issues`].
    fn pool_at(&self) -> Vec<usize> {
        let d = &self.db;
        let away: HashSet<&str> = d
            .projects
            .iter()
            .filter(|p| p.archived)
            .map(|p| p.id.as_str())
            .collect();
        let asked: HashSet<&str> = d.inbox.iter().map(|a| a.issue.as_str()).collect();
        let product = self
            .proj
            .as_ref()
            .and_then(|p| d.project(p))
            .is_some_and(|p| p.product);
        let (filter, soon) = self.sieve();
        let week = self.week();
        let sifted = |i: &Issue| {
            d.matches(i, filter)
                && soon.is_none_or(|x| {
                    i.st != St::Done
                        && i.due.as_ref().is_some_and(|due| match x {
                            Soon::Week => week.contains(&due.day),
                            Soon::Overdue => due.day < d.timeline.today,
                        })
                })
        };
        let shown = |i: &Issue| match (self.screen, &self.proj) {
            (Screen::My, _) => {
                !d.me.is_empty() && (i.who == d.me || asked.contains(i.id.as_str())) && sifted(i)
            }
            (Screen::Projects, Some(p)) => i.project == *p && (!product || i.side == self.side),
            (Screen::Projects, None) => d.in_cycle.contains(&i.id),
            _ => sifted(i) && (self.view != "Active" || !matches!(i.st, St::Done | St::Backlog)),
        };
        // On the page of the project itself they stay.
        let here =
            |i: &Issue| self.screen == Screen::Projects || !away.contains(i.project.as_str());
        let all = d.issues.iter().enumerate();
        all.filter(|(_, i)| here(i) && shown(i))
            .map(|(n, _)| n)
            .collect()
    }
    /// The issues the current screen is about.
    pub fn pool(&self) -> Vec<&Issue> {
        let all = self.pool_at();
        all.into_iter().map(|n| &self.db.issues[n]).collect()
    }

    /// The name this list has on this device.
    fn list_name(&self) -> String {
        match (self.screen, &self.proj) {
            (Screen::My, _) => "my".into(),
            (Screen::Projects, Some(p)) => format!("project:{p}"),
            (Screen::Projects, None) => "cycles".into(),
            _ => self.view.clone(),
        }
    }
    /// How this list is grouped and sorted.
    pub fn how(&self) -> (Group, Sort) {
        let how = self.lists.how.get(&self.list_name());
        let (group, sort) = how.copied().unwrap_or_default();
        // A board has to have columns.
        if group == Group::None && self.is_board() {
            (Group::Status, sort)
        } else {
            (group, sort)
        }
    }
    fn set_how(&mut self, f: impl Fn(&mut (Group, Sort))) {
        let name = self.list_name();
        let how = self.lists.how.entry(name.clone()).or_default();
        f(how);
        let to = [how.0.row(), how.1.row()];
        // Another order is read from its top.
        self.cur = self.first();
        let Some(file) = self.prefs.as_ref().map(|p| p.with_file_name("lists.json")) else {
            return;
        };
        // Another window may have written since.
        let mut all = Self::read_lists(&file);
        all.insert(name, json!(to));
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&file, json!(all).to_string()) {
            tracing::warn!("order of the lists not saved: {e}");
        }
    }
    fn read_lists(file: &Path) -> BTreeMap<String, Value> {
        std::fs::read_to_string(file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
    /// What this part kept on this device. `theme` is the file next to it.
    pub(super) fn open_lists(&mut self, theme: &Path) {
        let all = Self::read_lists(&theme.with_file_name("lists.json"));
        self.lists.how = all
            .into_iter()
            .map(|(name, v)| {
                let group = Group::ALL.into_iter().find(|g| v[0] == g.row());
                let sort = Sort::ALL.into_iter().find(|s| v[1] == s.row());
                (name, (group.unwrap_or_default(), sort.unwrap_or_default()))
            })
            .collect();
    }

    /// All groups there can be, in order. Issues without a value come after the others, and what is
    /// done comes last, whatever the list is grouped by.
    fn parts(&self, group: Group) -> Vec<Part> {
        let d = &self.db;
        let mut out: Vec<Part> = match group {
            Group::Status => return St::ORDER.map(Part::Status).to_vec(),
            Group::Priority => (0..5).rev().map(Part::Priority).collect(),
            Group::None => vec![Part::All],
            Group::Person => {
                let mut who: Vec<&Who> = d.who.iter().collect();
                who.sort_by_key(|w| (w.id != d.me, !w.human));
                let ids = who.into_iter().map(|w| w.id.clone());
                ids.chain([String::new()]).map(Part::Person).collect()
            }
            Group::Project => {
                let mut all: Vec<&Project> = d.projects.iter().collect();
                all.sort_by_key(|p| p.archived);
                let ids = all.into_iter().map(|p| p.id.clone());
                ids.chain([String::new()]).map(Part::Project).collect()
            }
            Group::Milestone => {
                let mut dated: Vec<&Milestone> = d.projects.iter().flat_map(|p| &p.ms).collect();
                dated.sort_by_key(|m| m.day);
                let open = d.projects.iter().flat_map(|p| &p.undated);
                let ids = dated.into_iter().chain(open).map(|m| m.id.clone());
                ids.chain([String::new()]).map(Part::Milestone).collect()
            }
        };
        out.push(Part::Status(St::Done));
        out
    }
    /// The issues of this screen in their groups. Sorted once per change, not once per frame.
    pub fn arrange(&self) -> Arc<Arranged> {
        let d = &self.db;
        let (filter, soon) = self.sieve();
        let how = self.how();
        let seen = Seen {
            data: (d.stamp.0, d.issues.len(), d.timeline.today),
            screen: (
                self.screen,
                self.proj.clone(),
                self.side,
                self.view == "Active",
            ),
            filter: (filter.clone(), soon),
            how,
        };
        if let Some((was, all)) = &*self.lists.seen.borrow()
            && *was == seen
        {
            return all.clone();
        }
        let (group, sort) = how;
        let parts = self.parts(group);
        let at: HashMap<&Part, usize> = parts.iter().zip(0..).collect();
        // Asking for what is done means to see it in groups as well.
        let apart = group != Group::Status && filter.st != Some(St::Done);
        let none = parts.len().saturating_sub(2);
        let mut lists: Vec<Vec<usize>> = vec![vec![]; parts.len()];
        for n in self.pool_at() {
            let i = &d.issues[n];
            let part = match group {
                _ if apart && i.st == St::Done => Part::Status(St::Done),
                Group::Status => Part::Status(i.st),
                Group::Person => Part::Person(i.who.clone()),
                Group::Project => Part::Project(i.project.clone()),
                Group::Priority => Part::Priority(i.prio),
                Group::Milestone => Part::Milestone(i.milestone.clone()),
                Group::None => Part::All,
            };
            lists[at.get(&part).copied().unwrap_or(none)].push(n);
        }
        for list in &mut lists {
            list.sort_by_cached_key(|n| {
                let i = &d.issues[*n];
                key(i, sort, i.prio, i.changed)
            });
        }
        // A few fixed columns stay on the board. Of people and projects only those with work.
        let fixed = matches!(group, Group::Status | Group::Priority);
        let all = Arc::new(Arranged {
            parts: parts
                .into_iter()
                .zip(lists)
                .filter(|(p, l)| fixed || !l.is_empty() || *p == Part::Status(St::Done))
                .collect(),
            placed: self.live.is_none() || d.issues.iter().any(|i| i.position != 0.0),
        });
        *self.lists.seen.borrow_mut() = Some((seen, all.clone()));
        all
    }
    /// Whether this group shows only its name. On a board only Done folds.
    pub fn is_folded(&self, part: &Part) -> bool {
        match part {
            Part::Status(st) => self.fold.contains(st) && (!self.is_board() || *st == St::Done),
            Part::All => false,
            _ => !self.is_board() && self.lists.folded.contains(part),
        }
    }
    /// Issues in the order they are drawn, folded groups left out.
    pub fn ordered(&self) -> Vec<&Issue> {
        let all = self.arrange();
        let open = all.parts.iter().filter(|(p, _)| !self.is_folded(p));
        open.flat_map(|(_, list)| list)
            .filter_map(|n| self.db.issues.get(*n))
            .collect()
    }
    /// The IDs of [`State::ordered`].
    pub fn order(&self) -> Vec<String> {
        self.ordered().into_iter().map(|i| i.id.clone()).collect()
    }
    pub(super) fn first(&self) -> String {
        self.ordered()
            .first()
            .map_or_else(String::new, |i| i.id.clone())
    }
    pub(super) fn fold_group(&mut self, s: St) {
        if !self.fold.remove(&s) {
            self.fold.insert(s);
        }
    }
    pub(super) fn set_board(&mut self, b: bool) {
        self.board = b;
        if !self.order().contains(&self.cur) {
            self.cur = self.first();
        }
    }
    /// The first card of the next column that shows one.
    pub(crate) fn beside(&self, right: bool) -> Option<String> {
        let all = self.arrange();
        let mine = |n: &usize| self.db.issues.get(*n).is_some_and(|i| i.id == self.cur);
        let here = all.parts.iter().position(|(_, l)| l.iter().any(mine));
        let here = here.unwrap_or(0);
        let first = |(part, list): &(Part, Vec<usize>)| {
            let n = list.first().filter(|_| !self.is_folded(part))?;
            Some(self.db.issues.get(*n)?.id.clone())
        };
        if right {
            all.parts.iter().skip(here + 1).find_map(first)
        } else {
            all.parts[..here.min(all.parts.len())]
                .iter()
                .rev()
                .find_map(first)
        }
    }
    pub fn milestone(&self, id: &str) -> Option<&Milestone> {
        let all = self.db.projects.iter();
        all.flat_map(|p| p.ms.iter().chain(&p.undated))
            .find(|m| m.id == id)
    }

    // ── Moving by hand ─────────────────────────────────────────────────────

    /// Whether the order inside a priority can be set here.
    fn can_place(&self) -> bool {
        self.how().1 == Sort::Priority && self.arrange().placed
    }
    /// What the hand takes along with this issue: the selection it is part of, in the order shown.
    pub fn grip(&self, id: &str) -> Vec<String> {
        if !self.sel.contains(id) {
            return vec![id.into()];
        }
        let all = self.arrange();
        all.parts
            .iter()
            .flat_map(|(_, list)| list)
            .filter_map(|n| self.db.issues.get(*n))
            .filter(|i| !i.draft && self.sel.contains(&i.id))
            .map(|i| i.id.clone())
            .collect()
    }
    fn at(&self, ids: &[String]) -> Vec<usize> {
        let all = &self.db.issues;
        // Mostly one issue is in the hand, and the hand asks on every move.
        if let [id] = ids {
            return all.iter().position(|i| i.id == *id).into_iter().collect();
        }
        let at: HashMap<&str, usize> = all.iter().map(|i| i.id.as_str()).zip(0..).collect();
        ids.iter()
            .filter_map(|id| at.get(id.as_str()).copied())
            .collect()
    }
    /// Put `held` into the gap `gap` of `list`, counted without them. The same for hand and keys.
    fn place(&self, list: &[usize], held: &[usize], gap: usize) -> Option<((String, bool), Act)> {
        let of = |n: usize| &self.db.issues[n];
        let prio = of(*held.first()?).prio;
        if !self.can_place() || held.iter().any(|n| of(*n).prio != prio || of(*n).draft) {
            return None;
        }
        let rest: Vec<usize> = list.iter().filter(|n| !held.contains(n)).copied().collect();
        let mut next = rest.clone();
        drop(next.splice(gap..gap, held.iter().copied()));
        if next == list {
            return None;
        }
        // Another priority, and a draft, is where the room ends.
        let near = |n: usize| {
            let i = of(*rest.get(n)?);
            (i.prio == prio && !i.draft).then_some(i)
        };
        let (above, below) = (gap.checked_sub(1).and_then(near), near(gap));
        // Issues that this list does not show keep their place between the others.
        let after = above.or_else(|| self.ahead(below?, held));
        if after.is_some_and(|i| !seat(i).is_finite()) {
            return None;
        }
        let line = match (above, below) {
            (_, Some(i)) => (i.id.clone(), false),
            (Some(i), None) => (i.id.clone(), true),
            _ => return None,
        };
        let ids = held.iter().map(|n| of(*n).id.clone()).collect();
        let after = after.map(|i| i.id.clone());
        Some((line, Act::Lists(Do::Place(ids, after))))
    }
    /// The issue right before this one among all of its priority.
    fn ahead(&self, i: &Issue, held: &[usize]) -> Option<&Issue> {
        let all = self.db.issues.iter().enumerate();
        all.filter(|(n, x)| x.prio == i.prio && !x.draft && !held.contains(n))
            .map(|(_, x)| x)
            .filter(|x| rank(x) < rank(i))
            .max_by_key(|x| rank(x))
    }
    /// The positions these get here until the server says which they are.
    fn seats(&self, ids: &[String], after: Option<&str>) -> Option<Vec<f64>> {
        let d = &self.db;
        let place = |i: &Issue| (seat(i), number(i));
        let above = match after {
            Some(a) => Some(place(d.issue(a)?)),
            None => None,
        };
        let rest = d.issues.iter();
        let rest = rest.filter(|i| !i.draft && !ids.contains(&i.id));
        between(above.map(|x| x.0), below(rest.map(place), above), ids.len())
    }
    /// One step up or down inside the same priority of the same group.
    fn step(&self, ids: &[String], down: bool) -> Option<Act> {
        let all = self.arrange();
        let picked = self.at(ids);
        let held = |n: &&usize| picked.contains(n);
        let (_, list) = all.parts.iter().find(|(_, l)| l.iter().any(|n| held(&n)))?;
        let mine: Vec<usize> = list.iter().filter(held).copied().collect();
        if mine.len() != ids.len() {
            return None;
        }
        let edge = if down { mine.last() } else { mine.first() };
        let edge = list.iter().position(|n| Some(n) == edge)?;
        let before = list[..edge].iter().filter(|n| !held(n)).count();
        let gap = if down {
            before + 1
        } else {
            before.checked_sub(1)?
        };
        if gap > list.len() - mine.len() {
            return None;
        }
        self.place(list, &mine, gap).map(|x| x.1)
    }
    /// What dropping `held` here does.
    pub fn aim(&self, held: &[String], over: &Over) -> Option<Aim> {
        let made = |into, line, act| {
            Some(Aim {
                over: over.clone(),
                into,
                line,
                act,
            })
        };
        let all = self.arrange();
        let picked = self.at(held);
        if picked.is_empty() || picked.iter().any(|n| self.db.issues[*n].draft) {
            return None;
        }
        let (part, list, spot) = match over {
            Over::Place(Place::Project(p)) => {
                return made(None, None, self.join(&Part::Project(p.clone()), held)?);
            }
            Over::Place(Place::Side(side)) => {
                let ids: Vec<String> = self.not(held, |i| i.sided && i.side == *side);
                let product = |id: &String| {
                    let i = self.db.issue(id);
                    let p = i.and_then(|i| self.db.project(&i.project));
                    p.is_some_and(|p| p.product)
                };
                let fits = !ids.is_empty() && ids.iter().all(product);
                return fits
                    .then(|| made(None, None, Act::Lists(Do::Side(ids, *side))))
                    .flatten();
            }
            Over::Part(part) => {
                let (part, list) = all.parts.iter().find(|x| x.0 == *part)?;
                (part, list, None)
            }
            Over::Issue(id, low) => {
                let is = |n: &usize| self.db.issues.get(*n).is_some_and(|i| i.id == *id);
                let (part, list, at) = all
                    .parts
                    .iter()
                    .find_map(|(p, l)| Some((p, l, l.iter().position(is)?)))?;
                (part, list, Some((at, *low)))
            }
        };
        if picked.iter().all(|n| list.contains(n)) {
            let (at, low) = spot?;
            let mine: Vec<usize> = list
                .iter()
                .filter(|n| picked.contains(n))
                .copied()
                .collect();
            let before = list[..at].iter().filter(|n| !mine.contains(n)).count();
            let gap = before + usize::from(low && !mine.contains(&list[at]));
            let (line, act) = self.place(list, &mine, gap)?;
            return made(None, Some(line), act);
        }
        // Another group: they land where the order puts them.
        let act = self.join(part, held)?;
        let line = self.landing(part, list, &picked);
        made(Some(part.clone()), line, act)
    }
    /// Those of `ids` for which something is not true yet.
    fn not(&self, ids: &[String], is: impl Fn(&Issue) -> bool) -> Vec<String> {
        ids.iter()
            .filter(|id| self.db.issue(id).is_some_and(|i| !is(i)))
            .cloned()
            .collect()
    }
    /// What makes these issues part of a group. The same requests the menus send.
    fn join(&self, part: &Part, held: &[String]) -> Option<Act> {
        let d = &self.db;
        // What is done stays in its own group until somebody opens it again.
        if !matches!(part, Part::Status(_))
            && self.sieve().0.st != Some(St::Done)
            && self.how().0 != Group::Status
            && held
                .iter()
                .any(|id| d.issue(id).is_some_and(|i| i.st == St::Done))
        {
            return None;
        }
        let ids = match part {
            Part::Status(st) => self.not(held, |i| i.st == *st),
            Part::Person(w) => self.not(held, |i| i.who == *w),
            Part::Project(p) => self.not(held, |i| i.project == *p),
            Part::Priority(p) => self.not(held, |i| i.prio == *p),
            Part::Milestone(m) => self.not(held, |i| i.milestone == *m),
            Part::All => return None,
        };
        let found: Vec<&Issue> = ids.iter().filter_map(|i| d.issue(i)).collect();
        if found.is_empty() {
            return None;
        }
        match part {
            // One question or one blocker belongs to one issue.
            Part::Status(st) => {
                (st.writes().is_some() || ids.len() == 1).then_some(Act::Status(ids, *st))
            }
            Part::Priority(p) => Some(Act::Priority(ids, *p)),
            Part::Person(w) if w.is_empty() => Some(Act::Lists(Do::Nobody(ids))),
            Part::Person(w) => {
                let who = d.person(w)?;
                let open = who.human || d.agent(w).is_some();
                let fits = open && (d.is_mine(w) || found.iter().all(|i| !i.private));
                fits.then(|| Act::Assign(ids, w.clone()))
            }
            Part::Project(p) => {
                let saved = |p: &Project| self.live.is_none() || p.remote.is_some();
                // Without a name it is the group of those in no project.
                let fits = p.is_empty() || d.project(p).is_some_and(|p| !p.archived && saved(p));
                let free = found.iter().all(|i| i.subs.is_empty());
                (fits && free).then(|| Act::Move(ids, p.clone()))
            }
            Part::Milestone(m) => {
                let of = |p: &&Project| p.ms.iter().chain(&p.undated).any(|x| x.id == *m);
                let home = d.projects.iter().find(of);
                let fits =
                    m.is_empty() || home.is_some_and(|p| found.iter().all(|i| i.project == p.id));
                fits.then(|| Act::Lists(Do::Milestone(ids, m.clone())))
            }
            Part::All => None,
        }
    }
    /// The line at the place the order gives them in their new group.
    fn landing(&self, part: &Part, list: &[usize], held: &[usize]) -> Option<(String, bool)> {
        if let Part::Status(st) = part
            && st.writes().is_none()
        {
            return None;
        }
        let sort = self.how().1;
        let of = |n: usize| &self.db.issues[n];
        let i = of(*held.iter().find(|n| !list.contains(n))?);
        let prio = match part {
            Part::Priority(p) => *p,
            _ => i.prio,
        };
        let to = key(i, sort, prio, i64::MAX);
        let rest: Vec<usize> = list.iter().filter(|n| !held.contains(n)).copied().collect();
        let at = rest.partition_point(|n| key(of(*n), sort, of(*n).prio, of(*n).changed) < to);
        match rest.get(at) {
            Some(n) => Some((of(*n).id.clone(), false)),
            None => Some((of(*rest.last()?).id.clone(), true)),
        }
    }
    /// The hand took this issue.
    pub fn lift(&mut self, id: &str) {
        self.lists.held = self.grip(id);
        self.lift = Some(id.into());
    }
    /// The hand is empty again. Changes nothing else.
    pub fn let_go(&mut self) {
        self.lists.held.clear();
        self.lists.aim = None;
        self.lift = None;
    }
    /// The hand moved over something.
    pub fn hover(&mut self, over: Over) {
        if self.lists.aim.as_ref().is_none_or(|a| a.over != over) {
            self.lists.aim = self.aim(&self.lists.held, &over);
        }
    }
    /// The hand left it.
    pub fn unhover(&mut self, over: &Over) {
        let same = |a: &Aim| match (&a.over, over) {
            (Over::Issue(a, _), Over::Issue(b, _)) => a == b,
            (a, b) => a == b,
        };
        if self.lists.aim.as_ref().is_some_and(same) {
            self.lists.aim = None;
        }
    }
    /// The hand lets them fall here.
    pub fn drop_here(&mut self, over: &Over, tx: &mut Tx) {
        let aim = self.aim(&self.lists.held, over);
        let first = self.lists.held.first().cloned().unwrap_or_default();
        let id = format!("row-{first}");
        self.let_go();
        self.pointer = true;
        tx.instant();
        if let Some(a) = aim {
            // Some states ask something first, and the drop is heard once that is answered.
            let asks = match &a.into {
                Some(Part::Status(st)) => {
                    self.landing = Some((first, *st));
                    true
                }
                _ => false,
            };
            self.run(a.act, tx);
            if !asks {
                self.sound(Sound::Drop);
            }
            // They land where you see them, also in a column that is scrolled.
            if let Some(part) = a.into.filter(|_| self.is_board()) {
                tx.scroll_into_view_in(format!("cards-{}", part.key()), id);
            }
        }
    }

    // ── Views ──────────────────────────────────────────────────────────────

    pub fn saved(&self, id: &str) -> Option<&SavedView> {
        self.db.views.iter().find(|v| v.id == id)
    }
    /// The saved view that is open.
    pub fn open_saved(&self) -> Option<&SavedView> {
        (self.screen == Screen::Issues)
            .then(|| self.saved(&self.view))
            .flatten()
    }
    pub(super) fn open_view(&mut self, name: String) {
        self.commit_inspector();
        let view = self
            .saved(&name)
            .or_else(|| self.db.views.iter().find(|v| v.name == name))
            .map(|v| (v.id.clone(), v.board, v.filter.clone()));
        (self.view, self.board, self.filter) =
            view.unwrap_or_else(|| (name, self.board, Filter::default()));
        self.lists.soon = None;
        self.lists.naming = None;
        self.leave_archived();
        self.screen = Screen::Issues;
        self.proj = None;
        self.contacts.leave();
        self.shut();
        self.ov = None;
        self.sel.clear();
        self.cur = self.first();
    }
    /// One change to a view. `input` holds only what changes, the rest is filled in on the way out.
    fn edit_view(&mut self, id: &str, msg: String, input: Value, f: impl Fn(&mut SavedView)) {
        let Some(v) = self.saved(id) else { return };
        let remote = v.remote.clone();
        if self.live.is_some() && remote.is_none() {
            let text = "This view is not saved yet. Try again in a moment";
            return self.say(text, ToastAct::None);
        }
        let gone = input["archived"] == true;
        self.change(msg, |db| {
            if gone {
                db.views.retain(|v| v.id != id);
            } else if let Some(v) = db.views.iter_mut().find(|v| v.id == id) {
                f(v);
            }
        });
        if gone && self.view == id {
            self.view = "All".into();
            self.sift(Filter::default(), None);
        }
        self.send("view.save", remote, input);
    }
    fn view_rows(&self, id: &str) -> Vec<Row> {
        let Some(v) = self.saved(id) else {
            return vec![];
        };
        let act = Act::Lists;
        let mut out = vec![];
        if self.open_saved().is_none_or(|o| o.id != v.id) {
            out.push(row("view.open", "Open", 0, Act::View(v.id.clone())));
        } else if self.changed_view().is_some() {
            let update = act(Do::Update(v.id.clone()));
            out.push(row("view.update", "Update view", 1, update));
        }
        let who = if v.private { "Everyone" } else { "Only me" };
        out.extend([Row {
            words: &["name"],
            ..row(
                "view.rename",
                "Rename",
                1,
                act(Do::Name(Some(v.id.clone()))),
            )
        }]);
        // Who sees it is up to the one who made it.
        if v.mine {
            let on = act(Do::Private(v.id.clone(), !v.private));
            out.push(Row {
                words: &["private", "share", "teilen", "privat"],
                ..row("view.private", who, 1, on)
            });
        }
        out.push(Row {
            words: &["delete", "remove", "löschen"],
            ..row("view.archive", "Archive", 9, act(Do::Archive(v.id.clone())))
        });
        out
    }
    fn list_rows(&self) -> Vec<Row> {
        let act = Act::Lists;
        let mut out = vec![];
        if self.is_list() && !self.is_archived() {
            let (group, sort) = self.how();
            let mark = |on: bool, name: &str| {
                if on {
                    format!("{name} ✓")
                } else {
                    name.into()
                }
            };
            let groups = Group::ALL
                .into_iter()
                .filter(|g| *g != Group::None || !self.is_board());
            out.extend([
                Row {
                    more: groups
                        .map(|g| row(g.row(), &mark(g == group, g.name()), 1, act(Do::Group(g))))
                        .collect(),
                    ..row("list.group", "Group by", 1, act(Do::Group(group)))
                },
                Row {
                    more: Sort::ALL
                        .map(|x| row(x.row(), &mark(x == sort, x.name()), 1, act(Do::Sort(x))))
                        .to_vec(),
                    words: &["order", "sortieren"],
                    ..row("list.sort", "Sort by", 1, act(Do::Sort(sort)))
                },
            ]);
            if self.can_filter() {
                out.push(Row {
                    keys: Some("f"),
                    ..row("list.filter", "Filter…", 1, Act::FilterMenu)
                });
            }
            if self.screen == Screen::Issues && self.can_save_view() && !self.filter.is_empty() {
                out.push(row("view.save", "Save view", 2, act(Do::Name(None))));
            }
        }
        if self.live.is_some() && self.arrange().placed {
            out.push(Row {
                words: &["restore", "deleted", "gelöscht", "archiv"],
                ..row("issues.archived", "Archived issues", 0, act(Do::Archived))
            });
        }
        out
    }
    /// The open view, when its filter is no longer the saved one.
    pub fn changed_view(&self) -> Option<&SavedView> {
        self.open_saved()
            .filter(|v| v.filter != self.filter && self.can_save_view())
    }
    /// The data changed: drop what no longer exists.
    pub(super) fn repair_lists(&mut self) {
        let known =
            matches!(self.view.as_str(), "All" | "Active") || self.saved(&self.view).is_some();
        if !known {
            self.view = "All".into();
        }
        if let Some(Some(id)) = &self.lists.naming
            && self.saved(id).is_none()
        {
            self.lists.naming = None;
        }
    }
    /// Escape in a text field of a page.
    pub(crate) fn leave_name(&mut self) {
        self.lists.naming = None;
    }

    // ── Archived issues ────────────────────────────────────────────────────

    pub fn is_archived(&self) -> bool {
        self.screen == Screen::Issues && self.lists.archived.is_some()
    }
    /// Another screen or a project opens: what was put away is no longer looked at.
    pub(super) fn leave_archived(&mut self) {
        self.lists.archived = None;
    }
    /// The archived issues, newest first. `None` as long as the server has not answered.
    pub fn archived(&self) -> Option<Result<Vec<Gone>, String>> {
        let answer = match self.answer(self.lists.archived?)? {
            Ok(v) => v,
            Err(e) => return Some(Err(e.clone())),
        };
        let items = answer["items"].as_array().into_iter().flatten();
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let gone = items.map(|v| Gone {
            remote: Remote {
                id: text(&v["id"]),
                rev: text(&v["rev"]),
            },
            number: v["number"]
                .as_u64()
                .map_or_else(String::new, |n| format!("Z-{n}")),
            title: text(&v["title"]),
            project: self
                .db
                .projects
                .iter()
                .find(|p| p.remote.as_ref().is_some_and(|r| v["project"] == r.id))
                .map_or_else(String::new, |p| p.id.clone()),
        });
        let still = |g: &Gone| !self.lists.restored.contains(&g.remote.id);
        Some(Ok(gone.filter(still).collect()))
    }

    // ── Filter ─────────────────────────────────────────────────────────────

    /// `F` opens the filter here.
    pub(crate) fn can_filter(&self) -> bool {
        matches!(self.screen, Screen::Issues | Screen::My) && !self.is_archived()
    }
    pub(super) fn set_filter(&mut self, f: Filter) {
        // Nothing left to filter by means the days as well.
        let soon = if f.is_empty() { None } else { self.sieve().1 };
        self.sift(f, soon);
    }
    pub(super) fn filter_menu(&mut self) {
        let d = &self.db;
        let any = |f: fn(&Issue) -> bool| d.issues.iter().any(f);
        // Only what can match something.
        let items = [
            ("Group by", 20, true),
            ("Sort by", 21, true),
            ("Status", 0, true),
            ("Project", 1, d.active().next().is_some()),
            ("Assignee", 2, true),
            ("Label", 3, any(|i| !i.labels.is_empty())),
            ("Milestone", 6, any(|i| !i.milestone.is_empty())),
            ("Cycle", 7, any(|i| !i.cycle.is_empty())),
            (Soon::Week.name(), 8, any(|i| i.due.is_some())),
            (Soon::Overdue.name(), 9, any(|i| i.due.is_some())),
            ("Private", 10, any(|i| i.private)),
            ("Agent drafts", 4, any(|i| i.draft)),
            ("High and urgent", 5, any(|i| i.prio >= 3)),
        ]
        .into_iter()
        .filter(|x| x.2)
        .map(|(text, n, _)| MenuItem {
            glyph: Glyph::None,
            text: text.into(),
            on: false,
            act: Act::FilterBy(n),
        })
        .collect();
        self.menu("", "filter", items);
        // The first two change the list, so the menu starts at the filters.
        if let Some(Overlay::Menu(m)) = &mut self.ov {
            m.sel = 2;
        }
    }

    pub(super) fn filter_by(&mut self, n: u8) {
        let (f, soon) = self.sieve();
        let f = f.clone();
        let with = |g: &dyn Fn(&mut Filter)| {
            let mut x = f.clone();
            g(&mut x);
            Act::Lists(Do::Filter(x, soon))
        };
        let item = |glyph, text: &str, on, act| MenuItem {
            glyph,
            text: text.into(),
            on,
            act,
        };
        let d = &self.db;
        let (title, items): (&str, Vec<MenuItem>) = match n {
            0 => (
                "Status",
                St::ORDER
                    .map(|s| {
                        let on = f.st == Some(s);
                        item(Glyph::Ring(s), s.name(), on, with(&|f| f.st = Some(s)))
                    })
                    .to_vec(),
            ),
            1 => (
                "Project",
                d.active()
                    .map(|p| {
                        let act = with(&|f| f.project = Some(p.id.clone()));
                        let on = f.project.as_ref() == Some(&p.id);
                        item(Glyph::Bead(p.bead), &p.name, on, act)
                    })
                    .collect(),
            ),
            2 => {
                let kind =
                    |agent| with(&move |f: &mut Filter| (f.agent, f.who) = (Some(agent), None));
                let mut items = vec![
                    item(
                        Glyph::Icon(&icons::USERS),
                        "People",
                        f.agent == Some(false),
                        kind(false),
                    ),
                    item(
                        Glyph::Icon(&icons::BOLT),
                        "Agents",
                        f.agent == Some(true),
                        kind(true),
                    ),
                ];
                let known = d.who.iter().filter(|w| w.human || d.agent(&w.id).is_some());
                items.extend(known.map(|w| {
                    let id = w.id.clone();
                    let act = with(&|f| (f.agent, f.who) = (None, Some(id.clone())));
                    let on = f.who.as_ref() == Some(&w.id);
                    item(Glyph::Badge(w.id.clone()), &w.name, on, act)
                }));
                ("Assignee", items)
            }
            3 => (
                "Label",
                d.labels()
                    .iter()
                    .map(|l| {
                        let on = f.label.as_ref() == Some(l);
                        item(Glyph::None, l, on, with(&|f| f.label = Some(l.clone())))
                    })
                    .collect(),
            ),
            4 => return self.apply(with(&|f| f.draft = true)),
            5 => return self.apply(with(&|f| f.high = true)),
            6 => (
                "Milestone",
                d.active()
                    .flat_map(|p| p.ms.iter().chain(&p.undated).map(move |m| (p, m)))
                    .map(|(p, m)| {
                        let on = f.milestone.as_ref() == Some(&m.id);
                        let act = with(&|f| f.milestone = Some(m.id.clone()));
                        item(Glyph::Bead(p.bead), &m.name, on, act)
                    })
                    .collect(),
            ),
            7 => (
                "Cycle",
                d.cycles
                    .iter()
                    .rev()
                    .map(|c| {
                        let on = f.cycle.as_ref() == Some(&c.id);
                        let act = with(&|f| f.cycle = Some(c.id.clone()));
                        item(Glyph::None, &c.name, on, act)
                    })
                    .collect(),
            ),
            8 => return self.sift(f, Some(Soon::Week)),
            9 => return self.sift(f, Some(Soon::Overdue)),
            10 => return self.apply(with(&|f| f.private = true)),
            20 => {
                let now = self.how().0;
                let all = Group::ALL
                    .into_iter()
                    .filter(|g| *g != Group::None || !self.is_board());
                let act = |g| Act::Lists(Do::Group(g));
                (
                    "Group by",
                    all.map(|g| item(Glyph::None, g.name(), g == now, act(g)))
                        .collect(),
                )
            }
            _ => {
                let now = self.how().1;
                let act = |x| Act::Lists(Do::Sort(x));
                (
                    "Sort by",
                    Sort::ALL
                        .map(|x| item(Glyph::None, x.name(), x == now, act(x)))
                        .to_vec(),
                )
            }
        };
        self.menu(title, "filter", items);
    }
    /// Whether the server can keep this filter. The days only this device knows are left out.
    pub fn can_save_view(&self) -> bool {
        let (d, f) = (&self.db, &self.filter);
        if f.is_empty() {
            return false;
        }
        let known = |id: &Option<String>, is: &dyn Fn(&str) -> bool| id.as_deref().is_none_or(is);
        self.live.is_none()
            || (f.st.is_none_or(|s| s.writes().is_some())
                && known(&f.label, &|l| d.label_ids.contains_key(l))
                && known(&f.project, &|p| {
                    d.project(p).is_some_and(|p| p.remote.is_some())
                })
                && known(&f.who, &|w| d.person(w).is_some_and(|w| w.remote.is_some())))
    }
    /// Names of the active filter parts, in chip order.
    pub fn filter_names(&self) -> Vec<String> {
        self.filter_parts().into_iter().map(|p| p.1).collect()
    }
    /// Chips, each with what removes it.
    pub fn filter_parts(&self) -> Vec<(&'static str, String, Act)> {
        let (f, soon) = self.sieve();
        let mut out: Vec<(&'static str, String, Act)> = self
            .split(f)
            .into_iter()
            .map(|(key, name, rest)| (key, name, Act::Lists(Do::Filter(rest, soon))))
            .collect();
        if let Some(x) = soon {
            let rest = Act::Lists(Do::Filter(f.clone(), None));
            out.push(("soon", x.name().into(), rest));
        }
        out
    }
    /// The parts of a filter: a fixed key, the words, and the filter that remains without it.
    fn split(&self, f: &Filter) -> Vec<(&'static str, String, Filter)> {
        let d = &self.db;
        let mut out = vec![];
        let mut add = |key: &'static str, name: String, g: &dyn Fn(&mut Filter)| {
            let mut x = f.clone();
            g(&mut x);
            out.push((key, name, x));
        };
        if let Some(s) = f.st {
            add("status", format!("Status: {}", s.name()), &|f| f.st = None);
        }
        if let Some(p) = &f.project {
            let name = d.project(p).map_or("not available", |p| &p.name);
            add("project", format!("Project: {name}"), &|f| f.project = None);
        }
        if let Some(a) = f.agent {
            let who = if a { "Agents" } else { "People" };
            add("kind", format!("Assignee: {who}"), &|f| f.agent = None);
        }
        if let Some(w) = &f.who {
            let name = d.person(w).map_or("not available", |w| &w.name);
            add("person", format!("Assignee: {name}"), &|f| f.who = None);
        }
        if let Some(l) = &f.label {
            let known = self.live.is_none() || d.label_ids.contains_key(l);
            let name = if known { l.as_str() } else { "archived" };
            add("label", format!("Label: {name}"), &|f| f.label = None);
        }
        if let Some(m) = &f.milestone {
            let name = self.milestone(m).map_or("archived", |m| &m.name);
            add("milestone", format!("Milestone: {name}"), &|f| {
                f.milestone = None
            });
        }
        if let Some(c) = &f.cycle {
            let c = d.cycles.iter().find(|x| x.id == *c);
            let name = c.map_or("archived", |c| &c.name);
            add("cycle", format!("Cycle: {name}"), &|f| f.cycle = None);
        }
        if f.private {
            add("private", "Private".into(), &|f| f.private = false);
        }
        if f.draft {
            add("draft", "Agent drafts".into(), &|f| f.draft = false);
        }
        if f.high {
            add("high", "High and urgent".into(), &|f| f.high = false);
        }
        out
    }
    /// What a view shows, in words.
    pub fn view_caption(&self, v: &SavedView) -> String {
        if !v.caption.is_empty() {
            return v.caption.clone();
        }
        let parts: Vec<String> = self.split(&v.filter).into_iter().map(|p| p.1).collect();
        parts.join(", ")
    }
    /// The name a view gets when nobody types another one.
    fn view_words(&self, f: &Filter) -> String {
        let parts = self.split(f);
        let short =
            |p: &(&str, String, Filter)| p.1.rsplit(": ").next().unwrap_or(&p.1).to_string();
        parts.iter().map(short).collect::<Vec<_>>().join(", ")
    }
    pub(super) fn save_view(&mut self) {
        if !self.can_save_view() {
            return self.say(
                "Remove the unsupported filter to save this view.",
                ToastAct::None,
            );
        }
        let typed = self.lists.name.text.trim().to_string();
        let name = match self.lists.naming.take() {
            Some(None) if !typed.is_empty() => typed,
            _ => self.view_words(&self.filter),
        };
        let input = sync::view_input(&name, &self.filter, self.board, &self.db);
        let id = input["id"].as_str().unwrap_or_default().to_string();
        let view = SavedView {
            id: id.clone(),
            private: false,
            mine: true,
            remote: None,
            board: self.board,
            name: name.clone(),
            filter: self.filter.clone(),
            caption: String::new(),
        };
        // The new view looks like the list it was made from.
        let how = self.how();
        self.change(format!("View saved as “{name}”"), |db| {
            db.views.insert(0, view)
        });
        self.send("view.save", None, input);
        self.view = id;
        if how != Default::default() {
            self.set_how(|x| *x = how);
        }
    }
}
