//! Properties of an issue: status, labels, dates, sub-issues, relations, private.
//!
//! One small window serves them all. A [`Sheet`] says what it asks and for which issues, and
//! [`State::choices`] reads its rows from the workspace on every draw, so a tick shows at once and
//! nothing in it can be out of date.
use super::*;
use crate::actions::{On, Row};
use chrono::{Datelike, Days, NaiveDate};
use rune::{Key, KeyEvent};
use zack_proto::when;

/// A question the window can ask.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// Everything the issue does not have yet.
    More,
    Status,
    Priority,
    Who,
    Project,
    Due,
    Labels,
    /// `id` of the label.
    Rename(String),
    Milestone,
    Cycle,
    Private,
    Parent,
    BlockedBy,
    Blocks,
    Duplicate,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Blocks,
    Duplicate,
}

/// Every action of this part. `Act::Props` carries it.
#[derive(Clone, Debug)]
pub enum Do {
    Open(Kind, Vec<String>),
    /// The row of the open window with this `id`.
    Run(String),
    Status(Vec<String>, Stored),
    Unassign(Vec<String>),
    Due(Vec<String>, Option<NaiveDate>),
    /// Gives the label to all, or takes it away when all have it.
    Label(Vec<String>, String),
    NewLabel(Vec<String>, String),
    Rename(String, String),
    /// Empty takes it away, here and in the next two.
    Milestone(Vec<String>, String),
    Cycle(Vec<String>, String),
    Parent(Vec<String>, String),
    Private(Vec<String>, bool),
    Keep(Vec<String>),
    /// `from` blocks `to`, or is a duplicate of it.
    Relate {
        link: Link,
        from: Vec<String>,
        to: Vec<String>,
        remove: bool,
    },
    /// Shows the line for a new sub-issue.
    Adding(String),
    /// Creates what stands in it.
    AddSub(String),
}

/// What this part remembers while the window is open.
#[derive(Clone, Debug, Default)]
pub struct Local {
    /// Text of the field in the window.
    pub find: TextEdit,
    /// Where the window hangs, read once. What it changes may move the thing it was opened from,
    /// and a list to tick must not move with it.
    pub at: Option<[f32; 4]>,
    /// Where the open window itself was put. One with a field stays there.
    pub top: Option<[f32; 2]>,
    pub sub: TextEdit,
    /// The issue whose line for a new sub-issue is open.
    pub adding: Option<String>,
}

/// The open window.
#[derive(Clone, Debug)]
pub struct Sheet {
    pub kind: Kind,
    pub ids: Vec<String>,
    /// `id` of the chosen row. None means the one that holds, or the first.
    pub sel: Option<String>,
    /// Key of the element it was opened from.
    pub anchor: String,
}
impl Sheet {
    /// The text field it starts in.
    pub fn field(&self) -> Option<&'static str> {
        match self.kind {
            Kind::Labels => Some("props-labels"),
            Kind::Rename(_) => Some("props-rename"),
            Kind::Due => Some("props-due"),
            Kind::Parent | Kind::BlockedBy | Kind::Blocks | Kind::Duplicate => Some("props-issue"),
            _ => None,
        }
    }
    pub fn title(&self) -> &'static str {
        match self.kind {
            Kind::More => "Add",
            Kind::Status => "Status",
            Kind::Priority => "Priority",
            Kind::Who => "Assign to",
            Kind::Project => "Project",
            Kind::Due => "Due date",
            Kind::Labels => "Labels",
            Kind::Rename(_) => "Rename label",
            Kind::Milestone => "Milestone",
            Kind::Cycle => "Cycle",
            Kind::Private => "Only you can see this",
            Kind::Parent => "Make sub-issue of",
            Kind::BlockedBy => "Blocked by",
            Kind::Blocks => "Blocks",
            Kind::Duplicate => "Duplicate of",
        }
    }
    /// Stands in the empty field.
    pub fn hint(&self) -> &'static str {
        match self.kind {
            Kind::Due => "Friday, 9 Jan, in 3 days",
            Kind::Labels => "Find or create a label",
            _ => self.title(),
        }
    }
}

/// Leading mark of a choice.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    None,
    Icon(&'static str),
    Status(Stored),
    Prio(u8),
    Badge(String),
    Bead(Bead),
    Issue(String),
    Tick,
}
/// How many of the issues have it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Has {
    None,
    Some,
    All,
}
#[derive(Clone, Debug)]
pub struct Choice {
    pub id: String,
    pub mark: Mark,
    pub text: String,
    /// Gray, on the right: a date, or why it cannot be chosen.
    pub note: String,
    pub has: Has,
    pub off: bool,
    /// A line above.
    pub line: bool,
    pub act: Act,
}
impl From<Do> for Act {
    fn from(act: Do) -> Self {
        Act::Props(act)
    }
}
impl Choice {
    fn new(
        id: impl Into<String>,
        mark: Mark,
        text: impl Into<String>,
        act: impl Into<Act>,
    ) -> Self {
        Self {
            id: id.into(),
            mark,
            text: text.into(),
            note: String::new(),
            has: Has::None,
            off: false,
            line: false,
            act: act.into(),
        }
    }
    fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }
    fn on(mut self, on: bool) -> Self {
        if on {
            self.has = Has::All;
        }
        self
    }
    /// There, but not to be chosen, and it says why.
    fn off(mut self, why: impl Into<String>) -> Self {
        self.note = why.into();
        self.off = true;
        self
    }
    fn line(mut self) -> Self {
        self.line = true;
        self
    }
}

/// The statuses a person chooses from.
const CHOICES: [Stored; 6] = [
    Stored::InProgress,
    Stored::Todo,
    Stored::InReview,
    Stored::Backlog,
    Stored::Done,
    Stored::Canceled,
];
/// The word for a stored status. Nobody needs to know that new work arrives in triage.
pub fn word(s: Stored) -> &'static str {
    match s {
        Stored::Triage | Stored::Backlog => "Backlog",
        Stored::Todo => "Todo",
        Stored::InProgress => "Working",
        Stored::InReview => "In review",
        Stored::Done => "Done",
        Stored::Canceled => "Canceled",
    }
}
/// New work arrives in triage, which is backlog to everybody who looks at it.
fn same(a: Stored, b: Stored) -> bool {
    let shown = |s| {
        if s == Stored::Triage {
            Stored::Backlog
        } else {
            s
        }
    };
    shown(a) == shown(b)
}
fn closed(s: Stored) -> bool {
    matches!(s, Stored::Done | Stored::Canceled)
}
/// Backlog that nobody confirms is canceled after this many days, and says so this long before.
const KEEP: u64 = 7;
const WARN: i32 = 3;
/// More issues than this do not help anybody to choose. Typing finds the rest.
const SHOWN: usize = 50;

