//! Properties of an issue: labels, dates, milestone, cycle, sub-issues, relations, private.
//!
//! One small window serves them all. A [`Sheet`] says what it asks and for which issues, and
//! [`State::sheet_rows`] reads its rows from the workspace on every draw, so a tick shows at once and
//! nothing in it can be out of date. Status, priority, person, project and due date have menus of
//! their own, and the window leads to them.
use super::*;
use crate::actions::Row;
use crate::model::RecordId;
use chrono::{Datelike, Days, NaiveDate};
use rune::{Key, KeyEvent};
use std::collections::BTreeMap;
use zack_i18n::worded;
use zack_proto::when;

/// A question the window can ask.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// Every property there is, with its value.
    All,
    Labels,
    Customer,
    /// `id` of the label.
    Rename(String),
    Milestone,
    Cycle,
    Planned,
    Parent,
    BlockedBy,
    Blocks,
    Relates,
    Duplicate,
}
impl Kind {
    /// Its window opens at the first chip and not at the `+`: the first label is a new chip and moves
    /// the `+` away, and a list of issues is too wide for what is left beside it.
    fn apart(&self) -> bool {
        matches!(
            self,
            Kind::Labels
                | Kind::Parent
                | Kind::BlockedBy
                | Kind::Blocks
                | Kind::Relates
                | Kind::Duplicate
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Blocks,
    Relates,
    Duplicate,
}
impl Link {
    fn wire(self) -> &'static str {
        match self {
            Link::Blocks => "blocks",
            Link::Relates => "relates",
            Link::Duplicate => "duplicate",
        }
    }
}

/// Every action of this part. `Act::Props` carries it.
#[derive(Clone, Debug)]
pub enum Do {
    Open(Kind, Vec<String>),
    /// The row of the open window with this `id`.
    Run(String),
    /// Gives the label to all, or takes it away when all have it.
    Label(Arc<[String]>, String),
    NewLabel(Vec<String>, String),
    Rename(String, String),
    /// Empty takes it away, here and in the next two.
    Milestone(Vec<String>, String),
    Cycle(Vec<String>, String),
    /// One firm or person instead of everybody it was about, or nobody.
    Customer(Vec<String>, Option<RecordId>),
    NewCustomer(Vec<String>, String),
    /// Takes the customer out of the form for a new issue.
    DraftCustomer,
    Parent(Vec<String>, String),
    Planned(Vec<String>, Option<NaiveDate>),
    Private(Vec<String>, bool),
    /// Backlog that would be canceled soon stays for another week.
    Keep(Vec<String>),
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
impl Do {
    /// See `State::named`.
    pub(super) fn named(self, db: &Db) -> Self {
        let one = |id: String| db.issue(&id).map_or(id, |i| i.id.clone());
        let all = |ids: Vec<String>| -> Vec<String> {
            let found = db.many(&ids);
            let both = ids.iter().zip(found);
            both.map(|(id, i)| i.map_or(id, |i| &i.id).clone())
                .collect()
        };
        match self {
            Do::Open(k, i) => Do::Open(k, all(i)),
            Do::Label(i, v) => Do::Label(all(i.to_vec()).into(), v),
            Do::NewLabel(i, v) => Do::NewLabel(all(i), v),
            Do::Milestone(i, v) => Do::Milestone(all(i), v),
            Do::Cycle(i, v) => Do::Cycle(all(i), v),
            Do::Customer(i, v) => Do::Customer(all(i), v),
            Do::NewCustomer(i, v) => Do::NewCustomer(all(i), v),
            Do::Parent(i, v) => Do::Parent(all(i), one(v)),
            Do::Planned(i, v) => Do::Planned(all(i), v),
            Do::Private(i, v) => Do::Private(all(i), v),
            Do::Keep(i) => Do::Keep(all(i)),
            Do::Relate {
                link,
                from,
                to,
                remove,
            } => Do::Relate {
                link,
                from: all(from),
                to: all(to),
                remove,
            },
            Do::Adding(i) => Do::Adding(one(i)),
            Do::AddSub(i) => Do::AddSub(one(i)),
            x @ (Do::Run(_) | Do::Rename(..) | Do::DraftCustomer) => x,
        }
    }
}
impl From<Do> for Act {
    fn from(act: Do) -> Self {
        Act::Props(act)
    }
}

/// What this part remembers while the window is open.
#[derive(Clone, Debug, Default)]
pub struct Local {
    /// Text of the field in the window.
    pub find: TextEdit,
    /// The name of the label when its form opened.
    was: String,
    pub sub: TextEdit,
    /// The issue whose line for a new sub-issue is open.
    pub adding: Option<String>,
    /// Titles of sub-issues somebody began and did not add, by the lasting ID of the issue above.
    pub(super) begun: BTreeMap<String, String>,
}

/// The open window.
#[derive(Clone, Debug)]
pub struct Sheet {
    pub kind: Kind,
    /// Lasting IDs.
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
            Kind::Customer => Some("props-customer"),
            Kind::Rename(_) => Some("props-rename"),
            Kind::Planned => Some("props-day"),
            Kind::Parent | Kind::BlockedBy | Kind::Blocks | Kind::Relates | Kind::Duplicate => {
                Some("props-issue")
            }
            Kind::All | Kind::Milestone | Kind::Cycle => None,
        }
    }
    pub fn title(&self) -> &'static str {
        match self.kind {
            Kind::All => t!("linear-edit.properties"),
            Kind::Labels => t!("linear-edit.labels"),
            Kind::Customer => t!("customer.customer"),
            Kind::Rename(_) => t!("linear-edit.rename_label"),
            Kind::Milestone => t!("linear-edit.milestone"),
            Kind::Cycle => t!("linear-edit.cycle"),
            Kind::Planned => t!("overlays.start_date"),
            Kind::Parent => t!("linear-edit.sub_issue_of_2"),
            Kind::BlockedBy => t!("inspector.blocked_by"),
            Kind::Blocks => t!("inspector.blocks"),
            Kind::Relates => t!("linear-edit.relates_to_2"),
            Kind::Duplicate => t!("linear-edit.duplicate_of_2"),
        }
    }
    /// Stands in the empty field.
    pub fn hint(&self) -> &'static str {
        match self.kind {
            Kind::Planned => t!("linear-edit.monday_9_jan_in_3_days"),
            Kind::Labels => t!("linear-edit.find_or_create_a_label"),
            Kind::Customer => t!("customer.find"),
            _ => self.title(),
        }
    }
}

