//! What a person changes about a project, its milestones and cycles where they stand, and what they
//! drag on the timeline.
use super::*;
use crate::actions::{On, Row};
use chrono::{Datelike, Days, NaiveDate};
use rune::KeyEvent;
use std::collections::{BTreeMap, HashSet};
use zack_proto::when;

/// Every action of this part. `Act::Plan` carries it. Projects go by their ID, and so do milestones
/// and cycles.
#[derive(Clone, Debug)]
pub enum Do {
    /// Type in the name of a project, on its page.
    Name(String),
    Goal(String),
    Prefix(String),
    LeadMenu(String),
    Lead(String, String),
    Day(String, End),
    KindMenu(String),
    Kind(String, Tier),
    ColorMenu(String),
    Color(String, Bead),
    NewMilestone(String),
    MilestoneMenu(String),
    EditMilestone(String, Part),
    ArchiveMilestone(String),
    /// A cycle of this project. Empty: of the whole workspace.
    NewCycle(String),
    CycleMenu(String),
    EditCycle(String, Part),
    ArchiveCycle(String),
    /// Whether the cycle in the open form belongs to its project or to everybody.
    Own(bool),
    /// Take the day away in the open form.
    NoDay,
    /// Enter in the open form.
    Save,
    /// The cycles that are over.
    Earlier,
    /// What stands folded below the head of a project page. Again closes it.
    Below(String, Below),
    /// The issues and milestones of a project on the timeline.
    Unfold(String),
    Scale(Scale),
    Today,
    /// What was dragged stays where it was put.
    Put(Drag),
}
/// What a project has besides its issues. One of them is open at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Below {
    Pages,
    Said,
    Worth,
}
impl From<Do> for Act {
    fn from(act: Do) -> Self {
        Act::Plan(act)
    }
}
impl Do {
    /// See `State::named`.
    pub(super) fn named(self, db: &Db) -> Self {
        let p = |id: String| db.project(&id).map_or(id, |p| p.id.clone());
        match self {
            Do::Name(i) => Do::Name(p(i)),
            Do::Goal(i) => Do::Goal(p(i)),
            Do::Prefix(i) => Do::Prefix(p(i)),
            Do::LeadMenu(i) => Do::LeadMenu(p(i)),
            Do::Lead(i, v) => Do::Lead(p(i), v),
            Do::Day(i, v) => Do::Day(p(i), v),
            Do::KindMenu(i) => Do::KindMenu(p(i)),
            Do::Kind(i, v) => Do::Kind(p(i), v),
            Do::ColorMenu(i) => Do::ColorMenu(p(i)),
            Do::Color(i, v) => Do::Color(p(i), v),
            Do::NewMilestone(i) => Do::NewMilestone(p(i)),
            Do::NewCycle(i) => Do::NewCycle(p(i)),
            Do::Unfold(i) => Do::Unfold(p(i)),
            Do::Below(i, v) => Do::Below(p(i), v),
            Do::Put(d) => Do::Put(d.named(db)),
            x => x,
        }
    }
}

/// The two days of a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum End {
    Start,
    Target,
}
/// What an edit is about: the name or the day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Part {
    Name,
    Day,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Tier {
    Company,
    Product,
    Consulting,
}
impl Tier {
    pub const ALL: [Tier; 3] = [Tier::Company, Tier::Product, Tier::Consulting];
    pub fn wire(self) -> &'static str {
        match self {
            Tier::Company => "firma",
            Tier::Product => "produkt",
            Tier::Consulting => "beratung",
        }
    }
    pub fn name(self) -> &'static str {
        tier(self.wire())
    }
}

/// How much of the calendar the timeline shows at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    Years,
    Quarters,
    Months,
    Weeks,
    Days,
}
impl Scale {
    pub const ALL: [Scale; 5] = [
        Scale::Years,
        Scale::Quarters,
        Scale::Months,
        Scale::Weeks,
        Scale::Days,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Scale::Years => t!("linear-edit.years"),
            Scale::Quarters => t!("linear-edit.quarters"),
            Scale::Months => t!("linear-edit.months"),
            Scale::Weeks => t!("linear-edit.weeks"),
            Scale::Days => t!("linear-edit.days"),
        }
    }
    pub fn days(self) -> f32 {
        match self {
            Scale::Years => 1461.0,
            Scale::Quarters => 547.0,
            Scale::Months => Span::OPENS.days,
            Scale::Weeks => 42.0,
            Scale::Days => 10.0,
        }
    }
    /// The one that a zoomed timeline is closest to.
    pub fn of(span: Span) -> Self {
        let off = |s: &Scale| (span.days / s.days()).ln().abs();
        let all = Self::ALL.into_iter();
        all.min_by(|a, b| off(a).total_cmp(&off(b)))
            .unwrap_or(Scale::Months)
    }
}

/// What can be dragged on the timeline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bar {
    Project(String),
    Milestone(String),
    /// By its lasting ID.
    Issue(String),
}
/// Something on the timeline, and the days it has now or gets. None: that day is not touched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drag {
    pub of: Bar,
    pub from: Option<i32>,
    pub to: Option<i32>,
}
impl Drag {
    fn named(mut self, db: &Db) -> Self {
        if let Bar::Project(id) = &mut self.of
            && let Some(p) = db.project(id)
        {
            id.clone_from(&p.id);
        }
        self
    }
}

/// The small form that is open. What is typed in it stands in [`Local`].
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Sheet {
    Day {
        project: String,
        end: End,
    },
    /// "Beta friday" is a name and a day.
    NewMilestone {
        project: String,
    },
    Milestone {
        id: String,
        part: Part,
    },
    NewCycle {
        /// Where it was opened. Empty on the page of all projects.
        project: String,
        /// Belongs to that project and not to the whole workspace.
        own: bool,
    },
    Cycle {
        id: String,
        part: Part,
    },
    /// Issues that would stand in the way of another kind.
    Sides {
        project: String,
        to: Tier,
    },
}
impl Sheet {
    /// Where it starts: in its field, or on the button that answers the question.
    pub fn field(&self) -> &'static str {
        match self {
            Sheet::Sides { .. } => "plan-save",
            _ => "plan-input",
        }
    }
    /// The project it is about, or none for the whole workspace.
    pub(super) fn project(&mut self) -> Option<&mut String> {
        match self {
            Sheet::Day { project, .. }
            | Sheet::NewMilestone { project }
            | Sheet::NewCycle { project, .. }
            | Sheet::Sides { project, .. } => Some(project),
            Sheet::Milestone { .. } | Sheet::Cycle { .. } => None,
        }
    }
    /// The element it hangs on.
    pub fn anchor(&self) -> String {
        match self {
            Sheet::Day { end, .. } => match end {
                End::Start => "plan-start".into(),
                End::Target => "plan-target".into(),
            },
            Sheet::NewMilestone { .. } => "new-milestone".into(),
            Sheet::Milestone { id, .. } => format!("milestone-{id}"),
            Sheet::NewCycle { project, .. } if project.is_empty() => "new-cycle".into(),
            Sheet::NewCycle { .. } => "own-cycle".into(),
            Sheet::Sides { .. } => "plan-kind".into(),
            Sheet::Cycle { id, .. } => format!("cycle-{id}"),
        }
    }
}