/// "Z-12", or "3 issues".
pub fn what(ids: &[String]) -> String {
    match ids {
        [one] => one.clone(),
        many => format!("{} issues", many.len()),
    }
}
/// The verb for one or for several.
fn verb<'a>(ids: &[String], one: &'a str, many: &'a str) -> &'a str {
    if ids.len() == 1 { one } else { many }
}
fn holds(n: usize, all: usize) -> Has {
    match n {
        0 => Has::None,
        n if n == all => Has::All,
        _ => Has::Some,
    }
}

/// The keys of the open window. True means the key is used up.
pub fn key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(Overlay::Props(x)) = s.ov.clone() else {
        return false;
    };
    let typing = x.field().is_some();
    let list = s.choices(&x);
    let mut go = |s: &mut State, id: &str| {
        s.pointer = false;
        tx.instant();
        s.run(Act::Props(Do::Run(id.into())), tx);
        true
    };
    match &e.key {
        Key::Down | Key::Up => {
            let open: Vec<&Choice> = list.iter().filter(|c| !c.off).collect();
            let n = open.len();
            if n > 0 {
                let now = s.chosen(&x, &list);
                let at = open.iter().position(|c| Some(&c.id) == now.as_ref());
                let step = if e.key == Key::Down { 1 } else { n - 1 };
                let to = at.map_or(0, |at| (at + step) % n);
                let id = open[to].id.clone();
                tx.instant();
                tx.scroll_into_view(format!("choice-{id}"));
                s.ov = Some(Overlay::Props(Sheet { sel: Some(id), ..x }));
            }
            true
        }
        Key::Enter => match s.chosen(&x, &list) {
            Some(id) => go(s, &id),
            None => true,
        },
        // The same as a right-click on the label.
        Key::Function(2) | Key::ContextMenu if x.kind == Kind::Labels => {
            if let Some(label) = s.chosen(&x, &list)
                && s.db.labels.iter().any(|l| l.id == label)
            {
                s.pointer = false;
                tx.instant();
                s.run(Act::Props(Do::Open(Kind::Rename(label), x.ids)), tx);
            }
            true
        }
        Key::Text(t) if !typing => {
            let n = t.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
            if let Some(c) = n.filter(|n| *n < 9).and_then(|n| list.get(n)) {
                return go(s, &c.id);
            }
            true
        }
        Key::Tab => true,
        _ => !typing,
    }
}

/// The rows for right-click, Cmd K and keys.
pub fn rows(s: &State, on: &On) -> Vec<Row> {
    let On::Issues(ids) = on else { return vec![] };
    let list = s.settable(ids);
    if list.is_empty() {
        return vec![];
    }
    let ids: Vec<String> = list.iter().map(|i| i.id.clone()).collect();
    let row = |id, name: &str, words, group, act| Row {
        id,
        name: name.into(),
        words,
        keys: None,
        group,
        danger: false,
        act: Act::Props(act),
        more: vec![],
    };
    let ask = |kind| Do::Open(kind, ids.clone());
    let mut out = vec![
        Row {
            keys: Some("s"),
            more: s
                .statuses(&ids)
                .into_iter()
                .filter(|(_, why)| why.is_none())
                .map(|(to, _)| {
                    let id = match to {
                        Stored::InProgress => "issue.status.working",
                        Stored::Todo => "issue.status.todo",
                        Stored::InReview => "issue.status.review",
                        Stored::Backlog | Stored::Triage => "issue.status.backlog",
                        Stored::Done => "issue.status.done",
                        Stored::Canceled => "issue.status.canceled",
                    };
                    let words: &[&str] = match to {
                        Stored::InProgress => &["start", "in progress", "in arbeit"],
                        Stored::InReview => &["review", "prüfen"],
                        Stored::Done => &["close", "finish", "erledigt", "fertig"],
                        Stored::Canceled => &["cancel", "abbrechen"],
                        _ => &[],
                    };
                    row(id, word(to), words, 1, Do::Status(ids.clone(), to))
                })
                .collect(),
            ..row("issue.status", "Status", &["state"], 1, ask(Kind::Status))
        },
        Row {
            keys: Some("l"),
            ..row("issue.labels", "Labels…", &["tag"], 1, ask(Kind::Labels))
        },
        Row {
            keys: Some("d"),
            ..row(
                "issue.due",
                "Due date…",
                &["deadline", "fällig", "datum", "termin"],
                1,
                ask(Kind::Due),
            )
        },
    ];
    if !s.milestones(&ids).is_empty() {
        let act = ask(Kind::Milestone);
        out.push(row(
            "issue.milestone",
            "Milestone…",
            &["meilenstein"],
            1,
            act,
        ));
    }
    if !s.cycles(&ids).is_empty() {
        out.push(row(
            "issue.cycle",
            "Cycle…",
            &["sprint", "zyklus"],
            1,
            ask(Kind::Cycle),
        ));
    }
    if s.expiring(&ids) {
        let act = Do::Keep(ids.clone());
        out.push(row(
            "issue.keep",
            "Keep 7 days",
            &["renew", "behalten"],
            1,
            act,
        ));
    }
    if list.iter().all(|i| s.owns(i)) {
        let all = list.iter().all(|i| i.private);
        out.push(row(
            "issue.private",
            if all {
                "Share with everyone"
            } else {
                "Make private"
            },
            &["private", "privat", "visible", "sichtbar"],
            1,
            Do::Private(ids.clone(), !all),
        ));
    }
    if let [id] = &ids[..] {
        let act = Do::Adding(id.clone());
        out.push(row(
            "issue.sub",
            "Add sub-issue",
            &["child", "unteraufgabe"],
            2,
            act,
        ));
    }
    if s.may_link(&ids, &Kind::Parent).next().is_some() {
        out.push(row(
            "issue.parent",
            "Make sub-issue of…",
            &["parent"],
            2,
            ask(Kind::Parent),
        ));
    }
    if list.iter().all(|i| !i.parent.is_empty()) {
        out.push(row(
            "issue.unparent",
            "Remove from parent",
            &[],
            2,
            Do::Parent(ids.clone(), String::new()),
        ));
    }
    for (id, name, words, kind) in [
        (
            "issue.blocked_by",
            "Blocked by…",
            &["waits for", "blockiert"][..],
            Kind::BlockedBy,
        ),
        ("issue.blocks", "Blocks…", &["blockiert"][..], Kind::Blocks),
        (
            "issue.duplicate",
            "Duplicate of…",
            &["same", "doppelt"][..],
            Kind::Duplicate,
        ),
    ] {
        if s.may_link(&ids, &kind).next().is_some() {
            out.push(row(id, name, words, 2, ask(kind)));
        }
    }
    out
}

impl State {
    // ── Reading ────────────────────────────────────────────────────────────