/// Leading mark of a choice.
#[derive(Clone, Debug)]
pub enum Mark {
    None,
    Glyph(Glyph),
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
    /// Gray, on the right: a value, or why it cannot be chosen.
    pub note: String,
    pub has: Has,
    pub off: bool,
    /// A line above.
    pub line: bool,
    pub act: Act,
}
impl Choice {
    pub(super) fn new(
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
    pub(super) fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }
    pub(super) fn on(mut self, on: bool) -> Self {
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
    pub(super) fn line(mut self) -> Self {
        self.line = true;
        self
    }
}
fn icon(i: &'static rune::Icon) -> Mark {
    Mark::Glyph(Glyph::Icon(i))
}

/// Backlog that nobody confirms is canceled after this many days, and says so this long before.
const KEEP: u64 = 7;
const WARN: i32 = 3;
/// More issues than this do not help anybody to choose. Typing finds the rest.
const SHOWN: usize = 50;
/// The most the server takes for a title or a name.
const NAME: usize = 180;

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
    let list = s.sheet_rows(&x);
    let mut go = |s: &mut State, act: Do| {
        s.pointer = false;
        tx.instant();
        s.run(Act::Props(act), tx);
        true
    };
    match &e.key {
        Key::Down | Key::Up => {
            let open: Vec<&Choice> = list.iter().filter(|c| !c.off).collect();
            let n = open.len();
            if n > 0 {
                let now = s.sheet_pick(&x, &list);
                let at = open.iter().position(|c| Some(&c.id) == now.as_ref());
                let step = if e.key == Key::Down { 1 } else { n - 1 };
                let id = open[at.map_or(0, |at| (at + step) % n)].id.clone();
                tx.instant();
                tx.scroll_into_view(format!("choice-{id}"));
                s.ov = Some(Overlay::Props(Sheet { sel: Some(id), ..x }));
            }
            true
        }
        Key::Enter => match s.sheet_pick(&x, &list) {
            Some(id) => go(s, Do::Run(id)),
            None => true,
        },
        // The same as the dots behind the label.
        Key::Function(2) | Key::ContextMenu if x.kind == Kind::Labels => {
            match s.sheet_pick(&x, &list) {
                Some(l) if s.db.labels.iter().any(|x| x.id == l) => {
                    go(s, Do::Open(Kind::Rename(l), x.ids))
                }
                _ => true,
            }
        }
        Key::Text(t) if !typing => {
            let n = t.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
            match n.filter(|n| *n < 9).and_then(|n| list.get(n)) {
                Some(c) => go(s, Do::Run(c.id.clone())),
                None => true,
            }
        }
        Key::Tab => true,
        _ => !typing,
    }
}

/// What a right-click, a key and Cmd K offer for these issues besides the menus.
pub fn rows(s: &State, ids: &[String]) -> Vec<Row> {
    let list = s.settable(ids);
    if list.is_empty() {
        return vec![];
    }
    let row = |i, name: &str, keys, also, act: Do| Row {
        glyph: Glyph::Icon(i),
        name: name.into(),
        keys,
        also,
        group: 1,
        act: Act::Props(act),
    };
    let ask = |kind| Do::Open(kind, ids.to_vec());
    let day = t!("linear-edit.begin_planned_geplant_beginn");
    let mut out = vec![
        row(
            &icons::MORE,
            t!("linear-edit.all_properties"),
            "",
            "edit eigenschaften",
            ask(Kind::All),
        ),
        row(
            &icons::TAG,
            t!("linear-edit.labels"),
            "L",
            "tag",
            ask(Kind::Labels),
        ),
        row(
            &icons::CLOCK,
            t!("overlays.start_date"),
            "",
            day,
            ask(Kind::Planned),
        ),
    ];
    if s.has_crm() {
        let name = t!("customer.customer");
        let also = t!("customer.also");
        out.push(row(&icons::USERS, name, "", also, ask(Kind::Customer)));
    }
    if !s.milestones_of(ids).is_empty() {
        let act = ask(Kind::Milestone);
        out.push(row(
            &icons::MILESTONE,
            t!("linear-edit.milestone"),
            "",
            "meilenstein",
            act,
        ));
    }
    if !s.cycles_of(ids).is_empty() {
        let act = ask(Kind::Cycle);
        out.push(row(
            &icons::CYCLE,
            t!("linear-edit.cycle"),
            "",
            t!("linear-edit.sprint_zyklus"),
            act,
        ));
    }
    let private = !list.iter().all(|i| i.private);
    if list.iter().all(|i| s.owns(i)) && s.not_private(ids, private).is_none() {
        let name = if private {
            t!("actions.make_private")
        } else {
            t!("actions.share_with_everyone")
        };
        let act = Do::Private(ids.to_vec(), private);
        out.push(row(
            &icons::LOCK,
            name,
            "",
            t!("linear-edit.only_me_privat_sichtbar"),
            act,
        ));
    }
    if s.expiring(ids) {
        let act = Do::Keep(ids.to_vec());
        out.push(row(
            &icons::CLOCK,
            t!("linear-edit.keep_7_days"),
            "",
            "renew behalten",
            act,
        ));
    }
    if let [id] = ids {
        let act = Do::Adding(id.clone());
        out.push(row(
            &icons::SUB,
            t!("linear-edit.add_sub_issue"),
            "",
            "child unter",
            act,
        ));
    }
    for (kind, i, name, also) in [
        (
            Kind::Parent,
            &icons::SUB,
            t!("linear-edit.make_sub_issue_of"),
            "parent above",
        ),
        (
            Kind::BlockedBy,
            &icons::BLOCK,
            t!("linear-edit.blocked_by_2"),
            "waits for blockiert",
        ),
        (
            Kind::Blocks,
            &icons::RIGHT,
            t!("linear-edit.blocks"),
            "blockiert",
        ),
        (
            Kind::Relates,
            &icons::LINK,
            t!("linear-edit.relates_to"),
            "verwandt",
        ),
        (
            Kind::Duplicate,
            &icons::COPY,
            t!("linear-edit.duplicate_of"),
            "same doppelt",
        ),
    ] {
        if s.may_link(ids, &kind).next().is_some() {
            out.push(row(i, name, "", also, ask(kind)));
        }
    }
    out
}

impl State {
    // ── Reading ────────────────────────────────────────────────────────────