/// What this part remembers while the window is open.
#[derive(Clone, Debug, Default)]
pub struct Local {
    /// The project whose name or goal is being typed, and which of the two.
    pub typing: Option<(String, Typing)>,
    pub words: TextEdit,
    /// The words before anybody typed.
    was: String,
    /// The field of the open form, and the days of a cycle.
    pub text: TextEdit,
    pub days: TextEdit,
    /// What the two said before anybody typed.
    first: [String; 2],
    /// The name or the day of what the form changes, when it opened.
    stood: String,
    /// The cycles that are over are unfolded.
    pub earlier: bool,
    pub below: Option<(String, Below)>,
    /// Projects whose issues stand on the timeline.
    pub open: HashSet<String>,
    /// What stood there when the field or the form opened. News that comes while a person types is
    /// not what they changed.
    seen: Option<sync::Seen>,
    /// Words of the last window that were never saved, by project and field.
    pub(super) begun: BTreeMap<String, String>,
}
impl Local {
    /// Somebody typed in the form.
    pub(super) fn touched(&self, x: &Sheet) -> bool {
        let same = self.text.text == self.first[0] && self.days.text == self.first[1];
        !same && !matches!(x, Sheet::Sides { .. })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typing {
    Name,
    Goal,
    Prefix,
}
impl Typing {
    pub(super) fn field(self) -> &'static str {
        match self {
            Typing::Name => "plan-name",
            Typing::Goal => "plan-goal",
            Typing::Prefix => "plan-prefix",
        }
    }
    fn slot(self, project: &str) -> String {
        match self {
            Typing::Name => format!("name {project}"),
            Typing::Goal => format!("goal {project}"),
            Typing::Prefix => format!("prefix:{project}"),
        }
    }
}

/// What the open form would save, or why it cannot.
#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// Nothing typed yet.
    Nothing,
    Day(NaiveDate),
    Named(String, Option<NaiveDate>),
    Span(String, NaiveDate, NaiveDate),
    No(String),
}

// ── Days ───────────────────────────────────────────────────────────────────

/// A day in words, with nothing else beside it. [`when::find`] reads what lies ahead. A project may
/// have started, so here a day that has passed counts as well.
pub fn read_day(text: &str, today: NaiveDate) -> Option<NaiveDate> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Ok(d) = text.parse() {
        return Some(d);
    }
    if let Ok(d) = NaiveDate::parse_from_str(text, "%b %d %Y") {
        return Some(d);
    }
    [0, 90, 180, 270, 360]
        .into_iter()
        .filter_map(|n| today.checked_sub_days(Days::new(n)))
        .find_map(|from| {
            let found = || when::find(text, from).filter(|f| f.rest.trim().is_empty());
            when::day(text, from).or_else(|| Some(found()?.day))
        })
}
/// "Beta friday". In a sentence that could be somebody's name, here the day ends the line.
fn named_day(text: &str, today: NaiveDate) -> Option<(String, NaiveDate)> {
    if let Some(f) = when::find(text, today) {
        let rest: Vec<&str> = f.rest.split_whitespace().collect();
        return Some((rest.join(" "), f.day));
    }
    // "Release 2.1" is a version.
    let number = |day: &str| day.trim().parse::<f64>().is_ok();
    let cuts = text.match_indices(' ').map(|(at, _)| text.split_at(at));
    let cuts = cuts.filter(|(name, day)| !name.trim().is_empty() && !number(day));
    cuts.into_iter()
        .find_map(|(name, day)| Some((name.trim().to_string(), when::day(day, today)?)))
}
/// "Jan 4 to Jan 17", also "4.1. - 17.1.".
pub fn read_days(text: &str, today: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
    [" to ", " bis ", " - ", " – "].iter().find_map(|cut| {
        let (a, b) = text.split_once(cut)?;
        let (start, end) = (read_day(a, today)?, read_day(b, today)?);
        // In January "Dec 28 to Jan 10" began last year.
        let before = || read_day(a, today.checked_sub_days(Days::new(180))?);
        let start = if end < start {
            before().filter(|d| *d <= end).unwrap_or(start)
        } else {
            start
        };
        Some((start, end))
    })
}
/// The first characters, at most as many as the server takes for a name.
fn name(s: &str) -> String {
    s.chars().take(180).collect()
}
/// A name in a message. It leaves room for what happened.
pub fn brief(name: &str) -> String {
    let short: String = name.chars().take(32).collect();
    match short == name {
        true => short,
        false => format!("{}…", short.trim_end()),
    }
}

// ── Rows ───────────────────────────────────────────────────────────────────