    /// The issues of `ids` that have properties. A draft waits for a yes or a no first.
    fn settable(&self, ids: &[String]) -> Vec<&Issue> {
        ids.iter()
            .filter_map(|i| self.db.issue(i))
            .filter(|i| !i.draft)
            .collect()
    }
    pub(crate) fn day_now(&self) -> NaiveDate {
        match self.live {
            Some(_) => chrono::Local::now().date_naive(),
            // The day the sample data was written for.
            None => NaiveDate::from_ymd_opt(2026, 12, 27).unwrap_or_default(),
        }
    }
    fn due_on(&self, day: NaiveDate) -> Due {
        Due {
            label: day.format("%b %-d").to_string(),
            day: self.db.timeline.today + (day - self.day_now()).num_days() as i32,
        }
    }
    /// Days until it is canceled, once that is worth a word.
    pub fn runs_out(&self, i: &Issue) -> Option<i32> {
        let left = i.expires.as_ref()?.day - self.db.timeline.today;
        (i.stored == Stored::Backlog && !i.draft && left <= WARN).then_some(left.max(0))
    }
    /// Only whoever made it, or somebody it is assigned to, keeps it alive.
    pub fn keeps_alive(&self, i: &Issue) -> bool {
        self.db.is_mine(&i.creator) || self.db.is_mine(&i.who)
    }
    fn expiring(&self, ids: &[String]) -> bool {
        self.settable(ids)
            .iter()
            .any(|i| self.runs_out(i).is_some() && self.keeps_alive(i))
    }
    pub fn overdue(&self, i: &Issue) -> bool {
        i.st != St::Done
            && i.due
                .as_ref()
                .is_some_and(|d| d.day < self.db.timeline.today)
    }
    /// Who may say who else sees it. One that was made a moment ago is yours.
    pub fn owns(&self, i: &Issue) -> bool {
        i.creator.is_empty() || self.db.is_mine(&i.creator)
    }
    /// Why these issues cannot become private, or be shared.
    fn not_private(&self, ids: &[String], private: bool) -> Option<String> {
        self.settable(ids).into_iter().find_map(|i| {
            let shared = |x: &String| self.db.issue(x).is_some_and(|i| !i.private);
            if private && !i.who.is_empty() && !self.db.is_mine(&i.who) {
                Some("Assign it to yourself or your agent first".into())
            } else if private && i.subs.iter().any(|x| shared(x) && !ids.contains(x)) {
                Some("Make its sub-issues private first".into())
            } else if !private
                && !i.parent.is_empty()
                && !shared(&i.parent)
                && !ids.contains(&i.parent)
            {
                Some(format!("Share {} first", i.parent))
            } else {
                None
            }
        })
    }
    /// The one project of all these issues.
    fn common(&self, ids: &[String]) -> Option<&str> {
        let list = self.settable(ids);
        let first = &list.first()?.project;
        list.iter()
            .all(|i| i.project == *first)
            .then_some(first.as_str())
    }
    fn milestones(&self, ids: &[String]) -> Vec<&Milestone> {
        self.common(ids)
            .and_then(|p| self.db.project(p))
            .map(|p| p.ms.iter().chain(&p.undated).collect())
            .unwrap_or_default()
    }
    /// The running cycle and those ahead. A past one only while an issue still stands in it.
    fn cycles(&self, ids: &[String]) -> Vec<&Cycle> {
        let project = self.common(ids);
        let list = self.settable(ids);
        let today = self.db.timeline.today;
        self.db
            .cycles
            .iter()
            .filter(|c| c.project.is_empty() || Some(c.project.as_str()) == project)
            .filter(|c| c.to >= today || list.iter().any(|i| i.cycle == c.id))
            .collect()
    }
    /// Every status with the reason why it cannot be chosen.
    fn statuses(&self, ids: &[String]) -> Vec<(Stored, Option<String>)> {
        let list = self.settable(ids);
        CHOICES
            .into_iter()
            .map(|to| {
                let held = to == Stored::InProgress
                    && list.iter().all(|i| !self.db.blockers(&i.id).is_empty());
                let why = held.then(|| match &list[..] {
                    [i] => self.blocked_by(&i.id),
                    _ => "All blocked".into(),
                });
                (to, why)
            })
            .collect()
    }
    fn blocked_by(&self, id: &str) -> String {
        let by = self.db.blockers(id);
        let more = by.len().saturating_sub(1);
        let first = by.first().map_or("", |i| i.id.as_str());
        match more {
            0 => format!("Blocked by {first}"),
            n => format!("Blocked by {first} and {n} more"),
        }
    }
    /// Everything that hangs below `id`, itself included. `next` names the step down.
    fn below(&self, id: &str, next: impl Fn(&Issue) -> Vec<String>) -> HashSet<String> {
        let mut seen = HashSet::new();
        let mut open = vec![id.to_string()];
        while let Some(id) = open.pop() {
            if let Some(i) = self.db.issue(&id)
                && seen.insert(id)
            {
                open.extend(next(i));
            }
        }
        seen
    }
    /// How many issues stand above this one.
    fn depth(&self, id: &str) -> usize {
        let up = |i: &Issue| vec![i.parent.clone()];
        self.below(id, up).len()
    }
    /// The issues one of these can point to. What would close a circle is not offered, and neither
    /// is what the server refuses.
    fn may_link(&self, ids: &[String], kind: &Kind) -> Box<dyn Iterator<Item = &Issue> + '_> {
        let list = self.settable(ids);
        let mut no: HashSet<String> = ids.iter().cloned().collect();
        let (mut project, mut private) = (None, false);
        for i in &list {
            match kind {
                Kind::Parent => {
                    no.extend(self.below(&i.id, |i| i.subs.clone()));
                    no.insert(i.parent.clone());
                }
                Kind::BlockedBy => {
                    no.extend(self.below(&i.id, |i| i.blocks.clone()));
                    no.extend(self.db.blockers(&i.id).iter().map(|b| b.id.clone()));
                }
                Kind::Blocks => {
                    no.extend(self.below(&i.id, |i| {
                        let up = self.db.issues.iter().filter(|b| b.blocks.contains(&i.id));
                        up.map(|b| b.id.clone()).collect()
                    }));
                    no.extend(i.blocks.iter().cloned());
                }
                _ => no.extend(self.below(&i.id, |i| {
                    let same = self.db.issues.iter().filter(|b| b.duplicate == i.id);
                    same.map(|b| b.id.clone()).collect()
                })),
            }
        }
        if *kind == Kind::Parent {
            match self.common(ids) {
                Some(p) => project = Some(p.to_string()),
                None => return Box::new(std::iter::empty()),
            }
            // Under a private issue everything is private.
            private = list.iter().any(|i| !i.private);
        }
        if *kind == Kind::Duplicate && list.iter().any(|i| !i.duplicate.is_empty()) {
            return Box::new(std::iter::empty());
        }
        let any = *kind == Kind::Duplicate;
        Box::new(self.db.issues.iter().filter(move |i| {
            !i.draft
                && (any || i.st != St::Done)
                && project.as_ref().is_none_or(|p| i.project == *p)
                && !(private && i.private)
                && !no.contains(&i.id)
        }))
    }

    /// The rows of the window.
    pub fn choices(&self, x: &Sheet) -> Vec<Choice> {
        let ids = &x.ids;
        let list = self.settable(ids);
        let find = self.props.find.text.trim();
        let low = find.to_lowercase();
        let count =
            |f: &dyn Fn(&Issue) -> bool| holds(list.iter().filter(|i| f(i)).count(), list.len());
        let all = |f: &dyn Fn(&Issue) -> bool| count(f) == Has::All;
        if list.is_empty() {
            return vec![];
        }
        match &x.kind {
            Kind::More => self.unset(ids, &list),
            Kind::Status => self
                .statuses(ids)
                .into_iter()
                .map(|(to, why)| {
                    let act = Do::Status(ids.clone(), to);
                    let mut c = Choice::new(to.wire(), Mark::Status(to), word(to), act)
                        .on(all(&|i| same(i.stored, to)));
                    c.line = to == Stored::Canceled;
                    match why {
                        Some(why) => c.off(why),
                        None => c,
                    }
                })
                .collect(),
            Kind::Priority => (0..5u8)
                .rev()
                .map(|p| {
                    let act = Act::Priority(ids.clone(), p);
                    Choice::new(p.to_string(), Mark::Prio(p), PRIORITY[p as usize], act)
                        .on(all(&|i| i.prio == p))
                })
                .collect(),
            Kind::Who => {
                let private = list.iter().any(|i| i.private);
                let people = self
                    .db
                    .who
                    .iter()
                    .filter(|w| w.human || self.db.agent(&w.id).is_some());
                let mut out: Vec<Choice> = people
                    .map(|w| {
                        let act = Act::Assign(ids.clone(), w.id.clone());
                        let c = Choice::new(&w.id, Mark::Badge(w.id.clone()), &w.name, act)
                            .on(all(&|i| i.who == w.id));
                        if private && !self.db.is_mine(&w.id) {
                            c.off("Issue is private")
                        } else {
                            c
                        }
                    })
                    .collect();
                if list.iter().any(|i| !i.who.is_empty()) {
                    let act = Do::Unassign(ids.clone());
                    out.push(Choice::new("", Mark::Badge(String::new()), "Nobody", act).line());
                }
                out
            }
            Kind::Project => {
                let mut out: Vec<Choice> = self
                    .db
                    .active()
                    .map(|p| {
                        let act = Act::Move(ids.clone(), p.id.clone());
                        Choice::new(&p.id, Mark::Bead(p.bead), &p.name, act)
                            .on(all(&|i| i.project == p.id))
                    })
                    .collect();
                if list.iter().any(|i| !i.project.is_empty()) {
                    let act = Act::Move(ids.clone(), String::new());
                    out.push(Choice::new("", Mark::None, "No project", act).line());
                }
                out
            }
            Kind::Due => self.days(ids, &list, find),
            Kind::Labels => {
                let mut out: Vec<Choice> = self
                    .db
                    .labels
                    .iter()
                    .filter(|l| l.name.to_lowercase().contains(&low))
                    .map(|l| Choice {
                        has: count(&|i| i.labels.contains(&l.name)),
                        ..Choice::new(
                            &l.id,
                            Mark::Tick,
                            &l.name,
                            Do::Label(ids.clone(), l.name.clone()),
                        )
                    })
                    .collect();
                if !find.is_empty() && !self.taken(find, "") {
                    let act = Do::NewLabel(ids.clone(), find.into());
                    let text = format!("New label “{find}”");
                    out.push(Choice::new("new", Mark::Icon("plus"), text, act));
                }
                out
            }
            Kind::Rename(id) => {
                let old = self.db.labels.iter().find(|l| l.id == *id);
                if find.is_empty() || old.is_none_or(|l| l.name == find) {
                    return vec![];
                }
                let act = Do::Rename(id.clone(), find.into());
                let c = Choice::new(
                    "rename",
                    Mark::Icon("tag"),
                    format!("Rename to “{find}”"),
                    act,
                );
                vec![if self.taken(find, id) {
                    c.off("Exists already")
                } else {
                    c
                }]
            }
            Kind::Milestone => {
                let mut out: Vec<Choice> = self
                    .milestones(ids)
                    .into_iter()
                    .map(|m| {
                        let act = Do::Milestone(ids.clone(), m.id.clone());
                        Choice::new(&m.id, Mark::Icon("milestone"), &m.name, act)
                            .note(&m.date)
                            .on(all(&|i| i.milestone == m.id))
                    })
                    .collect();
                if list.iter().any(|i| !i.milestone.is_empty()) {
                    let act = Do::Milestone(ids.clone(), String::new());
                    out.push(Choice::new("", Mark::None, "No milestone", act).line());
                }
                out
            }
            Kind::Cycle => {
                let mut out: Vec<Choice> = self
                    .cycles(ids)
                    .into_iter()
                    .map(|c| {
                        let act = Do::Cycle(ids.clone(), c.id.clone());
                        Choice::new(&c.id, Mark::Icon("cycle"), &c.name, act)
                            .note(&c.dates)
                            .on(all(&|i| i.cycle == c.id))
                    })
                    .collect();
                if list.iter().any(|i| !i.cycle.is_empty()) {
                    let act = Do::Cycle(ids.clone(), String::new());
                    out.push(Choice::new("", Mark::None, "No cycle", act).line());
                }
                out
            }
            Kind::Private => {
                let act = Do::Private(ids.clone(), false);
                let c = Choice::new("share", Mark::Icon("users"), "Share with everyone", act);
                vec![match self.not_private(ids, false) {
                    Some(why) => c.off(why),
                    None => c,
                }]
            }
            kind => {
                let act = |to: &Issue| {
                    let (from, to) = (ids.clone(), vec![to.id.clone()]);
                    match kind {
                        Kind::Parent => Do::Parent(from, to[0].clone()),
                        Kind::BlockedBy => Do::Relate {
                            link: Link::Blocks,
                            from: to,
                            to: from,
                            remove: false,
                        },
                        _ => Do::Relate {
                            link: if *kind == Kind::Blocks {
                                Link::Blocks
                            } else {
                                Link::Duplicate
                            },
                            from,
                            to,
                            remove: false,
                        },
                    }
                };
                let number = low.trim_start_matches("z-");
                let mut hits: Vec<&Issue> = self
                    .may_link(ids, kind)
                    .filter(|i| {
                        let id = i.id.to_lowercase();
                        low.is_empty()
                            || id.trim_start_matches("z-") == number
                            || i.title.to_lowercase().contains(&low)
                    })
                    .collect();
                // The number somebody typed out comes first.
                hits.sort_by_key(|i| i.id.to_lowercase().trim_start_matches("z-") != number);
                hits.into_iter()
                    .take(SHOWN)
                    .map(|i| {
                        let mark = Mark::Issue(i.id.clone());
                        Choice::new(&i.id, mark, &i.title, act(i))
                    })
                    .collect()
            }
        }
    }
    fn taken(&self, name: &str, but: &str) -> bool {
        let name = name.to_lowercase();
        let mut all = self.db.labels.iter().filter(|l| l.id != but);
        all.any(|l| l.name.to_lowercase() == name)
    }
    fn days(&self, ids: &[String], list: &[&Issue], find: &str) -> Vec<Choice> {
        let today = self.day_now();
        let day = |id: &str, text: &str, day: NaiveDate| {
            let act = Do::Due(ids.to_vec(), Some(day));
            let far = day.year() != today.year();
            let note = day.format(if far { "%a, %b %-d, %Y" } else { "%a, %b %-d" });
            let due = self.due_on(day);
            Choice::new(id, Mark::Icon("calendar"), text, act)
                .note(note.to_string())
                .on(list
                    .iter()
                    .all(|i| i.due.as_ref().is_some_and(|d| d.day == due.day)))
        };
        if !find.is_empty() {
            let Some(found) = when::find(find, today) else {
                return vec![];
            };
            let mut c = day("typed", "", found.day);
            c.text = std::mem::take(&mut c.note);
            return vec![c];
        }
        let monday = 7 - u64::from(today.weekday().num_days_from_monday());
        let mut out = vec![
            day("today", "Today", today),
            day("tomorrow", "Tomorrow", today + Days::new(1)),
        ];
        // On a Sunday that is tomorrow.
        if monday > 1 {
            out.push(day("week", "Next week", today + Days::new(monday)));
        }
        if list.iter().any(|i| i.due.is_some()) {
            let act = Do::Due(ids.to_vec(), None);
            out.push(Choice::new("none", Mark::None, "No date", act).line());
        }
        out
    }
    /// What the `+` offers: everything that is not set and can be.
    fn unset(&self, ids: &[String], list: &[&Issue]) -> Vec<Choice> {
        let none = |f: &dyn Fn(&Issue) -> bool| list.iter().all(|i| f(i));
        let ask = |id: &str, icon: &'static str, text: &str, kind: Kind| {
            Choice::new(id, Mark::Icon(icon), text, Do::Open(kind, ids.to_vec()))
        };
        let mut out = vec![];
        if none(&|i| i.prio == 0) {
            out.push(ask("priority", "signal", "Priority", Kind::Priority));
        }
        if none(&|i| i.who.is_empty()) {
            out.push(ask("who", "user", "Assign to", Kind::Who));
        }
        if none(&|i| i.project.is_empty()) && self.db.active().next().is_some() {
            out.push(ask("project", "project", "Project", Kind::Project));
        }
        if none(&|i| i.due.is_none()) {
            out.push(ask("due", "calendar", "Due date", Kind::Due));
        }
        if none(&|i| i.labels.is_empty()) {
            out.push(ask("labels", "tag", "Labels", Kind::Labels));
        }
        if none(&|i| i.milestone.is_empty()) && !self.milestones(ids).is_empty() {
            out.push(ask("milestone", "milestone", "Milestone", Kind::Milestone));
        }
        if none(&|i| i.cycle.is_empty()) && !self.cycles(ids).is_empty() {
            out.push(ask("cycle", "cycle", "Cycle", Kind::Cycle));
        }
        if none(&|i| !i.private && self.owns(i)) {
            let act = Do::Private(ids.to_vec(), true);
            let c = Choice::new("private", Mark::Icon("lock"), "Private", act);
            out.push(match self.not_private(ids, true) {
                Some(why) => c.off(why),
                None => c.note("Only you can see this"),
            });
        }
        let at = out.len();
        if let [id] = ids {
            let act = Do::Adding(id.clone());
            out.push(Choice::new("sub", Mark::Icon("sub"), "Sub-issue", act));
        }
        for (id, icon, text, kind) in [
            ("parent", "sub", "Make sub-issue of", Kind::Parent),
            ("blocked_by", "block", "Blocked by", Kind::BlockedBy),
            ("blocks", "right", "Blocks", Kind::Blocks),
            ("duplicate", "copy", "Duplicate of", Kind::Duplicate),
        ] {
            if self.may_link(ids, &kind).next().is_some() {
                out.push(ask(id, icon, text, kind));
            }
        }
        if at > 0
            && let Some(c) = out.get_mut(at)
        {
            c.line = true;
        }
        out
    }
    /// The row Enter runs.
    pub fn chosen(&self, x: &Sheet, list: &[Choice]) -> Option<String> {
        let mut open = list.iter().filter(|c| !c.off);
        let picked = |c: &&Choice| Some(&c.id) == x.sel.as_ref();
        open.clone()
            .find(picked)
            .or_else(|| {
                // In a list to tick the first one is as good as any.
                let one = |c: &&Choice| c.has == Has::All && x.kind != Kind::Labels;
                open.clone().find(one)
            })
            .or_else(|| open.next())
            .map(|c| c.id.clone())
    }

    // ── Writing ────────────────────────────────────────────────────────────

    pub(super) fn props(&mut self, act: Do) {
        match act {
            Do::Open(kind, ids) => self.open_sheet(kind, ids),
            Do::Run(id) => self.run_choice(&id),
            Do::Status(ids, to) => self.write_status(ids, to),
            Do::Unassign(ids) => {
                let ids = self.those(ids, |i| !i.who.is_empty());
                let (verb, note) = ("assigned to nobody", "removed the assignee");
                let patch = |_: &Issue| json!({"assignee": null});
                self.patch_each(&ids, verb, note, patch, |i| i.who.clear());
            }
            Do::Due(ids, day) => self.set_due(ids, day),
            Do::Label(ids, name) => self.set_label(ids, &name),
            Do::NewLabel(ids, name) => self.new_label(ids, name),
            Do::Rename(id, name) => self.rename_label(&id, name),
            Do::Milestone(ids, to) => {
                let ids = self.those(ids, |i| i.milestone != to);
                let name = self.milestones(&ids).into_iter().find(|m| m.id == to);
                let name = name.map(|m| m.name.clone());
                self.put(&ids, "milestone", &to, name, |i| {
                    i.milestone.clone_from(&to)
                });
            }
            Do::Cycle(ids, to) => {
                let ids = self.those(ids, |i| i.cycle != to);
                let name = self.db.cycles.iter().find(|c| c.id == to);
                let name = name.map(|c| c.name.clone());
                self.put(&ids, "cycle", &to, name, |i| i.cycle.clone_from(&to));
                // The page of the running cycle reads this set.
                let running = self.db.cycle.as_ref().map(|c| c.id.clone());
                for id in ids {
                    if Some(&to) == running.as_ref() {
                        self.db.in_cycle.insert(id);
                    } else {
                        self.db.in_cycle.remove(&id);
                    }
                }
            }
            Do::Parent(ids, to) => self.set_parent(ids, &to),
            Do::Private(ids, private) => self.set_private(ids, private),
            Do::Keep(ids) => {
                let ids = self.those(ids, |i| self.runs_out(i).is_some() && self.keeps_alive(i));
                if ids.is_empty() {
                    return;
                }
                let until = self.due_on(self.day_now() + Days::new(KEEP));
                let patch = |_: &Issue| json!({"renew_backlog": true});
                self.patch_each(&ids, "kept for 7 days", "kept it for 7 days", patch, |i| {
                    i.expires = Some(until.clone());
                });
            }
            Do::Relate {
                link,
                from,
                to,
                remove,
            } => self.relate(link, from, to, remove),
            Do::Adding(id) => {
                if self.open.as_ref() != Some(&id) {
                    self.apply(Act::Open(id.clone()));
                }
                if self.props.adding.as_ref() != Some(&id) {
                    self.props.sub.clear();
                }
                self.props.adding = Some(id);
                self.focus = Some("sub-title");
            }
            Do::AddSub(id) => self.add_sub(&id),
        }
    }
    /// The issues a change is about: no drafts, and none that has it already.
    fn those(&self, ids: Vec<String>, f: impl Fn(&Issue) -> bool) -> Vec<String> {
        let mut ids = ids;
        ids.retain(|x| self.db.issue(x).is_some_and(|i| !i.draft && f(i)));
        ids
    }

    /// Status, priority, person and project open here too, from wherever they are asked for.
    pub(super) fn props_menu(&mut self, p: Prop, ids: &[String], _anchor: &str) -> bool {
        let kind = match p {
            Prop::Status => Kind::Status,
            Prop::Priority => Kind::Priority,
            Prop::Who => Kind::Who,
            Prop::Project => Kind::Project,
            _ => return false,
        };
        self.open_sheet(kind, ids.to_vec());
        true
    }
    fn open_sheet(&mut self, kind: Kind, ids: Vec<String>) {
        let ids = self.those(ids, |_| true);
        if ids.is_empty() {
            return self.say("Approve the draft first", ToastAct::None);
        }
        // One window follows the other in the same place.
        let anchor = match &self.ov {
            Some(Overlay::Props(x)) => x.anchor.clone(),
            _ => {
                self.props.at = None;
                self.anchor(&kind, &ids)
            }
        };
        self.props.top = None;
        self.props.find = TextEdit::new(match &kind {
            Kind::Rename(id) => {
                let label = self.db.labels.iter().find(|l| l.id == *id);
                label.map(|l| l.name.clone()).unwrap_or_default()
            }
            _ => String::new(),
        });
        self.ov = Some(Overlay::Props(Sheet {
            kind,
            ids,
            sel: None,
            anchor,
        }));
    }
    /// The element the window belongs to: the chip of the value, the `+` when there is none, the
    /// bar of a selection, or the row in the list.
    fn anchor(&self, kind: &Kind, ids: &[String]) -> String {
        let one = match ids {
            [id] => self.db.issue(id),
            _ => None,
        };
        let inside = one.filter(|i| self.open.as_ref() == Some(&i.id));
        if let Some(i) = inside {
            let chip = match kind {
                Kind::Status => Some("prop-Status"),
                Kind::Priority if i.prio > 0 => Some("prop-Priority"),
                Kind::Who if !i.who.is_empty() => Some("prop-Who"),
                Kind::Project if !i.project.is_empty() => Some("prop-Project"),
                Kind::Due if i.due.is_some() => Some("prop-Due"),
                Kind::Labels if !i.labels.is_empty() => Some("prop-Labels"),
                Kind::Milestone if !i.milestone.is_empty() => Some("prop-Milestone"),
                Kind::Cycle if !i.cycle.is_empty() => Some("prop-Cycle"),
                Kind::Private if i.private => Some("prop-Private"),
                _ => None,
            };
            return chip.unwrap_or("prop-more").into();
        }
        if !self.sel.is_empty() {
            return match kind {
                Kind::Status => "bulk-Status",
                Kind::Priority => "bulk-Priority",
                Kind::Who => "bulk-Who",
                Kind::Project => "bulk-Project",
                _ => "capsule",
            }
            .into();
        }
        format!("row-{}", ids[0])
    }

    fn run_choice(&mut self, id: &str) {
        let Some(Overlay::Props(x)) = self.ov.clone() else {
            return;
        };
        let list = self.choices(&x);
        let Some(c) = list.into_iter().find(|c| c.id == id && !c.off) else {
            return;
        };
        match &c.act {
            // The next window takes the place of this one.
            Act::Props(Do::Open(..)) => {}
            Act::Props(Do::Label(..)) => {
                // A press took the focus out of the field, and typing goes on filtering.
                self.focus = x.field();
                self.ov = Some(Overlay::Props(Sheet {
                    sel: Some(c.id),
                    ..x
                }));
            }
            Act::Props(Do::NewLabel(..) | Do::Rename(..)) => self.focus = Some("props-labels"),
            _ => self.ov = None,
        }
        self.apply(c.act);
    }

    pub(super) fn write_status(&mut self, ids: Vec<String>, to: Stored) {
        if ids.iter().all(|i| self.db.issue(i).is_none_or(|i| i.draft)) {
            return self.say("Approve the draft first", ToastAct::None);
        }
        let ids = self.those(ids, |i| !same(i.stored, to));
        let (held, ids): (Vec<String>, Vec<String>) = ids
            .into_iter()
            .partition(|i| to == Stored::InProgress && !self.db.blockers(i).is_empty());
        let held = held.first().map(|id| {
            let by = self.blocked_by(id);
            format!("{id} is {}{}", by[..1].to_lowercase(), &by[1..])
        });
        if ids.is_empty() {
            if let Some(why) = held {
                self.say(why, ToastAct::None);
            }
            return;
        }
        let shut: HashSet<String> = self
            .those(ids.clone(), |i| closed(i.stored))
            .into_iter()
            .collect();
        let name = word(to);
        let moved = if to == Stored::Canceled {
            "canceled".to_string()
        } else {
            format!("moved to {name}")
        };
        let until = self.due_on(self.day_now() + Days::new(KEEP));
        let ids = self.set(
            &ids,
            moved.clone(),
            |_, i| {
                let old = if i.st == i.stored.plain() {
                    word(i.stored)
                } else {
                    i.st.name()
                };
                format!("changed status from {old} to {name}")
            },
            |i| {
                i.stored = to;
                i.unmet = false;
                i.expires = (to == Stored::Backlog).then(|| until.clone());
            },
        );
        // An open question or blocker still decides what is shown. Say so instead of looking broken.
        if let Some(why) = held {
            self.say(format!("{} {moved}, {why}", what(&ids)), ToastAct::Undo);
        } else if let [id] = &ids[..]
            && let Some(i) = self.db.issue(id)
            && i.st != to.plain()
            && to != Stored::InReview
        {
            let why = if i.st == St::Needs {
                "a question is still open"
            } else {
                "another issue still blocks it"
            };
            self.say(format!("{id} is set to {name}, but {why}"), ToastAct::Undo);
        }
        for id in ids {
            // Closed work opens as Todo, and goes on from there.
            if shut.contains(&id) && to != Stored::Todo {
                let r = self.remote(&id);
                self.send("issue.transition", r, json!({"status": "todo"}));
            }
            let r = self.remote(&id);
            self.send("issue.transition", r, json!({"status": to.wire()}));
        }
    }

    fn set_due(&mut self, ids: Vec<String>, day: Option<NaiveDate>) {
        let due = day.map(|d| self.due_on(d));
        let ids = self.those(ids, |i| {
            i.due.as_ref().map(|d| d.day) != due.as_ref().map(|d| d.day)
        });
        if ids.is_empty() {
            return;
        }
        let (verb, note) = match &due {
            Some(d) => (
                format!("due {}", d.label),
                format!("set the due date to {}", d.label),
            ),
            None => (String::new(), "removed the due date".into()),
        };
        let patch = |_: &Issue| json!({ "due_on": day });
        self.patch_each(&ids, &verb, &note, patch, |i| i.due.clone_from(&due));
        if due.is_none() {
            self.say(
                format!("Due date of {} cleared", what(&ids)),
                ToastAct::Undo,
            );
        }
    }
    /// Milestone and cycle: one `id`, or none.
    fn put(
        &mut self,
        ids: &[String],
        field: &str,
        to: &str,
        name: Option<String>,
        f: impl Fn(&mut Issue),
    ) {
        if ids.is_empty() || (name.is_none() && !to.is_empty()) {
            return;
        }
        let (verb, note) = match &name {
            Some(n) => (format!("added to {n}"), format!("added it to {n}")),
            None => (String::new(), format!("removed the {field}")),
        };
        let id = (!to.is_empty()).then_some(to);
        self.patch_each(ids, &verb, &note, |_| json!({ field: id }), f);
        if name.is_none() {
            let field = format!("{}{}", field[..1].to_uppercase(), &field[1..]);
            self.say(format!("{field} of {} cleared", what(ids)), ToastAct::Undo);
        }
    }

    /// The labels of an issue as the server wants them: all of them, by `id`.
    fn label_patch(&self, names: impl Iterator<Item = String>) -> Value {
        let id = |n: String| {
            let label = self.db.labels.iter().find(|l| l.name == n);
            label.map(|l| l.id.clone())
        };
        json!({"labels": names.filter_map(id).collect::<Vec<_>>()})
    }
    fn set_label(&mut self, ids: Vec<String>, name: &str) {
        let has = |i: &Issue| i.labels.iter().any(|l| l == name);
        let add = self.settable(&ids).iter().any(|i| !has(i));
        let ids = self.those(ids, |i| has(i) != add);
        if ids.is_empty() {
            return;
        }
        let writes: HashMap<String, Value> = self
            .settable(&ids)
            .into_iter()
            .map(|i| {
                let rest = i.labels.iter().filter(|l| *l != name).cloned();
                let new = add.then(|| name.to_string());
                (i.id.clone(), self.label_patch(rest.chain(new)))
            })
            .collect();
        let (verb, note) = if add {
            (format!("labeled {name}"), format!("added the label {name}"))
        } else {
            (String::new(), format!("removed the label {name}"))
        };
        // The list stays open for the next tick, so the selection stays too.
        let sel = self.sel.clone();
        self.patch_each(
            &ids,
            &verb,
            &note,
            |i| writes[&i.id].clone(),
            |i| {
                i.labels.retain(|l| l != name);
                if add {
                    i.labels.push(name.into());
                }
            },
        );
        self.sel = sel;
        if !add {
            let text = format!("{name} removed from {}", what(&ids));
            self.say(text, ToastAct::Undo);
        }
    }
    fn new_label(&mut self, ids: Vec<String>, name: String) {
        let name = name.trim().to_string();
        if name.is_empty() || self.taken(&name, "") {
            return;
        }
        let limit = 180;
        if name.chars().count() > limit {
            return self.say(
                format!("A label has at most {limit} characters"),
                ToastAct::None,
            );
        }
        let ids = self.those(ids, |_| true);
        let id = uuid::Uuid::new_v4().to_string();
        let label = Label {
            id: id.clone(),
            name: name.clone(),
            remote: self.live.as_ref().map(|_| Remote {
                id: id.clone(),
                rev: "0".into(),
            }),
        };
        let me = self.db.me.clone();
        let sel = self.sel.clone();
        self.change(format!("{} labeled {name}", what(&ids)), |db| {
            db.label_ids.insert(name.clone(), id.clone());
            db.labels.push(label);
            db.labels.sort_by_key(|l| l.name.to_lowercase());
            for x in &ids {
                if let Some(i) = db.issue_mut(x) {
                    i.labels.push(name.clone());
                    log(i, &me, &format!("added the label {name}"));
                }
            }
        });
        self.sel = sel;
        // The label first: the server knows no label that is on its way.
        let input = json!({"id": id, "expected": "0", "name": name, "color": "gray"});
        self.send("label.save", None, input);
        for x in &ids {
            let Some(i) = self.db.issue(x) else { continue };
            let patch = self.label_patch(i.labels.iter().cloned());
            let remote = i.remote.clone();
            self.send("issue.update", remote, json!({ "patch": patch }));
        }
        self.props.find.clear();
        if let Some(Overlay::Props(x)) = &mut self.ov {
            x.sel = Some(id);
        }
    }
    fn rename_label(&mut self, id: &str, name: String) {
        let Some(old) = self.db.labels.iter().find(|l| l.id == id).cloned() else {
            return;
        };
        let name = name.trim().to_string();
        if name.is_empty() || name.chars().count() > 180 || self.taken(&name, id) {
            return;
        }
        self.change(format!("{} renamed to {name}", old.name), |db| {
            db.label_ids.remove(&old.name);
            db.label_ids.insert(name.clone(), id.into());
            for l in db.labels.iter_mut().filter(|l| l.id == id) {
                l.name.clone_from(&name);
            }
            db.labels.sort_by_key(|l| l.name.to_lowercase());
            for l in db.issues.iter_mut().flat_map(|i| &mut i.labels) {
                if *l == old.name {
                    l.clone_from(&name);
                }
            }
        });
        let input = json!({ "name": name });
        self.send("label.save", old.remote, input);
        // Back to the list it was opened from.
        if let Some(Overlay::Props(x)) = &self.ov {
            self.open_sheet(Kind::Labels, x.ids.clone());
            if let Some(Overlay::Props(x)) = &mut self.ov {
                x.sel = Some(id.into());
            }
        }
    }

    /// The server's `id` of an issue. The one behind a new issue comes a moment after it.
    fn known(&self, ids: &[String]) -> bool {
        self.live.is_none() || ids.iter().all(|i| self.remote(i).is_some())
    }
    fn not_yet(&mut self) {
        self.say("Not saved yet. Try again in a moment", ToastAct::None);
    }

    fn set_parent(&mut self, ids: Vec<String>, to: &str) {
        let ids = self.those(ids, |i| i.parent != to);
        if ids.is_empty() || (!to.is_empty() && self.db.issue(to).is_none()) {
            return;
        }
        if !to.is_empty() && !self.known(&[to.to_string()]) {
            return self.not_yet();
        }
        let old: HashMap<String, String> = self
            .settable(&ids)
            .iter()
            .map(|i| (i.id.clone(), i.parent.clone()))
            .collect();
        let parent = self.remote(to).map(|r| r.id);
        let above: BTreeSet<&String> = old.values().collect();
        let (verb, note) = match above.first() {
            _ if !to.is_empty() => (
                format!("moved under {to}"),
                format!("made it a sub-issue of {to}"),
            ),
            Some(p) if above.len() == 1 => {
                (format!("removed from {p}"), format!("removed it from {p}"))
            }
            _ => (
                "removed from their parents".into(),
                "removed the parent".into(),
            ),
        };
        let patch = |_: &Issue| json!({ "parent": parent });
        self.patch_each(&ids, &verb, &note, patch, |i| i.parent = to.into());
        for (child, parent) in old {
            if let Some(i) = self.db.issue_mut(&parent) {
                i.subs.retain(|x| *x != child);
            }
        }
        if let Some(i) = self.db.issue_mut(to) {
            i.subs.extend(ids);
        }
    }

    fn set_private(&mut self, ids: Vec<String>, private: bool) {
        let ids = self.those(ids, |i| i.private != private && self.owns(i));
        if ids.is_empty() {
            return;
        }
        if let Some(why) = self.not_private(&ids, private) {
            return self.say(why, ToastAct::None);
        }
        // Children first when they go private, parents first when they are shared.
        let mut ids = ids;
        ids.sort_by_key(|x| self.depth(x));
        if private {
            ids.reverse();
        }
        let scope = if private { "private" } else { "workspace" };
        let (verb, note) = if private {
            (
                verb(&ids, "is private now", "are private now"),
                "made it private",
            )
        } else {
            ("", "shared it with everyone")
        };
        let patch = |_: &Issue| json!({ "scope": scope });
        self.patch_each(&ids, verb, note, patch, |i| i.private = private);
        if !private {
            let text = format!("Everyone in the workspace can see {}", what(&ids));
            self.say(text, ToastAct::Undo);
        }
    }

    fn relate(&mut self, link: Link, from: Vec<String>, to: Vec<String>, remove: bool) {
        let from = self.those(from, |_| true);
        let to = self.those(to, |_| true);
        let has = |a: &str, b: &String| {
            self.db.issue(a).is_some_and(|i| match link {
                Link::Blocks => i.blocks.contains(b),
                Link::Duplicate => i.duplicate == *b,
            })
        };
        let pairs: Vec<(String, String)> = from
            .iter()
            .flat_map(|a| to.iter().map(move |b| (a.clone(), b.clone())))
            .filter(|(a, b)| a != b && has(a, b) == remove)
            .collect();
        if pairs.is_empty() {
            return;
        }
        if !self.known(&from) || !self.known(&to) {
            return self.not_yet();
        }
        let (a, b) = (what(&from), what(&to));
        let text = match (link, remove) {
            (Link::Blocks, false) if from.len() == 1 && to.len() == 1 => {
                format!("{b} is blocked by {a}")
            }
            (Link::Blocks, false) => format!("{a} {} {b}", verb(&from, "blocks", "block")),
            (Link::Blocks, true) => {
                format!("{a} no longer {} {b}", verb(&from, "blocks", "block"))
            }
            (Link::Duplicate, false) => format!("{a} marked as duplicate of {b}"),
            (Link::Duplicate, true) => format!("{a} no longer a duplicate of {b}"),
        };
        let me = self.db.me.clone();
        self.change(text, |db| {
            for (a, b) in &pairs {
                let (mine, theirs) = match (link, remove) {
                    (Link::Blocks, false) => (
                        format!("marked it as blocking {b}"),
                        format!("marked it as blocked by {a}"),
                    ),
                    (Link::Blocks, true) => (
                        format!("removed “blocks {b}”"),
                        format!("removed “blocked by {a}”"),
                    ),
                    (Link::Duplicate, false) => (
                        format!("marked it as a duplicate of {b}"),
                        format!("marked {a} as a duplicate of it"),
                    ),
                    (Link::Duplicate, true) => (
                        format!("removed “duplicate of {b}”"),
                        format!("removed the duplicate {a}"),
                    ),
                };
                if let Some(i) = db.issue_mut(a) {
                    match (link, remove) {
                        (Link::Blocks, false) => i.blocks.push(b.clone()),
                        (Link::Blocks, true) => i.blocks.retain(|x| x != b),
                        (Link::Duplicate, false) => i.duplicate.clone_from(b),
                        (Link::Duplicate, true) => i.duplicate.clear(),
                    }
                    log(i, &me, &mine);
                }
                if let Some(i) = db.issue_mut(b) {
                    log(i, &me, &theirs);
                }
            }
        });
        self.sel.clear();
        let relation = match link {
            Link::Blocks => "blocks",
            Link::Duplicate => "duplicate",
        };
        for (a, b) in pairs {
            let ends = (self.remote(&a), self.remote(&b));
            if let (Some(a), Some(b)) = ends {
                let input = json!({"to": b.id, "relation": relation, "remove": remove});
                self.send("issue.relate", Some(a), input);
            }
        }
    }

    fn add_sub(&mut self, id: &str) {
        let title = self.props.sub.text.trim().to_string();
        let Some(above) = self.db.issue(id).cloned() else {
            return;
        };
        if title.is_empty() {
            return;
        }
        let limit = 180;
        if title.chars().count() > limit {
            return self.say(
                format!("A title has at most {limit} characters"),
                ToastAct::None,
            );
        }
        if !self.known(&[id.to_string()]) {
            return self.not_yet();
        }
        self.seq += 1;
        let key = uuid::Uuid::new_v4().to_string();
        let (new, remote) = if self.live.is_some() {
            let remote = Remote {
                id: key.clone(),
                rev: "0".into(),
            };
            (format!("New {}", self.seq), Some(remote))
        } else {
            (format!("Z-{}", self.seq), None)
        };
        let issue = Issue {
            project: above.project.clone(),
            side: above.side,
            parent: id.into(),
            private: above.private,
            creator: self.db.me.clone(),
            up: "now".into(),
            remote,
            ..Issue::new(&new, &title, Stored::Triage)
        };
        let me = self.db.me.clone();
        self.change(format!("Sub-issue added to {id}"), |db| {
            db.issues.push(issue);
            if let Some(i) = db.issue_mut(id) {
                i.subs.push(new);
                log(i, &me, &format!("added the sub-issue {title}"));
            }
        });
        let mut fields = json!({
            "title": title, "project": self.project_id(&above.project),
            "parent": above.remote.map(|r| r.id),
            "scope": above.private.then_some("private"),
        });
        // Absent create fields must be omitted.
        if let Some(f) = fields.as_object_mut() {
            f.retain(|_, v| !v.is_null());
        }
        let input = json!({"id": key, "mode": zack_proto::Mode::Commit, "fields": fields});
        self.send("issue.create", None, input);
        self.props.sub.clear();
        self.focus = Some("sub-title");
    }
}
