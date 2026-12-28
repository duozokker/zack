//! Project settings, milestones, cycles: what is typed there, and every action on them.
use super::*;
use crate::actions::{self, On, Row};
use chrono::{Datelike, Days, Months, NaiveDate};
use rune::KeyEvent;
use std::cell::OnceCell;

/// Every action of this part. `Act::Plan` carries it.
#[derive(Clone, Debug)]
pub enum Do {
    /// Type in the name of a project, on its page.
    Name(String),
    Goal(String),
    /// The rows of a project behind the dots in its header.
    Menu(String),
    LeadMenu(String),
    Lead(String, String),
    Day(String, End),
    KindMenu(String),
    Kind(String, Tier),
    Archive(String),
    Restore(String),
    /// To the contacts of a project, which has none yet.
    Contact(String),
    NewMilestone(String),
    /// The milestones of a project, to pick one from.
    Milestones(String),
    MilestoneMenu(String),
    EditMilestone(String, Part),
    ArchiveMilestone(String),
    /// A cycle of this project. Empty: of the whole workspace.
    NewCycle(String),
    Cycles(String),
    CycleMenu(String),
    EditCycle(String, Part),
    ArchiveCycle(String),
    /// Whether the cycle in the open form belongs to its project or to everybody.
    Own(bool),
    /// Take the day away in the open form.
    NoDay,
    /// Enter in the open form.
    Save,
    FoldEarlier,
    FoldArchived,
    Zoom(Zoom),
}

/// The two days of a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Start,
    Target,
}
/// What an edit is about: the name or the day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Name,
    Day,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Company,
    Product,
    Consulting,
}
impl Tier {
    pub const ALL: [Tier; 3] = [Tier::Company, Tier::Product, Tier::Consulting];
    pub fn name(self) -> &'static str {
        match self {
            Tier::Company => "Company",
            Tier::Product => "Product",
            Tier::Consulting => "Consulting",
        }
    }
    pub fn wire(self) -> &'static str {
        match self {
            Tier::Company => "firma",
            Tier::Product => "produkt",
            Tier::Consulting => "beratung",
        }
    }
}

/// How much of the calendar the roadmap shows. It always starts with the month before this one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Zoom {
    Quarter,
    #[default]
    Half,
    Year,
}
impl Zoom {
    pub const ALL: [Zoom; 3] = [Zoom::Quarter, Zoom::Half, Zoom::Year];
    pub fn name(self) -> &'static str {
        match self {
            Zoom::Quarter => "Quarter",
            Zoom::Half => "Half year",
            Zoom::Year => "Year",
        }
    }
    fn word(self) -> &'static str {
        match self {
            Zoom::Quarter => "quarter",
            Zoom::Half => "half",
            Zoom::Year => "year",
        }
    }
    pub fn months(self) -> u32 {
        match self {
            Zoom::Quarter => 3,
            Zoom::Half => 6,
            Zoom::Year => 12,
        }
    }
}