/// What a right-click, a key and Cmd K offer.
pub fn rows(s: &State, on: &On) -> Vec<Row> {
    let row = |icon, name: &str, also, group, act: Do| Row {
        glyph: Glyph::Icon(icon),
        name: name.into(),
        keys: "",
        also,
        group,
        act: act.into(),
    };
    match on {
        On::Project(id) if s.db.project(id).is_some() => {
            let id = || s.db.lasting_project(id);
            let day = "date datum tag";
            let worth = (s.db.is_admin() && !s.off(zack_proto::parts::Part::Time)).then(|| {
                row(
                    &icons::CLOCK,
                    t!("calm.rate_and_budget"),
                    t!("time.billable"),
                    1,
                    Do::Below(id(), Below::Worth),
                )
            });
            let mut all = vec![
                row(
                    &icons::PROJECT,
                    t!("actions.rename"),
                    "name umbenennen",
                    1,
                    Do::Name(id()),
                ),
                row(
                    &icons::PAGE,
                    t!("inspector.goal"),
                    "ziel",
                    1,
                    Do::Goal(id()),
                ),
                row(
                    &icons::PROJECT,
                    t!("card.issue_prefix"),
                    "prefix",
                    1,
                    Do::Prefix(id()),
                ),
                row(
                    &icons::USER,
                    t!("linear-edit.lead"),
                    "owner leitung",
                    1,
                    Do::LeadMenu(id()),
                ),
                row(
                    &icons::CLOCK,
                    t!("overlays.start_date"),
                    day,
                    1,
                    Do::Day(id(), End::Start),
                ),
                row(
                    &icons::CALENDAR,
                    t!("state.target_date"),
                    day,
                    1,
                    Do::Day(id(), End::Target),
                ),
                row(
                    &icons::ISSUES,
                    t!("state.kind"),
                    t!("linear-edit.company_product_consulting_art"),
                    1,
                    Do::KindMenu(id()),
                ),
                row(
                    &icons::PALETTE,
                    t!("linear-edit.color"),
                    "farbe",
                    1,
                    Do::ColorMenu(id()),
                ),
                row(
                    &icons::MILESTONE,
                    t!("linear-edit.new_milestone"),
                    "meilenstein",
                    2,
                    Do::NewMilestone(id()),
                ),
                row(
                    &icons::CYCLE,
                    t!("linear-edit.new_cycle"),
                    t!("linear-edit.sprint_zyklus"),
                    2,
                    Do::NewCycle(id()),
                ),
            ];
            all.extend(worth);
            all
        }
        On::Milestone(id) if s.milestone(id).is_some() => {
            let edit = |part| Do::EditMilestone(id.clone(), part);
            vec![
                row(
                    &icons::MILESTONE,
                    t!("actions.rename"),
                    "name umbenennen",
                    1,
                    edit(Part::Name),
                ),
                row(
                    &icons::CALENDAR,
                    t!("linear-edit.change_day"),
                    t!("linear-edit.date_due_datum_tag"),
                    1,
                    edit(Part::Day),
                ),
                row(
                    &icons::ARCHIVE,
                    t!("linear-edit.close_milestone"),
                    t!("linear-edit.delete_remove_archive_archivieren"),
                    9,
                    Do::ArchiveMilestone(id.clone()),
                ),
            ]
        }
        On::Cycle(id) if s.cycle(id).is_some() => {
            let edit = |part| Do::EditCycle(id.clone(), part);
            vec![
                row(
                    &icons::CYCLE,
                    t!("actions.rename"),
                    "name umbenennen",
                    1,
                    edit(Part::Name),
                ),
                row(
                    &icons::CALENDAR,
                    t!("linear-edit.change_days"),
                    "date datum tage",
                    1,
                    edit(Part::Day),
                ),
                row(
                    &icons::ARCHIVE,
                    t!("linear-edit.close_cycle"),
                    t!("linear-edit.delete_remove_archive_archivieren"),
                    9,
                    Do::ArchiveCycle(id.clone()),
                ),
            ]
        }
        _ => vec![],
    }
}

/// Keys of the open form. Its fields take the rest. Enter says yes to the question, unless somebody
/// went to Cancel.
pub fn key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    let sides = matches!(s.ov, Some(Overlay::Plan(Sheet::Sides { .. })));
    if sides && e.key == rune::Key::Enter && tx.focused() != Some("plan-cancel") {
        s.pointer = false;
        tx.instant();
        s.run(Act::Plan(Do::Save), tx);
        return true;
    }
    false
}

/// Those with a day in order, the others behind them.
fn sort_milestones(p: &mut Project, mut all: Vec<Milestone>) {
    all.sort_by(|a, b| (a.day, &a.name).cmp(&(b.day, &b.name)));
    (p.ms, p.undated) = all.into_iter().partition(|m| !m.date.is_empty());
}

impl State {
    pub fn milestone(&self, id: &str) -> Option<(&Project, &Milestone)> {
        self.db
            .projects
            .iter()
            .find_map(|p| Some((p, p.milestones().find(|m| m.id == id)?)))
    }
    pub fn cycle(&self, id: &str) -> Option<&Cycle> {
        self.db.cycles.iter().find(|c| c.id == id)
    }
    fn day_at(&self, d: NaiveDate) -> i32 {
        self.due_on(d).day
    }
    /// "Jan 9", with the year when that could be another one: more than four months ago, or more
    /// than eight ahead.
    pub fn say_day(&self, d: NaiveDate) -> String {
        let near = (-120..=240).contains(&(d - self.today()).num_days());
        let day = d.format(if near { "%b %-d" } else { "%b %-d %Y" });
        worded(&day.to_string()).into()
    }
    /// "Fri, Jan 8".
    pub fn say_weekday(&self, d: NaiveDate) -> String {
        let near = (-120..=240).contains(&(d - self.today()).num_days());
        match near {
            true => worded(&d.format("%a, %b %-d").to_string()).into(),
            false => self.say_day(d),
        }
    }
    /// The same for a day of the timeline.
    pub fn said_on(&self, day: i32) -> String {
        self.say_day(self.db.timeline.date(day))
    }
    /// How a day stands in a field. Reading it again gives the same day.
    fn write_day(&self, d: NaiveDate) -> String {
        let short = d.format("%b %-d").to_string();
        if read_day(&short, self.today()) == Some(d) {
            return short;
        }
        d.format("%b %-d %Y").to_string()
    }
    fn write_days(&self, a: NaiveDate, b: NaiveDate) -> String {
        t!(
            "linear-edit.to",
            a = self.write_day(a),
            b = self.write_day(b)
        )
    }
    /// First and last day of a project, as far as somebody set them.
    pub fn ends(&self, p: &Project) -> (Option<NaiveDate>, Option<NaiveDate>) {
        let date = |d| self.db.timeline.date(d);
        (p.started.then(|| date(p.from)), p.to.map(date))
    }
    /// Issues that carry a side, which only a product has.
    pub fn sided(&self, project: &str) -> Vec<String> {
        let all = self.db.issues.iter();
        all.filter(|i| i.project == project && i.sided)
            .map(|i| i.id.clone())
            .collect()
    }

    // ── Typed text ─────────────────────────────────────────────────────────

