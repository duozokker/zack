//! How the issue lists and boards are divided and sorted, what they show, saved views, the order set
//! by hand and where a dragged issue lands. The due date of an issue is here too.
use super::crm_lists::Tab;
use super::*;
use chrono::{Datelike, Days, NaiveDate};
use zack_i18n::worded;
use zack_proto as wire;

/// The field that groups or sorts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    None,
    Status,
    Priority,
    Who,
    Project,
    Customer,
    Milestone,
    Cycle,
    Label,
    Parent,
    Due,
    /// The order somebody made by hand.
    Hand,
    Newest,
    Changed,
    Title,
}
impl By {
    pub const GROUPS: [By; 11] = [
        By::Status,
        By::Priority,
        By::Who,
        By::Project,
        By::Customer,
        By::Milestone,
        By::Cycle,
        By::Label,
        By::Parent,
        By::Due,
        By::None,
    ];
    pub const SORTS: [By; 12] = [
        By::Priority,
        By::Hand,
        By::Status,
        By::Who,
        By::Project,
        By::Milestone,
        By::Cycle,
        By::Label,
        By::Due,
        By::Newest,
        By::Changed,
        By::Title,
    ];
    pub fn name(self) -> &'static str {
        match self {
            By::None => t!("linear-lists.nothing"),
            By::Status => t!("actions.status"),
            By::Priority => t!("actions.priority"),
            By::Who => t!("state.assignee_2"),
            By::Project => t!("actions.project"),
            By::Customer => t!("customer.customer"),
            By::Milestone => t!("card.milestone"),
            By::Cycle => t!("card.cycle"),
            By::Label => t!("state.label_2"),
            By::Parent => t!("linear-lists.parent_issue"),
            By::Due => t!("linear-lists.due_date"),
            By::Hand => t!("linear-lists.manual_order"),
            By::Newest => t!("linear-lists.newest"),
            By::Changed => t!("linear-lists.last_change"),
            By::Title => t!("inspector.title"),
        }
    }
    const WIRE: [(By, wire::By); 15] = [
        (By::None, wire::By::None),
        (By::Status, wire::By::Status),
        (By::Priority, wire::By::Priority),
        (By::Who, wire::By::Assignee),
        (By::Project, wire::By::Project),
        (By::Customer, wire::By::Customer),
        (By::Milestone, wire::By::Milestone),
        (By::Cycle, wire::By::Cycle),
        (By::Label, wire::By::Label),
        (By::Parent, wire::By::Parent),
        (By::Due, wire::By::Due),
        (By::Hand, wire::By::Manual),
        (By::Newest, wire::By::Newest),
        (By::Changed, wire::By::Changed),
        (By::Title, wire::By::Title),
    ];
    fn wire(self) -> Option<wire::By> {
        Self::WIRE.iter().find(|x| x.0 == self).map(|x| x.1)
    }
    fn of(by: wire::By) -> Option<By> {
        Self::WIRE.iter().find(|x| x.1 == by).map(|x| x.0)
    }
    /// As the file on this device has it.
    fn named(name: &str) -> Option<By> {
        let mut all = Self::WIRE.iter().map(|x| x.0);
        all.find(|b| format!("{b:?}") == name)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum When {
    Overdue,
    Week,
    Later,
    Never,
}
/// One group of a list, one column or row of a board. People, projects and the like go by their ID,
/// labels by their name. Empty means nobody and nothing.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    All,
    Status(St),
    Priority(u8),
    Who(String),
    Project(String),
    Customer(String),
    Milestone(String),
    Cycle(String),
    Label(String),
    Parent(String),
    Due(When),
    Deadline,
    Planned,
    Carried,
    /// A stage of the customers, by its ID.
    Stage(String),
}
impl Group {
    /// In the key of an element.
    pub fn key(&self) -> String {
        match self {
            Group::Status(st) => format!("{st:?}"),
            g => format!("{g:?}"),
        }
    }
    pub fn by(&self) -> By {
        match self {
            Group::Deadline | Group::Planned | Group::Carried | Group::All | Group::Stage(_) => {
                By::None
            }
            Group::Status(_) => By::Status,
            Group::Priority(_) => By::Priority,
            Group::Who(_) => By::Who,
            Group::Project(_) => By::Project,
            Group::Customer(_) => By::Customer,
            Group::Milestone(_) => By::Milestone,
            Group::Cycle(_) => By::Cycle,
            Group::Label(_) => By::Label,
            Group::Parent(_) => By::Parent,
            Group::Due(_) => By::Due,
        }
    }
    pub(super) fn id(&self) -> &str {
        match self {
            Group::Who(x)
            | Group::Project(x)
            | Group::Customer(x)
            | Group::Milestone(x)
            | Group::Cycle(x)
            | Group::Label(x)
            | Group::Parent(x)
            | Group::Stage(x) => x,
            _ => "",
        }
    }
}

impl Shape {
    pub fn wire(&self) -> wire::Display {
        let hidden = (!self.hidden.is_empty()).then(|| self.hidden.clone());
        wire::Display {
            group: self.group.wire(),
            lanes: self.lanes.wire().filter(|_| self.lanes != By::None),
            sort: self.sort.wire(),
            hidden,
            children: self.nest.then_some(true),
        }
    }
    /// A view that was saved before it had a look keeps the usual one.
    pub fn read(d: wire::Display, board: bool) -> Self {
        let usual = Self::default();
        Self {
            board,
            group: d.group.and_then(By::of).unwrap_or(usual.group),
            lanes: d.lanes.and_then(By::of).unwrap_or(usual.lanes),
            sort: d.sort.and_then(By::of).unwrap_or(usual.sort),
            hidden: d.hidden.unwrap_or_default(),
            nest: d.children == Some(true),
        }
    }
}

/// A place beside an issue: its ID, and whether it is the one below.
pub type Beside = (String, bool);

/// Every action of this part. `Act::List` carries it.
#[derive(Clone, Debug)]
pub enum Do {
    Lanes(By),
    Nest(bool),
    /// Opens and shuts a lane.
    Lane(Group),
    /// Shows a column again, or hides it.
    Hide(Group),
    /// What a drag does: these issues belong to these groups now and stand beside that one.
    Put(Vec<String>, Vec<Group>, Option<Beside>),
    /// One step up or down in the order set by hand.
    Step(i32),
    PickAll(Vec<String>),
    /// All Issues with nothing but this filter.
    Show(Box<Filter>),
    /// A new issue that starts in this group.
    New(Group),
    Archive(Vec<String>),
    /// Everything else that can be done with the selection.
    More(Vec<String>),
    /// The dialog for a new view, or for the one with this ID.
    Form(Option<String>),
    Icon(&'static str),
    Private(bool),
    Named,
    /// Saves what is on screen into the view.
    Update(String),
    /// Back to what the view says.
    Reset(String),
    Drop(String),
}
impl From<Do> for Act {
    fn from(act: Do) -> Self {
        Act::List(act)
    }
}
impl Do {
    /// See `State::named`.
    pub(super) fn named(self, db: &Db) -> Self {
        let one = |id: String| db.issue(&id).map_or(id, |i| i.id.clone());
        let all = |ids: Vec<String>| ids.into_iter().map(one).collect();
        match self {
            Do::Put(i, to, at) => Do::Put(all(i), to, at.map(|(id, below)| (one(id), below))),
            Do::PickAll(i) => Do::PickAll(all(i)),
            Do::Archive(i) => Do::Archive(all(i)),
            Do::More(i) => Do::More(all(i)),
            x => x,
        }
    }
}

/// Where the issues in the hand would land.
#[derive(Clone, Debug, PartialEq)]
pub struct Aim {
    pub to: Vec<Group>,
    pub at: Option<Beside>,
}
/// The dialog for the name of a view.
#[derive(Clone, Debug, Default)]
pub struct Form {
    /// The view it is about. None makes a new one.
    pub of: Option<String>,
    /// The view as it stood when the form opened. Only what differs from it was changed here.
    pub(super) was: SavedView,
    pub name: TextEdit,
    pub icon: String,
    pub private: bool,
}
impl Form {
    pub(super) fn touched(&self) -> bool {
        let now = (&*self.name.text, &*self.icon, self.private);
        now != (&*self.was.name, &*self.was.icon, self.was.private)
    }
    /// The way the disk has it.
    pub(super) fn written(&self) -> Value {
        let v = &self.was;
        json!({"kind": "view", "of": self.of, "text": self.name.text, "icon": self.icon,
            "private": self.private, "filter": v.filter, "board": v.shape.board,
            "display": v.shape.wire(), "was": [v.name, v.icon, v.private]})
    }
}
/// What this part remembers.
#[derive(Clone, Debug, Default)]
pub struct Lists {
    /// All Issues and My Issues, the pages of projects, the cycles, and the saved view that is open.
    pub all: Shape,
    pub project: Shape,
    pub cycle: Shape,
    pub view: Shape,
    /// The customers, all of them and those of a project, and the saved view of them that is open.
    /// Their groups are the stages.
    pub customers: Shape,
    pub customers_view: Shape,
    /// Lanes somebody shut.
    pub shut: HashSet<Group>,
    pub aim: Option<Aim>,
    pub form: Form,
}
/// The menus of a filter.
fn filters() -> [&'static str; 12] {
    [
        t!("actions.status"),
        t!("actions.project"),
        t!("state.assignee_2"),
        t!("state.label_2"),
        t!("demo.agent_drafts"),
        t!("demo.high_and_urgent"),
        t!("actions.priority"),
        t!("linear-lists.due_date"),
        t!("card.milestone"),
        t!("card.cycle"),
        t!("widgets.private"),
        t!("customer.customer"),
    ]
}
/// The customer stands beside the project.
const FILTERS: [u8; 12] = [0, 1, 11, 2, 3, 4, 5, 6, 7, 8, 9, 10];
const CUSTOMER: u8 = 11;
/// The part of a filter that has no menu.
const NO_MENU: u8 = u8::MAX;
/// One chip above a list.
pub struct Part {
    /// The menu it came from.
    pub menu: u8,
    pub name: String,
    /// The filter without it.
    pub rest: Filter,
}
pub(super) fn flip<T: PartialEq>(all: &mut Vec<T>, x: T) {
    match all.iter().position(|y| *y == x) {
        Some(n) => drop(all.remove(n)),
        None => all.push(x),
    }
}

impl State {
    // ── How a list looks ───────────────────────────────────────────────────