    /// "Z-12", or "3 issues".
    pub fn what(&self, ids: &[String]) -> String {
        match ids {
            [one] => self.db.called(one),
            many => t!("linear-edit.issues", a = many.len()),
        }
    }
    /// The issues of `ids` that have properties. A draft waits for a yes or a no first.
    fn settable(&self, ids: &[String]) -> Vec<&Issue> {
        let all = self.db.many(ids).into_iter().flatten();
        all.filter(|i| !i.draft).collect()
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
        let list = self.settable(ids);
        let mut list = list.iter();
        list.any(|i| self.runs_out(i).is_some() && self.keeps_alive(i))
    }
    /// Who may say who else sees it. One that was made a moment ago is yours.
    pub fn owns(&self, i: &Issue) -> bool {
        i.creator.is_empty() || self.db.is_mine(&i.creator)
    }
    /// Why these issues cannot become private, or be shared.
    fn not_private(&self, ids: &[String], private: bool) -> Option<String> {
        self.settable(ids).into_iter().find_map(|i| {
            let shared = |x: &String| self.db.issue(x).is_some_and(|i| !i.private);
            if !self.owns(i) {
                Some(t!("linear-edit.only_who_created_it_can_change").into())
            } else if private && !i.who.is_empty() && !self.db.is_mine(&i.who) {
                Some(match ids.len() {
                    1 => t!("linear-edit.assign_it_to_yourself_first").into(),
                    _ => t!("linear-edit.assign_them_to_yourself_first").into(),
                })
            } else if private && i.subs.iter().any(|x| shared(x) && !ids.contains(x)) {
                Some(t!("linear-edit.make_its_sub_issues_private_first").into())
            } else if !private
                && !i.parent.is_empty()
                && !shared(&i.parent)
                && !ids.contains(&i.parent)
            {
                Some(t!("linear-edit.share_first", a = self.db.called(&i.parent)))
            } else if !private
                && let Some(r) = i.about.iter().find(|r| self.db.is_private_customer(r))
            {
                let name = self.db.record_name(r).unwrap_or_default();
                Some(t!("linear-edit.share_first", a = name))
            } else {
                None
            }
        })
    }
    /// The one project of all these issues.
    fn common(&self, ids: &[String]) -> Option<&str> {
        let list = self.settable(ids);
        let first = &list.first()?.project;
        let same = list.iter().all(|i| i.project == *first);
        same.then_some(first.as_str())
    }
    fn milestones_of(&self, ids: &[String]) -> Vec<&Milestone> {
        let project = self.common(ids).and_then(|p| self.db.project(p));
        project.map_or(vec![], |p| p.milestones().collect())
    }
    /// The running cycle and those ahead. A past one only while an issue still stands in it.
    fn cycles_of(&self, ids: &[String]) -> Vec<&Cycle> {
        let project = self.common(ids);
        let list = self.settable(ids);
        let today = self.db.timeline.today;
        let fits = |c: &&Cycle| c.project.is_empty() || Some(c.project.as_str()) == project;
        let all = self.db.cycles.iter().filter(fits);
        all.filter(|c| c.to >= today || list.iter().any(|i| i.cycle == c.id))
            .collect()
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
        self.below(id, |i| vec![i.parent.clone()]).len()
    }
    /// The issues one of these can point to. What would close a circle is not offered, and neither
    /// is what the server refuses.
    fn may_link(&self, ids: &[String], kind: &Kind) -> Box<dyn Iterator<Item = &Issue> + '_> {
        let list = self.settable(ids);
        let mut no: HashSet<String> = ids.iter().cloned().collect();
        let (mut project, mut private) = (None, false);
        let all = || self.db.issues.iter();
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
                        let up = all().filter(|b| b.blocks.contains(&i.id));
                        up.map(|b| b.id.clone()).collect()
                    }));
                    no.extend(i.blocks.iter().cloned());
                }
                Kind::Relates => no.extend(i.relates.iter().cloned()),
                _ => no.extend(self.below(&i.id, |i| {
                    let same = all().filter(|b| b.duplicate == i.id);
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
        let any = matches!(kind, Kind::Duplicate | Kind::Relates);
        let all = self.db.issues.iter().map(|i| &**i);
        Box::new(all.filter(move |i| {
            !i.draft
                && (any || i.st != St::Done)
                && project.as_ref().is_none_or(|p| i.project == *p)
                && !(private && i.private)
                && !no.contains(&i.id)
        }))
    }
    fn taken(&self, name: &str, but: &str) -> bool {
        let name = name.to_lowercase();
        let mut all = self.db.labels.iter().filter(|l| l.id != but);
        all.any(|l| l.name.to_lowercase() == name)
    }

    /// The rows of the window.
    pub fn sheet_rows(&self, x: &Sheet) -> Vec<Choice> {
        self.rows_for(x, self.props.find.text.trim())
    }
    /// The same as if `find` stood in the field.
    pub fn rows_for(&self, x: &Sheet, find: &str) -> Vec<Choice> {
        let list = self.settable(&x.ids);
        let ids: Vec<String> = list.iter().map(|i| i.id.clone()).collect();
        let ids = &ids[..];
        let low = find.to_lowercase();
        let count =
            |f: &dyn Fn(&Issue) -> bool| holds(list.iter().filter(|i| f(i)).count(), list.len());
        let all = |f: &dyn Fn(&Issue) -> bool| count(f) == Has::All;
        if list.is_empty() {
            return vec![];
        }
        match &x.kind {
            Kind::All => self.every(ids, &list),
            Kind::Planned => self.start_days(ids, &list, find),
            Kind::Labels => {
                let all: Arc<[String]> = ids.into();
                let found = |l: &&Label| l.name.to_lowercase().contains(&low);
                let labels = self.db.labels.iter().filter(found);
                let mut out: Vec<Choice> = labels
                    .map(|l| {
                        let act = Do::Label(all.clone(), l.id.clone());
                        Choice {
                            has: count(&|i| i.labels.contains(&l.name)),
                            ..Choice::new(&l.id, Mark::Tick, &l.name, act)
                        }
                    })
                    .collect();
                if !find.is_empty() && !self.taken(find, "") {
                    let act = Do::NewLabel(ids.to_vec(), find.into());
                    let text = t!("linear-edit.new_label", find = find);
                    out.push(Choice::new("new", icon(&icons::PLUS), text, act));
                }
                out
            }
            Kind::Customer => self.customer_rows(ids, &list, find, SHOWN),
            Kind::Rename(id) => {
                let old = self.db.labels.iter().find(|l| l.id == *id);
                if find.is_empty() || old.is_none_or(|l| l.name == find) {
                    return vec![];
                }
                let act = Do::Rename(id.clone(), find.into());
                let text = t!("linear-edit.rename_to", find = find);
                let c = Choice::new("rename", icon(&icons::TAG), text, act);
                vec![match self.taken(find, id) {
                    true => c.off(t!("linear-edit.exists_already")),
                    false => c,
                }]
            }
            Kind::Milestone => {
                let found = self.milestones_of(ids).into_iter();
                let mut out: Vec<Choice> = found
                    .map(|m| {
                        let act = Do::Milestone(ids.to_vec(), m.id.clone());
                        Choice::new(&m.id, icon(&icons::MILESTONE), &m.name, act)
                            .note(worded(&m.date))
                            .on(all(&|i| i.milestone == m.id))
                    })
                    .collect();
                if list.iter().any(|i| !i.milestone.is_empty()) {
                    let act = Do::Milestone(ids.to_vec(), String::new());
                    out.push(
                        Choice::new("", Mark::None, t!("linear-edit.no_milestone"), act).line(),
                    );
                }
                out
            }
            Kind::Cycle => {
                let found = self.cycles_of(ids).into_iter();
                let mut out: Vec<Choice> = found
                    .map(|c| {
                        let act = Do::Cycle(ids.to_vec(), c.id.clone());
                        Choice::new(&c.id, icon(&icons::CYCLE), &c.name, act)
                            .note(&c.dates)
                            .on(all(&|i| i.cycle == c.id))
                    })
                    .collect();
                if list.iter().any(|i| !i.cycle.is_empty()) {
                    let act = Do::Cycle(ids.to_vec(), String::new());
                    out.push(Choice::new("", Mark::None, t!("linear-edit.no_cycle"), act).line());
                }
                out
            }
            kind => {
                let act = |to: &Issue| {
                    let (from, to) = (ids.to_vec(), vec![to.id.clone()]);
                    let link = match kind {
                        Kind::Parent => return Do::Parent(from, to[0].clone()),
                        Kind::BlockedBy | Kind::Blocks => Link::Blocks,
                        Kind::Relates => Link::Relates,
                        _ => Link::Duplicate,
                    };
                    let (from, to) = match kind {
                        Kind::BlockedBy => (to, from),
                        _ => (from, to),
                    };
                    let remove = false;
                    Do::Relate {
                        link,
                        from,
                        to,
                        remove,
                    }
                };
                let number = low.trim_start_matches("z-");
                let key = zack_proto::Ref::typed_key(&low).map(|key| key.to_string());
                let is = |i: &Issue| {
                    i.id.trim_start_matches("Z-") == number
                        || key.as_ref().is_some_and(|key| i.numbered(key))
                };
                let mut hits: Vec<&Issue> = self
                    .may_link(ids, kind)
                    .filter(|i| low.is_empty() || is(i) || i.title.to_lowercase().contains(&low))
                    .collect();
                // The number somebody typed out comes first.
                hits.sort_by_key(|i| !is(i));
                let hits = hits.into_iter().take(SHOWN);
                hits.map(|i| Choice::new(&i.id, Mark::Issue(i.id.clone()), &i.title, act(i)))
                    .collect()
            }
        }
    }
    fn start_days(&self, ids: &[String], list: &[&Issue], find: &str) -> Vec<Choice> {
        let today = self.today();
        let day = |id: &str, text: &str, day: NaiveDate| {
            let act = Do::Planned(ids.to_vec(), Some(day));
            let far = day.year() != today.year();
            let note = day.format(if far { "%a, %b %-d, %Y" } else { "%a, %b %-d" });
            let on = self.due_on(day).day;
            let is = |i: &&Issue| i.planned.as_ref().is_some_and(|d| d.day == on);
            Choice::new(id, icon(&icons::CALENDAR), text, act)
                .note(note.to_string())
                .on(list.iter().all(is))
        };
        if !find.is_empty() {
            let said = when::day(find, today);
            let Some(to) = said.or_else(|| Some(when::find(find, today)?.day)) else {
                return vec![];
            };
            let mut c = day("typed", "", to);
            c.text = std::mem::take(&mut c.note);
            return vec![c];
        }
        let monday = 7 - u64::from(today.weekday().num_days_from_monday());
        let mut out = vec![
            day("today", t!("contacts.today"), today),
            day("tomorrow", t!("lists.tomorrow"), today + Days::new(1)),
        ];
        // On a Sunday that is tomorrow.
        if monday > 1 {
            out.push(day(
                "week",
                t!("linear-edit.next_week"),
                today + Days::new(monday),
            ));
        }
        if list.iter().any(|i| i.planned.is_some()) {
            let act = Do::Planned(ids.to_vec(), None);
            out.push(Choice::new("none", Mark::None, t!("linear-edit.no_start_date"), act).line());
        }
        out
    }
    /// Every property with its value, and what an issue can be to another one.
    fn every(&self, ids: &[String], list: &[&Issue]) -> Vec<Choice> {
        // What they all say, or that they do not agree.
        let says = |f: &dyn Fn(&Issue) -> String| {
            let first = f(list[0]);
            match list.iter().all(|i| f(i) == first) {
                true => first,
                false => t!("linear-edit.mixed").into(),
            }
        };
        let day = |d: &Option<Due>| {
            let day = d.as_ref().map(|d| worded(&d.label).into_owned());
            day.unwrap_or_default()
        };
        let ask = |kind| Do::Open(kind, ids.to_vec());
        let menu = |p| Act::PropMenu(p, ids.to_vec());
        let first = list[0];
        let row = |id: &str, mark, text: &str, act: Act| Choice::new(id, mark, text, act);
        let mut out = vec![
            row(
                "status",
                Mark::Glyph(Glyph::Ring(first.st)),
                t!("actions.status"),
                menu(Prop::Status),
            )
            .note(says(&|i| i.st.name().into())),
            row(
                "priority",
                Mark::Glyph(Glyph::Prio(first.prio)),
                t!("actions.priority"),
                menu(Prop::Priority),
            )
            .note(says(&|i| {
                worded(PRIORITY[usize::from(i.prio.min(4))]).into()
            })),
            row(
                "who",
                Mark::Glyph(Glyph::Badge(first.who.clone())),
                t!("actions.assign_to"),
                menu(Prop::Who),
            )
            .note(says(&|i| self.db.name(&i.who).into())),
            row(
                "project",
                icon(&icons::PROJECT),
                t!("actions.project"),
                menu(Prop::Project),
            )
            .note(says(&|i| {
                let p = self.db.project(&i.project);
                p.map(|p| p.name.clone()).unwrap_or_default()
            })),
            row(
                "customer",
                icon(&icons::USERS),
                t!("customer.customer"),
                ask(Kind::Customer).into(),
            )
            .note(says(&|i| self.customer_name(i).unwrap_or_default().into())),
            row(
                "due",
                icon(&icons::CALENDAR),
                t!("actions.due_date"),
                menu(Prop::Due),
            )
            .note(says(&|i| day(&i.due))),
            row(
                "planned",
                icon(&icons::CLOCK),
                t!("overlays.start_date"),
                ask(Kind::Planned).into(),
            )
            .note(says(&|i| day(&i.planned))),
            row(
                "labels",
                icon(&icons::TAG),
                t!("linear-edit.labels"),
                ask(Kind::Labels).into(),
            )
            .note(says(&|i| i.labels.join(", "))),
        ];
        if !self.has_crm() {
            out.retain(|c| c.id != "customer");
        }
        let milestones = self.milestones_of(ids);
        let milestone = Choice::new(
            "milestone",
            icon(&icons::MILESTONE),
            t!("linear-edit.milestone"),
            ask(Kind::Milestone),
        );
        out.push(match self.common(ids) {
            None => milestone.off(t!("linear-edit.different_projects")),
            Some("") => milestone.off(t!("linear-edit.needs_a_project")),
            _ if milestones.is_empty() => milestone.off(t!("linear-edit.none_in_this_project")),
            _ => milestone.note(says(&|i| {
                let found = milestones.iter().find(|m| m.id == i.milestone);
                found.map(|m| m.name.clone()).unwrap_or_default()
            })),
        });
        let cycles = self.cycles_of(ids);
        let cycle = Choice::new(
            "cycle",
            icon(&icons::CYCLE),
            t!("linear-edit.cycle"),
            ask(Kind::Cycle),
        );
        out.push(match cycles.is_empty() {
            true => cycle.off(t!("linear-edit.none_is_planned")),
            false => cycle.note(says(&|i| {
                let found = cycles.iter().find(|c| c.id == i.cycle);
                found.map(|c| c.name.clone()).unwrap_or_default()
            })),
        });
        let private = list.iter().all(|i| i.private);
        let act = Do::Private(ids.to_vec(), !private);
        let c = Choice::new(
            "private",
            icon(&icons::LOCK),
            t!("linear-edit.only_you_see_it"),
            act,
        );
        out.push(match self.not_private(ids, !private) {
            Some(why) => c.off(why),
            None => c.on(private),
        });
        let mut line = true;
        let mut add = |mut c: Choice| {
            c.line = std::mem::take(&mut line);
            out.push(c);
        };
        if let [id] = ids {
            let act = Do::Adding(id.clone());
            add(Choice::new(
                "sub",
                icon(&icons::SUB),
                t!("linear-edit.add_sub_issue"),
                act,
            ));
        }
        for (id, i, text, kind) in [
            (
                "parent",
                &icons::SUB,
                t!("linear-edit.sub_issue_of"),
                Kind::Parent,
            ),
            (
                "blocked_by",
                &icons::BLOCK,
                t!("linear-edit.blocked_by_2"),
                Kind::BlockedBy,
            ),
            (
                "blocks",
                &icons::RIGHT,
                t!("linear-edit.blocks"),
                Kind::Blocks,
            ),
            (
                "relates",
                &icons::LINK,
                t!("linear-edit.relates_to"),
                Kind::Relates,
            ),
            (
                "duplicate",
                &icons::COPY,
                t!("linear-edit.duplicate_of"),
                Kind::Duplicate,
            ),
        ] {
            if self.may_link(ids, &kind).next().is_some() {
                add(Choice::new(id, icon(i), text, ask(kind)));
            }
        }
        out
    }
    /// The row Enter runs.
    pub fn sheet_pick(&self, x: &Sheet, list: &[Choice]) -> Option<String> {
        let open = || list.iter().filter(|c| !c.off);
        // In a list to tick the first one is as good as any.
        let ticks = matches!(x.kind, Kind::Labels | Kind::All);
        let picked = open().find(|c| Some(&c.id) == x.sel.as_ref());
        picked
            .or_else(|| open().find(|c| c.has == Has::All && !ticks))
            .or_else(|| open().next())
            .map(|c| c.id.clone())
    }

    // ── Half typed ─────────────────────────────────────────────────────────

    /// The title of a sub-issue somebody began under `id` and did not add.
    pub fn begun(&self, id: &str) -> Option<&str> {
        let kept = self.props.begun.get(&self.db.lasting_issue(id));
        kept.map(String::as_str)
    }
    /// With every letter, because any press may lead away from the field.
    pub fn keep_begun(&mut self) {
        if let Some(id) = &self.props.adding {
            let id = self.db.lasting_issue(id);
            match self.props.sub.text.trim() {
                "" => self.props.begun.remove(&id),
                _ => self.props.begun.insert(id, self.props.sub.text.clone()),
            };
        }
    }

    // ── Writing ────────────────────────────────────────────────────────────

    pub(super) fn props(&mut self, act: Do) {
        match act {
            Do::Open(kind, ids) => self.open_sheet(kind, ids),
            Do::Run(id) => self.run_choice(&id),
            Do::Label(ids, id) => self.set_label(ids.to_vec(), &id),
            Do::NewLabel(ids, name) => self.new_label(ids, name),
            Do::Rename(id, name) => self.rename_label(&id, name),
            Do::Milestone(ids, to) => {
                let ids = self.those(ids, |i| i.milestone != to);
                let name = self.milestones_of(&ids).into_iter().find(|m| m.id == to);
                let name = name.map(|m| m.name.clone());
                let f = |i: &mut Issue| i.milestone.clone_from(&to);
                self.put(&ids, "milestone", &to, name, f);
            }
            Do::Cycle(ids, to) => {
                let ids = self.those(ids, |i| i.cycle != to);
                let name = self.db.cycles.iter().find(|c| c.id == to);
                let name = name.map(|c| c.name.clone());
                self.put(&ids, "cycle", &to, name, |i| i.cycle.clone_from(&to));
            }
            Do::Customer(ids, to) => self.set_customer(ids, to),
            Do::NewCustomer(ids, name) => self.new_customer(ids, name),
            Do::DraftCustomer => self.draft.about.clear(),
            Do::Parent(ids, to) => self.set_parent(ids, &to),
            Do::Planned(ids, day) => {
                let to = day.map(|d| self.due_on(d));
                let on = |d: &Option<Due>| d.as_ref().map(|d| d.day);
                let ids = self.those(ids, |i| on(&i.planned) != on(&to));
                let (told, note) = match &to {
                    Some(d) => (
                        t!(
                            "linear-edit.starts_2",
                            a = self.what(&ids),
                            b = worded(&d.label)
                        ),
                        t!("linear-edit.set_the_start_date_to", a = worded(&d.label)),
                    ),
                    None => (
                        t!("linear-edit.start_date_of_cleared", a = self.what(&ids)),
                        t!("linear-edit.removed_the_start_date").into(),
                    ),
                };
                let patch = |_: &Issue| json!({ "planned_on": day });
                self.edit(&ids, told, &note, patch, |i| i.planned.clone_from(&to));
            }
            Do::Private(ids, private) => self.set_private(ids, private),
            Do::Keep(ids) => {
                let ids = self.those(ids, |i| self.runs_out(i).is_some() && self.keeps_alive(i));
                let until = self.due_on(self.today() + Days::new(KEEP));
                let told = t!("linear-edit.kept_for_7_days", a = self.what(&ids));
                let patch = |_: &Issue| json!({"renew_backlog": true});
                self.edit(
                    &ids,
                    told,
                    t!("linear-edit.kept_it_for_7_days"),
                    patch,
                    |i| {
                        i.expires = Some(until.clone());
                    },
                );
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
                self.ov = None;
                if self.props.adding.as_ref() != Some(&id) {
                    self.props.sub = TextEdit::new(self.begun(&id).unwrap_or_default());
                }
                self.props.adding = Some(id);
            }
            Do::AddSub(id) => self.add_sub(&id),
        }
    }
    /// The issues a change is about: no drafts, and none that has it already.
    pub(super) fn those(&self, mut ids: Vec<String>, f: impl Fn(&Issue) -> bool) -> Vec<String> {
        let mut all = self.db.many(&ids).into_iter();
        ids.retain(|_| all.next().flatten().is_some_and(|i| !i.draft && f(i)));
        ids
    }
    /// One change of all these issues, as one undo step, and what the server is told about each.
    pub(super) fn edit(
        &mut self,
        ids: &[String],
        told: String,
        note: &str,
        patch: impl Fn(&Issue) -> Value,
        f: impl Fn(&mut Issue),
    ) {
        let list = self.settable(ids);
        let writes: Vec<_> = list.iter().map(|i| (i.remote.clone(), patch(i))).collect();
        if writes.is_empty() {
            return;
        }
        let me = self.db.me.clone();
        self.change(told, |db| {
            for id in ids {
                if let Some(i) = db.issue_mut(id) {
                    f(i);
                    log(i, &me, note);
                }
            }
        });
        for (remote, patch) in writes {
            self.send("issue.update", remote, json!({ "patch": patch }));
        }
    }

    /// After news: a window stays open only for issues that are still there.
    pub fn props_tidy(&mut self) {
        let db = &self.db;
        let here = |id: &String| db.issue(id).is_some_and(|i| !i.draft);
        if self.props.adding.as_ref().is_some_and(|id| !here(id)) {
            self.props.adding = None;
        }
        if let Some(Overlay::Props(x)) = &mut self.ov {
            x.ids.retain(here);
            if x.ids.is_empty() {
                self.ov = None;
                self.menu_lost = true;
                self.warn(target::LOST, ToastAct::None);
            }
        }
    }
    fn open_sheet(&mut self, kind: Kind, ids: Vec<String>) {
        let ids = self.those(ids, |_| true);
        if ids.is_empty() {
            return self.warn(APPROVE, ToastAct::None);
        }
        // One window follows the other in the same place.
        let anchor = match &self.ov {
            Some(Overlay::Props(x)) if !kind.apart() => x.anchor.clone(),
            _ => self.anchor(&kind, &ids),
        };
        let label = match &kind {
            Kind::Rename(id) => self.db.labels.iter().find(|l| l.id == *id),
            _ => None,
        };
        self.props.was = label.map_or(String::new(), |l| l.name.clone());
        self.props.find = TextEdit::new(&self.props.was);
        let ids = ids.iter().map(|id| self.db.lasting_issue(id)).collect();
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
        if let Some(i) = one.filter(|i| self.open.as_ref() == Some(&i.id)) {
            let chip = match kind {
                Kind::Labels if !i.labels.is_empty() => "prop-Labels",
                kind if kind.apart() => "prop-Status",
                Kind::Customer if self.customer_of(i).is_some() => "prop-Customer",
                Kind::Milestone if !i.milestone.is_empty() => "prop-Milestone",
                Kind::Cycle if !i.cycle.is_empty() => "prop-Cycle",
                Kind::Planned if i.planned.is_some() => "prop-Planned",
                _ => "prop-more",
            };
            return chip.into();
        }
        match one.filter(|i| !self.sel.contains(&i.id)) {
            Some(i) => format!("row-{}", i.id),
            None => "capsule".into(),
        }
    }

    /// What the search offers without the window: labels, milestones and cycles by their names.
    pub(super) fn props_choices(&self, act: &Do) -> Vec<MenuItem> {
        let Do::Open(kind, ids) = act else {
            return vec![];
        };
        if !matches!(
            kind,
            Kind::Labels | Kind::Customer | Kind::Milestone | Kind::Cycle
        ) {
            return vec![];
        }
        let sheet = Sheet {
            kind: kind.clone(),
            ids: ids.clone(),
            sel: None,
            anchor: String::new(),
        };
        let all = match kind {
            // Typing looks through all of them, not only through the first.
            Kind::Customer => self.customer_rows(ids, &self.settable(ids), "", usize::MAX),
            _ => self.sheet_rows(&sheet),
        };
        let all = all.into_iter().filter(|c| !c.off);
        all.map(|c| MenuItem {
            glyph: match c.mark {
                Mark::Glyph(g) => g,
                _ => Glyph::None,
            },
            text: c.text,
            on: c.has == Has::All,
            act: c.act,
        })
        .collect()
    }
    fn run_choice(&mut self, id: &str) {
        let Some(Overlay::Props(x)) = self.ov.clone() else {
            return;
        };
        let list = self.sheet_rows(&x);
        let Some(c) = list.into_iter().find(|c| c.id == id && !c.off) else {
            return;
        };
        match &c.act {
            // The next window takes the place of this one.
            Act::Props(Do::Open(..) | Do::NewLabel(..) | Do::Rename(..)) => {}
            // The list stays for the next tick.
            Act::Props(Do::Label(..) | Do::Private(..)) => {
                let sel = Some(c.id);
                self.ov = Some(Overlay::Props(Sheet { sel, ..x }));
            }
            _ => self.ov = None,
        }
        self.apply(c.act);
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
        let what = self.what(ids);
        let (told, note) = match &name {
            Some(n) => (
                t!("linear-edit.added_to", what = what, n = n),
                t!("linear-edit.added_it_to", n = n),
            ),
            None => {
                let named = format!("{}{}", field[..1].to_uppercase(), &field[1..]);
                let named = worded(&named);
                (
                    t!("linear-edit.of_cleared", field = named, what = what),
                    t!("linear-edit.removed_the", a = zack_i18n::lower(&named)),
                )
            }
        };
        let id = (!to.is_empty()).then_some(to);
        self.edit(ids, told, &note, |_| json!({ field: id }), f);
    }

    /// The labels of an issue as the server wants them: all of them, by `id`.
    fn label_patch(&self, names: impl Iterator<Item = String>) -> Value {
        let id = |n: String| self.db.label_ids.get(&n);
        json!({"labels": names.filter_map(id).collect::<Vec<_>>()})
    }
    fn set_label(&mut self, ids: Vec<String>, id: &str) {
        let Some(name) = self.db.labels.iter().find(|l| l.id == id) else {
            return;
        };
        let name = name.name.clone();
        let has = |i: &Issue| i.labels.contains(&name);
        let add = self.settable(&ids).iter().any(|i| !has(i));
        let ids = self.those(ids, |i| has(i) != add);
        let writes: HashMap<String, Value> = self
            .settable(&ids)
            .into_iter()
            .map(|i| {
                let rest = i.labels.iter().filter(|l| **l != name).cloned();
                let new = add.then(|| name.clone());
                (i.id.clone(), self.label_patch(rest.chain(new)))
            })
            .collect();
        let what = self.what(&ids);
        let (told, note) = match add {
            true => (
                t!("linear-edit.labeled_2", what = what, name = name),
                t!("linear-edit.added_the_label", name = name),
            ),
            false => (
                t!("linear-edit.removed_from", name = name, what = what),
                t!("linear-edit.removed_the_label", name = name),
            ),
        };
        let patch = |i: &Issue| writes[&i.id].clone();
        self.edit(&ids, told, &note, patch, |i| {
            i.labels.retain(|l| *l != name);
            if add {
                i.labels.push(name.clone());
            }
        });
    }
    /// Whether the server takes this as a name. It says so if not.
    pub(super) fn fits(&mut self, name: &str, what: &str) -> bool {
        let long = name.chars().count() > NAME;
        if long {
            let why = t!(
                "linear-edit.has_at_most_characters",
                what = what,
                name = NAME
            );
            self.warn(why, ToastAct::None);
        }
        !long && !name.is_empty()
    }
    fn new_label(&mut self, ids: Vec<String>, name: String) {
        let name = name.trim().to_string();
        if !self.fits(&name, t!("linear-edit.a_label")) || self.taken(&name, "") {
            return;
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
        self.change(
            t!("linear-edit.labeled", a = self.what(&ids), name = name),
            |db| {
                db.labels.push(label);
                db.labels.sort_by_key(|l| l.name.to_lowercase());
                for x in &ids {
                    if let Some(i) = db.issue_mut(x) {
                        i.labels.push(name.clone());
                        log(i, &me, &t!("linear-edit.added_the_label", name = name));
                    }
                }
            },
        );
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
        if !self.fits(&name, t!("linear-edit.a_label")) || self.taken(&name, id) {
            return;
        }
        let form = matches!(&self.ov, Some(Overlay::Props(x)) if x.kind == Kind::Rename(id.into()));
        let was = if form { &self.props.was } else { &old.name };
        let was = was.clone();
        // Nobody typed, or it is called that already.
        if name == was || name == old.name {
            return self.back_to_labels(id);
        }
        if self.asks(&was, &old.name, &name) {
            self.props.was = old.name;
            return;
        }
        self.change(
            t!("linear-edit.renamed_to", a = old.name, name = name),
            |db| {
                for l in db.labels.iter_mut().filter(|l| l.id == id) {
                    l.name.clone_from(&name);
                }
                db.labels.sort_by_key(|l| l.name.to_lowercase());
                for i in db.issues.iter_mut() {
                    if i.labels.contains(&old.name) {
                        let all = Arc::make_mut(i).labels.iter_mut();
                        all.filter(|l| **l == old.name)
                            .for_each(|l| l.clone_from(&name));
                    }
                }
            },
        );
        self.send("label.save", old.remote, json!({ "name": name }));
        self.back_to_labels(id);
    }
    /// Back to the list the form was opened from.
    fn back_to_labels(&mut self, id: &str) {
        if let Some(Overlay::Props(x)) = &self.ov {
            self.open_sheet(Kind::Labels, x.ids.clone());
            if let Some(Overlay::Props(x)) = &mut self.ov {
                x.sel = Some(id.into());
            }
        }
    }

    fn set_parent(&mut self, ids: Vec<String>, to: &str) {
        let ids = self.those(ids, |i| i.parent != to);
        if ids.is_empty() || (!to.is_empty() && self.db.issue(to).is_none()) {
            return;
        }
        let old: Vec<(String, String)> = self
            .settable(&ids)
            .iter()
            .map(|i| (i.id.clone(), i.parent.clone()))
            .collect();
        let parent = self.remote(to).map(|r| r.id);
        let what = self.what(&ids);
        let (told, note) = match to {
            "" => (
                if ids.len() == 1 {
                    t!("linear-edit.one_on_its_own", what = what)
                } else {
                    t!("linear-edit.many_on_their_own", what = what)
                },
                t!("linear-edit.took_it_out_of_the_issue").into(),
            ),
            to => {
                let to = self.db.called(to);
                (
                    t!("linear-edit.moved_under", what = what, to = to),
                    t!("linear-edit.made_it_a_sub_issue_of", to = to),
                )
            }
        };
        let me = self.db.me.clone();
        self.change(told, |db| {
            for (child, above) in &old {
                if let Some(i) = db.issue_mut(above) {
                    i.subs.retain(|x| x != child);
                }
                if let Some(i) = db.issue_mut(child) {
                    i.parent = to.into();
                    log(i, &me, &note);
                }
            }
            if let Some(i) = db.issue_mut(to) {
                i.subs.extend(ids.iter().cloned());
            }
        });
        for id in &ids {
            let r = self.remote(id);
            self.send("issue.update", r, json!({"patch": {"parent": parent}}));
        }
    }

    fn set_private(&mut self, ids: Vec<String>, private: bool) {
        let mut ids = self.those(ids, |i| i.private != private);
        if ids.is_empty() {
            return;
        }
        if let Some(why) = self.not_private(&ids, private) {
            return self.warn(why, ToastAct::None);
        }
        // Children first when they go private, parents first when they are shared.
        ids.sort_by_key(|x| self.depth(x));
        if private {
            ids.reverse();
        }
        let scope = if private { "private" } else { "workspace" };
        let what = self.what(&ids);
        let (told, note) = match private {
            true => (
                t!("linear-edit.only_you_can_see_now", what = what),
                t!("linear-edit.made_it_private"),
            ),
            false => (
                t!("linear-edit.everyone_in_the_workspace_can_see", what = what),
                t!("linear-edit.shared_it_with_everyone"),
            ),
        };
        let patch = |_: &Issue| json!({ "scope": scope });
        self.edit(&ids, told, note, patch, |i| i.private = private);
    }

    fn relate(&mut self, link: Link, from: Vec<String>, to: Vec<String>, remove: bool) {
        let from = self.those(from, |_| true);
        let to = self.those(to, |_| true);
        let has = |a: &str, b: &String| {
            self.db.issue(a).is_some_and(|i| match link {
                Link::Blocks => i.blocks.contains(b),
                Link::Relates => i.relates.contains(b),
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
        let (a, b) = (self.what(&from), self.what(&to));
        let text = match (link, remove) {
            (Link::Blocks, false) if from.len() == 1 && to.len() == 1 => {
                t!("linear-edit.is_blocked_by", b = b, a = a)
            }
            (Link::Blocks, false) if from.len() == 1 => t!("linear-edit.one_blocks", a = a, b = b),
            (Link::Blocks, false) => t!("linear-edit.many_block", a = a, b = b),
            (Link::Blocks, true) if from.len() == 1 => {
                t!("linear-edit.one_no_longer_blocks", a = a, b = b)
            }
            (Link::Blocks, true) => t!("linear-edit.many_no_longer_block", a = a, b = b),
            (Link::Relates, false) => t!("linear-edit.and_belong_together", a = a, b = b),
            (Link::Relates, true) => t!("linear-edit.and_no_longer_belong_together", a = a, b = b),
            (Link::Duplicate, false) => t!("linear-edit.marked_as_duplicate_of", a = a, b = b),
            (Link::Duplicate, true) => t!("linear-edit.no_longer_a_duplicate_of", a = a, b = b),
        };
        let me = self.db.me.clone();
        self.change(text, |db| {
            for (a, b) in &pairs {
                let (na, nb) = (db.called(a), db.called(b));
                let said = |what: &str, of: &str| match remove {
                    true => t!("linear-edit.removed", what = what, of = of),
                    false => t!("linear-edit.marked_it_as", what = what, of = of),
                };
                let (mine, theirs) = match link {
                    Link::Blocks => (
                        said(t!("linear-edit.blocking"), &nb),
                        said(t!("linear-edit.blocked_by"), &na),
                    ),
                    Link::Relates => (
                        said(t!("linear-edit.related_to"), &nb),
                        said(t!("linear-edit.related_to"), &na),
                    ),
                    Link::Duplicate => (
                        said(t!("linear-edit.a_duplicate_of"), &nb),
                        said(t!("linear-edit.the_same_as"), &na),
                    ),
                };
                let put = |list: &mut Vec<String>, x: &String| match remove {
                    true => list.retain(|y| y != x),
                    false => list.push(x.clone()),
                };
                if let Some(i) = db.issue_mut(a) {
                    match link {
                        Link::Blocks => put(&mut i.blocks, b),
                        Link::Relates => put(&mut i.relates, b),
                        Link::Duplicate if remove => i.duplicate.clear(),
                        Link::Duplicate => i.duplicate.clone_from(b),
                    }
                    log(i, &me, &mine);
                }
                if let Some(i) = db.issue_mut(b) {
                    if link == Link::Relates {
                        put(&mut i.relates, a);
                    }
                    log(i, &me, &theirs);
                }
            }
        });
        for (a, b) in pairs {
            if let (Some(a), Some(b)) = (self.remote(&a), self.remote(&b)) {
                let input = json!({"to": b.id, "relation": link.wire(), "remove": remove});
                self.send("issue.relate", Some(a), input);
            }
        }
    }

    /// Where a menu about one property of the open issue stands: at its chip, or at the `+` while
    /// the property has no value and so no chip.
    pub(super) fn chip(&self, p: Prop, id: &str) -> String {
        let shown = self.db.issue(id).is_some_and(|i| match p {
            Prop::Priority => i.prio > 0,
            Prop::Who => !i.who.is_empty(),
            Prop::Due => i.due.is_some(),
            Prop::Project => self.db.project(&i.project).is_some(),
            _ => true,
        });
        if shown {
            format!("prop-{p:?}")
        } else {
            "prop-more".into()
        }
    }

    fn add_sub(&mut self, id: &str) {
        let title = self.props.sub.text.trim().to_string();
        if self.fits(&title, t!("linear-edit.a_title")) && self.sub_issue(id, &title) {
            // It is in the list and on its way, so the field is for the next one.
            self.props.sub.clear();
            self.keep_begun();
        }
    }
    /// One more issue inside this one. False if that is gone.
    pub(super) fn sub_issue(&mut self, id: &str, title: &str) -> bool {
        let Some(above) = self.db.issue(id).cloned() else {
            return false;
        };
        self.seq += 1;
        let (new, remote) = self.new_issue_id();
        let key = new.clone();
        let issue = Issue {
            project: above.project.clone(),
            side: above.side,
            sided: above.sided,
            parent: above.id.clone(),
            private: above.private,
            creator: self.db.me.clone(),
            up: "now".into(),
            remote,
            ..Issue::new(&new, title, Stored::Triage)
        };
        let me = self.db.me.clone();
        let told = t!("linear-edit.sub_issue_added_to", a = above.called());
        self.change(told, |db| {
            db.issues.push(Arc::new(issue));
            if let Some(i) = db.issue_mut(&above.id) {
                i.subs.push(new);
                log(
                    i,
                    &me,
                    &t!("linear-edit.added_the_sub_issue", title = title),
                );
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
        true
    }
}