    fn type_in(&mut self, id: String, what: Typing) {
        self.commit_project();
        self.visit(&id);
        let Some(p) = self.db.project(&id) else {
            return;
        };
        let text = match what {
            Typing::Name => p.name.clone(),
            Typing::Goal => p.goal.clone(),
            Typing::Prefix => p.prefix.clone().unwrap_or_default(),
        };
        let remote = p.remote.clone();
        let begun = self
            .plan
            .begun
            .remove(&what.slot(&self.db.lasting_project(&id)));
        self.see(remote);
        self.plan.words = TextEdit::new(begun.unwrap_or_else(|| text.clone()));
        self.plan.was = text;
        self.plan.typing = Some((id, what));
    }
    fn see(&mut self, remote: Option<Remote>) {
        let live = self.live.as_ref();
        self.plan.seen = remote.and_then(|r| live.map(|h| h.seen("project.save", &r.id)));
    }
    /// What is typed in the name or the goal and was not saved yet, by project and field.
    pub(super) fn begun_plans(&self) -> BTreeMap<String, String> {
        let mut all = self.plan.begun.clone();
        if let Some((id, what)) = &self.plan.typing
            && self.plan.words.text.trim() != self.plan.was.trim()
        {
            let slot = what.slot(&self.db.lasting_project(id));
            all.insert(slot, self.plan.words.text.clone());
        }
        all
    }
    /// Write back the name or the goal once the person leaves the field.
    pub(super) fn commit_project(&mut self) {
        let Some((id, what)) = self.plan.typing.take() else {
            return;
        };
        let text = self.plan.words.text.trim().to_string();
        let Some(p) = self.db.project(&id).cloned() else {
            return;
        };
        if text == self.plan.was.trim() {
            return;
        }
        match what {
            // A project without a name cannot be found again.
            Typing::Name if text.is_empty() => {}
            Typing::Name => {
                let name = name(&text);
                let msg = t!("linear-edit.renamed", a = brief(&name));
                let patch = json!({ "name": name });
                self.save_project(&p, msg, patch, |p| p.name = name);
            }
            Typing::Prefix => {
                let prefix = (!text.is_empty()).then(|| text.to_ascii_uppercase());
                if let Some(key) = &prefix {
                    if !zack_proto::valid_issue_prefix(key) {
                        return self.warn(t!("linear-edit.bad_prefix"), ToastAct::None);
                    }
                    if self
                        .db
                        .projects
                        .iter()
                        .any(|other| other.id != p.id && other.prefix.as_ref() == Some(key))
                    {
                        return self.warn(t!("linear-edit.prefix_taken"), ToastAct::None);
                    }
                }
                if p.prefix != prefix {
                    let msg = t!("linear-edit.prefix_changed", a = brief(&p.name));
                    self.save_project(&p, msg, json!({"prefix":prefix}), |p| p.prefix = prefix);
                }
            }
            Typing::Goal => {
                let goal = match text.is_empty() {
                    true => Value::Null,
                    false => json!(text),
                };
                let msg = t!("linear-edit.goal_of_changed", a = brief(&p.name));
                self.save_project(&p, msg, json!({ "goal": goal }), |p| p.goal = text);
            }
        }
    }
    /// Drop references to things that no longer exist.
    pub(super) fn repair_project(&mut self) {
        let gone = |p: &str| self.db.project(p).is_none();
        if self.plan.typing.as_ref().is_some_and(|(p, _)| gone(p)) {
            self.plan.typing = None;
        }
        let Some(Overlay::Plan(sheet)) = &self.ov else {
            return;
        };
        let gone = match sheet {
            Sheet::Day { project, .. }
            | Sheet::NewMilestone { project }
            | Sheet::Sides { project, .. } => gone(project),
            Sheet::NewCycle { project, .. } => !project.is_empty() && gone(project),
            Sheet::Milestone { id, .. } => self.milestone(id).is_none(),
            Sheet::Cycle { id, .. } => self.cycle(id).is_none(),
        };
        if gone {
            self.ov = None;
            self.menu_lost = true;
            self.warn(target::LOST, ToastAct::None);
        }
    }
    /// What the open form would save. The form says it while the person types.
    pub fn said(&self, sheet: &Sheet) -> Said {
        let today = self.today();
        let text = self.plan.text.text.trim();
        let no_day = || Said::No(t!("linear-edit.no_day_in_that_try_friday").into());
        match sheet {
            Sheet::Sides { .. } => Said::Nothing,
            _ if text.is_empty() => Said::Nothing,
            Sheet::Day { project, end } => {
                let Some(d) = read_day(text, today) else {
                    return no_day();
                };
                let Some(p) = self.db.project(project) else {
                    return Said::Nothing;
                };
                let (start, target) = match (*end, self.ends(p)) {
                    (End::Start, (_, target)) => (Some(d), target),
                    (End::Target, (start, _)) => (start, Some(d)),
                };
                match (start, target) {
                    (Some(a), Some(b)) if b < a => self.backwards(a, b),
                    _ => Said::Day(d),
                }
            }
            Sheet::Milestone {
                part: Part::Day, ..
            } => read_day(text, today).map_or_else(no_day, Said::Day),
            Sheet::Milestone { .. }
            | Sheet::Cycle {
                part: Part::Name, ..
            } => Said::Named(name(text), None),
            Sheet::NewMilestone { .. } => match named_day(text, today) {
                _ if when::day(text, today).is_some() => {
                    Said::No(t!("linear-edit.give_it_a_name_as_well").into())
                }
                Some((rest, day)) => match name(rest.trim_end_matches(',')) {
                    x if x.is_empty() => Said::No(t!("linear-edit.give_it_a_name_as_well").into()),
                    x => Said::Named(x, Some(day)),
                },
                None => Said::Named(name(text), None),
            },
            Sheet::Cycle {
                part: Part::Day, ..
            } => self.said_days(String::new(), text),
            Sheet::NewCycle { .. } => self.said_days(name(text), &self.plan.days.text),
        }
    }
    fn said_days(&self, name: String, days: &str) -> Said {
        match read_days(days, self.today()) {
            None => Said::No(t!("linear-edit.two_days_please_like_jan_4").into()),
            Some((a, b)) if b < a => self.backwards(a, b),
            Some((a, b)) if a == b => {
                Said::No(t!("linear-edit.a_cycle_takes_more_than_one").into())
            }
            Some((a, b)) => Said::Span(name, a, b),
        }
    }
    fn backwards(&self, start: NaiveDate, end: NaiveDate) -> Said {
        let (start, end) = (self.say_day(start), self.say_day(end));
        Said::No(t!(
            "linear-edit.the_end_is_before_the_start",
            end = end,
            start = start
        ))
    }

    // ── Writing ────────────────────────────────────────────────────────────