    /// What can divide a list here.
    pub fn divisions(&self) -> Vec<By> {
        let there = |by: &By| *by != By::Customer || self.has_crm();
        By::GROUPS.into_iter().filter(there).collect()
    }

    /// The saved view that is on screen.
    pub fn saved(&self) -> Option<&SavedView> {
        let mut all = self.db.views.iter();
        let here = match self.screen {
            Screen::Customers => &self.crm.lists.view,
            Screen::Issues => &self.view,
            _ => return None,
        };
        all.find(|v| v.id == *here)
    }
    pub fn shape(&self) -> &Shape {
        // The day has its own fixed sections, independent of saved lists and board lanes.
        if self.screen == Screen::Today {
            static DAY: Shape = Shape {
                board: false,
                group: By::None,
                lanes: By::None,
                sort: By::None,
                hidden: Vec::new(),
                nest: false,
            };
            return &DAY;
        }
        match (self.screen, &self.proj) {
            _ if self.on_customers() => match self.saved() {
                Some(_) => &self.lists.customers_view,
                None => &self.lists.customers,
            },
            (Screen::Projects, Some(_)) => &self.lists.project,
            (Screen::Projects, None) => &self.lists.cycle,
            _ if self.saved().is_some() => &self.lists.view,
            _ => &self.lists.all,
        }
    }
    fn reshape(&mut self, f: impl FnOnce(&mut Shape)) {
        let (saved, customers) = (self.saved().is_some(), self.on_customers());
        f(match (self.screen, &self.proj) {
            _ if customers && saved => &mut self.lists.customers_view,
            _ if customers => &mut self.lists.customers,
            (Screen::Projects, Some(_)) => &mut self.lists.project,
            (Screen::Projects, None) => &mut self.lists.cycle,
            _ if saved => &mut self.lists.view,
            _ => &mut self.lists.all,
        });
        self.save_prefs();
    }
    /// The open view does not look any more as it was saved.
    pub fn strayed(&self) -> bool {
        let same = |v: &SavedView| v.filter == *self.asked() && v.shape == *self.shape();
        self.saved().is_some_and(|v| !same(v))
    }
    /// How lists look, for the file of this device.
    pub(super) fn shape_words(&self) -> String {
        let mut out = String::new();
        let first = Shape::default();
        let all = [
            ("", &self.lists.all),
            ("project.", &self.lists.project),
            ("cycle.", &self.lists.cycle),
            ("customers.", &self.lists.customers),
        ];
        for (at, x) in all {
            let mut word = |w: String| {
                out.push(' ');
                out.push_str(at);
                out.push_str(&w);
            };
            if x.board {
                word("board".into());
            }
            if x.nest {
                word("nest".into());
            }
            for (name, by, was) in [
                ("group", x.group, first.group),
                ("lanes", x.lanes, first.lanes),
                ("sort", x.sort, first.sort),
            ] {
                if by != was {
                    word(format!("{name}:{by:?}"));
                }
            }
            let plain = |h: &&String| !h.contains(char::is_whitespace);
            x.hidden
                .iter()
                .filter(plain)
                .for_each(|h| word(format!("hide:{h}")));
        }
        out
    }
    pub(super) fn read_shape(&mut self, w: &str) {
        let (x, w) = if let Some(w) = w.strip_prefix("project.") {
            (&mut self.lists.project, w)
        } else if let Some(w) = w.strip_prefix("cycle.") {
            (&mut self.lists.cycle, w)
        } else if let Some(w) = w.strip_prefix("customers.") {
            (&mut self.lists.customers, w)
        } else {
            (&mut self.lists.all, w)
        };
        let (word, name) = w.split_once(':').unwrap_or((w, ""));
        match word {
            "board" => x.board = true,
            "nest" => x.nest = true,
            "group" => x.group = By::named(name).unwrap_or(x.group),
            "lanes" => x.lanes = By::named(name).unwrap_or(x.lanes),
            "sort" => x.sort = By::named(name).unwrap_or(x.sort),
            "hide" => x.hidden.push(name.into()),
            _ => {}
        }
    }

    // ── Groups ─────────────────────────────────────────────────────────────