/// The small form that is open. What is typed in it stands in [`Local`].
#[derive(Clone, Debug, PartialEq)]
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
    pub fn field(&self) -> Option<&'static str> {
        Some(match self {
            Sheet::Sides { .. } => "plan-save",
            _ => "plan-input",
        })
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
            Sheet::NewCycle { .. } | Sheet::Sides { .. } => "project-menu".into(),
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
    /// The archived projects, and the cycles that are over, are unfolded.
    pub archived: bool,
    pub earlier: bool,
    zoom: OnceCell<Zoom>,
    /// What stood there when the field or the form opened. News that comes while a person types is
    /// not what they changed.
    seen: Option<sync::Seen>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typing {
    Name,
    Goal,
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

/// A day in words, with nothing else beside it. [`zack_proto::when`] reads what lies ahead. A
/// project may have started, so here a day that has passed counts as well.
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
        .find_map(|from| zack_proto::when::find(text, from))
        .filter(|f| f.rest.trim().is_empty())
        .map(|f| f.day)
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
/// The first characters, at most `n`.
fn first(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}
/// A name in a message. It leaves room for what happened.
pub fn brief(name: &str) -> String {
    match first(name, 32) {
        s if s == name => s,
        s => format!("{}…", s.trim_end()),
    }
}
/// The address of a new project. The same for good, whatever it is called later.
fn address(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let plain = name
        .to_lowercase()
        .replace('ä', "ae")
        .replace('ö', "oe")
        .replace('ü', "ue")
        .replace('ß', "ss");
    let slug = match sync::slug(&plain) {
        s if s.is_empty() => "project".into(),
        s => first(&s, 160).trim_end_matches('-').to_string(),
    };
    if !taken(&slug) {
        return slug;
    }
    (2..)
        .map(|n| format!("{slug}-{n}"))
        .find(|s| !taken(s))
        .unwrap_or(slug)
}

// ── Rows ───────────────────────────────────────────────────────────────────

const AWAY: &[&str] = &["delete", "remove", "löschen", "entfernen", "archivieren"];

fn row(id: &'static str, name: impl Into<String>, group: u8, act: Do) -> Row {
    Row {
        id,
        name: name.into(),
        words: &[],
        keys: None,
        group,
        danger: false,
        act: Act::Plan(act),
        more: vec![],
    }
}
fn away(id: &'static str, act: Do) -> Row {
    Row {
        words: AWAY,
        keys: Some("mod+backspace"),
        danger: true,
        ..row(id, "Archive", 9, act)
    }
}

/// The rows for right-click, Cmd K and keys.
pub fn rows(s: &State, on: &On) -> Vec<Row> {
    match on {
        On::Project(id) => s.db.project(id).map_or_else(Vec::new, |p| project(s, p)),
        On::Milestone(id) if s.milestone(id).is_some() => vec![
            Row {
                words: &["name", "umbenennen"],
                ..row(
                    "milestone.rename",
                    "Rename",
                    1,
                    Do::EditMilestone(id.clone(), Part::Name),
                )
            },
            Row {
                words: &["date", "due", "datum", "tag"],
                ..row(
                    "milestone.day",
                    "Change day",
                    1,
                    Do::EditMilestone(id.clone(), Part::Day),
                )
            },
            away("milestone.archive", Do::ArchiveMilestone(id.clone())),
        ],
        On::Cycle(id) if s.cycle(id).is_some() => vec![
            Row {
                words: &["name", "umbenennen"],
                ..row(
                    "cycle.rename",
                    "Rename",
                    1,
                    Do::EditCycle(id.clone(), Part::Name),
                )
            },
            Row {
                words: &["date", "datum", "tage"],
                ..row(
                    "cycle.days",
                    "Change days",
                    1,
                    Do::EditCycle(id.clone(), Part::Day),
                )
            },
            away("cycle.archive", Do::ArchiveCycle(id.clone())),
        ],
        On::Nothing if s.screen == Screen::Projects && s.proj.is_none() => {
            let mut all = vec![row(
                "cycle.new",
                "New cycle",
                2,
                Do::NewCycle(String::new()),
            )];
            if !s.db.cycles.is_empty() {
                all.push(row(
                    "cycle.change",
                    "Change cycle…",
                    1,
                    Do::Cycles(String::new()),
                ));
            }
            all
        }
        _ => vec![],
    }
}

fn project(s: &State, p: &Project) -> Vec<Row> {
    let id = || p.id.clone();
    if p.archived {
        return vec![Row {
            words: &["unarchive", "bring back", "wiederherstellen"],
            ..row("project.restore", "Restore", 1, Do::Restore(id()))
        }];
    }
    let mut all = vec![
        Row {
            words: &["rename", "settings", "goal", "bearbeiten", "umbenennen"],
            ..row("project.edit", "Edit project", 1, Do::Name(id()))
        },
        Row {
            words: &["type", "tier", "company", "product", "consulting", "art"],
            more: Tier::ALL
                .into_iter()
                .zip(["project.company", "project.product", "project.consulting"])
                .filter(|(k, _)| k.wire() != p.tier)
                .map(|(k, row_id)| row(row_id, k.name(), 1, Do::Kind(id(), k)))
                .collect(),
            ..row("project.kind", "Kind…", 1, Do::KindMenu(id()))
        },
        row(
            "project.milestone",
            "New milestone",
            2,
            Do::NewMilestone(id()),
        ),
        row("project.cycle", "New cycle", 2, Do::NewCycle(id())),
    ];
    if p.ms.len() + p.undated.len() > 0 {
        all.push(row(
            "project.milestones",
            "Change milestone…",
            1,
            Do::Milestones(id()),
        ));
    }
    if s.db.cycles.iter().any(|c| c.project == p.id) {
        all.push(row("project.cycles", "Change cycle…", 1, Do::Cycles(id())));
    }
    if !s.db.contacts.iter().any(|c| c.project == p.id) {
        all.push(Row {
            words: &["customer", "crm", "kontakt"],
            ..row("project.contact", "Add contact", 2, Do::Contact(id()))
        });
    }
    // The agent that asked would never hear back. This leads to the question instead.
    let asks = s.db.inbox.iter().chain(&s.db.snoozed);
    let open = asks
        .filter(|a| s.db.issue(&a.issue).is_some_and(|i| i.project == p.id))
        .map(|a| a.issue.clone())
        .next();
    all.push(match open {
        Some(issue) => Row {
            words: AWAY,
            act: Act::Answer(issue.clone()),
            ..row(
                "project.archive",
                format!("Answer the question on {issue} first"),
                9,
                Do::Save,
            )
        },
        None => away("project.archive", Do::Archive(id())),
    });
    all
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

impl State {
    pub fn milestone(&self, id: &str) -> Option<(&Project, &Milestone)> {
        self.db.projects.iter().find_map(|p| {
            let m = p.ms.iter().chain(&p.undated).find(|m| m.id == id)?;
            Some((p, m))
        })
    }
    pub fn cycle(&self, id: &str) -> Option<&Cycle> {
        self.db.cycles.iter().find(|c| c.id == id)
    }
    /// The date of a day on the timeline.
    pub fn date_at(&self, day: i32) -> NaiveDate {
        self.today() + chrono::Duration::days((day - self.db.timeline.today).into())
    }
    pub fn day_at(&self, d: NaiveDate) -> i32 {
        self.db.timeline.today + (d - self.today()).num_days() as i32
    }
    /// "Jan 9", with the year when that could be another one: more than four months ago, or more
    /// than eight ahead.
    pub fn say_day(&self, d: NaiveDate) -> String {
        let near = (-120..=240).contains(&(d - self.today()).num_days());
        d.format(if near { "%b %-d" } else { "%b %-d %Y" })
            .to_string()
    }
    /// How a day stands in a field. Reading it again gives the same day.
    fn write_day(&self, d: NaiveDate) -> String {
        let short = d.format("%b %-d").to_string();
        if read_day(&short, self.today()) == Some(d) {
            return short;
        }
        d.format("%b %-d %Y").to_string()
    }
    /// First and last day of a project, as far as somebody set them.
    pub fn ends(&self, p: &Project) -> (Option<NaiveDate>, Option<NaiveDate>) {
        let read = |s: &str| NaiveDate::parse_from_str(s, "%b %d %Y").ok();
        // The sample data writes its days without a year.
        let target = read(&p.target).or_else(|| (!p.target.is_empty()).then(|| self.date_at(p.to)));
        (read(&p.start), target)
    }
    /// Done and total issues of a cycle.
    pub fn cycle_progress(&self, id: &str) -> (usize, usize) {
        let all = self.db.issues.iter().filter(|i| i.cycle == id && !i.draft);
        all.fold((0, 0), |(done, n), i| {
            (done + usize::from(i.st == St::Done), n + 1)
        })
    }
    /// Issues that carry a side, which only a product has.
    pub fn sided(&self, project: &str) -> Vec<String> {
        let all = self.db.issues.iter();
        all.filter(|i| i.project == project && i.sided && !i.draft)
            .map(|i| i.id.clone())
            .collect()
    }

    pub fn zoom(&self) -> Zoom {
        *self.plan.zoom.get_or_init(|| {
            let saved = self
                .zoom_file()
                .and_then(|f| std::fs::read_to_string(f).ok());
            let word = saved.unwrap_or_default();
            Zoom::ALL
                .into_iter()
                .find(|z| z.word() == word.trim())
                .unwrap_or_default()
        })
    }
    fn zoom_file(&self) -> Option<std::path::PathBuf> {
        Some(self.prefs.as_ref()?.with_file_name("roadmap"))
    }
    fn set_zoom(&mut self, z: Zoom) {
        self.plan.zoom = OnceCell::from(z);
        if let Some(f) = self.zoom_file() {
            let dir = f.parent().map_or(Ok(()), std::fs::create_dir_all);
            if let Err(e) = dir.and_then(|()| std::fs::write(&f, z.word())) {
                tracing::warn!("roadmap zoom not saved: {e}");
            }
        }
    }
    /// The months of the roadmap: name and first day of each, and the day after the last one.
    pub fn months(&self) -> (Vec<(NaiveDate, i32)>, i32) {
        let start = self.date_at(0);
        let first = start.with_day(1).unwrap_or(start);
        let at = |n: u32| first.checked_add_months(Months::new(n)).unwrap_or(first);
        let n = self.zoom().months();
        let days = (0..n).map(|n| (at(n), self.day_at(at(n)))).collect();
        (days, self.day_at(at(n)))
    }

    // ── Typed text ─────────────────────────────────────────────────────────

    fn type_in(&mut self, id: String, what: Typing) {
        self.commit_project();
        self.visit(&id);
        let Some(p) = self.db.project(&id) else {
            return;
        };
        let (text, key) = match what {
            Typing::Name => (p.name.clone(), "plan-name"),
            Typing::Goal => (p.goal.clone(), "plan-goal"),
        };
        let remote = p.remote.clone();
        self.see(remote);
        self.plan.was.clone_from(&text);
        self.plan.words = TextEdit::new(text);
        self.plan.typing = Some((id, what));
        self.focus = Some(key);
    }
    fn see(&mut self, remote: Option<Remote>) {
        let live = self.live.as_ref();
        self.plan.seen = remote.and_then(|r| live.map(|h| h.seen(&r.id)));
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
                let name = first(&text, 180);
                let msg = format!("{} renamed", brief(&name));
                let patch = json!({ "name": name });
                self.save_project(&p, msg, patch, |p| p.name = name);
            }
            Typing::Goal => {
                let patch =
                    json!({"goal": if text.is_empty() { Value::Null } else { json!(text) }});
                let msg = format!("Goal of {} changed", brief(&p.name));
                self.save_project(&p, msg, patch, |p| p.goal = text);
            }
        }
    }
    /// Drop references to things that no longer exist.
    pub(super) fn repair_project(&mut self) {
        let gone = |p: &str| self.db.project(p).is_none_or(|p| p.archived);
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
        }
    }
    /// What the open form would save. The form says it while the person types.
    pub fn said(&self, sheet: &Sheet) -> Said {
        let today = self.today();
        let text = self.plan.text.text.trim();
        let no_day = || Said::No("No day in that. Try “friday” or “Jan 30”".into());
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
            } => Said::Named(first(text, 180), None),
            Sheet::NewMilestone { .. } => match zack_proto::when::find(text, today) {
                Some(f) => {
                    let name: Vec<&str> = f.rest.split_whitespace().collect();
                    let name = name.join(" ").trim_end_matches(',').to_string();
                    if name.is_empty() {
                        return Said::No("Give it a name as well".into());
                    }
                    Said::Named(first(&name, 180), Some(f.day))
                }
                None => Said::Named(first(text, 180), None),
            },
            Sheet::Cycle {
                part: Part::Day, ..
            } => self.said_days(String::new(), text),
            Sheet::NewCycle { .. } => self.said_days(first(text, 180), &self.plan.days.text),
        }
    }
    fn said_days(&self, name: String, days: &str) -> Said {
        match read_days(days, self.today()) {
            None => Said::No("Two days, please, like “Jan 4 to Jan 17”".into()),
            Some((a, b)) if b < a => self.backwards(a, b),
            Some((a, b)) if a == b => Said::No("A cycle takes more than one day".into()),
            Some((a, b)) => Said::Span(name, a, b),
        }
    }
    fn backwards(&self, start: NaiveDate, end: NaiveDate) -> Said {
        Said::No(format!(
            "The end, {}, is before the start, {}",
            self.say_day(end),
            self.say_day(start)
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
            if let Some(p) = db.projects.iter_mut().find(|x| x.id == p.id) {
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
            for p in &mut db.projects {
                let mut all: Vec<Milestone> = p.ms.drain(..).chain(p.undated.drain(..)).collect();
                all.iter_mut().filter(|m| m.id == id).for_each(&f);
                sort_milestones(p, all);
            }
        });
        let seen = self.plan.seen.take();
        self.send_seen("milestone.save", remote, patch, seen);
    }
    fn save_cycle(&mut self, id: &str, msg: String, patch: Value, f: impl Fn(&mut Cycle)) {
        let Some(remote) = self.cycle(id).map(|c| c.remote.clone()) else {
            return;
        };
        self.change(msg, |db| {
            let running = db.cycle.iter_mut();
            db.cycles
                .iter_mut()
                .chain(running)
                .filter(|c| c.id == id)
                .for_each(f);
            db.cycles.sort_by_key(|c| (c.from, c.to));
        });
        let seen = self.plan.seen.take();
        self.send_seen("cycle.save", remote, patch, seen);
    }
    /// The new kind. Issues of a product carry a side the server wants gone first.
    fn set_kind(&mut self, id: &str, to: Tier, clear: bool) {
        let Some(p) = self.db.project(id).cloned() else {
            return;
        };
        if p.tier == to.wire() {
            return;
        }
        let sided = match to {
            Tier::Product => vec![],
            _ => self.sided(id),
        };
        if !sided.is_empty() && !clear {
            self.visit(id);
            self.ov = Some(Overlay::Plan(Sheet::Sides {
                project: id.into(),
                to,
            }));
            return;
        }
        let product = to == Tier::Product;
        let remotes: Vec<_> = sided.iter().map(|i| self.remote(i)).collect();
        self.change(
            format!("{} changed to {}", brief(&p.name), to.name()),
            |db| {
                for i in db.issues.iter_mut().filter(|i| sided.contains(&i.id)) {
                    (i.sided, i.side) = (false, Side::Product);
                }
                if let Some(p) = db.projects.iter_mut().find(|p| p.id == id) {
                    p.tier = to.wire().into();
                    p.product = product;
                    p.side = p.side.filter(|_| product);
                }
            },
        );
        for r in remotes {
            self.send("issue.update", r, json!({"patch": {"side": null}}));
        }
        let mut patch = json!({"tier": to.wire()});
        if p.side.is_some() && !product {
            patch["side"] = Value::Null;
        }
        self.send("project.save", p.remote, patch);
    }
    /// The next two weeks behind the last cycle of the same project, or of the whole workspace.
    pub fn next_cycle(&self, project: &str) -> (String, NaiveDate, NaiveDate) {
        let today = self.today();
        let last = self.db.cycles.iter().rfind(|c| c.project == project);
        let monday = (7 - today.weekday().num_days_from_monday()) % 7;
        let free = today + Days::new(monday.into());
        let behind = last.map(|c| self.date_at(c.to + 1));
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
        self.plan.text = TextEdit::new(name);
        self.plan.days = TextEdit::new(self.write_days(a, b));
    }
    fn write_days(&self, a: NaiveDate, b: NaiveDate) -> String {
        format!("{} to {}", self.write_day(a), self.write_day(b))
    }

    pub(super) fn new_project(&mut self) {
        self.draft = capture::draft();
        self.draft.lead = self.db.me.clone();
        self.ov = Some(Overlay::NewProject);
    }
    pub(super) fn create_project(&mut self) {
        let d = self.draft.clone();
        let name = d.title.text.trim().to_string();
        if name.is_empty() {
            return;
        }
        let name = first(&name, 180);
        // The address is the one the server will give it, so the page stays open when it answers.
        let id = address(&name, |s| self.db.project(s).is_some());
        let used: Vec<Bead> = self.db.active().map(|p| p.bead).collect();
        let target = NaiveDate::parse_from_str(&d.target, "%b %d %Y").ok();
        let day = match d.target.as_str() {
            "Jan 30" => 90,
            "Feb 27" => 118,
            "Mar 27" => 146,
            _ => target.map_or(0, |date| self.day_at(date)),
        };
        let goal = d.desc.text.trim().to_string();
        let bead = Bead::ALL
            .into_iter()
            .find(|b| !used.contains(b))
            .unwrap_or(Bead::Slate);
        let known = uuid::Uuid::new_v4().to_string();
        let project = Project {
            lead: d.lead.clone(),
            target: d.target,
            goal: goal.clone(),
            from: self.db.timeline.today,
            to: day,
            // The ID is ours from the start, so it can be edited before the server has it.
            remote: self.live.is_some().then(|| Remote {
                id: known.clone(),
                rev: "0".into(),
            }),
            ..Project::new(&id, &name, bead)
        };
        self.ov = None;
        self.change(format!("{} created", brief(&name)), |db| {
            db.projects.push(project)
        });
        let mut input = json!({"id": known, "expected": "0", "name": name, "slug": id,
            "tier": "firma", "archived": false, "health": "unknown"});
        if !goal.is_empty() {
            input["goal"] = json!(goal);
        }
        if let lead @ Value::String(_) = self.person_id(&d.lead) {
            input["lead_id"] = lead;
        }
        if let Some(date) = target {
            input["target_date"] = json!(date.to_string());
        }
        self.send("project.save", None, input);
        if self.ptab != PTab::Roadmap || self.proj.is_some() {
            self.apply(Act::OpenProject(id));
        }
    }

    fn save_sheet(&mut self, sheet: Sheet) {
        // Enter in an empty field means "leave it as it is".
        match (sheet, self.said_now()) {
            (Sheet::Sides { project, to }, _) => {
                self.ov = None;
                self.set_kind(&project, to, true);
            }
            (_, Said::No(_)) => {}
            (_, Said::Nothing) => self.ov = None,
            (Sheet::Day { project, end }, Said::Day(d)) => {
                self.ov = None;
                self.set_day(&project, end, Some(d));
            }
            (Sheet::NewMilestone { project }, Said::Named(name, day)) => {
                self.ov = None;
                self.add_milestone(&project, name, day);
            }
            (Sheet::Milestone { id, .. }, Said::Named(name, _)) => {
                self.ov = None;
                if self.milestone(&id).is_some_and(|(_, m)| m.name != name) {
                    let msg = format!("{} renamed", brief(&name));
                    let patch = json!({ "name": name });
                    self.save_milestone(&id, msg, patch, |m| m.name.clone_from(&name));
                }
            }
            (Sheet::Milestone { id, .. }, Said::Day(d)) => {
                self.ov = None;
                self.set_milestone_day(&id, Some(d));
            }
            (Sheet::NewCycle { project, own }, Said::Span(name, a, b)) => {
                self.ov = None;
                self.add_cycle(if own { project } else { String::new() }, name, a, b);
            }
            (Sheet::Cycle { id, .. }, Said::Named(name, _)) => {
                self.ov = None;
                if self.cycle(&id).is_some_and(|c| c.name != name) {
                    let msg = format!("{} renamed", brief(&name));
                    let patch = json!({ "name": name });
                    self.save_cycle(&id, msg, patch, |c| c.name.clone_from(&name));
                }
            }
            (Sheet::Cycle { id, .. }, Said::Span(_, a, b)) => {
                self.ov = None;
                let (from, to) = (self.day_at(a), self.day_at(b));
                let Some(c) = self.cycle(&id).filter(|c| (c.from, c.to) != (from, to)) else {
                    return;
                };
                let msg = format!(
                    "{} is from {} to {}",
                    brief(&c.name),
                    self.say_day(a),
                    self.say_day(b)
                );
                let dates = self.short_days(a, b);
                let patch = json!({"start": a.to_string(), "end": b.to_string()});
                self.save_cycle(&id, msg, patch, |c| {
                    (c.from, c.to) = (from, to);
                    c.dates.clone_from(&dates);
                });
                self.run_cycle();
            }
            _ => {}
        }
    }
    fn said_now(&self) -> Said {
        match &self.ov {
            Some(Overlay::Plan(sheet)) => self.said(sheet),
            _ => Said::Nothing,
        }
    }
    fn short_days(&self, a: NaiveDate, b: NaiveDate) -> String {
        format!("{} to {}", a.format("%b %-d"), b.format("%b %-d"))
    }
    /// Which cycle runs today, after one came, went or moved. The whole workspace comes first.
    fn run_cycle(&mut self) {
        let today = self.db.timeline.today;
        let now = |c: &&Cycle| c.from <= today && today <= c.to;
        let running = self.db.cycles.iter().filter(now);
        let mut one = running.min_by_key(|c| !c.project.is_empty()).cloned();
        if let Some(c) = &mut one {
            c.note = days_left(c.to - today);
        }
        let id = one.as_ref().map(|c| c.id.clone()).unwrap_or_default();
        let all = self.db.issues.iter();
        self.db.in_cycle = all
            .filter(|i| !id.is_empty() && i.cycle == id)
            .map(|i| i.id.clone())
            .collect();
        self.db.cycle = one;
        if self.db.issue(&self.cur).is_none() {
            self.cur = self.first();
        }
    }
    fn set_day(&mut self, project: &str, end: End, day: Option<NaiveDate>) {
        let Some(p) = self.db.project(project).cloned() else {
            return;
        };
        let now = self.ends(&p);
        let (now, field, what) = match end {
            End::Start => (now.0, "start_date", "starts"),
            End::Target => (now.1, "target_date", "ends"),
        };
        if now == day {
            return;
        }
        let msg = match (day, end) {
            (Some(d), _) => format!("{} {what} {}", brief(&p.name), self.say_day(d)),
            (None, End::Start) => format!("{} has no start", brief(&p.name)),
            (None, End::Target) => format!("{} has no target", brief(&p.name)),
        };
        let patch = json!({field: day.map(|d| d.to_string())});
        let long = day.map(|d| d.format("%b %-d %Y").to_string());
        let at = day.map(|d| self.day_at(d));
        let today = self.db.timeline.today;
        self.save_project(&p, msg, patch, |p| match end {
            End::Start => (p.start, p.from) = (long.unwrap_or_default(), at.unwrap_or(today)),
            End::Target => (p.target, p.to) = (long.unwrap_or_default(), at.unwrap_or(0)),
        });
    }
    fn add_milestone(&mut self, project: &str, name: String, day: Option<NaiveDate>) {
        let id = uuid::Uuid::new_v4().to_string();
        let new = Milestone {
            id: id.clone(),
            name: name.clone(),
            date: day
                .map(|d| d.format("%b %-d").to_string())
                .unwrap_or_default(),
            day: day.map_or(0, |d| self.day_at(d)),
            remote: Some(Remote {
                id: id.clone(),
                rev: "0".into(),
            }),
        };
        let mut input =
            json!({"id": id, "expected": "0", "project": self.project_id(project), "name": name});
        if let Some(d) = day {
            input["due_on"] = json!(d.to_string());
        }
        self.change(format!("{} added", brief(&name)), |db| {
            if let Some(p) = db.projects.iter_mut().find(|p| p.id == project) {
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
            Some(d) => format!("{} is due {}", brief(&m.name), self.say_day(d)),
            None => format!("{} has no day", brief(&m.name)),
        };
        let date = day.map(|d| d.format("%b %-d").to_string());
        let date = date.unwrap_or_default();
        let patch = json!({"due_on": day.map(|d| d.to_string())});
        self.save_milestone(id, msg, patch, |m| {
            m.date.clone_from(&date);
            m.day = at.unwrap_or(0);
        });
    }
    fn add_cycle(&mut self, project: String, name: String, a: NaiveDate, b: NaiveDate) {
        let id = uuid::Uuid::new_v4().to_string();
        let new = Cycle {
            id: id.clone(),
            project: project.clone(),
            from: self.day_at(a),
            to: self.day_at(b),
            remote: Some(Remote {
                id: id.clone(),
                rev: "0".into(),
            }),
            name: name.clone(),
            dates: self.short_days(a, b),
            note: String::new(),
        };
        let mut input = json!({"id": id, "expected": "0", "name": name, "start": a.to_string(),
            "end": b.to_string()});
        if !project.is_empty() {
            input["project"] = self.project_id(&project);
        }
        self.change(format!("{} added", brief(&name)), |db| {
            db.cycles.push(new);
            db.cycles.sort_by_key(|c| (c.from, c.to));
        });
        self.run_cycle();
        self.send("cycle.save", None, input);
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
    fn sheet(&mut self, sheet: Sheet, text: String) {
        // The whole text is selected, so typing replaces it and Enter keeps it.
        self.plan.text = TextEdit::new(text);
        let remote = match &sheet {
            Sheet::Day { project, .. } => self.db.project(project).and_then(|p| p.remote.clone()),
            Sheet::Milestone { id, .. } => self.milestone(id).and_then(|(_, m)| m.remote.clone()),
            Sheet::Cycle { id, .. } => self.cycle(id).and_then(|c| c.remote.clone()),
            _ => None,
        };
        self.see(remote);
        let end = self.plan.text.text.len();
        self.plan.text.set_selection(0, end);
        self.ov = Some(Overlay::Plan(sheet));
    }
    /// The same rows as a right-click, as a menu. What stands on the page to press is left out.
    fn row_menu(&mut self, title: &str, anchor: &str, on: &On) {
        let items = actions::rows(self, on)
            .into_iter()
            .filter(|r| r.group > 0 && !matches!(r.id, "project.milestones" | "project.cycles"))
            .map(|r| MenuItem {
                glyph: Glyph::None,
                text: r.name,
                on: false,
                act: r.act,
            })
            .collect();
        self.menu(title, anchor, items);
    }

    pub(super) fn plan(&mut self, act: Do) {
        if !matches!(act, Do::Name(_) | Do::Goal(_)) {
            self.commit_project();
            if !matches!(act, Do::Save | Do::NoDay) {
                self.plan.seen = None;
            }
        }
        match act {
            Do::Name(id) => self.type_in(id, Typing::Name),
            Do::Goal(id) => self.type_in(id, Typing::Goal),
            Do::Menu(id) => self.row_menu("", "project-menu", &On::Project(id)),
            Do::Contact(id) => {
                self.visit(&id);
                self.contact(contacts::ContactAct::Start);
            }
            Do::LeadMenu(id) => {
                self.visit(&id);
                let Some(now) = self.db.project(&id).map(|p| p.lead.clone()) else {
                    return;
                };
                let item = |glyph, text: &str, who: &str| MenuItem {
                    glyph,
                    text: text.into(),
                    on: now == who,
                    act: Act::Plan(Do::Lead(id.clone(), who.into())),
                };
                let people = self.db.who.iter().filter(|w| w.human);
                let mut items: Vec<_> = people
                    .map(|w| item(Glyph::Badge(w.id.clone()), &w.name, &w.id))
                    .collect();
                items.push(item(Glyph::Badge(String::new()), "No lead", ""));
                self.menu("Lead", "plan-lead", items);
            }
            Do::Lead(id, who) => {
                let Some(p) = self.db.project(&id).filter(|p| p.lead != who).cloned() else {
                    return;
                };
                let msg = match who.as_str() {
                    "" => format!("{} has no lead", brief(&p.name)),
                    w => format!("{} leads {}", self.db.name(w), brief(&p.name)),
                };
                let patch = json!({"lead_id": self.person_id(&who)});
                self.save_project(&p, msg, patch, |p| p.lead = who);
            }
            Do::Day(project, end) => {
                self.visit(&project);
                let Some(p) = self.db.project(&project) else {
                    return;
                };
                let (start, target) = self.ends(p);
                let now = if end == End::Start { start } else { target };
                let text = now.map(|d| self.write_day(d)).unwrap_or_default();
                self.sheet(Sheet::Day { project, end }, text);
            }
            Do::KindMenu(id) => {
                let Some(now) = self.db.project(&id).map(|p| p.tier.clone()) else {
                    return;
                };
                self.visit(&id);
                let items = Tier::ALL
                    .map(|k| MenuItem {
                        glyph: Glyph::None,
                        text: k.name().into(),
                        on: k.wire() == now,
                        act: Act::Plan(Do::Kind(id.clone(), k)),
                    })
                    .to_vec();
                self.menu("Kind", "project-menu", items);
            }
            Do::Kind(id, to) => self.set_kind(&id, to, false),
            Do::Archive(id) => {
                let Some(p) = self.db.project(&id).cloned() else {
                    return;
                };
                let open = self.proj.as_ref() == Some(&id);
                let msg = format!("{} archived", brief(&p.name));
                self.save_project(&p, msg, json!({"archived": true}), |p| p.archived = true);
                if open {
                    let toast = self.toast.clone();
                    self.apply(Act::Go(Screen::Projects));
                    self.toast = toast;
                }
            }
            Do::Restore(id) => {
                let Some(p) = self.db.project(&id).cloned() else {
                    return;
                };
                let msg = format!("{} restored", brief(&p.name));
                self.save_project(&p, msg, json!({"archived": false}), |p| {
                    (p.archived, p.quiet) = (false, false);
                    p.quiet_since.clear();
                });
            }
            Do::NewMilestone(project) => {
                self.visit(&project);
                self.sheet(Sheet::NewMilestone { project }, String::new());
            }
            Do::Milestones(id) => {
                self.visit(&id);
                let Some(p) = self.db.project(&id) else {
                    return;
                };
                let items =
                    p.ms.iter()
                        .chain(&p.undated)
                        .map(|m| MenuItem {
                            glyph: Glyph::Icon(&icons::MILESTONE),
                            text: m.name.clone(),
                            on: false,
                            act: Act::Plan(Do::MilestoneMenu(m.id.clone())),
                        })
                        .collect();
                self.menu("Change milestone", "project-menu", items);
            }
            Do::MilestoneMenu(id) => {
                self.row_menu("", &format!("milestone-{id}"), &On::Milestone(id));
            }
            Do::EditMilestone(id, part) => {
                let Some((_, m)) = self.milestone(&id) else {
                    return;
                };
                let text = match part {
                    Part::Name => m.name.clone(),
                    Part::Day if m.date.is_empty() => String::new(),
                    Part::Day => self.write_day(self.date_at(m.day)),
                };
                self.sheet(Sheet::Milestone { id, part }, text);
            }
            Do::ArchiveMilestone(id) => {
                let Some((_, m)) = self.milestone(&id) else {
                    return;
                };
                let (remote, msg) = (m.remote.clone(), format!("{} archived", brief(&m.name)));
                self.change(msg, |db| {
                    for p in &mut db.projects {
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
                self.sheet(Sheet::NewCycle { project, own }, name);
            }
            Do::Own(own) => {
                if let Some(Overlay::Plan(Sheet::NewCycle { project, own: now })) = &mut self.ov
                    && *now != own
                {
                    *now = own;
                    let project = if own { project.clone() } else { String::new() };
                    self.propose_cycle(&project);
                }
            }
            Do::Cycles(id) => {
                if id.is_empty() {
                    self.apply(Act::ProjectTab(PTab::Cycles));
                } else {
                    self.visit(&id);
                }
                let all = self.db.cycles.iter().rev();
                let items = all
                    .filter(|c| id.is_empty() || c.project == id)
                    .map(|c| MenuItem {
                        glyph: Glyph::Icon(&icons::CYCLE),
                        text: format!("{}, {}", c.name, c.dates),
                        on: false,
                        act: Act::Plan(Do::CycleMenu(c.id.clone())),
                    })
                    .collect();
                let anchor = if id.is_empty() {
                    "new-cycle"
                } else {
                    "project-menu"
                };
                self.menu("Change cycle", anchor, items);
            }
            Do::CycleMenu(id) => {
                let over = |c: &Cycle| c.to < self.db.timeline.today;
                if self.cycle(&id).is_some_and(over) {
                    self.plan.earlier = true;
                }
                self.row_menu("", &format!("cycle-{id}"), &On::Cycle(id));
            }
            Do::EditCycle(id, part) => {
                let Some(c) = self.cycle(&id) else {
                    return;
                };
                let text = match part {
                    Part::Name => c.name.clone(),
                    Part::Day => self.write_days(self.date_at(c.from), self.date_at(c.to)),
                };
                self.sheet(Sheet::Cycle { id, part }, text);
            }
            Do::ArchiveCycle(id) => {
                let Some(c) = self.cycle(&id).cloned() else {
                    return;
                };
                self.change(format!("{} archived", brief(&c.name)), |db| {
                    db.cycles.retain(|c| c.id != id);
                });
                self.run_cycle();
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
            Do::FoldEarlier => self.plan.earlier = !self.plan.earlier,
            Do::FoldArchived => self.plan.archived = !self.plan.archived,
            Do::Zoom(z) => self.set_zoom(z),
        }
    }
}

/// "1 day left", "7 days left", "Last day".
pub fn days_left(n: i32) -> String {
    match n {
        0 => "Last day".into(),
        1 => "1 day left".into(),
        n => format!("{n} days left"),
    }
}
/// Those with a day in order, the others behind them.
fn sort_milestones(p: &mut Project, mut all: Vec<Milestone>) {
    all.sort_by(|a, b| (a.day, &a.name).cmp(&(b.day, &b.name)));
    (p.ms, p.undated) = all.into_iter().partition(|m| !m.date.is_empty());
}