    /// One change to one project. Only the touched fields travel, `null` clears one.
    fn save_project(
        &mut self,
        p: &Project,
        msg: String,
        patch: Value,
        f: impl FnOnce(&mut Project),
    ) {
        self.change(msg, |db| {
            if let Some(p) = db.projects.row(|x| x.id == p.id) {
                f(p);
            }
        });
        let seen = self.plan.seen.take();
        self.send_seen("project.save", p.remote.clone(), patch, seen);
    }
    fn save_milestone(&mut self, id: &str, msg: String, patch: Value, f: impl Fn(&mut Milestone)) {
        let Some(remote) = self.milestone(id).map(|(_, m)| m.remote.clone()) else {
            return;
        };
        self.change(msg, |db| {
            if let Some(p) = db.projects.row(|p| p.milestones().any(|m| m.id == id)) {
                let all = p.ms.drain(..).chain(p.undated.drain(..));
                let mut all: Vec<Milestone> = all.collect();
                all.iter_mut().filter(|m| m.id == id).for_each(&f);
                sort_milestones(p, all);
            }
        });
        self.plan.seen = None;
        self.send("milestone.save", remote, patch);
    }
    fn save_cycle(&mut self, id: &str, msg: String, patch: Value, f: impl FnOnce(&mut Cycle)) {
        let Some(remote) = self.cycle(id).map(|c| c.remote.clone()) else {
            return;
        };
        self.change(msg, |db| {
            if let Some(c) = db.cycles.row(|c| c.id == id) {
                f(c);
            }
        });
        self.plan.seen = None;
        self.send("cycle.save", remote, patch);
    }
    /// The new kind. Issues of a product carry a side the server wants gone first.
    fn set_kind(&mut self, id: &str, to: Tier, clear: bool) {
        let Some(p) = self.db.project(id).filter(|p| p.tier != to.wire()).cloned() else {
            return;
        };
        let sided = match to {
            Tier::Product => vec![],
            _ => self.sided(id),
        };
        if !sided.is_empty() && !clear {
            self.visit(id);
            let project = id.into();
            self.ov = Some(Overlay::Plan(Sheet::Sides { project, to }));
            return;
        }
        let remotes: Vec<_> = sided.iter().map(|i| self.remote(i)).collect();
        let msg = t!("linear-edit.changed_to", a = brief(&p.name), b = to.name());
        self.change(msg, |db| {
            for id in &sided {
                if let Some(i) = db.issue_mut(id) {
                    (i.sided, i.side) = (false, Side::Product);
                }
            }
            if let Some(p) = db.projects.row(|p| p.id == id) {
                p.tier = to.wire().into();
                p.product = to == Tier::Product;
            }
        });
        for r in remotes {
            self.send("issue.update", r, json!({"patch": {"side": null}}));
        }
        let mut patch = json!({"tier": to.wire()});
        if to != Tier::Product {
            patch["side"] = Value::Null;
        }
        self.send("project.save", p.remote, patch);
    }
    /// The next two weeks behind the last cycle of the same project, or of the whole workspace.
    pub fn next_cycle(&self, project: &str) -> (String, NaiveDate, NaiveDate) {
        let today = self.today();
        let mine = self.db.cycles.iter().filter(|c| c.project == project);
        let last = mine.max_by_key(|c| c.to);
        let monday = (7 - today.weekday().num_days_from_monday()) % 7;
        let free = today + Days::new(monday.into());
        let behind = last.map(|c| self.db.timeline.date(c.to + 1));
        let start = behind.filter(|d| *d >= today).unwrap_or(free);
        let name = last.map_or("Cycle 1".to_string(), |c| {
            let head = c.name.trim_end_matches(|x: char| x.is_ascii_digit());
            match c.name[head.len()..].parse::<u64>() {
                Ok(n) => format!("{head}{}", n.saturating_add(1)),
                Err(_) => format!("{} 2", c.name),
            }
        });
        (name, start, start + Days::new(13))
    }
    fn propose_cycle(&mut self, project: &str) {
        let (name, a, b) = self.next_cycle(project);
        let new = [name, self.write_days(a, b)];
        self.plan.text = TextEdit::new(&new[0]);
        self.plan.days = TextEdit::new(&new[1]);
        self.plan.first = new;
    }