    /// The name of a group that stays the same on every device.
    fn word(&self, g: &Group) -> String {
        let d = &self.db;
        match g {
            Group::Deadline | Group::Planned | Group::Carried => g.key(),
            Group::All => "all".into(),
            Group::Status(st) => format!("status:{}", format!("{st:?}").to_lowercase()),
            Group::Priority(p) => format!("priority:{}", PRIORITY_WIRE[*p as usize]),
            Group::Who(w) => format!("assignee:{}", d.lasting_person(w)),
            Group::Project(p) => format!("project:{}", d.lasting_project(p)),
            Group::Customer(c) => format!("customer:{c}"),
            Group::Milestone(m) => format!("milestone:{m}"),
            Group::Cycle(c) => format!("cycle:{c}"),
            Group::Label(l) => format!("label:{}", d.label_ids.get(l).unwrap_or(l)),
            Group::Parent(p) => format!("parent:{}", d.lasting_issue(p)),
            Group::Due(w) => format!("due:{}", format!("{w:?}").to_lowercase()),
            Group::Stage(x) => format!("stage:{x}"),
        }
    }
    /// The group of an issue in this division.
    fn group_in(&self, by: By, i: &Issue) -> Group {
        let d = &self.db;
        match by {
            By::Status => Group::Status(i.st),
            By::Priority => Group::Priority(i.prio),
            By::Who => Group::Who(d.person(&i.who).map_or("", |w| &w.id).into()),
            By::Project => Group::Project(d.project(&i.project).map_or("", |p| &p.id).into()),
            By::Customer => Group::Customer(self.customer_of(i).map_or(String::new(), |r| r.id)),
            By::Milestone => Group::Milestone(i.milestone.clone()),
            By::Cycle => Group::Cycle(i.cycle.clone()),
            By::Label => {
                let mut all = d.labels.iter().map(|l| &l.name);
                let first = all.find(|l| i.labels.contains(l));
                Group::Label(first.or(i.labels.first()).cloned().unwrap_or_default())
            }
            By::Parent => Group::Parent(i.parent.clone()),
            By::Due => Group::Due(match &i.due {
                None => When::Never,
                Some(d) => match d.day - self.db.timeline.today {
                    ..0 => When::Overdue,
                    0..7 => When::Week,
                    _ => When::Later,
                },
            }),
            By::None | By::Hand | By::Newest | By::Changed | By::Title => Group::All,
        }
    }
    pub(super) fn today_group(&self, i: &Issue) -> Option<Group> {
        self.on_day(i, self.db.timeline.today)
    }
    fn on_day(&self, i: &Issue, today: i32) -> Option<Group> {
        if self.db.me.is_empty() || i.who != self.db.me || i.draft || i.stored.plain() == St::Done {
            return None;
        }
        if i.due.as_ref().is_some_and(|d| d.day <= today) {
            return Some(Group::Deadline);
        }
        match i.planned.as_ref()?.day.cmp(&today) {
            std::cmp::Ordering::Less => Some(Group::Carried),
            std::cmp::Ordering::Equal => Some(Group::Planned),
            std::cmp::Ordering::Greater => None,
        }
    }
    pub fn holds(&self, g: &Group, i: &Issue) -> bool {
        self.group_in(g.by(), i) == *g
    }
    pub fn group_of(&self, i: &Issue) -> Group {
        if self.screen == Screen::Today {
            return self.today_group(i).unwrap_or(Group::All);
        }
        self.group_in(self.shape().group, i)
    }
    /// The row of the board, or the group inside the group.
    pub fn lane_of(&self, i: &Issue) -> Option<Group> {
        let by = self.shape().lanes;
        (by != By::None && by != self.shape().group).then(|| self.group_in(by, i))
    }
    /// The same for the `n`th row. Customers have no lanes.
    pub fn lane_at(&self, n: usize) -> Option<Group> {
        self.lane_of(self.db.issues.get(n).filter(|_| !self.on_customers())?)
    }
    /// The group of an issue or a customer on the screen.
    pub fn group_at(&self, id: &str) -> Option<Group> {
        match self.on_customers() {
            true => Some(Group::Stage(self.db.customer_at(id)?.stage())),
            false => self.db.issue(id).map(|i| self.group_of(i)),
        }
    }
    /// The ID of the `n`th row, as [`State::groups`] counts them.
    pub fn row_at(&self, n: usize) -> Option<&str> {
        match self.on_customers() {
            true => self.crm_deck().id(&self.db, n),
            false => self.db.issues.get(n).map(|i| &*i.id),
        }
    }
    /// Every group there can be, in its order.
    fn every_group(&self, by: By) -> Vec<Group> {
        let d = &self.db;
        let ids = |all: Vec<&String>, to: fn(String) -> Group| -> Vec<Group> {
            let none = std::iter::once(String::new());
            all.into_iter().cloned().chain(none).map(to).collect()
        };
        match by {
            By::Status => St::ORDER.map(Group::Status).into(),
            By::Priority => (0..5).rev().map(Group::Priority).collect(),
            By::Who => ids(d.who.iter().map(|w| &w.id).collect(), Group::Who),
            By::Project => ids(d.projects.iter().map(|p| &p.id).collect(), Group::Project),
            By::Customer => {
                let all = d.customers_of(d.issues.iter().map(|i| &**i));
                let all = all.iter().filter(|_| self.has_crm()).map(|r| &r.id);
                ids(all.collect(), Group::Customer)
            }
            By::Milestone => {
                let all = d.projects.iter().flat_map(|p| p.milestones());
                ids(all.map(|m| &m.id).collect(), Group::Milestone)
            }
            By::Cycle => ids(d.cycles.iter().map(|c| &c.id).collect(), Group::Cycle),
            By::Label => {
                let mut all: Vec<_> = d.labels.iter().map(|l| &l.name).collect();
                let known: HashSet<&String> = all.iter().copied().collect();
                let on = d.issues.iter().flat_map(|i| &i.labels);
                let mut more: Vec<_> = on.filter(|l| !known.contains(l)).collect();
                more.sort();
                more.dedup();
                all.extend(more);
                ids(all, Group::Label)
            }
            By::Parent => {
                let above: HashSet<&String> = d.issues.iter().map(|i| &i.parent).collect();
                let all = d.issues.iter().map(|i| &i.id);
                ids(all.filter(|id| above.contains(id)).collect(), Group::Parent)
            }
            By::Due => [When::Overdue, When::Week, When::Later, When::Never]
                .map(Group::Due)
                .into(),
            _ => vec![Group::All],
        }
    }
    /// The place of an issue among [`State::every_group`]. It looks nothing up twice, because it runs for
    /// every issue on every key.
    fn seats<'a>(&'a self, by: By, kinds: &'a [Group]) -> impl Fn(&Issue) -> usize + 'a {
        let last = kinds.len() - 1;
        let mut at: HashMap<&str, usize> = HashMap::new();
        for (n, g) in kinds.iter().enumerate() {
            at.insert(g.id(), n);
        }
        // An issue may know a person or a project by the ID of the server.
        let who = self.db.who.iter().map(|w| (&w.id, &w.remote));
        let projects = self.db.projects.iter().map(|p| (&p.id, &p.remote));
        let more: Vec<_> = match by {
            By::Who => who.collect(),
            By::Project => projects.collect(),
            _ => vec![],
        };
        for (id, remote) in more {
            if let (Some(n), Some(r)) = (at.get(id.as_str()).copied(), remote) {
                at.insert(&r.id, n);
            }
        }
        let today = self.db.timeline.today;
        move |i| {
            let of = |id: &String| at.get(id.as_str()).copied().unwrap_or(last);
            match by {
                By::Status => i.st as usize,
                By::Priority => 4 - i.prio.min(4) as usize,
                By::Who => of(&i.who),
                By::Project => of(&i.project),
                By::Customer => self.customer_of(i).map_or(last, |r| of(&r.id)),
                By::Milestone => of(&i.milestone),
                By::Cycle => of(&i.cycle),
                By::Label => i.labels.iter().map(of).min().unwrap_or(last),
                By::Parent => of(&i.parent),
                By::Due => match i.due.as_ref().map(|d| d.day - today) {
                    None => 3,
                    Some(..0) => 0,
                    Some(0..7) => 1,
                    Some(_) => 2,
                },
                _ => 0,
            }
        }
    }
    pub fn group_name(&self, g: &Group) -> String {
        let d = &self.db;
        match g {
            Group::Deadline => t!("today.deadline").into(),
            Group::Planned => t!("today.planned").into(),
            Group::Carried => t!("today.carried").into(),
            Group::All => "All".into(),
            Group::Status(st) => st.name().into(),
            Group::Priority(p) => worded(PRIORITY[*p as usize]).into(),
            Group::Who(w) if w.is_empty() => t!("lists.nobody").into(),
            Group::Who(w) => d.name(w).into(),
            Group::Project(p) => d
                .project(p)
                .map_or(t!("lists.no_project"), |p| &p.name)
                .into(),
            Group::Customer(c) => {
                let name = d
                    .customer(c)
                    .and_then(|r| d.record_name(&r).map(str::to_owned));
                name.unwrap_or_else(|| t!("customer.none").into())
            }
            Group::Milestone(m) => match d.milestone(m) {
                // Two projects may both have a "Launch".
                Some((p, m)) if self.proj.is_none() => format!("{}, {}", m.name, p.name),
                Some((_, m)) => m.name.clone(),
                None => t!("linear-lists.no_milestone").into(),
            },
            Group::Cycle(c) => match d.cycles.iter().find(|x| x.id == *c) {
                Some(c) => c.name.clone(),
                None => t!("linear-lists.no_cycle").into(),
            },
            Group::Label(l) if l.is_empty() => t!("linear-lists.no_label").into(),
            Group::Label(l) => l.clone(),
            Group::Parent(p) => match d.issue(p) {
                Some(i) => format!("{} {}", i.number(), i.title),
                None => t!("linear-lists.no_parent_issue").into(),
            },
            Group::Due(When::Overdue) => t!("lists.overdue").into(),
            Group::Due(When::Week) => t!("lists.next_7_days").into(),
            Group::Due(When::Later) => t!("lists.later").into(),
            Group::Due(When::Never) => t!("lists.no_due_date").into(),
            Group::Stage(x) => match d.stage(x) {
                Some(x) => x.name.to_string(),
                None => t!("crm_table.without").into(),
            },
        }
    }
    fn sort(&self, pool: &mut [(usize, &Issue)], by: By) {
        let d = &self.db;
        match by {
            By::Priority => pool.sort_by_key(|(_, i)| std::cmp::Reverse(i.prio)),
            By::Status => pool.sort_by_key(|(_, i)| i.st as u8),
            By::Who => {
                // A name is looked up once for each person, not for each issue.
                let mut names: Vec<_> = d.who.iter().map(|w| w.name.to_lowercase()).collect();
                names.push(String::new());
                let kinds = self.every_group(By::Who);
                let at = self.seats(By::Who, &kinds);
                // Nobody comes first, as an empty name does.
                pool.sort_by(|(_, a), (_, b)| names[at(a)].cmp(&names[at(b)]));
            }
            By::Project => pool.sort_by_cached_key(|(_, i)| {
                let p = d.project(&i.project);
                (p.is_none(), p.map(|p| p.name.to_lowercase()))
            }),
            By::Due => pool.sort_by_key(|(_, i)| i.due.as_ref().map_or(i32::MAX, |d| d.day)),
            By::Customer | By::Milestone | By::Cycle | By::Label | By::Parent => {
                let kinds = self.every_group(by);
                let at = self.seats(by, &kinds);
                pool.sort_by_key(|(_, i)| at(i));
            }
            By::Hand => pool.sort_by(|(_, a), (_, b)| a.seat().total_cmp(&b.seat())),
            By::Newest => pool.sort_by(|(_, a), (_, b)| {
                let number = |i: &Issue| i.id.strip_prefix("Z-").and_then(|n| n.parse().ok());
                let new = |i: &Issue| number(i).unwrap_or(u64::MAX);
                new(b).cmp(&new(a))
            }),
            By::Changed => pool.sort_by(|(_, a), (_, b)| a.quiet().cmp(&b.quiet())),
            By::Title => pool.sort_by_cached_key(|(_, i)| i.title.to_lowercase()),
            By::None => {}
        }
    }
    /// Sub-issues right behind the issue they belong to, where that is in the same list.
    fn nested(&self, list: Vec<usize>) -> Vec<usize> {
        let issue = |n: usize| &self.db.issues[n];
        let here: HashMap<&str, usize> = list.iter().map(|n| (&*issue(*n).id, *n)).collect();
        let mut below: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut todo = vec![];
        for n in &list {
            match here.get(&*issue(*n).parent).filter(|up| *up != n) {
                Some(up) => below.entry(*up).or_default().push(*n),
                None => todo.push(*n),
            }
        }
        if below.is_empty() {
            return list;
        }
        todo.reverse();
        let mut out = Vec::with_capacity(list.len());
        while let Some(n) = todo.pop() {
            out.push(n);
            todo.extend(below.remove(&n).into_iter().flatten().rev());
        }
        // Two that stand below each other are in no tree. They still have to be seen.
        out.extend(
            list.into_iter()
                .filter(|n| below.values().flatten().any(|x| x == n)),
        );
        out
    }
    /// How many issues above it stand in the same list, for each issue of it.
    pub fn depths(&self, list: &[usize]) -> Vec<u8> {
        if !self.shape().nest || self.on_customers() {
            return vec![0; list.len()];
        }
        let mut at: HashMap<&str, u8> = HashMap::new();
        let mut lane = None;
        list.iter()
            .map(|n| {
                let i = &self.db.issues[*n];
                let now = self.lane_of(i);
                if now != lane {
                    at.clear();
                    lane = now;
                }
                let depth = at.get(&*i.parent).map_or(0, |d| d + 1);
                at.insert(&i.id, depth);
                depth
            })
            .collect()
    }
    /// Where the issues of the screen stand in the database, in the groups that are drawn. A person, a
    /// project or a label without issues has no group.
    pub fn groups(&self) -> Vec<(Group, Vec<usize>)> {
        if self.screen == Screen::Today {
            let today = self.db.timeline.today;
            let groups = [Group::Deadline, Group::Planned, Group::Carried];
            return groups
                .into_iter()
                .map(|g| {
                    let mut rows: Vec<_> = self
                        .db
                        .issues
                        .iter()
                        .enumerate()
                        .filter(|(_, i)| self.on_day(i, today).as_ref() == Some(&g))
                        .map(|(n, _)| n)
                        .collect();
                    rows.sort_by_key(|n| {
                        self.db.issues[*n]
                            .id
                            .strip_prefix("Z-")
                            .and_then(|id| id.parse::<u64>().ok())
                    });
                    (g, rows)
                })
                .collect();
        }
        if self.on_customers() {
            return self.crm_deck().groups.clone();
        }
        let shape = self.shape();
        let all = self.db.issues.iter().enumerate();
        let all = all.map(|(n, i)| (n, &**i));
        let mut pool: Vec<_> = all.filter(|(_, i)| self.shows(i)).collect();
        self.sort(&mut pool, shape.sort);
        let kinds = self.every_group(shape.group);
        let mut lists = vec![vec![]; kinds.len()];
        {
            let at = self.seats(shape.group, &kinds);
            for (n, i) in pool {
                lists[at(i)].push(n);
            }
        }
        if shape.nest {
            lists = lists.into_iter().map(|l| self.nested(l)).collect();
        }
        if shape.lanes != By::None && shape.lanes != shape.group {
            let kinds = self.every_group(shape.lanes);
            let at = self.seats(shape.lanes, &kinds);
            for l in &mut lists {
                l.sort_by_key(|n| at(&self.db.issues[*n]));
            }
        }
        let always = matches!(shape.group, By::Status | By::Priority | By::Due | By::None);
        let all = kinds.into_iter().zip(lists);
        all.filter(|(_, l)| always || !l.is_empty()).collect()
    }
    /// The rows of a board that has some, with how many issues are in each.
    pub fn lanes(&self) -> Vec<(Group, usize)> {
        let by = self.shape().lanes;
        if by == By::None || by == self.shape().group {
            return vec![];
        }
        let kinds = self.every_group(by);
        let mut n = vec![0; kinds.len()];
        let at = self.seats(by, &kinds);
        let shown = self.db.issues.iter().filter(|i| self.shows(i));
        shown.for_each(|i| n[at(i)] += 1);
        drop(at);
        kinds.into_iter().zip(n).filter(|x| x.1 > 0).collect()
    }
    /// Shut, so its issues are not drawn. On a board that is a column at its edge.
    pub fn folded(&self, g: &Group) -> bool {
        let done = *g == Group::Status(St::Done);
        if let Group::Stage(x) = g {
            // What is over stands folded until somebody opens it, and so does what has no stage as
            // long as something else has one.
            let folds = match self.db.stage(x) {
                Some(x) => x.kind != StageKind::Open,
                None => self.crm_deck().any_stage(),
            };
            return folds != self.shape().hidden.contains(&self.word(g));
        }
        if !self.is_board() {
            return self.fold.contains(g);
        }
        let hidden = &self.shape().hidden;
        done && self.fold.contains(g) || !hidden.is_empty() && hidden.contains(&self.word(g))
    }
    pub fn shut(&self, lane: Option<&Group>) -> bool {
        lane.is_some_and(|l| self.lists.shut.contains(l))
    }
    /// Issues in the order they are drawn.
    pub fn ordered(&self) -> Vec<&Issue> {
        if self.on_customers() {
            return vec![];
        }
        let open = self.groups().into_iter().filter(|(g, _)| !self.folded(g));
        let all = open.flat_map(|(_, list)| list).map(|n| &*self.db.issues[n]);
        if self.lists.shut.is_empty() {
            return all.collect();
        }
        all.filter(|i| !self.shut(self.lane_of(i).as_ref()))
            .collect()
    }
    /// The IDs of the rows, issues or customers, in the order they are drawn.
    pub fn ids(&self) -> Vec<&str> {
        if !self.on_customers() {
            return self.ordered().into_iter().map(|i| &*i.id).collect();
        }
        let open = self.groups().into_iter().filter(|(g, _)| !self.folded(g));
        let all = open.flat_map(|(_, list)| list);
        all.filter_map(|n| self.row_at(n)).collect()
    }
    pub fn order(&self) -> Vec<String> {
        self.ids().into_iter().map(String::from).collect()
    }
    /// An issue or a customer with this ID is there.
    pub fn has_row(&self, id: &str) -> bool {
        self.db.issue(id).is_some() || self.has_crm() && self.db.customer_at(id).is_some()
    }