    fn save_sheet(&mut self, sheet: Sheet) {
        let said = self.said(&sheet);
        if matches!(said, Said::No(_)) {
            return;
        }
        if matches!(sheet, Sheet::Milestone { .. } | Sheet::Cycle { .. }) {
            // Nobody typed, so there is nothing to put over what others may have written since.
            if !self.plan.touched(&sheet) {
                self.ov = None;
                return;
            }
            let (was, now) = (self.plan.stood.clone(), self.said_now(&sheet));
            let new = self.plan.text.text.trim().to_string();
            if self.asks(&was, &now, &new) {
                self.plan.stood = now;
                return;
            }
        }
        // Enter in an empty field means "leave it as it is".
        self.ov = None;
        match (sheet, said) {
            (Sheet::Sides { project, to }, _) => self.set_kind(&project, to, true),
            (Sheet::Day { project, end }, Said::Day(d)) => self.set_day(&project, end, Some(d)),
            (Sheet::NewMilestone { project }, Said::Named(name, day)) => {
                self.add_milestone(&project, name, day);
            }
            (Sheet::Milestone { id, .. }, Said::Named(name, _)) => {
                if self.milestone(&id).is_some_and(|(_, m)| m.name != name) {
                    let msg = t!("linear-edit.renamed", a = brief(&name));
                    let patch = json!({ "name": name });
                    self.save_milestone(&id, msg, patch, |m| m.name.clone_from(&name));
                }
            }
            (Sheet::Milestone { id, .. }, Said::Day(d)) => self.set_milestone_day(&id, Some(d)),
            (Sheet::NewCycle { project, own }, Said::Span(name, a, b)) => {
                self.add_cycle(if own { project } else { String::new() }, name, a, b);
            }
            (Sheet::Cycle { id, .. }, Said::Named(name, _)) => {
                if self.cycle(&id).is_some_and(|c| c.name != name) {
                    let msg = t!("linear-edit.renamed", a = brief(&name));
                    let patch = json!({ "name": name });
                    self.save_cycle(&id, msg, patch, |c| c.name = name);
                }
            }
            (Sheet::Cycle { id, .. }, Said::Span(_, a, b)) => {
                let (from, to) = (self.day_at(a), self.day_at(b));
                let Some(c) = self.cycle(&id).filter(|c| (c.from, c.to) != (from, to)) else {
                    return;
                };
                let days = (self.say_day(a), self.say_day(b));
                let msg = t!(
                    "linear-edit.is_from_to",
                    a = brief(&c.name),
                    b = days.0,
                    c = days.1
                );
                let patch = json!({"start": a.to_string(), "end": b.to_string()});
                self.save_cycle(&id, msg, patch, |c| {
                    (c.from, c.to) = (from, to);
                    c.dates = short_days(a, b);
                });
            }
            _ => {}
        }
    }
    fn set_day(&mut self, project: &str, end: End, day: Option<NaiveDate>) {
        let Some(p) = self.db.project(project).cloned() else {
            return;
        };
        let now = self.ends(&p);
        let (now, field) = match end {
            End::Start => (now.0, "start_date"),
            End::Target => (now.1, "target_date"),
        };
        if now == day {
            return;
        }
        let who = brief(&p.name);
        let msg = match (day, end) {
            (Some(d), End::Start) => {
                t!("linear-edit.starts_2", a = who, b = self.say_day(d))
            }
            (Some(d), End::Target) => t!("state.ends", name = who, date = self.say_day(d)),
            (None, End::Start) => t!("linear-edit.has_no_start", who = who),
            (None, End::Target) => t!("linear-edit.has_no_target", who = who),
        };
        let patch = json!({field: day.map(|d| d.to_string())});
        let at = day.map(|d| self.day_at(d));
        let today = self.db.timeline.today;
        self.save_project(&p, msg, patch, |p| match end {
            End::Start => (p.started, p.from) = (at.is_some(), at.unwrap_or(today)),
            End::Target => {
                p.target = day.map(target_words).unwrap_or_default();
                p.to = at;
            }
        });
    }
    pub(super) fn add_milestone(&mut self, project: &str, name: String, day: Option<NaiveDate>) {
        let (id, remote) = own_id();
        let new = Milestone {
            id: id.clone(),
            name: name.clone(),
            date: day.map(short_day).unwrap_or_default(),
            day: day.map_or(0, |d| self.day_at(d)),
            remote,
        };
        let mut input =
            json!({"id": id, "expected": "0", "project": self.project_id(project), "name": name});
        if let Some(d) = day {
            input["due_on"] = json!(d.to_string());
        }
        self.create(&brief(&name), |db| {
            if let Some(p) = db.projects.row(|p| p.id == project) {
                let all = p.ms.drain(..).chain(p.undated.drain(..)).chain([new]);
                let all = all.collect();
                sort_milestones(p, all);
            }
        });
        self.send("milestone.save", None, input);
    }
    fn set_milestone_day(&mut self, id: &str, day: Option<NaiveDate>) {
        let Some((_, m)) = self.milestone(id) else {
            return;
        };
        let at = day.map(|d| self.day_at(d));
        if at == (!m.date.is_empty()).then_some(m.day) {
            return;
        }
        let msg = match day {
            Some(d) => t!(
                "linear-edit.is_due_2",
                a = brief(&m.name),
                b = self.say_day(d)
            ),
            None => t!("linear-edit.has_no_day", a = brief(&m.name)),
        };
        let patch = json!({"due_on": day.map(|d| d.to_string())});
        self.save_milestone(id, msg, patch, |m| {
            m.date = day.map(short_day).unwrap_or_default();
            m.day = at.unwrap_or(0);
        });
    }
    fn add_cycle(&mut self, project: String, name: String, a: NaiveDate, b: NaiveDate) {
        let (id, remote) = own_id();
        let mut input = json!({"id": id, "expected": "0", "name": name, "start": a.to_string(),
            "end": b.to_string()});
        if !project.is_empty() {
            input["project"] = self.project_id(&project);
        }
        let new = Cycle {
            id,
            project,
            from: self.day_at(a),
            to: self.day_at(b),
            remote,
            name: name.clone(),
            dates: short_days(a, b),
        };
        self.create(&brief(&name), |db| db.cycles.push(new));
        self.send("cycle.save", None, input);
    }

    /// What was dragged on the timeline. Days that stay the same are not sent.
    fn dropped(&mut self, d: Drag) {
        let date = |day: i32| self.db.timeline.date(day);
        let (from, to) = (d.from.map(date), d.to.map(date));
        match d.of {
            Bar::Milestone(id) => self.set_milestone_day(&id, to.or(from)),
            Bar::Project(id) => {
                let Some(p) = self.db.project(&id).cloned() else {
                    return;
                };
                let now = self.ends(&p);
                let (from, to) = (
                    from.filter(|d| now.0 != Some(*d)),
                    to.filter(|d| now.1 != Some(*d)),
                );
                let (Some(from), Some(to)) = (from, to) else {
                    match (from, to) {
                        (Some(d), None) => self.set_day(&id, End::Start, Some(d)),
                        (None, Some(d)) => self.set_day(&id, End::Target, Some(d)),
                        _ => {}
                    }
                    return;
                };
                let days = (self.say_day(from), self.say_day(to));
                let msg = t!(
                    "linear-edit.is_from_to",
                    a = brief(&p.name),
                    b = days.0,
                    c = days.1
                );
                let patch = json!({"start_date": from.to_string(), "target_date": to.to_string()});
                self.save_project(&p, msg, patch, |p| {
                    (p.started, p.from, p.to) = (true, d.from.unwrap_or(p.from), d.to);
                    p.target = target_words(to);
                });
            }
            Bar::Issue(id) => {
                let Some(i) = self.db.issue(&id).filter(|i| !i.draft).cloned() else {
                    return;
                };
                let same = |d: &Option<Due>, day: &NaiveDate| {
                    d.as_ref().is_some_and(|d| d.day == self.day_at(*day))
                };
                let from = from.filter(|d| !same(&i.planned, d));
                let to = to.filter(|d| !same(&i.due, d));
                let mut patch = json!({});
                let mut told = vec![];
                if let Some(d) = from {
                    patch["planned_on"] = json!(d.to_string());
                    told.push(t!("linear-edit.starts", a = self.say_day(d)));
                }
                if let Some(d) = to {
                    patch["due_on"] = json!(d.to_string());
                    told.push(t!("linear-edit.is_due", a = self.say_day(d)));
                }
                if told.is_empty() {
                    return;
                }
                let (from, to) = (from.map(|d| self.due_on(d)), to.map(|d| self.due_on(d)));
                let msg = format!("{} {}", i.called(), told.join(t!("linear-edit.and")));
                self.change(msg, |db| {
                    if let Some(i) = db.issue_mut(&id) {
                        i.planned = from.or(i.planned.take());
                        i.due = to.or(i.due.take());
                    }
                });
                self.send("issue.update", i.remote.clone(), json!({ "patch": patch }));
            }
        }
    }

    // ── Actions ────────────────────────────────────────────────────────────