    // ── Drag, and the order by hand ────────────────────────────────────────

    /// Why this issue cannot go to this group. A stretch of time is no date.
    pub fn refuses(&self, on: &Group, i: &Issue) -> Option<&'static str> {
        if self.holds(on, i) {
            return None;
        }
        let d = &self.db;
        let elsewhere = |p: &str| !p.is_empty() && p != i.project;
        match on {
            Group::All | Group::Priority(_) | Group::Due(When::Never) => None,
            Group::Status(st) => {
                // A question or a blocker is only for work that goes on.
                if i.stored.plain() == St::Done && st.writes() != Some(Stored::Todo) {
                    return Some(t!("lists.todo_first"));
                }
                let to = st.writes()?;
                (i.stored != to && !d.takes(i, to)).then_some(t!("lists.still_blocked"))
            }
            Group::Who(w) => {
                (i.private && !w.is_empty() && *w != d.me).then_some(t!("widgets.private"))
            }
            Group::Project(_) if !i.parent.is_empty() => Some(t!("linear-lists.refuses_sub_issue")),
            Group::Project(_) if d.issues.iter().any(|x| x.parent == i.id) => {
                Some(t!("linear-lists.refuses_has_sub_issues"))
            }
            Group::Project(_) => None,
            Group::Customer(c) => {
                let r = d.customer(c)?;
                let hides = !i.private && d.is_private_customer(&r);
                hides.then_some(t!("customer.private"))
            }
            Group::Milestone(m) if m.is_empty() => None,
            Group::Milestone(m) => {
                let (p, _) = d.milestone(m)?;
                (p.id != i.project).then_some(t!("linear-lists.refuses_other_project"))
            }
            Group::Cycle(c) => {
                let c = d.cycles.iter().find(|x| x.id == *c)?;
                elsewhere(&c.project).then_some(t!("linear-lists.refuses_other_project"))
            }
            Group::Label(_) => {
                // It has to end where it was dropped, and the first label decides.
                let mut left = i.clone();
                self.relabel(&mut left, on.id());
                (!self.holds(on, &left)).then_some(t!("linear-lists.refuses_other_labels"))
            }
            Group::Parent(p) if p.is_empty() => None,
            Group::Parent(p) => {
                let up = d.issue(p)?;
                if up.project != i.project {
                    return Some(t!("linear-lists.refuses_other_project"));
                }
                let mut at = Some(up);
                for _ in 0..50 {
                    match at {
                        Some(x) if x.id == i.id => {
                            return Some(t!("linear-lists.refuses_below_it"));
                        }
                        Some(x) => at = d.issue(&x.parent),
                        None => break,
                    }
                }
                None
            }
            Group::Deadline | Group::Planned | Group::Carried | Group::Due(_) => {
                Some(t!("linear-lists.refuses_no_date"))
            }
            // No issue has one.
            Group::Stage(_) => Some(t!("crm_table.no_deal")),
        }
    }
    /// The same for whatever is in the hand. Somebody who has a stage goes to another one, not to none.
    pub fn refuses_it(&self, on: &Group, id: &str) -> Option<&'static str> {
        match self.db.issue(id) {
            Some(i) => self.refuses(on, i),
            None => {
                let home = self.stands_in(on, id);
                let takes = matches!(on, Group::Stage(x) | Group::Project(x) if !x.is_empty());
                (!home && !takes).then_some(t!("crm_table.no_deal"))
            }
        }
    }
    fn stands_in(&self, on: &Group, id: &str) -> bool {
        match self.db.issue(id) {
            Some(i) => self.holds(on, i),
            None => self.db.customer_at(id).is_some_and(|c| match on {
                Group::Project(p) => c.project(&self.db) == *p,
                on => *on == Group::Stage(c.stage()),
            }),
        }
    }
    /// Leaves the group of its first label for that of `to`.
    fn relabel(&self, i: &mut Issue, to: &str) {
        if let Group::Label(from) = self.group_in(By::Label, i) {
            i.labels.retain(|l| *l != from && l != to);
        }
        if !to.is_empty() {
            i.labels.push(to.into());
        }
    }
    /// The issues in the hand: the one that was taken, and everything marked with it.
    pub fn carried(&self) -> Vec<String> {
        let Some(id) = &self.lift else {
            return vec![];
        };
        if !self.sel.contains(id) {
            return vec![id.clone()];
        }
        let draft = |id: &str| self.db.issue(id).is_some_and(|i| i.draft);
        let all = self.ids().into_iter();
        let all = all.filter(|id| self.sel.contains(*id) && !draft(id));
        all.map(String::from).collect()
    }
    /// Whether letting go there would do something, and whether all of it can be done.
    pub fn may_drop(&self, aim: &Aim) -> bool {
        let ids = self.carried();
        let all: Vec<_> = ids.iter().filter(|id| self.has_row(id)).collect();
        let changes = |id: &&String| aim.to.iter().any(|g| !self.stands_in(g, id));
        let refuses = |id: &&String| aim.to.iter().any(|g| self.refuses_it(g, id).is_some());
        let beside = aim.at.as_ref().is_some_and(|(id, _)| !ids.contains(id));
        !all.is_empty() && (beside || all.iter().any(changes)) && !all.iter().any(refuses)
    }
    /// The mouse is over a place with something in its hand.
    pub fn hover(&mut self, aim: Aim) {
        self.lists.aim = self.may_drop(&aim).then_some(aim);
    }
    pub fn drop_here(&mut self, aim: Aim, tx: &mut Tx) {
        self.lists.aim = None;
        self.pointer = true;
        tx.instant();
        if !self.may_drop(&aim) {
            return;
        }
        let ids = self.carried();
        let Some(id) = ids.first().cloned() else {
            return;
        };
        self.landing = aim.to.first().map(|g| (id.clone(), g.clone()));
        let column = aim.to.first().map(Group::key).unwrap_or_default();
        self.run(Do::Put(ids, aim.to, aim.at).into(), tx);
        // It lands where you see it, also in a column that is scrolled.
        if self.is_board() && self.shape().lanes == By::None {
            tx.scroll_into_view_in(format!("cards-{column}"), format!("row-{id}"));
        }
    }
    /// New places for these issues beside another one, and for those behind it if there is no room.
    fn places_beside(&self, ids: &[String], (beside, below): &Beside) -> Vec<(String, f64)> {
        let groups = self.groups();
        let has = |l: &Vec<usize>| l.iter().any(|n| self.db.issues[*n].id == *beside);
        let list = groups.into_iter().map(|g| g.1).find(has);
        let list = list.unwrap_or_default().into_iter();
        let all = list.map(|n| &*self.db.issues[n]);
        let mut rest: Vec<_> = all.filter(|i| !ids.contains(&i.id)).collect();
        rest.sort_by(|a, b| a.seat().total_cmp(&b.seat()));
        let Some(at) = rest.iter().position(|i| i.id == *beside) else {
            return vec![];
        };
        let at = at + usize::from(*below);
        let n = ids.len() as f64 + 1.0;
        let up = at.checked_sub(1).map(|n| rest[n].seat());
        let down = rest.get(at).map(|i| i.seat());
        let low = up.or(down.map(|d| d - n)).unwrap_or(0.0);
        let high = down.unwrap_or(low + n);
        let mut out = vec![];
        if high - low > n * 1e-6 {
            for (k, id) in (1..).zip(ids) {
                let place = low + (high - low) * f64::from(k) / n;
                // Zero means that nobody moved it.
                let place = if place == 0.0 {
                    (high - low) / n / 9.0
                } else {
                    place
                };
                out.push((id.clone(), place));
            }
            return out;
        }
        let mut place = low;
        let mut next = || {
            place += 1.0;
            if place == 0.0 {
                place = 0.5;
            }
            place
        };
        for id in ids {
            out.push((id.clone(), next()));
        }
        for i in &rest[at..] {
            if i.seat() > out.last().map_or(low, |x| x.1) {
                break;
            }
            out.push((i.id.clone(), next()));
        }
        out
    }
    /// The fields that belong to the project an issue leaves for `to`. A closed milestone is not in
    /// the list here, and stays behind as well.
    pub(super) fn leaves(&self, i: &Issue, to: &str) -> Vec<&'static str> {
        let d = &self.db;
        let there = d.milestone(&i.milestone).is_some_and(|m| m.0.id == to);
        let cycle = d.cycles.iter().find(|c| c.id == i.cycle);
        let theirs = cycle.is_some_and(|c| !c.project.is_empty() && c.project != to);
        let product = d.project(to).is_some_and(|p| p.product);
        [
            (!i.milestone.is_empty() && !there, "milestone"),
            (theirs, "cycle"),
            (!i.parent.is_empty(), "parent"),
            (i.sided && !product, "side"),
        ]
        .into_iter()
        .filter_map(|(gone, field)| gone.then_some(field))
        .collect()
    }
    /// Gives an issue what belonging to a group means, and says how the server is told.
    fn belong(&self, i: &mut Issue, g: &Group, patch: &mut Value) -> Option<Stored> {
        let d = &self.db;
        let id = |r: Option<&Remote>| r.map_or(Value::Null, |r| json!(r.id));
        match g {
            Group::Status(st) => {
                let to = st.writes()?;
                i.stored = to;
                i.unmet = false;
                return Some(to);
            }
            Group::Priority(p) => {
                i.prio = *p;
                patch["priority"] = json!(PRIORITY_WIRE[*p as usize]);
            }
            Group::Who(w) => {
                i.who.clone_from(w);
                patch["assignee"] = self.person_id(w);
            }
            Group::Project(p) => {
                i.project.clone_from(p);
                patch["project"] = self.project_id(p);
                for field in self.leaves(i, p) {
                    i.leave(field);
                    patch[field] = Value::Null;
                }
            }
            Group::Customer(c) => {
                let to = d.customer(c).map(|r| d.as_customer(&r));
                patch["about"] = json!(to.as_deref().map(crate::model::about));
                i.about = to.unwrap_or_default();
            }
            Group::Milestone(m) => {
                i.milestone.clone_from(m);
                patch["milestone"] = id(d.milestone(m).and_then(|m| m.1.remote.as_ref()));
            }
            Group::Cycle(c) => {
                i.cycle.clone_from(c);
                let c = d.cycles.iter().find(|x| x.id == *c);
                patch["cycle"] = id(c.and_then(|c| c.remote.as_ref()));
            }
            Group::Label(l) => {
                self.relabel(i, l);
                let ids = i.labels.iter().filter_map(|l| d.label_ids.get(l));
                patch["labels"] = json!(ids.collect::<Vec<_>>());
            }
            Group::Parent(p) => {
                i.parent.clone_from(p);
                patch["parent"] = id(d.issue(p).and_then(|i| i.remote.as_ref()));
            }
            Group::Due(_) => {
                i.due = None;
                patch["due_on"] = Value::Null;
            }
            Group::Deadline | Group::Planned | Group::Carried | Group::All | Group::Stage(_) => {}
        }
        None
    }
    /// Several fields of one or many issues and their place, as one undo step.
    fn move_to(&mut self, ids: Vec<String>, to: Vec<Group>, at: Option<Beside>) {
        if self.are_customers(&ids) {
            return self.crm_put(ids, &to);
        }
        // Needs you and Blocked follow from a question or a relation, so that is asked first.
        for g in &to {
            if let Group::Status(st) = g
                && st.writes().is_none()
            {
                let new = |id: &&String| self.db.issue(id).is_some_and(|i| i.st != *st);
                let new: Vec<_> = ids.iter().filter(new).cloned().collect();
                if !new.is_empty() {
                    return self.set_status(new, *st);
                }
            }
        }
        let ready = |id: &String| self.db.issue(id).is_some_and(|i| !i.draft);
        let ids: Vec<String> = ids.into_iter().filter(ready).collect();
        let places = at.map_or(vec![], |at| self.places_beside(&ids, &at));
        self.arrange(ids, to, places);
    }
    /// The same with every new place known.
    fn arrange(&mut self, ids: Vec<String>, to: Vec<Group>, places: Vec<(String, f64)>) {
        let (me, live) = (self.db.me.clone(), self.live.is_some());
        let mut steps = vec![];
        let mut fields = false;
        for id in &ids {
            let Some(old) = self.db.issue(id) else {
                continue;
            };
            let why = to.iter().find_map(|g| self.refuses(g, old).map(|w| (g, w)));
            if let Some((g, why)) = why {
                let why = zack_i18n::lower(why);
                let text = t!(
                    "linear-lists.cannot_go_to",
                    what = old.called(),
                    to = self.group_name(g),
                    why = why
                );
                return self.warn(text, ToastAct::None);
            }
            let (mut new, mut patch, mut status) = (old.clone(), json!({}), None);
            for g in to.iter().filter(|g| !self.holds(g, old)) {
                status = self.belong(&mut new, g, &mut patch).or(status);
                let name = self.group_name(g);
                let what = zack_i18n::lower(g.by().name());
                log(
                    &mut new,
                    &me,
                    &t!("linear-lists.changed_to", what = what, name = name),
                );
                fields = true;
                // A person or a project this window has only on paper cannot be sent.
                let field = match g.by() {
                    By::Who => "assignee",
                    By::Project => "project",
                    _ => continue,
                };
                if live && !g.id().is_empty() && patch[field].is_null() {
                    let why = if field == "project" {
                        NO_PROJECT
                    } else {
                        NO_PERSON
                    };
                    return self.warn(why, ToastAct::None);
                }
            }
            steps.push((id.clone(), new, patch, status));
        }
        for (id, place) in places {
            let at = steps.iter().position(|s| s.0 == id);
            let at = at.or_else(|| {
                let i = self.db.issue(&id)?.clone();
                steps.push((id, i, json!({}), None));
                Some(steps.len() - 1)
            });
            if let Some(n) = at {
                steps[n].1.position = place;
                steps[n].2["position"] = json!(place);
            }
        }
        steps.retain(|s| s.2 != json!({}) || s.3.is_some());
        let Some(first) = ids.first().filter(|_| !steps.is_empty()).cloned() else {
            return;
        };
        if !matches!(&ids[..], [one] if self.open.as_ref() == Some(one)) {
            self.sel.retain(|id| !ids.contains(id));
        }
        let what = match ids.len() {
            1 => self.db.called(&first),
            n => tn!("linear-lists.issues", n),
        };
        let names: Vec<_> = to.iter().map(|g| self.group_name(g)).collect();
        let text = match fields {
            true => t!("linear-lists.moved_to", what = what, to = names.join(", ")),
            false => t!("linear-lists.moved", what = what),
        };
        let new: Vec<_> = steps.iter().map(|s| (s.0.clone(), s.1.clone())).collect();
        self.change(text, move |db| {
            for (id, new) in new {
                if let Some(i) = db.issue_mut(&id) {
                    *i = new;
                }
            }
        });
        for (id, _, patch, status) in steps {
            let r = self.remote(&id);
            if patch != json!({}) {
                self.send("issue.update", r.clone(), json!({"patch": patch}));
            }
            if let Some(to) = status {
                self.send("issue.transition", r, json!({"status": to.wire()}));
            }
        }
    }
    fn step(&mut self, by: i32) {
        if self.shape().sort != By::Hand {
            let text = t!("linear-lists.sort_by_hand_first");
            return self.warn(text, ToastAct::None);
        }
        let actions::On::Issues(ids) = actions::current(self) else {
            return;
        };
        // Each group moves its own, and all of it is one step to take back.
        let (mut moved, mut places) = (vec![], vec![]);
        let id = |n: &usize| self.db.issues[*n].id.clone();
        let lane = |n: &usize| self.lane_of(&self.db.issues[*n]);
        for (_, list) in self.groups() {
            for list in list.chunk_by(|a, b| lane(a) == lane(b)) {
                let list: Vec<String> = list.iter().map(id).collect();
                let ids: Vec<_> = list.iter().filter(|i| ids.contains(i)).cloned().collect();
                let edge = if by < 0 { ids.first() } else { ids.last() };
                let at = edge.and_then(|e| list.iter().position(|i| i == e));
                let to = at.and_then(|n| n.checked_add_signed(by as isize));
                if let Some(to) = to.and_then(|n| list.get(n)) {
                    places.extend(self.places_beside(&ids, &(to.clone(), by > 0)));
                    moved.extend(ids);
                }
            }
        }
        if moved.is_empty() {
            return;
        }
        let marked = self.sel.clone();
        self.arrange(moved, vec![], places);
        // The next step moves the same ones.
        self.sel = marked;
    }

    // ── Filters and saved views ────────────────────────────────────────────

    pub(super) fn filter_menu(&mut self) {
        let names = filters();
        let there = |n: &u8| *n != CUSTOMER || self.has_crm();
        let items = FILTERS.into_iter().filter(there).map(|n| MenuItem {
            glyph: Glyph::None,
            text: names[usize::from(n)].into(),
            on: false,
            act: Act::FilterBy(n),
        });
        let items = match self.on_customers() {
            true => self.customer_filters(),
            false => items.collect(),
        };
        self.menu(About::Nothing, t!("state.filter_by"), "filter", items);
    }
    /// The values of one part of the filter. Each goes on or off, and the parts combine.
    pub(super) fn filter_by(&mut self, n: u8) {
        if self.on_customers() {
            if let Some((title, items)) = self.customer_filter(n) {
                self.filter_values(&title, items);
            }
            return;
        }
        let f = self.filter.clone();
        let d = &self.db;
        let item = |glyph, text: &str, on, set: &dyn Fn(&mut Filter)| {
            let mut x = f.clone();
            set(&mut x);
            MenuItem {
                glyph,
                text: text.into(),
                on,
                act: Act::SetFilter(x.into()),
            }
        };
        let icon = |i| Glyph::Icon(i);
        let one = |x: &mut Option<String>, id: &String| {
            *x = (x.as_ref() != Some(id)).then(|| id.clone());
        };
        let items: Vec<MenuItem> = match n {
            0 => St::ORDER
                .map(|s| {
                    let on = f.st.contains(&s);
                    item(Glyph::Ring(s), s.name(), on, &|f| flip(&mut f.st, s))
                })
                .into(),
            1 => {
                let all = d.projects.iter().map(|p| {
                    let on = f.project.contains(&p.id);
                    let set = |f: &mut Filter| flip(&mut f.project, p.id.clone());
                    item(Glyph::Bead(p.bead), &p.name, on, &set)
                });
                all.collect()
            }
            2 => {
                let kind = |glyph, text, a: bool| {
                    item(glyph, text, f.agent == Some(a), &|f| {
                        f.agent = (f.agent != Some(a)).then_some(a);
                    })
                };
                let who = d.who.iter().filter(|w| !w.gone).map(|w| {
                    let on = f.who.contains(&w.id);
                    let set = |f: &mut Filter| flip(&mut f.who, w.id.clone());
                    item(Glyph::Badge(w.id.clone()), &w.name, on, &set)
                });
                let kinds = [
                    kind(icon(&icons::USERS), t!("state.people"), false),
                    kind(icon(&icons::BOLT), t!("state.agents"), true),
                ];
                kinds.into_iter().chain(who).collect()
            }
            3 => {
                let all = d.labels();
                let all = all.iter().map(|l| {
                    let set = |f: &mut Filter| flip(&mut f.label, l.clone());
                    item(icon(&icons::TAG), l, f.label.contains(l), &set)
                });
                all.collect()
            }
            4 => vec![item(Glyph::None, "", false, &|f| f.draft = !f.draft)],
            5 => vec![item(Glyph::None, "", false, &|f| {
                f.prio = match f.prio[..] == Filter::HIGH {
                    true => vec![],
                    false => Filter::HIGH.into(),
                }
            })],
            6 => (0..5u8)
                .rev()
                .map(|p| {
                    let on = f.prio.contains(&p);
                    let set = |f: &mut Filter| flip(&mut f.prio, p);
                    item(Glyph::Prio(p), &worded(PRIORITY[p as usize]), on, &set)
                })
                .collect(),
            7 => [
                (t!("lists.overdue"), Soon::Overdue),
                (t!("lists.next_7_days"), Soon::Week),
            ]
            .map(|(text, soon)| {
                item(icon(&icons::CALENDAR), text, f.due == Some(soon), &|f| {
                    f.due = (f.due != Some(soon)).then_some(soon);
                })
            })
            .into(),
            8 => {
                let all = d.projects.iter().flat_map(|p| p.milestones());
                let all = all.map(|m| {
                    let text = self.group_name(&Group::Milestone(m.id.clone()));
                    let on = f.milestone.as_ref() == Some(&m.id);
                    let set = |f: &mut Filter| one(&mut f.milestone, &m.id);
                    item(icon(&icons::MILESTONE), &text, on, &set)
                });
                all.collect()
            }
            9 => {
                let all = d.cycles.iter().map(|c| {
                    let on = f.cycle.as_ref() == Some(&c.id);
                    let set = |f: &mut Filter| one(&mut f.cycle, &c.id);
                    item(icon(&icons::CYCLE), &c.name, on, &set)
                });
                all.collect()
            }
            CUSTOMER => {
                let kind = |glyph, text, yes: bool| {
                    item(glyph, text, f.customer == Some(yes), &|f| {
                        f.customer = (f.customer != Some(yes)).then_some(yes);
                        if !yes {
                            f.customers.clear();
                        }
                    })
                };
                let mut out = vec![
                    kind(icon(&icons::USERS), t!("customer.has"), true),
                    kind(icon(&icons::X), t!("customer.without"), false),
                ];
                // Only who has an issue: anybody else would leave an empty list.
                let mut all = d.customers_of(d.issues.iter().map(|i| &**i));
                let more = f.customers.iter().filter_map(|id| d.customer(id));
                let more: Vec<_> = more.filter(|r| !all.contains(r)).collect();
                all.extend(more);
                out.extend(all.iter().map(|r| {
                    let glyph = icon(match r.kind {
                        CrmKind::Company => &icons::COMPANY,
                        _ => &icons::USER,
                    });
                    let on = f.customers.contains(&r.id);
                    item(glyph, d.record_name(r).unwrap_or_default(), on, &|f| {
                        flip(&mut f.customers, r.id.clone());
                        f.customer = f.customer.filter(|yes| *yes);
                    })
                }));
                out
            }
            _ => vec![item(Glyph::None, "", false, &|f| f.private = !f.private)],
        };
        // A part that is only on or off needs no menu.
        if let [only] = &items[..]
            && only.text.is_empty()
        {
            return self.apply(only.act.clone());
        }
        self.filter_values(filters()[usize::from(n).min(11)], items);
    }
    fn filter_values(&mut self, title: &str, items: Vec<MenuItem>) {
        if items.is_empty() {
            let text = t!(
                "linear-lists.there_is_none_yet",
                what = zack_i18n::lower(title)
            );
            return self.warn(text, ToastAct::None);
        }
        self.menu(About::Nothing, title, "filter", items);
    }
    pub fn can_save_view(&self) -> bool {
        let f = &self.filter;
        let d = &self.db;
        let known = |r: &Option<Remote>| r.is_some();
        self.live.is_none()
            || self.on_customers()
            || f.lasts()
                && f.label.iter().all(|l| d.label_ids.contains_key(l))
                && (f.project.iter()).all(|p| d.project(p).is_some_and(|p| known(&p.remote)))
                && (f.who.iter()).all(|w| d.person(w).is_some_and(|w| known(&w.remote)))
    }
    /// Names of the active filter parts, in chip order.
    fn filter_names(&self, f: &Filter) -> Vec<String> {
        self.parts_of(f).into_iter().map(|p| p.name).collect()
    }
    /// The chips above the list.
    pub fn filter_parts(&self) -> Vec<Part> {
        self.parts_of(self.asked())
    }
    fn parts_of(&self, f: &Filter) -> Vec<Part> {
        if f.list.is_some() {
            return self.customer_parts(f);
        }
        let mut out = vec![];
        let mut add = |menu, name: String, clear: &dyn Fn(&mut Filter)| {
            let mut rest = f.clone();
            clear(&mut rest);
            out.push(Part { menu, name, rest });
        };
        let named = |all: Vec<Group>| -> String {
            let all: Vec<_> = all.iter().map(|g| self.group_name(g)).collect();
            all.join(", ")
        };
        let ids =
            |all: &[String], to: fn(String) -> Group| named(all.iter().cloned().map(to).collect());
        if !f.st.is_empty() {
            let active = f.st.len() == Filter::ACTIVE.len()
                && Filter::ACTIVE.iter().all(|x| f.st.contains(x));
            let name = match active {
                true => t!("issues.active").into(),
                false => named(f.st.iter().copied().map(Group::Status).collect()),
            };
            add(0, t!("linear-lists.filter_status", name = name), &|f| {
                f.st.clear()
            });
        }
        if !f.project.is_empty() {
            let name = ids(&f.project, Group::Project);
            add(1, t!("linear-lists.filter_project", name = name), &|f| {
                f.project.clear()
            });
        }
        if let Some(yes) = f.customer {
            let name = match yes {
                true => t!("customer.has"),
                false => t!("customer.without"),
            };
            add(CUSTOMER, name.into(), &|f| f.customer = None);
        }
        if !f.customers.is_empty() {
            let name = |id: &String| match self.db.customer(id) {
                Some(_) => self.group_name(&Group::Customer(id.clone())),
                // Somebody else shared a view with one of their own.
                None => t!("customer.not_visible").into(),
            };
            let mut all: Vec<_> = f.customers.iter().map(name).collect();
            all.dedup();
            let name = all.join(", ");
            add(CUSTOMER, t!("customer.filter", name = name), &|f| {
                f.customers.clear()
            });
        }
        if let Some(a) = f.agent {
            let name = if a {
                t!("state.agents")
            } else {
                t!("state.people")
            };
            add(2, t!("linear-lists.filter_assignee", name = name), &|f| {
                f.agent = None
            });
        }
        if !f.who.is_empty() {
            let name = ids(&f.who, Group::Who);
            add(2, t!("linear-lists.filter_assignee", name = name), &|f| {
                f.who.clear()
            });
        }
        if !f.label.is_empty() {
            let name = f.label.join(&format!(" {} ", t!("linear-lists.and")));
            add(3, t!("linear-lists.filter_label", name = name), &|f| {
                f.label.clear()
            });
        }
        if f.draft {
            add(4, t!("demo.agent_drafts").into(), &|f| f.draft = false);
        }
        if !f.prio.is_empty() {
            let name = match f.prio[..] == Filter::HIGH {
                true => t!("demo.high_and_urgent").into(),
                false => {
                    let all = f.prio.iter().copied().map(Group::Priority);
                    t!("linear-lists.filter_priority", name = named(all.collect()))
                }
            };
            add(6, name, &|f| f.prio.clear());
        }
        if let Some(soon) = f.due {
            let name = match soon {
                Soon::Overdue => t!("lists.overdue"),
                Soon::Week => t!("linear-lists.due_in_7_days"),
            };
            add(7, name.into(), &|f| f.due = None);
        }
        if let Some(m) = &f.milestone {
            let name = self.group_name(&Group::Milestone(m.clone()));
            add(8, t!("linear-lists.filter_milestone", name = name), &|f| {
                f.milestone = None
            });
        }
        if let Some(c) = &f.cycle {
            let name = self.group_name(&Group::Cycle(c.clone()));
            add(9, t!("linear-lists.filter_cycle", name = name), &|f| {
                f.cycle = None
            });
        }
        if f.private {
            add(10, t!("widgets.private").into(), &|f| f.private = false);
        }
        // Only an agent asks for these, so there is no menu for them.
        if let Some(yes) = f.ready {
            let name = match yes {
                true => t!("linear-lists.filter_ready"),
                false => t!("linear-lists.filter_not_ready"),
            };
            add(NO_MENU, name.into(), &|f| f.ready = None);
        }
        if let Some(side) = f.side {
            let name = match side {
                Side::Sales => t!("projects.sales"),
                Side::Product => t!("model.product"),
            };
            add(NO_MENU, name.into(), &|f| f.side = None);
        }
        if let Some(up) = &f.parent {
            let name = self.db.called(up);
            add(
                NO_MENU,
                t!("linear-lists.filter_parent", name = name),
                &|f| f.parent = None,
            );
        }
        out
    }
    /// What a view shows, in words.
    pub fn view_caption(&self, v: &SavedView) -> String {
        let mut all = self.filter_names(&v.filter);
        if all.is_empty() {
            all.push(match v.filter.list {
                Some(_) => t!("crm_table.everybody").into(),
                None => t!("linear-lists.all_issues").into(),
            });
        }
        if v.shape.group != By::Status {
            all.push(t!(
                "linear-lists.by",
                what = zack_i18n::lower(v.shape.group.name())
            ));
        }
        all.join(", ")
    }
    pub(super) fn open_view(&mut self, id: String) {
        self.commit_inspector();
        let view = self.db.views.iter().find(|v| v.id == id);
        if let Some(v) = view.filter(|v| v.filter.list.is_some()) {
            let v = v.clone();
            self.apply(Act::Go(Screen::Customers));
            if self.on_customers() {
                self.show_customers(Tab::All, Some(v));
            }
            return;
        }
        if let Some(v) = view {
            self.lists.view = v.shape.clone();
        }
        self.filter = view.map(|v| v.filter.clone()).unwrap_or_default();
        self.view = id;
        self.screen = Screen::Issues;
        self.proj = None;
        self.contacts.on = false;
        self.open = None;
        self.ov = None;
        self.cur = self.first();
    }
    /// What the list on screen would be as a view. "Active" is a filter there, not a tab.
    pub(super) fn as_view(&self) -> SavedView {
        let customers = self.on_customers();
        let mut filter = match customers {
            true => self.with_tab(),
            false => self.filter.clone(),
        };
        if self.view == "Active" && !customers {
            let mut st: Vec<St> = Filter::ACTIVE.into();
            if !filter.st.is_empty() {
                st.retain(|s| filter.st.contains(s));
            }
            filter.st = st;
        }
        let names = self.filter_names(&filter);
        let short = names.iter().map(|p| p.rsplit(": ").next().unwrap_or(p));
        let name = match (&self.view[..], names.is_empty()) {
            (_, true) if customers => t!("crm_app.customers").into(),
            ("Active", _) if !customers && self.filter.is_empty() => {
                t!("linear-lists.active_issues").into()
            }
            (_, true) => t!(
                "linear-lists.by_name",
                what = zack_i18n::lower(self.shape().group.name())
            ),
            _ => short.collect::<Vec<_>>().join(", "),
        };
        SavedView {
            id: match self.live {
                Some(_) => uuid::Uuid::new_v4().to_string(),
                None => name.clone(),
            },
            name: name.chars().take(100).collect(),
            icon: String::new(),
            private: false,
            owner: self.db.me.clone(),
            filter,
            shape: self.shape().clone(),
            kept: None,
            remote: None,
        }
    }
    pub(super) fn check_view(&mut self) -> bool {
        let ok = self.can_save_view();
        if !ok {
            let text = t!("state.remove_the_unsupported_filter_to");
            self.warn(text, ToastAct::None);
        }
        ok
    }
    /// Saves the list on screen as a new view.
    pub(super) fn save_view(&mut self, view: SavedView) {
        let input = sync::view_input(&view, &self.db);
        let new = view.clone();
        self.change(t!("linear-lists.view_saved", name = view.name), |db| {
            db.views.retain(|v| v.id != view.id);
            db.views.insert(0, view);
        });
        self.send("view.save", None, input);
        if new.filter.list.is_some() {
            return self.show_customers(Tab::All, Some(new));
        }
        self.lists.view = new.shape;
        self.filter = new.filter;
        self.view = new.id;
    }
    fn change_view(
        &mut self,
        id: &str,
        said: fn(&str) -> String,
        edit: impl FnOnce(&mut SavedView),
    ) {
        let Some(old) = self.db.views.iter().find(|v| v.id == id) else {
            return self.warn(target::LOST, ToastAct::None);
        };
        let mut view = old.clone();
        edit(&mut view);
        if view == *old {
            return;
        }
        let input = sync::view_input(&view, &self.db);
        let remote = view.remote.clone();
        self.change(said(&view.name), |db| {
            if let Some(v) = db.views.row(|v| v.id == view.id) {
                *v = view;
            }
        });
        self.send("view.save", remote, input);
    }
    /// Somebody else gave it another name or day than the one this form opened with. That is said once
    /// before ours takes its place.
    pub(super) fn asks(&mut self, was: &str, now: &str, new: &str) -> bool {
        let theirs = now != was && now != new;
        if theirs {
            let text = t!("linear-lists.changed_meanwhile", now = now);
            self.warn(text, ToastAct::None);
        }
        theirs
    }
    /// The form of a view the way it was left.
    pub(super) fn view_form(&self, d: &Value) -> Form {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let of = d["of"].as_str().map(String::from);
        let old = self.db.views.iter().find(|v| Some(&v.id) == of.as_ref());
        let read = |v: &Value| serde_json::from_value(v.clone()).unwrap_or_default();
        let was = SavedView {
            name: text(&d["was"][0]),
            icon: text(&d["was"][1]),
            private: d["was"][2] == true,
            filter: serde_json::from_value(d["filter"].clone()).unwrap_or_default(),
            shape: Shape::read(read(&d["display"]), d["board"] == true),
            ..old.cloned().unwrap_or_else(|| self.as_view())
        };
        Form {
            of,
            was,
            name: TextEdit::new(text(&d["text"])),
            icon: text(&d["icon"]),
            private: d["private"] == true,
        }
    }
    /// The pictures a view can have.
    pub fn view_icon(name: &str) -> &'static Icon {
        let mut all = icons::VIEW.iter();
        all.find(|i| i.name == name).unwrap_or(&&icons::VIEWS)
    }

    // ── What happens ───────────────────────────────────────────────────────

    pub(super) fn list_act(&mut self, act: Do) {
        match act {
            Do::Lanes(by) => self.reshape(|x| x.lanes = by),
            Do::Nest(yes) => self.reshape(|x| x.nest = yes),
            Do::Lane(g) => {
                if !self.lists.shut.remove(&g) {
                    self.lists.shut.insert(g);
                }
            }
            Do::Hide(g) => {
                let word = self.word(&g);
                let done = g == Group::Status(St::Done);
                let listed = self.shape().hidden.contains(&word);
                if done && !listed {
                    if !self.fold.remove(&g) {
                        self.fold.insert(g);
                    }
                    return;
                }
                self.reshape(|x| flip(&mut x.hidden, word));
            }
            Do::Put(ids, to, at) => self.move_to(ids, to, at),
            Do::Step(by) => self.step(by),
            Do::PickAll(ids) => {
                let draft = |id: &String| self.db.issue(id).is_some_and(|i| i.draft);
                let ready = |id: &String| self.has_row(id) && !draft(id);
                let ids: Vec<_> = ids.into_iter().filter(ready).collect();
                if ids.iter().all(|id| self.sel.contains(id)) {
                    self.sel.retain(|id| !ids.contains(id));
                } else {
                    self.sel.extend(ids);
                }
            }
            Do::Show(f) => {
                self.open_view("All".into());
                self.filter = *f;
                self.cur = self.first();
            }
            Do::New(g) => {
                self.apply(Act::New(String::new()));
                match g {
                    Group::Who(w) if !w.is_empty() => self.draft.who = w,
                    Group::Project(p) if !p.is_empty() => self.draft.project = p,
                    Group::Priority(p) => self.draft.prio = p,
                    Group::Customer(c) => {
                        if let Some(r) = self.db.customer(&c) {
                            self.draft_for(&r);
                        }
                    }
                    _ => {}
                }
            }
            Do::Archive(ids) => {
                self.commit_inspector();
                let ready = |id: &&String| self.db.issue(id).is_some_and(|i| !i.draft);
                let ids: Vec<String> = ids.iter().filter(ready).cloned().collect();
                let remotes: Vec<_> = ids.iter().map(|id| self.remote(id)).collect();
                let text = match &ids[..] {
                    [] => return self.warn(GONE, ToastAct::None),
                    [one] => t!("linear-lists.archived", what = self.db.called(one)),
                    all => tn!("linear-lists.issues_archived", all.len()),
                };
                self.sel.retain(|id| !ids.contains(id));
                self.change(text, |db| db.archive_issues(|i| ids.contains(&i.id)));
                self.repair();
                for r in remotes {
                    let input = json!({"patch": {"archived": true}});
                    self.send("issue.update", r, input);
                }
            }
            Do::More(ids) => {
                let on = self.on(ids);
                let items = self.action_items(&on, 1);
                self.menu(About::Nothing, on.title(), "bulk-more", items);
            }
            Do::Form(of) => {
                if of.is_none() && !self.check_view() {
                    return;
                }
                let old = of
                    .as_ref()
                    .and_then(|id| self.db.views.iter().find(|v| v.id == *id));
                let v = match old {
                    Some(v) => v.clone(),
                    None => self.as_view(),
                };
                // What was typed in the same form before comes back.
                let same = |d: &Value| {
                    let filter = || serde_json::to_value(&v.filter).ok();
                    d["kind"] == "view"
                        && d["of"] == json!(of)
                        && (of.is_some() || Some(&d["filter"]) == filter().as_ref())
                };
                if let Some(d) = self.take_laid(same) {
                    return self.reopen(d);
                }
                self.brought = false;
                self.lists.form = Form {
                    of,
                    name: TextEdit::new(&v.name),
                    icon: v.icon.clone(),
                    private: v.private,
                    was: v,
                };
                self.ov = Some(Overlay::ViewForm);
            }
            Do::Icon(name) => self.lists.form.icon = name.into(),
            Do::Private(yes) => self.lists.form.private = yes,
            Do::Named => {
                let form = self.lists.form.clone();
                let name = form.name.text.trim().to_string();
                if name.is_empty() {
                    return self.warn(t!("linear-lists.give_it_a_name"), ToastAct::None);
                }
                let was = &form.was;
                // Only what was changed in this form travels. Somebody may have changed the rest, or
                // taken the view back for themselves, while it was open.
                let (named, drawn) = (name != was.name, form.icon != was.icon);
                let shared = form.private != was.private;
                let edit = |v: &mut SavedView| {
                    if named {
                        v.name.clone_from(&name);
                    }
                    if drawn {
                        v.icon.clone_from(&form.icon);
                    }
                    if shared {
                        v.private = form.private;
                    }
                };
                let Some(id) = &form.of else {
                    self.ov = None;
                    let mut view = form.was.clone();
                    edit(&mut view);
                    return self.save_view(view);
                };
                let now = self.db.views.iter().find(|v| v.id == *id);
                if let Some(now) = now.map(|v| v.name.clone())
                    && named
                    && self.asks(&form.was.name, &now, &name)
                {
                    self.lists.form.was.name = now;
                    return;
                }
                self.ov = None;
                self.change_view(id, |n| t!("linear-lists.view_changed", name = n), edit);
            }
            Do::Update(id) => {
                if self.saved().is_none_or(|v| v.id != id) || !self.check_view() {
                    return;
                }
                let (filter, shape) = (self.asked().clone(), self.shape().clone());
                self.change_view(
                    &id,
                    |n| t!("linear-lists.view_updated", name = n),
                    |v| {
                        v.filter = filter;
                        v.shape = shape;
                    },
                );
            }
            Do::Reset(id) => self.open_view(id),
            Do::Drop(id) => {
                let Some(v) = self.db.views.iter().find(|v| v.id == id).cloned() else {
                    return;
                };
                let mut input = sync::view_input(&v, &self.db);
                input["archived"] = json!(true);
                self.change(t!("linear-lists.view_deleted", name = v.name), |db| {
                    db.views.retain(|v| v.id != id);
                });
                self.send("view.save", v.remote, input);
                if self.crm.lists.view == id {
                    self.show_customers(Tab::All, None);
                }
                if self.view == id {
                    self.view = "All".into();
                    self.filter = Filter::default();
                }
            }
        }
    }
    pub(super) fn group_by(&mut self, by: By) {
        self.reshape(|x| x.group = by);
    }
    pub(super) fn sort_by(&mut self, by: By) {
        self.reshape(|x| x.sort = by);
    }
    pub(super) fn set_board(&mut self, yes: bool) {
        self.reshape(|x| x.board = yes);
        if !self.ids().contains(&&*self.cur) {
            self.cur = self.first();
        }
    }
    pub(super) fn set_filter(&mut self, f: Filter) {
        if f.list.is_some() || self.on_customers() {
            return self.narrow_customers(f);
        }
        self.filter = f;
        self.cur = self.first();
    }

    // ── Cmd K ──────────────────────────────────────────────────────────────

    /// The values of the actions of these rows: "priority high", "assign mara".
    pub(super) fn values(&self, on: &actions::On, hit: &dyn Fn(&str) -> bool) -> Vec<PalItem> {
        let mut out = vec![];
        for r in actions::rows(self, on) {
            let all = match &r.act {
                Act::Props(act) => self.props_choices(act),
                act => self.choices(act),
            };
            for m in all {
                let text = format!("{}: {}", r.name, m.text);
                if hit(&format!("{text} {}", r.also)) && !hit(&r.name) {
                    out.push(PalItem {
                        glyph: m.glyph,
                        text,
                        number: String::new(),
                        draft: false,
                        keys: "",
                        act: m.act,
                    });
                }
            }
        }
        out.truncate(6);
        out
    }
    /// Views, people, labels, cycles and milestones by their names. Each opens the issues it stands for.
    pub(super) fn places_named(
        &self,
        hit: &dyn Fn(&str) -> bool,
    ) -> Vec<(&'static str, Vec<PalItem>)> {
        let d = &self.db;
        let item = |glyph, text: &str, act| PalItem {
            glyph,
            text: text.into(),
            number: String::new(),
            draft: false,
            keys: "",
            act,
        };
        let show = |set: &dyn Fn(&mut Filter)| {
            let mut f = Filter::default();
            set(&mut f);
            Act::from(Do::Show(f.into()))
        };
        let views = d.views.iter().filter(|v| hit(&v.name)).map(|v| {
            let icon = Glyph::Icon(Self::view_icon(&v.icon));
            item(icon, &v.name, Act::View(v.id.clone()))
        });
        let who = d.who.iter().filter(|w| !w.gone && hit(&w.name)).map(|w| {
            let act = show(&|f| f.who = vec![w.id.clone()]);
            item(
                Glyph::Badge(w.id.clone()),
                &t!("linear-lists.issues_of", name = w.name),
                act,
            )
        });
        let labels = d.labels.iter().filter(|l| hit(&l.name)).map(|l| {
            let act = show(&|f| f.label = vec![l.name.clone()]);
            item(Glyph::Icon(&icons::TAG), &l.name, act)
        });
        let cycles = d.cycles.iter().filter(|c| hit(&c.name)).map(|c| {
            let act = show(&|f| f.cycle = Some(c.id.clone()));
            item(Glyph::Icon(&icons::CYCLE), &c.name, act)
        });
        let milestones = d.projects.iter().flat_map(|p| p.milestones());
        let milestones = milestones.filter(|m| hit(&m.name)).map(|m| {
            let act = show(&|f| f.milestone = Some(m.id.clone()));
            let name = self.group_name(&Group::Milestone(m.id.clone()));
            item(Glyph::Icon(&icons::MILESTONE), &name, act)
        });
        vec![
            (t!("actions.views"), views.take(6).collect()),
            (t!("linear-lists.people_and_agents"), who.take(6).collect()),
            (t!("card.labels"), labels.take(6).collect()),
            (t!("projects.cycles"), cycles.take(4).collect()),
            (t!("projects.milestones"), milestones.take(4).collect()),
        ]
    }

    // ── Due date ───────────────────────────────────────────────────────────

    pub(crate) fn due_on(&self, d: NaiveDate) -> Due {
        Due {
            label: d.format("%b %-d").to_string(),
            day: self.db.timeline.today + (d - self.today()).num_days() as i32,
        }
    }
    pub(super) fn due_items(&self, ids: &[String], now: Option<NaiveDate>) -> Vec<MenuItem> {
        let today = self.today();
        let monday = 7 - u64::from(today.weekday().num_days_from_monday());
        let item = |text: &str, on, act| MenuItem {
            glyph: Glyph::Icon(&icons::CALENDAR),
            text: text.into(),
            on,
            act,
        };
        let mut all: Vec<_> = [
            (t!("contacts.today"), 0),
            (t!("lists.tomorrow"), 1),
            (t!("lists.monday"), monday),
            (t!("lists.in_two_weeks"), 14),
        ]
        .into_iter()
        .map(|(text, n)| {
            let d = today + Days::new(n);
            item(text, now == Some(d), Act::Due(ids.to_vec(), Some(d)))
        })
        .collect();
        all.push(item(
            t!("lists.other_date"),
            false,
            Act::OtherDay(ids.to_vec()),
        ));
        all.push(item(
            t!("lists.no_due_date"),
            false,
            Act::Due(ids.to_vec(), None),
        ));
        all
    }
    pub(super) fn set_due(&mut self, ids: Vec<String>, to: Option<NaiveDate>) {
        let due = to.map(|d| self.due_on(d));
        let verb = due
            .as_ref()
            .map_or(t!("lists.has_no_due_date").into(), |d| {
                t!("lists.is_due", label = worded(&d.label))
            });
        let note = due
            .as_ref()
            .map_or(t!("lists.removed_the_due_date").into(), |d| {
                t!("lists.set_the_due_date_to", label = worded(&d.label))
            });
        let day = due.as_ref().map(|d| d.day);
        let done = self.set(
            &ids,
            verb,
            |i| i.due.as_ref().map(|d| d.day) == day,
            |_, _| note.clone(),
            |i| i.due.clone_from(&due),
        );
        for id in done {
            let r = self.remote(&id);
            self.send(
                "issue.update",
                r,
                json!({"patch": {"due_on": to.map(|d| d.to_string())}}),
            );
        }
    }
}