    /// The page of a project, if it is not the one on screen.
    fn visit(&mut self, id: &str) {
        if self.screen != Screen::Projects || self.proj.as_deref() != Some(id) {
            self.apply(Act::OpenProject(id.into()));
        } else if self.contacts.on {
            self.contact(contacts::ContactAct::Tab(false));
        }
    }
    fn plan_sheet(&mut self, sheet: Sheet, text: String) {
        // What was typed in the same form before comes back.
        let same = |d: &Value| {
            let old = serde_json::from_value::<Sheet>(d["sheet"].clone()).ok();
            match (&sheet, &old) {
                (Sheet::NewCycle { project: a, .. }, Some(Sheet::NewCycle { project: b, .. })) => {
                    *a == self.here(b)
                }
                _ => old.is_some_and(|x| self.sheet_here(x) == sheet),
            }
        };
        if let Some(at) = self.laid.iter().rposition(same) {
            let d = self.laid.remove(at);
            return self.reopen(d);
        }
        self.brought = false;
        // The whole text is selected, so typing replaces it and Enter keeps it.
        self.plan.text = TextEdit::new(text);
        let remote = match &sheet {
            Sheet::Day { project, .. } => self.db.project(project).and_then(|p| p.remote.clone()),
            _ => None,
        };
        self.see(remote);
        let end = self.plan.text.text.len();
        self.plan.text.set_selection(0, end);
        self.plan.first = [&self.plan.text, &self.plan.days].map(|e| e.text.clone());
        self.plan.stood = self.said_now(&sheet);
        self.ov = Some(Overlay::Plan(sheet));
    }
    fn here(&self, project: &str) -> String {
        let p = self.db.project(project);
        p.map_or(project, |p| &p.id).into()
    }
    /// The project has the ID of this moment.
    fn sheet_here(&self, mut x: Sheet) -> Sheet {
        if let Some(p) = x.project() {
            *p = self.here(p);
        }
        x
    }
    /// The open form the way the disk has it.
    pub(super) fn plan_written(&self, x: &Sheet) -> Value {
        let mut x = x.clone();
        if let Some(p) = x.project() {
            *p = self.db.lasting_project(p);
        }
        json!({"kind": "plan", "sheet": x, "text": self.plan.text.text,
            "days": self.plan.days.text, "first": self.plan.first, "stood": self.plan.stood})
    }
    pub(super) fn plan_resumed(&mut self, d: &Value) -> Option<Overlay> {
        let x = serde_json::from_value(d["sheet"].clone()).ok()?;
        let x = self.sheet_here(x);
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        self.plan.text = TextEdit::new(text(&d["text"]));
        self.plan.days = TextEdit::new(text(&d["days"]));
        self.plan.first = [0, 1].map(|n| text(&d["first"][n]));
        self.plan.stood = text(&d["stood"]);
        self.plan.seen = None;
        Some(Overlay::Plan(x))
    }
    /// What the thing in the form is called now, or its day. Empty for a new one.
    fn said_now(&self, x: &Sheet) -> String {
        let date = |d| self.db.timeline.date(d);
        match x {
            Sheet::Milestone { id, part } => match (self.milestone(id), part) {
                (Some((_, m)), Part::Name) => m.name.clone(),
                (Some((_, m)), Part::Day) if !m.date.is_empty() => self.write_day(date(m.day)),
                _ => String::new(),
            },
            Sheet::Cycle { id, part } => match (self.cycle(id), part) {
                (Some(c), Part::Name) => c.name.clone(),
                (Some(c), Part::Day) => self.write_days(date(c.from), date(c.to)),
                _ => String::new(),
            },
            _ => String::new(),
        }
    }
    fn leads(&self, id: &str) -> Vec<MenuItem> {
        let Some(p) = self.db.project(id) else {
            return vec![];
        };
        let item = |text: &str, who: &str| MenuItem {
            glyph: Glyph::Badge(who.into()),
            text: text.into(),
            on: p.lead == who,
            act: Do::Lead(self.db.lasting_project(id), who.into()).into(),
        };
        let people = self.db.who.iter().filter(|w| w.human && !w.gone);
        let people = people.map(|w| item(&w.name, &w.id));
        people
            .chain([item(t!("linear-edit.no_lead"), "")])
            .collect()
    }
    fn kinds(&self, id: &str) -> Vec<MenuItem> {
        let Some(p) = self.db.project(id) else {
            return vec![];
        };
        let item = |k: Tier| MenuItem {
            glyph: Glyph::None,
            text: k.name().into(),
            on: k.wire() == p.tier,
            act: Do::Kind(self.db.lasting_project(id), k).into(),
        };
        Tier::ALL.map(item).to_vec()
    }
    fn colors(&self, id: &str) -> Vec<MenuItem> {
        let Some(p) = self.db.project(id) else {
            return vec![];
        };
        let item = |b: Bead| MenuItem {
            glyph: Glyph::Bead(b),
            text: format!("{b:?}"),
            on: b == p.bead,
            act: Do::Color(self.db.lasting_project(id), b).into(),
        };
        Bead::ALL.map(item).to_vec()
    }
    /// What an action that only opens a menu offers there.
    pub(super) fn plan_choices(&self, act: &Do) -> Vec<MenuItem> {
        match act {
            Do::LeadMenu(id) => self.leads(id),
            Do::KindMenu(id) => self.kinds(id),
            Do::ColorMenu(id) => self.colors(id),
            _ => vec![],
        }
    }

    pub(super) fn plan(&mut self, act: Do) {
        self.commit_inspector();
        if !matches!(act, Do::Save | Do::NoDay | Do::Own(_)) {
            self.plan.seen = None;
        }
        match act {
            Do::Name(id) => self.type_in(id, Typing::Name),
            Do::Goal(id) => self.type_in(id, Typing::Goal),
            Do::Prefix(id) => self.type_in(id, Typing::Prefix),
            Do::LeadMenu(ref id) | Do::KindMenu(ref id) | Do::ColorMenu(ref id) => {
                let (title, anchor) = match act {
                    Do::LeadMenu(_) => (t!("linear-edit.lead"), "plan-lead"),
                    Do::KindMenu(_) => (t!("state.kind"), "plan-kind"),
                    _ => (t!("linear-edit.color"), "plan-color"),
                };
                self.visit(id);
                let items = self.plan_choices(&act);
                if !items.is_empty() {
                    self.menu(About::Nothing, title, anchor, items);
                }
            }
            Do::Lead(id, who) => {
                let Some(p) = self.db.project(&id).filter(|p| p.lead != who).cloned() else {
                    return;
                };
                let lead = self.person_id(&who);
                if self.live.is_some() && !who.is_empty() && lead.is_null() {
                    return self.warn(NO_PERSON, ToastAct::None);
                }
                let msg = match who.as_str() {
                    "" => t!("linear-edit.has_no_lead", a = brief(&p.name)),
                    w => t!("linear-edit.leads", a = self.db.name(w), b = brief(&p.name)),
                };
                self.save_project(&p, msg, json!({ "lead_id": lead }), |p| p.lead = who);
            }
            Do::Day(project, end) => {
                self.visit(&project);
                let Some(p) = self.db.project(&project) else {
                    return;
                };
                let (start, target) = self.ends(p);
                let now = if end == End::Start { start } else { target };
                let text = now.map(|d| self.write_day(d)).unwrap_or_default();
                self.plan_sheet(Sheet::Day { project, end }, text);
            }
            Do::Kind(id, to) => self.set_kind(&id, to, false),
            Do::Color(id, bead) => {
                let Some(p) = self.db.project(&id).filter(|p| p.bead != bead).cloned() else {
                    return;
                };
                let msg = t!("linear-edit.color_of_changed", a = brief(&p.name));
                let patch = json!({"color": bead.wire()});
                self.save_project(&p, msg, patch, |p| p.bead = bead);
            }
            Do::NewMilestone(project) => {
                self.visit(&project);
                self.plan_sheet(Sheet::NewMilestone { project }, String::new());
            }
            Do::MilestoneMenu(id) => {
                let items = self.action_items(&On::Milestone(id.clone()), 1);
                if !items.is_empty() {
                    self.menu(About::Nothing, "", &format!("milestone-{id}"), items);
                }
            }
            Do::EditMilestone(id, part) => {
                if self.milestone(&id).is_some() {
                    let x = Sheet::Milestone { id, part };
                    self.plan_sheet(x.clone(), self.said_now(&x));
                }
            }
            Do::ArchiveMilestone(id) => {
                let Some((_, m)) = self.milestone(&id) else {
                    return;
                };
                let (remote, msg) = (
                    m.remote.clone(),
                    t!("linear-edit.closed", a = brief(&m.name)),
                );
                self.change(msg, |db| {
                    if let Some(p) = db.projects.row(|p| p.milestones().any(|m| m.id == id)) {
                        p.ms.retain(|m| m.id != id);
                        p.undated.retain(|m| m.id != id);
                    }
                });
                self.send("milestone.save", remote, json!({"archived": true}));
            }
            Do::NewCycle(project) => {
                if project.is_empty() {
                    if self.screen != Screen::Projects || self.proj.is_some() {
                        self.apply(Act::Go(Screen::Projects));
                    }
                    self.apply(Act::ProjectTab(PTab::Cycles));
                } else {
                    self.visit(&project);
                }
                self.propose_cycle(&project);
                let name = self.plan.text.text.clone();
                let own = !project.is_empty();
                self.plan_sheet(Sheet::NewCycle { project, own }, name);
            }
            Do::Own(own) => {
                if let Some(Overlay::Plan(Sheet::NewCycle { project, own: now })) = &mut self.ov
                    && *now != own
                {
                    *now = own;
                    let project = if own { project.clone() } else { String::new() };
                    // What somebody typed stays, only a proposal gives way to the next one.
                    let [name, days] = [&self.plan.text, &self.plan.days].map(|e| e.text.clone());
                    let [name_was, days_was] = self.plan.first.clone();
                    self.propose_cycle(&project);
                    if name != name_was {
                        self.plan.text = TextEdit::new(name);
                    }
                    if days != days_was {
                        self.plan.days = TextEdit::new(days);
                    }
                }
            }
            Do::CycleMenu(id) => {
                let items = self.action_items(&On::Cycle(id.clone()), 1);
                if !items.is_empty() {
                    self.menu(About::Nothing, "", &format!("cycle-{id}"), items);
                }
            }
            Do::EditCycle(id, part) => {
                if self.cycle(&id).is_some() {
                    let x = Sheet::Cycle { id, part };
                    self.plan_sheet(x.clone(), self.said_now(&x));
                }
            }
            Do::ArchiveCycle(id) => {
                let Some(c) = self.cycle(&id).cloned() else {
                    return;
                };
                self.change(t!("linear-edit.closed", a = brief(&c.name)), |db| {
                    db.cycles.retain(|c| c.id != id);
                });
                self.send("cycle.save", c.remote, json!({"archived": true}));
            }
            Do::NoDay => {
                let Some(Overlay::Plan(sheet)) = self.ov.take() else {
                    return;
                };
                match sheet {
                    Sheet::Day { project, end } => self.set_day(&project, end, None),
                    Sheet::Milestone { id, .. } => self.set_milestone_day(&id, None),
                    _ => {}
                }
            }
            Do::Save => {
                if let Some(Overlay::Plan(sheet)) = self.ov.clone() {
                    self.save_sheet(sheet);
                }
            }
            Do::Earlier => self.plan.earlier = !self.plan.earlier,
            Do::Below(id, what) => {
                self.visit(&id);
                let id = self.db.lasting_project(&id);
                let new = Some((id, what));
                self.plan.below = if self.plan.below == new { None } else { new };
            }
            Do::Unfold(id) => {
                let id = self.db.lasting_project(&id);
                if !self.plan.open.remove(&id) {
                    self.plan.open.insert(id);
                }
            }
            Do::Scale(to) => {
                // Today stays where it stands, or the days would open on a week far from it.
                let now = (self.db.timeline.today as f32 - self.span.from) / self.span.days;
                let at = if (0.0..=1.0).contains(&now) { now } else { 0.5 };
                self.show_span(self.span.zoom(self.span.days / to.days(), at));
            }
            Do::Today => {
                let from = self.db.timeline.today as f32 - self.span.days / 4.0;
                self.show_span(Span { from, ..self.span });
            }
            Do::Put(d) => self.dropped(d),
        }
    }
}

/// The ID is ours from the start, so it can be edited before the server has it.
fn own_id() -> (String, Option<Remote>) {
    let id = uuid::Uuid::new_v4().to_string();
    let rev = "0".into();
    (id.clone(), Some(Remote { id, rev }))
}
fn short_day(d: NaiveDate) -> String {
    d.format("%b %-d").to_string()
}
fn target_words(d: NaiveDate) -> String {
    d.format("%b %-d %Y").to_string()
}
fn short_days(a: NaiveDate, b: NaiveDate) -> String {
    let (a, b) = (short_day(a), short_day(b));
    t!("linear-edit.to", a = worded(&a), b = worded(&b))
}
