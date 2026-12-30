//! Worked time: the timer, the week, what everybody did, and every action on it.
use super::*;

pub mod bring;
use bring::{Brought, Under, Whose};
use chrono::{DateTime, Datelike, Days, Local, NaiveDate, NaiveTime, TimeZone, Utc};
use std::collections::BTreeMap;
use zack_proto::phrase::{self, Said, Unclear, hours};
use zack_proto::{LockState, sheet};

#[derive(Clone, Debug)]
pub enum TimeAct {
    /// Start on this issue, or stop if that is where the timer runs. Without one it is just a timer.
    Toggle(Option<String>),
    /// Stop now, or when it should have been stopped.
    Stop(Option<DateTime<Utc>>),
    /// It was right after all.
    GoOn,
    /// A new timer with the words, the place and the price of this entry, and the ones to choose from.
    Again(String),
    AgainMenu,
    /// Go to the week and start typing.
    New,
    /// What was typed becomes an entry or a timer.
    Add,
    /// Weeks from the one on screen.
    Turn(i64),
    Today,
    Day(NaiveDate),
    Step(i64),
    Team(bool),
    /// Type into a cell: which line, which day.
    Cell(Spot, usize),
    SaveCell,
    /// Change the words of an entry.
    Fix(String),
    SaveFix,
    More(String),
    Billable(String, bool),
    /// The own work of an agent becomes yours.
    Take(String),
    Remove(String),
    FilterMenu,
    Only(Only),
    ExportMenu,
    Export(NaiveDate, NaiveDate),
    /// Hours of this project are paid for, or not.
    Paid(String, bool),
    SaveWorth(String),
    /// Choose a table of another program.
    Import,
    Bring,
    BringNot,
    /// Who a name of the table is: the choice, and what was chosen.
    WhoseMenu(usize),
    Assign(usize, Whose),
    /// Its dates begin with the day.
    DayFirst(bool),
    /// Somebody typed where its clock hung.
    Place,
    /// Your week on screen is done, or is not after all.
    HandIn,
    TakeBack(String),
    /// A week that was handed in: look at it, settle it, ask why it goes back, send it back.
    Look(String),
    Settle(String),
    Why(Option<String>),
    SendBack(String),
}
/// Which entries the week of the team is about.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Only {
    #[default]
    All,
    Project(String),
    /// Projects with a contact at this company.
    Company(String),
}
/// What a line of the week is about.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Spot {
    pub who: String,
    pub project: String,
    pub issue: String,
}
/// One line of the week. In that of the team a person has one, and one for each project.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub spot: Spot,
    /// Everything of this person.
    pub whole: bool,
    pub cells: [i64; 7],
    pub billable: i64,
    pub cents: BTreeMap<String, i64>,
    /// Came after the days were closed. It is in none of the other numbers.
    pub late: i64,
}
impl Line {
    /// The line of a person and what they did without a project are about the same.
    pub fn key(&self) -> String {
        let Spot {
            who,
            project,
            issue,
        } = &self.spot;
        let whole = if self.whole { "all" } else { "one" };
        format!("{whole} {who} {project} {issue}")
    }
    pub fn total(&self) -> i64 {
        self.cells.iter().sum()
    }
    fn add(&mut self, s: &State, w: &Work, day: usize, now: DateTime<Utc>) {
        let minutes = w.minutes(now);
        if w.late {
            self.late += minutes;
            return;
        }
        self.cells[day] += minutes;
        if w.billable {
            self.billable += minutes;
            if let Some((cents, currency)) = s.amount(w, now) {
                *self.cents.entry(currency).or_default() += cents;
            }
        }
    }
}
/// The timer may have been forgotten.
#[derive(Clone, Debug, PartialEq)]
pub struct Doubt {
    pub id: String,
    /// When it probably should have been stopped.
    pub end: DateTime<Utc>,
    /// The computer slept since. Otherwise it only runs for very long.
    pub slept: bool,
    /// It began in the future of a clock that is right by now, so only a person knows when.
    pub ahead: bool,
}
/// Nobody works longer than this without a break.
const LONG: i64 = 10 * 60;
/// Ticks are a minute apart. A longer gap means that the computer slept.
const GAP: i64 = 10;

/// View state and typed text. Lives as long as the window.
#[derive(Clone, Debug)]
pub struct Time {
    pub add: TextEdit,
    /// The Monday of the week on screen, and the day whose entries are listed. `None` is today.
    pub day: Option<NaiveDate>,
    pub team: bool,
    pub only: Only,
    /// The cell somebody types in.
    pub cell: Option<(Spot, usize)>,
    pub amount: TextEdit,
    /// The entry whose words are being changed.
    pub fix: Option<String>,
    pub words: TextEdit,
    /// The rate and the budget of the open project, and which one it is.
    pub worth_of: String,
    pub rate: TextEdit,
    pub budget: TextEdit,
    pub doubt: Option<Doubt>,
    /// A table that was read and waits for a yes.
    pub brought: Option<Brought>,
    /// The time zone of that table.
    pub zone: TextEdit,
    pub(super) under: Under,
    /// The week that goes back to its person, and why.
    pub back: Option<String>,
    pub why: TextEdit,
    /// The last tick, and the last thing somebody did here.
    seen: Option<DateTime<Utc>>,
    touched: Option<DateTime<Utc>>,
    /// The timer about which was asked already.
    asked: String,
    pub focus: Option<&'static str>,
    born: std::time::Instant,
}
impl Default for Time {
    fn default() -> Self {
        Self {
            add: TextEdit::default(),
            day: None,
            team: false,
            only: Only::All,
            cell: None,
            amount: TextEdit::default(),
            fix: None,
            words: TextEdit::default(),
            worth_of: String::new(),
            rate: TextEdit::default(),
            budget: TextEdit::default(),
            doubt: None,
            brought: None,
            zone: TextEdit::default(),
            under: Under::default(),
            back: None,
            why: TextEdit::default(),
            seen: None,
            touched: None,
            asked: String::new(),
            focus: None,
            born: std::time::Instant::now(),
        }
    }
}

/// "90", "90,50" or "90.50" of a currency in cents. Empty is none.
fn cents(text: &str) -> Option<Option<u32>> {
    let text = text.trim().replace(',', ".");
    if text.is_empty() {
        return Some(None);
    }
    let n: f64 = text.parse().ok()?;
    (0.0..=1_000_000.0)
        .contains(&n)
        .then(|| Some((n * 100.0).round() as u32))
}
/// "90" or "90.50".
fn plain(cents: u32) -> String {
    match cents % 100 {
        0 => (cents / 100).to_string(),
        rest => format!("{}.{rest:02}", cents / 100),
    }
}
/// Why a phrase is no entry, in the language of the person.
fn unclear(why: &Unclear) -> String {
    match why {
        Unclear::Word(word) => t!("time.there_is_no_word", word = word),
        Unclear::HowLong => t!("time.say_how_long").into(),
        Unclear::Ahead => t!("time.still_to_come").into(),
    }
}
/// "1,240.50 EUR", or "1.240,50 EUR" in German.
pub fn money(cents: i64, currency: &str) -> String {
    let point = if zack_i18n::now() == 0 { '.' } else { ',' };
    let whole = zack_i18n::number(cents / 100);
    format!("{whole}{point}{:02} {currency}", cents % 100)
}

impl State {
    /// What time it is. In the sample it is the afternoon of its own day.
    pub fn now(&self) -> DateTime<Utc> {
        if self.live.is_some() {
            return Utc::now();
        }
        let begins = NaiveTime::from_hms_opt(15, 20, 0).unwrap_or_default();
        let since = chrono::TimeDelta::from_std(self.time.born.elapsed()).unwrap_or_default();
        phrase::local(&Local, self.today(), begins) + since
    }
    pub fn on_time(&self) -> bool {
        self.screen == Screen::Time
    }
    pub fn running(&self) -> Option<&Work> {
        self.db.running(&self.db.me)
    }
    /// The timer runs on this issue.
    pub fn runs_on(&self, issue: &str) -> bool {
        self.running().is_some_and(|w| w.issue == issue)
    }
    pub fn time_day(&self) -> NaiveDate {
        self.time.day.unwrap_or_else(|| self.today())
    }
    /// The seven days on screen.
    pub fn time_week(&self) -> [NaiveDate; 7] {
        let first = phrase::monday(self.time_day());
        std::array::from_fn(|n| first + Days::new(n as u64))
    }
    /// Whether the week on screen is the one of the team.
    pub fn time_team(&self) -> bool {
        self.time.team && self.db.is_admin()
    }
    fn wanted(&self, w: &Work) -> bool {
        if !self.time_team() {
            return w.who == self.db.me;
        }
        match &self.time.only {
            Only::All => true,
            Only::Project(p) => w.project == *p,
            Only::Company(name) => {
                let mut all = self.db.contacts.iter();
                all.any(|c| c.project == w.project && c.company == *name)
            }
        }
    }
    /// Entries of these days that the screen is about, agents' own work or people's.
    fn worked(&self, from: NaiveDate, to: NaiveDate, agent: bool) -> impl Iterator<Item = &Work> {
        let all = self.db.work.iter().map(|w| &**w);
        all.filter(move |w| w.agent == agent && w.day >= from && w.day <= to && self.wanted(w))
    }
    /// The lines of the week: yours by what you worked on, or everybody's by person and project.
    pub fn time_lines(&self) -> Vec<Line> {
        let (week, now, team) = (self.time_week(), self.now(), self.time_team());
        let mut lines: BTreeMap<Spot, Line> = BTreeMap::new();
        let mut heads: BTreeMap<String, Line> = BTreeMap::new();
        for w in self.worked(week[0], week[6], false) {
            let day = (w.day - week[0]).num_days() as usize;
            let spot = Spot {
                who: w.who.clone(),
                project: w.project.clone(),
                issue: if team { String::new() } else { w.issue.clone() },
            };
            let one = lines.entry(spot.clone()).or_insert_with(|| Line {
                spot,
                ..Line::default()
            });
            one.add(self, w, day, now);
            if team {
                let head = heads.entry(w.who.clone()).or_insert_with(|| Line {
                    spot: Spot {
                        who: w.who.clone(),
                        ..Spot::default()
                    },
                    whole: true,
                    ..Line::default()
                });
                head.add(self, w, day, now);
            }
        }
        if !team {
            // What somebody worked on last week is there to type into, below what they did this week.
            let before = week[0] - Days::new(7);
            let mut old: Vec<Spot> = vec![];
            for w in self.worked(before, week[0] - Days::new(1), false) {
                let spot = Spot {
                    who: w.who.clone(),
                    project: w.project.clone(),
                    issue: w.issue.clone(),
                };
                let empty = spot.project.is_empty() && spot.issue.is_empty();
                if !empty && !lines.contains_key(&spot) && !old.contains(&spot) && old.len() < 5 {
                    old.push(spot);
                }
            }
            let name = |l: &Line| {
                (
                    l.spot.project.is_empty(),
                    self.time_name(&l.spot).to_lowercase(),
                )
            };
            let mut all: Vec<Line> = lines.into_values().collect();
            all.sort_by_key(name);
            if week.contains(&self.today()) {
                all.extend(old.into_iter().map(|spot| Line {
                    spot,
                    ..Line::default()
                }));
            }
            return all;
        }
        let mut heads: Vec<Line> = heads.into_values().collect();
        heads.sort_by_key(|l| self.db.name(&l.spot.who).to_lowercase());
        let mut out = vec![];
        for head in heads {
            let who = head.spot.who.clone();
            out.push(head);
            let mut of: Vec<Line> = lines
                .values()
                .filter(|l| l.spot.who == who)
                .cloned()
                .collect();
            of.sort_by_key(|l| std::cmp::Reverse(l.total()));
            out.extend(of);
        }
        out
    }
    /// Everything of the week in one line, of people or of agents.
    pub fn time_total(&self, agent: bool) -> Line {
        let (week, now) = (self.time_week(), self.now());
        let mut sum = Line::default();
        for w in self.worked(week[0], week[6], agent) {
            let day = (w.day - week[0]).num_days() as usize;
            sum.add(self, w, day, now);
        }
        sum
    }
    /// The entries of the chosen day, the earliest first.
    pub fn time_entries(&self, agent: bool) -> Vec<&Work> {
        let day = self.time_day();
        let mut all: Vec<&Work> = self.worked(day, day, agent).collect();
        all.sort_by_key(|w| (self.db.name(&w.who).to_lowercase(), w.start));
        if !self.time_team() {
            all.sort_by_key(|w| w.start);
        }
        all
    }
    /// What a line is about, in words.
    pub fn time_name(&self, spot: &Spot) -> String {
        if let Some(i) = self.db.issue(&spot.issue) {
            return i.title.clone();
        }
        match self.db.project(&spot.project) {
            Some(p) => p.name.clone(),
            None if spot.project.is_empty() => t!("time.no_project").into(),
            None => t!("time.archived_project").into(),
        }
    }
    /// What this entry is worth, at the price it was saved with. Only admins have the rates.
    pub fn amount(&self, w: &Work, now: DateTime<Utc>) -> Option<(i64, String)> {
        // For nothing is no amount: hours that nobody pays say so by themselves.
        let priced = |r: &&(u32, String)| w.billable && r.0 > 0;
        let (rate, currency) = w.rate.as_ref().filter(priced)?;
        Some((phrase::worth(w.minutes(now), *rate), currency.clone()))
    }
    /// Whose time it is, in words. Somebody who left long ago has only an ID here.
    pub fn time_who(&self, who: &str) -> String {
        match self.db.person(who) {
            Some(w) => w.name.clone(),
            None => t!("time.former_teammate", who = who.get(..4).unwrap_or(who)),
        }
    }

    // ── Weeks that are done ────────────────────────────────────────────────

    /// What was said about this week of this person.
    pub fn week_of(&self, who: &str, monday: NaiveDate) -> Option<&Closed> {
        let about = |c: &&Closed| c.about(who, monday) && c.about(who, monday + Days::new(6));
        // Settled for everybody says more than what somebody handed in.
        let mut all: Vec<&Closed> = self.db.closed.iter().filter(about).collect();
        all.sort_by_key(|c| c.state != LockState::Settled);
        all.first().copied()
    }
    /// Your week on screen can be handed in: there is something in it, it is not ahead, and nothing of
    /// it runs.
    pub fn can_hand_in(&self) -> bool {
        let week = self.time_week();
        let open = self
            .week_of(&self.db.me, week[0])
            .is_none_or(|c| !c.holds());
        let mut all = self.db.work.iter();
        open && !self.time_team()
            && week[0] <= self.today()
            && all.any(|w| w.who == self.db.me && !w.agent && week.contains(&w.day))
    }
    /// The week on screen is over, or nearly, and nobody handed it in. What came over from version 1
    /// was settled there, so a week with nothing else in it asks for nothing.
    pub fn week_asks(&self) -> bool {
        let week = self.time_week();
        let mut all = self.db.work.iter();
        self.can_hand_in()
            && self.today() >= week[4]
            && all.any(|w| w.who == self.db.me && !w.agent && !w.old && week.contains(&w.day))
    }
    /// The weeks that wait for an admin, the oldest first.
    pub fn weeks_to_settle(&self) -> Vec<&Closed> {
        if !self.time_team() {
            return vec![];
        }
        let waits = |c: &&Closed| c.state == LockState::HandedIn;
        let mut all: Vec<&Closed> = self.db.closed.iter().filter(waits).collect();
        let who = |c: &Closed| c.who.as_ref().map(|w| self.time_who(w).to_lowercase());
        all.sort_by_key(|c| (c.from, who(c)));
        all
    }
    /// Everything of these days, for whoever decides about them.
    pub fn sum_of(&self, c: &Closed) -> Line {
        let (now, mut sum) = (self.now(), Line::default());
        let all = self.db.work.iter().map(|w| &**w);
        for w in all.filter(|w| !w.agent && c.about(&w.who, w.day)) {
            sum.add(self, w, 0, now);
        }
        sum
    }
    /// Says something about days. That is no step to take back: the week has its own way back.
    fn say_closed(&mut self, c: Closed, gone: bool, msg: &str) {
        let input = json!({
            "id": c.id, "person": c.who.as_ref().map(|w| self.person_id(w)), "from": c.from, "until": c.until,
            "state": c.state, "note": Some(&c.note).filter(|n| !n.is_empty()), "archived": gone,
        });
        let input = input.as_object().map(|o| {
            let said = o.iter().filter(|(_, v)| !v.is_null());
            said.map(|(k, v)| (k.clone(), v.clone())).collect()
        });
        let new = (!gone).then_some(c.clone());
        self.settled(msg, |db| {
            let again =
                |o: &Closed| o.state == LockState::Returned && (&o.who, o.from) == (&c.who, c.from);
            db.closed.retain(|o| o.id != c.id && !again(o));
            db.closed.extend(new.clone());
            let ids: Vec<String> = db.work.iter().map(|w| w.id.clone()).collect();
            for id in ids {
                let Some(w) = db.work.iter().find(|w| w.id == id) else {
                    continue;
                };
                if !c.about(&w.who, w.day) || w.end.is_none() {
                    continue;
                }
                let closed = |c: &&Closed| c.holds() && c.about(&w.who, w.day);
                let holds: Vec<LockState> =
                    db.closed.iter().filter(closed).map(|c| c.state).collect();
                let settled = holds.contains(&LockState::Settled);
                if let Some(w) = db.work_mut(&id) {
                    (w.locked, w.settled) = (!holds.is_empty(), settled);
                }
            }
        });
        self.send("time.lock", None, input.map_or(Value::Null, Value::Object));
    }
    fn hand_in(&mut self) {
        let week = self.time_week();
        if !self.can_hand_in() {
            return;
        }
        if self.running().is_some_and(|w| week.contains(&w.day)) {
            return self.warn(t!("time.stop_the_timer_first"), ToastAct::None);
        }
        let c = Closed {
            id: uuid::Uuid::new_v4().to_string(),
            who: Some(self.db.me.clone()),
            from: Some(week[0]),
            until: week[6],
            state: LockState::HandedIn,
            note: String::new(),
        };
        self.leave_time();
        self.say_closed(c, false, t!("time.week_handed_in"));
    }
    fn closed(&self, id: &str) -> Option<Closed> {
        self.db.closed.iter().find(|c| c.id == id).cloned()
    }
    /// Minutes that people and agents spent on something.
    fn spent(&self, of: impl Fn(&Work) -> bool) -> (i64, i64) {
        let now = self.now();
        let all = self.db.work.iter().filter(|w| of(w));
        all.fold((0, 0), |(people, agents), w| match w.agent {
            true => (people, agents + w.minutes(now)),
            false => (people + w.minutes(now), agents),
        })
    }
    pub fn spent_on_issue(&self, id: &str) -> (i64, i64) {
        self.spent(|w| !w.late && w.issue == id)
    }
    pub fn spent_on_project(&self, id: &str) -> (i64, i64) {
        self.spent(|w| !w.late && w.project == id)
    }

    /// What came after its days were closed. It counts for no budget before somebody opens them.
    pub fn late_on_project(&self, id: &str) -> (i64, i64) {
        self.spent(|w| w.late && w.project == id)
    }

    // ── Asking about a timer that was forgotten ────────────────────────────

    fn time_file(&self) -> Option<std::path::PathBuf> {
        Some(self.prefs.as_ref()?.with_file_name("timer"))
    }
    /// Somebody is here. A timer that was forgotten ends when that was last so.
    pub(crate) fn time_touch(&mut self) {
        self.time.touched = Some(self.now());
    }
    /// The timer moves on, and the screen with it.
    pub(super) fn time_ticks(&self) -> bool {
        self.running().is_some()
    }
    pub(super) fn first_tick(&self) -> bool {
        self.time.seen.is_none()
    }
    pub(crate) fn time_tick(&mut self) -> bool {
        let now = self.now();
        let Some(w) = self.running().cloned() else {
            self.time.seen = None;
            self.time.doubt = None;
            return false;
        };
        if self.began_ahead(&w) {
            self.time.seen = Some(now);
            self.time.doubt = Some(Doubt {
                id: w.id.clone(),
                end: w.start,
                slept: false,
                ahead: true,
            });
            return true;
        }
        if self.time.doubt.as_ref().is_some_and(|d| d.ahead) {
            self.time.doubt = None;
        }
        let minutes = |from: DateTime<Utc>| (now - from).num_minutes();
        let slept = self
            .time
            .seen
            .filter(|t| *t > w.start && minutes(*t) >= GAP);
        if self.time.seen.is_none() {
            // The window is new. The one before may have known more about this timer.
            let text = self
                .time_file()
                .and_then(|p| std::fs::read_to_string(p).ok());
            let text = text.unwrap_or_default();
            let mut words = text.split_whitespace();
            if words.next() == Some(&*w.id) {
                let there = words.next().and_then(|t| t.parse().ok());
                self.time.touched = there.max(self.time.touched.filter(|_| there.is_none()));
                if words.next() == Some("asked") {
                    self.time.asked.clone_from(&w.id);
                }
            }
        }
        self.time.seen = Some(now);
        if self.time.doubt.as_ref().is_some_and(|d| d.id != w.id) {
            self.time.doubt = None;
        }
        if let Some(end) = slept {
            self.time.doubt = Some(Doubt {
                id: w.id.clone(),
                end,
                slept: true,
                ahead: false,
            });
        } else if self.time.doubt.is_none() && minutes(w.start) >= LONG && self.time.asked != w.id {
            let there = self.time.touched.filter(|t| *t > w.start && *t <= now);
            let day = w.start + chrono::Duration::hours(8);
            self.time.doubt = Some(Doubt {
                id: w.id.clone(),
                end: there.unwrap_or(day),
                slept: false,
                ahead: false,
            });
        }
        self.time_note(&w.id);
        true
    }
    /// This timer waits here and starts in the future: the clock was ahead and is right now. How long
    /// it runs already is in no clock, so nothing sends it before somebody said when it began. The
    /// queue remembers that it asks, also when that future is over.
    fn began_ahead(&self, w: &Work) -> bool {
        w.unsent && w.runs() && (w.asks || (w.start - self.now()).num_seconds() > 60)
    }
    /// Ends or changes no timer of which nobody knows when it began. True if that is so.
    fn asks_when(&mut self) -> bool {
        let Some(w) = self.running().filter(|w| self.began_ahead(w)).cloned() else {
            return false;
        };
        self.apply(Act::Time(TimeAct::Fix(w.id)));
        self.warn(t!("time.say_when_this_timer_started"), ToastAct::None);
        true
    }
    /// The next window has to know when somebody was here last, and that it was asked.
    fn time_note(&self, id: &str) {
        let Some((path, at)) = self.time_file().zip(self.time.touched) else {
            return;
        };
        let asked = if self.time.asked == id { "asked" } else { "" };
        let _ = std::fs::write(path, format!("{id} {} {asked}\n", at.to_rfc3339()));
    }

    // ── Writing ────────────────────────────────────────────────────────────

    /// Where an entry belongs, as the server takes it. The project comes with the issue.
    fn time_place(&self, issue: &str, project: &str) -> Value {
        if !issue.is_empty() {
            json!({ "issue": self.db.lasting_issue(issue) })
        } else if !project.is_empty() {
            json!({ "issue": null, "project": self.db.lasting_project(project) })
        } else {
            json!({ "issue": null, "project": null })
        }
    }
    fn new_work(&self, issue: &str, project: &str, start: DateTime<Utc>) -> Work {
        let of = self.db.issue(issue).map(|i| i.project.clone());
        let project = of.unwrap_or_else(|| project.into());
        Work {
            id: uuid::Uuid::new_v4().to_string(),
            rev: "0".into(),
            who: self.db.me.clone(),
            author: self.db.me.clone(),
            agent: false,
            billable: self.db.worth(&project).billable,
            issue: issue.into(),
            note: String::new(),
            day: start.with_timezone(&Local).date_naive(),
            start,
            end: None,
            offset: None,
            end_offset: None,
            timer: true,
            cut: false,
            rate: self.db.price(&project).filter(|_| self.db.is_admin()),
            project,
            locked: false,
            settled: false,
            late: false,
            old: false,
            unsent: true,
            asks: false,
        }
    }
    /// One more entry. A timer ends the one before.
    fn put_work(db: &mut Db, w: Work) {
        if w.timer {
            let open = db.work.iter().find(|o| {
                o.timer && !o.agent && o.who == w.who && o.start <= w.start && o.end.is_none()
            });
            if let Some(id) = open.map(|o| o.id.clone())
                && let Some(o) = db.work_mut(&id)
            {
                (o.end, o.cut) = (Some(w.start), true);
            }
        }
        db.work.insert(0, Arc::new(w));
    }
    fn send_new_work(&mut self, w: &Work, billable: Option<bool>) {
        let mut input = self.time_place(&w.issue, &w.project);
        if let Some(o) = input.as_object_mut() {
            o.retain(|_, v| !v.is_null());
        }
        input["id"] = json!(w.id);
        input["expected"] = json!("0");
        input["start"] = json!(w.start);
        input["zone"] = json!(phrase::zone());
        if let Some(end) = w.end {
            input["end"] = json!(end);
        }
        if !w.note.is_empty() {
            input["note"] = json!(w.note);
        }
        if let Some(billable) = billable {
            input["billable"] = json!(billable);
        }
        self.send("time.save", None, input);
    }
    fn send_work(&mut self, w: &Work, patch: Value) {
        let known = Remote {
            id: w.id.clone(),
            rev: w.rev.clone(),
        };
        self.send("time.save", Some(known), patch);
    }
    fn save_work(&mut self, w: &Work, msg: &str, patch: Value, f: impl FnOnce(&mut Work)) {
        self.change(msg, |db| {
            if let Some(w) = db.work_mut(&w.id) {
                f(w);
            }
        });
        self.send_work(w, patch);
    }
    fn stop(&mut self, at: DateTime<Utc>) {
        let Some(w) = self.running().cloned() else {
            return;
        };
        let end = at.max(w.start);
        let spent = hours(phrase::between(w.start, end));
        self.save_work(
            &w,
            &t!("time.stopped_after", spent = spent),
            json!({ "end": end }),
            |w| {
                w.end = Some(end);
            },
        );
        self.time.doubt = None;
    }
    fn work(&self, id: &str) -> Option<Work> {
        self.db
            .work
            .iter()
            .find(|w| w.id == id)
            .map(|w| (**w).clone())
    }
    /// Where the words say it belongs: the issue and the project.
    fn time_of(&self, said: &Said) -> Result<(String, String), String> {
        let issue = match &said.issue {
            None => String::new(),
            Some(id) => {
                let there = self.db.issue(id).map(|i| i.id.clone());
                there.ok_or(t!("time.not_in_your_workspace", id = id))?
            }
        };
        let project = match &said.project {
            None => String::new(),
            Some(name) => {
                let low = |t: &str| t.to_lowercase().replace(' ', "-");
                let mut all = self.db.projects.iter();
                let there = all.find(|p| p.id == *name || low(&p.name) == *name);
                let there = there.map(|p| p.id.clone());
                there.ok_or(t!("time.there_is_no_project", name = name))?
            }
        };
        Ok((issue, project))
    }
    fn last_end(&self, day: NaiveDate) -> Option<DateTime<Utc>> {
        let mine = self.db.work.iter();
        let mine = mine.filter(|w| w.who == self.db.me && !w.agent && w.day == day);
        mine.filter_map(|w| w.end).max()
    }
    fn add_time(&mut self) {
        let text = self.time.add.text.trim().to_owned();
        if text.is_empty() {
            return;
        }
        let read = phrase::read_with(&text, self.today(), "", |key| self.db.issue(key).is_some())
            .and_then(|mut said| {
                // Without a day it is the chosen one.
                if said.timed() && said.day.is_none() && !said.since {
                    said.day = self.time.day;
                }
                let there = Local.from_utc_datetime(&self.now().naive_utc());
                let span = said.span(&there, |day| self.last_end(day))?;
                Ok((said, span))
            });
        let (said, (start, end)) = match read {
            Ok(read) => read,
            Err(why) => return self.warn(unclear(&why), ToastAct::None),
        };
        let (issue, project) = match self.time_of(&said) {
            Ok(place) => place,
            Err(why) => return self.warn(why, ToastAct::None),
        };
        if end.is_none() && self.asks_when() {
            return;
        }
        let mut w = self.new_work(&issue, &project, start);
        (w.end, w.timer) = (end, end.is_none());
        w.note = said.note.clone();
        w.billable = said.billable.unwrap_or(w.billable);
        self.time.add.clear();
        if end.is_some() {
            self.time.day = Some(w.day).filter(|d| *d != self.today());
        }
        let new = w.clone();
        let msg = match end {
            Some(_) => t!("time.added", hours = hours(w.minutes(start))),
            None => String::new(),
        };
        self.change(msg, |db| Self::put_work(db, new));
        self.send_new_work(&w, said.billable);
    }
    /// What you did last, each thing once, the newest first. What is gone or runs is not in it.
    pub fn time_recent(&self) -> Vec<&Work> {
        let mut out: Vec<&Work> = vec![];
        let there = |w: &Work| {
            (w.issue.is_empty() || self.db.issue(&w.issue).is_some())
                && (w.project.is_empty() || self.db.project(&w.project).is_some())
                && !(w.issue.is_empty() && w.project.is_empty() && w.note.is_empty())
        };
        let mine = self.db.work.iter().map(|w| &**w);
        let mut mine: Vec<&Work> = mine
            .filter(|w| w.who == self.db.me && !w.agent && there(w))
            .collect();
        mine.sort_by_key(|w| std::cmp::Reverse(w.start));
        for w in mine {
            let same =
                |o: &&Work| (&o.issue, &o.project, &o.note) == (&w.issue, &w.project, &w.note);
            if !out.iter().any(same) {
                out.push(w);
            }
        }
        out.retain(|w| !w.runs());
        out.truncate(8);
        out
    }
    /// The phrase that says what this entry says now.
    fn time_words(&self, w: &Work) -> String {
        let number = self
            .db
            .issue(&w.issue)
            .map(Issue::number)
            .filter(|key| zack_proto::Ref::is_issue_key(key));
        let project = Some(&*w.project).filter(|p| !p.is_empty());
        phrase::write(&Local, (w.start, w.end), number, project, &w.note)
    }
    /// The new times of an entry whose words were changed. What the words still say as before stays
    /// to the second, whatever they leave out.
    fn retimed(
        &self,
        w: &Work,
        was: &Said,
        said: &Said,
    ) -> Result<(DateTime<Utc>, Option<DateTime<Utc>>), Unclear> {
        let there = |t: DateTime<Utc>| t.with_timezone(&Local).naive_local();
        let old = there(w.start);
        let day = said.day.unwrap_or(old.date());
        let moved = day - old.date();
        let same_start = said.start == was.start || said.start.is_none() && said.minutes.is_some();
        let start = match (same_start, moved.is_zero()) {
            (true, true) => w.start,
            (true, false) => phrase::local(&Local, day, old.time()),
            (false, _) => match said.start {
                Some(start) => phrase::local(&Local, day, start),
                None => return Err(Unclear::HowLong),
            },
        };
        let same_end = (said.end, said.minutes, said.since) == (was.end, was.minutes, was.since);
        let end = match (said.end, said.minutes, w.end) {
            _ if same_end && moved.is_zero() => w.end,
            (_, _, Some(end)) if same_end => {
                let end = there(end);
                Some(phrase::local(&Local, end.date() + moved, end.time()))
            }
            (Some(end), ..) => {
                // More than a day of it is in no words, so it still ends on the day it did.
                let last = w.end.filter(|e| (*e - w.start).num_hours() >= 24);
                let last = last.map(|e| phrase::local(&Local, there(e).date() + moved, end));
                let last = last.filter(|e| *e > start);
                Some(last.unwrap_or_else(|| phrase::until(&Local, start, end)))
            }
            (None, Some(m), _) => Some(start + chrono::Duration::minutes(m.into())),
            (None, None, _) if said.since => None,
            _ => return Err(Unclear::HowLong),
        };
        // Its start went past the end that nobody touched.
        let end = match end {
            Some(end) if end < start && same_end => {
                Some(phrase::until(&Local, start, there(end).time()))
            }
            end => end,
        };
        if day > self.today() || end.is_none() && start > self.now() {
            return Err(Unclear::Ahead);
        }
        Ok((start, end))
    }
    fn save_fix(&mut self) {
        let Some(w) = self.time.fix.take().and_then(|id| self.work(&id)) else {
            return;
        };
        let (text, words) = (self.time.words.text.trim().to_owned(), self.time_words(&w));
        // The same start once more is an answer too.
        if text == words && !w.asks {
            return;
        }
        let today = self.today();
        let known = |key: &str| self.db.issue(key).is_some();
        let was = phrase::read_with(&words, today, &w.note, known).unwrap_or_default();
        let read = phrase::read_with(&text, today, &w.note, known)
            .and_then(|said| Ok((self.retimed(&w, &was, &said)?, said)));
        let place = read.map_err(|why| unclear(&why)).and_then(|(span, said)| {
            // A project that is gone here has no name to find it by.
            let same = (&said.issue, &said.project) == (&was.issue, &was.project);
            let place = match same {
                true => (w.issue.clone(), w.project.clone()),
                false => self.time_of(&said)?,
            };
            Ok((place, said, span))
        });
        let ((issue, mut project), said, (start, end)) = match place {
            Ok(all) => all,
            Err(why) => {
                // The words stay to be put right.
                self.time.fix = Some(w.id);
                return self.warn(why, ToastAct::None);
            }
        };
        let mut patch = json!({});
        let moved = issue != w.issue || issue.is_empty() && project != w.project;
        if moved {
            patch = self.time_place(&issue, &project);
        }
        if let Some(i) = self.db.issue(&issue).filter(|_| moved) {
            project = i.project.clone();
        }
        if start != w.start || w.asks {
            patch["start"] = json!(start);
        }
        if end != w.end {
            patch["end"] = json!(end);
            // Only a timer that runs takes an end alone. Later that is a stop from another device.
            if !w.runs() {
                patch["start"] = json!(start);
            }
        }
        let note = if said.note == was.note {
            w.note.clone()
        } else {
            said.note
        };
        if note != w.note {
            patch["note"] = match &*note {
                "" => Value::Null,
                note => json!(note),
            };
        }
        if let Some(billable) = said.billable.filter(|b| *b != w.billable) {
            patch["billable"] = json!(billable);
        }
        if patch.as_object().is_none_or(|o| o.is_empty()) {
            return;
        }
        let day = match start == w.start {
            true => w.day,
            false => start.with_timezone(&Local).date_naive(),
        };
        let price = self.db.price(&project);
        self.save_work(&w, t!("time.changed"), patch, |w| {
            if start != w.start {
                w.offset = None;
            }
            if end != w.end {
                w.end_offset = None;
            }
            (w.issue, w.project, w.note) = (issue, project, note);
            (w.start, w.end, w.day, w.asks) = (start, end, day, false);
            w.billable = said.billable.unwrap_or(w.billable);
            if moved {
                w.rate = price;
            }
        });
    }
    /// Somebody typed how long they worked on something that day. More of it becomes an entry after the
    /// last one, less of it shortens what was entered by hand.
    fn save_cell(&mut self) {
        let Some((spot, day)) = self.time.cell.take() else {
            return;
        };
        let text = self.time.amount.text.trim().to_owned();
        let day = self.time_week()[day.min(6)];
        let now = self.now();
        let mut of: Vec<Work> = self
            .worked(day, day, false)
            .filter(|w| (&w.project, &w.issue) == (&spot.project, &spot.issue))
            .cloned()
            .collect();
        of.sort_by_key(|w| w.start);
        let was: i64 = of.iter().map(|w| w.minutes(now)).sum();
        let typed = if text.is_empty() {
            Some(0)
        } else {
            phrase::minutes(&text)
        };
        let Some(typed) = typed.map(i64::from) else {
            return self.warn(unclear(&Unclear::HowLong), ToastAct::None);
        };
        if typed == was {
            return;
        }
        if day > self.today() {
            return self.warn(unclear(&Unclear::Ahead), ToastAct::None);
        }
        let whole = phrase::minutes_of(&Local, day);
        if typed > whole {
            let text = tn!("time.only_hours", whole / 60);
            return self.warn(text, ToastAct::None);
        }
        let long = |m: i64| chrono::Duration::minutes(m);
        let last = of.last().filter(|w| !w.locked).cloned();
        if typed > was {
            let more = long(typed - was);
            let free = |w: &Work| {
                let mut all = self.db.work.iter();
                !all.any(|o| o.who == w.who && !o.agent && o.day == day && o.start > w.start)
            };
            if let Some(w) = last.filter(|w| !w.timer && free(w))
                && let Some(end) = w.end.map(|end| end + more)
            {
                let patch = json!({ "start": w.start, "end": end });
                return self.save_work(&w, t!("time.changed"), patch, |w| w.end = Some(end));
            }
            let nine = NaiveTime::from_hms_opt(9, 0, 0).unwrap_or_default();
            let start = self.last_end(day);
            let start = start.unwrap_or_else(|| phrase::local(&Local, day, nine));
            // It has to fit into that day.
            let night = phrase::local(&Local, day + Days::new(1), NaiveTime::MIN);
            let start = start.min(night - more);
            let mut w = self.new_work(&spot.issue, &spot.project, start);
            (w.end, w.timer, w.day) = (Some(start + more), false, day);
            let new = w.clone();
            self.change(t!("time.added", hours = hours(typed - was)), |db| {
                Self::put_work(db, new);
            });
            return self.send_new_work(&w, None);
        }
        let mut rest = was - typed;
        let mut cuts: Vec<(Work, Option<DateTime<Utc>>)> = vec![];
        let alone = of.len() == 1;
        for w in of.into_iter().rev() {
            let Some(end) = w
                .end
                .filter(|_| rest > 0 && !w.locked && (alone || !w.timer))
            else {
                continue;
            };
            let less = rest.min(w.minutes(now));
            rest -= less;
            let whole = less == w.minutes(now);
            cuts.push((w, (!whole).then(|| end - long(less))));
        }
        if rest > 0 {
            return self.warn(t!("time.change_the_timers_below"), ToastAct::None);
        }
        let new = cuts.clone();
        self.change(t!("time.changed"), |db| {
            for (w, end) in &new {
                match end {
                    None => db.work.retain(|o| o.id != w.id),
                    Some(_) => {
                        if let Some(o) = db.work_mut(&w.id) {
                            o.end = *end;
                        }
                    }
                }
            }
        });
        for (w, end) in cuts {
            let patch = match end {
                None => json!({ "archived": true }),
                Some(end) => json!({ "start": w.start, "end": end }),
            };
            self.send_work(&w, patch);
        }
    }

    // ── What a project is worth ────────────────────────────────────────────

    /// The two fields say what is there, unless somebody types in them.
    pub(super) fn follow_worth(&mut self) {
        let Some(p) = self.proj.clone().filter(|_| self.db.is_admin()) else {
            return;
        };
        let w = self.db.worth(&p);
        let new = self.time.worth_of != w.id;
        let rate = w.rate.map(plain).unwrap_or_default();
        let budget = w.budget.map(|b| hours(b.into())).unwrap_or_default();
        let budget = budget.trim_end_matches(":00").to_owned();
        if new || !self.time.rate.focused {
            self.time.rate = TextEdit::new(rate);
        }
        if new || !self.time.budget.focused {
            self.time.budget = TextEdit::new(budget);
        }
        self.time.worth_of = w.id;
    }
    fn save_worth(&mut self, project: &str, patch: Value, f: impl FnOnce(&mut Worth)) {
        let old = self.db.worth(project);
        let mut new = old.clone();
        f(&mut new);
        if new == old {
            return;
        }
        self.change(t!("time.changed"), |db| {
            if db.worth.iter().any(|w| w.id == new.id) {
                if let Some(w) = db.worth.row(|w| w.id == new.id) {
                    *w = new;
                }
            } else {
                db.worth.push(new);
            }
        });
        let known = Remote {
            id: old.id,
            rev: old.rev,
        };
        self.send("time.worth", Some(known), patch);
    }
    fn save_worth_fields(&mut self, project: &str) {
        let long = |text: &str| match text.trim().split_once(':') {
            _ if text.trim().is_empty() => Some(None),
            // A budget has more hours than a day.
            Some((h, m)) => {
                let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
                (m < 60 && h <= 1_000_000).then_some(Some(h * 60 + m))
            }
            None => {
                let text = text
                    .trim()
                    .trim_end_matches('h')
                    .trim_end()
                    .replace(',', ".");
                let n: f64 = text.parse().ok()?;
                (0.0..=1_000_000.0)
                    .contains(&n)
                    .then(|| Some((n * 60.0).round() as u32))
            }
        };
        let rate = cents(&self.time.rate.text);
        let budget = long(&self.time.budget.text).map(|b| b.filter(|b| *b > 0));
        let (Some(rate), Some(budget)) = (rate, budget) else {
            return self.warn(t!("time.this_is_not_a_number"), ToastAct::None);
        };
        let old = self.db.worth(project);
        let mut patch = json!({});
        if rate != old.rate {
            patch["rate_cents"] = json!(rate);
        }
        if budget != old.budget {
            patch["budget_minutes"] = json!(budget);
        }
        self.save_worth(project, patch, |w| (w.rate, w.budget) = (rate, budget));
    }

    // ── Export ─────────────────────────────────────────────────────────────

    /// These days as a table for a spreadsheet, the same one `zack export` writes.
    pub fn time_sheet(&self, from: NaiveDate, to: NaiveDate) -> String {
        let mut all: Vec<&Work> = self.worked(from, to, false).collect();
        all.extend(self.worked(from, to, true));
        all.sort_by_key(|w| (w.day, self.db.name(&w.who).to_lowercase(), w.start));
        let rows = all.into_iter().map(|w| {
            let issue = self.db.issue(&w.issue);
            let project = self.db.project(&w.project);
            let ahead = |at: DateTime<Utc>, known: Option<chrono::FixedOffset>| {
                let here = || *at.with_timezone(&Local).offset();
                known.unwrap_or_else(here).local_minus_utc() / 60
            };
            sheet::Hours {
                day: w.day,
                person: self.time_who(&w.who),
                author: self.time_who(&w.author),
                agent: w.agent,
                project: project.map(|p| p.name.clone()).unwrap_or_default(),
                issue: issue.map(|i| i.number().to_owned()).unwrap_or_default(),
                title: issue.map(|i| i.title.clone()).unwrap_or_default(),
                note: w.note.clone(),
                start: w.start,
                end: w.end,
                offsets: [
                    ahead(w.start, w.offset),
                    ahead(w.end.unwrap_or(w.start), w.end_offset),
                ],
                billable: w.billable,
                rate: w.rate.clone(),
                settled: match () {
                    _ if w.late => sheet::Settled::Late,
                    _ if w.settled => sheet::Settled::Yes,
                    _ if w.locked => sheet::Settled::HandedIn,
                    _ => sheet::Settled::No,
                },
            }
        });
        sheet::table(rows, self.now(), self.db.is_admin())
    }
    fn export_time(&mut self, from: NaiveDate, to: NaiveDate) {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        let Some(home) = home.map(std::path::PathBuf::from) else {
            return;
        };
        let down = home.join("Downloads");
        let dir = if down.is_dir() { down } else { home };
        let name = format!("zack-time-{from}-{to}");
        let mut path = dir.join(format!("{name}.csv"));
        // Nothing that is there is written over.
        for n in 2..1000 {
            if !path.exists() {
                break;
            }
            path = dir.join(format!("{name}-{n}.csv"));
        }
        let sheet = self.time_sheet(from, to);
        match std::fs::write(&path, sheet) {
            Ok(()) => self.say(t!("time.saved_as", path = path.display()), ToastAct::None),
            Err(e) => self.warn(t!("time.not_saved", why = e), ToastAct::None),
        }
    }

    // ── Actions ────────────────────────────────────────────────────────────

    /// What the screen shows no longer holds a field somebody types in.
    pub(crate) fn leave_time(&mut self) {
        (self.time.cell, self.time.fix, self.time.back) = (None, None, None);
    }
    /// The actions of one entry.
    pub(crate) fn time_items(&self, id: &str) -> Vec<MenuItem> {
        let Some(w) = self.work(id).filter(|w| w.who == self.db.me && !w.locked) else {
            return vec![];
        };
        let row = |icon, text: &str, act| MenuItem {
            glyph: Glyph::Icon(icon),
            text: text.into(),
            on: false,
            act: Act::Time(act),
        };
        let id = || id.to_string();
        let mut items = vec![];
        if let Some(i) = self.db.issue(&w.issue) {
            items.push(MenuItem {
                act: Act::Open(i.id.clone()),
                ..row(
                    &icons::RIGHT,
                    &t!("time.open_issue", number = i.number()),
                    TimeAct::Today,
                )
            });
        }
        if w.agent {
            items.extend([
                row(&icons::CHECK, t!("time.count_as_mine"), TimeAct::Take(id())),
                row(&icons::X, t!("time.remove"), TimeAct::Remove(id())),
            ]);
            return items;
        }
        let paid = if w.billable {
            t!("time.not_billable")
        } else {
            t!("time.billable")
        };
        items.extend([
            row(&icons::CLOCK, t!("time.change"), TimeAct::Fix(id())),
            row(&icons::CHECK, paid, TimeAct::Billable(id(), !w.billable)),
            row(&icons::X, t!("time.remove"), TimeAct::Remove(id())),
        ]);
        items
    }
    pub(super) fn act_time(&mut self, act: TimeAct) {
        use TimeAct::*;
        let item = |glyph, text: String, on, act| MenuItem {
            glyph,
            text,
            on,
            act: Act::Time(act),
        };
        match act {
            Toggle(_) | Stop(_) | Again(_) if self.asks_when() => self.ov = None,
            Toggle(issue) => {
                let now = self.now();
                let issue = issue.unwrap_or_default();
                let there = self.db.issue(&issue).map(|i| i.id.clone());
                let issue = there.unwrap_or_default();
                if self
                    .running()
                    .is_some_and(|w| issue.is_empty() || w.issue == issue)
                {
                    return self.stop(now);
                }
                let project = self.proj.clone().unwrap_or_default();
                let w = self.new_work(&issue, &project, now);
                let new = w.clone();
                self.change("", |db| Self::put_work(db, new));
                self.send_new_work(&w, None);
                self.time.doubt = None;
            }
            Stop(at) => self.stop(at.unwrap_or_else(|| self.now())),
            Again(id) => {
                self.ov = None;
                let Some(old) = self.work(&id).filter(|w| w.who == self.db.me) else {
                    return;
                };
                let mut w = self.new_work(&old.issue, &old.project, self.now());
                (w.note, w.billable) = (old.note, old.billable);
                let new = w.clone();
                self.change("", |db| Self::put_work(db, new));
                self.send_new_work(&w, Some(w.billable));
                self.time.doubt = None;
            }
            AgainMenu => {
                let all = self.time_recent().into_iter().map(|w| {
                    let project = self.db.project(&w.project);
                    // The note tells two entries of one issue apart, so it stands before the name.
                    let name = match (self.db.issue(&w.issue), &*w.note, project) {
                        (Some(i), "", _) => format!("{} {}", i.number(), i.title),
                        (Some(i), note, _) => format!("{} {note}", i.number()),
                        (None, "", Some(p)) => p.name.clone(),
                        (None, note, _) => note.to_owned(),
                    };
                    let glyph = match project {
                        Some(p) => Glyph::Bead(p.bead),
                        None => Glyph::Icon(&icons::CLOCK),
                    };
                    item(glyph, name, false, Again(w.id.clone()))
                });
                let all = all.collect();
                self.menu(About::Nothing, t!("time.start_again"), "time-again", all);
            }
            GoOn => {
                if let Some(d) = self.time.doubt.take() {
                    self.time.asked.clone_from(&d.id);
                    self.time_note(&d.id);
                }
            }
            New => {
                self.act(Act::Go(Screen::Time));
                self.time.focus = Some("time-add");
            }
            Add => self.add_time(),
            Turn(weeks) => {
                self.leave_time();
                let to = self.time_day() + chrono::Duration::weeks(weeks);
                self.time.day = Some(to).filter(|d| *d != self.today());
            }
            Step(days) => {
                self.leave_time();
                let to = self.time_day() + chrono::Duration::days(days);
                self.time.day = Some(to).filter(|d| *d != self.today());
            }
            Today => {
                self.leave_time();
                self.time.day = None;
            }
            Day(day) => {
                self.leave_time();
                self.time.day = Some(day).filter(|d| *d != self.today());
            }
            Team(on) => {
                self.leave_time();
                self.time.team = on;
            }
            Cell(spot, day) => {
                self.save_cell();
                self.time.fix = None;
                let date = self.time_week()[day.min(6)];
                self.time.day = Some(date).filter(|d| *d != self.today());
                let line = self.time_lines().into_iter().find(|l| l.spot == spot);
                let now = line.map_or(0, |l| l.cells[day.min(6)]);
                let text = if now == 0 { String::new() } else { hours(now) };
                self.time.amount = TextEdit::new(text);
                (self.time.amount.anchor, self.time.amount.focus) =
                    (0, self.time.amount.text.len());
                self.time.cell = Some((spot, day));
                self.time.focus = Some("time-cell");
            }
            SaveCell => self.save_cell(),
            Fix(id) => {
                let mine = |w: &Work| w.who == self.db.me && !w.agent && !w.locked;
                let Some(w) = self.work(&id).filter(mine) else {
                    return;
                };
                // Also from the notice above every other screen.
                if !self.on_time() || !self.time_week().contains(&w.day) {
                    self.act(Act::Go(Screen::Time));
                    self.time.day = Some(w.day).filter(|d| *d != self.today());
                }
                self.time.cell = None;
                self.time.words = TextEdit::new(self.time_words(&w));
                self.time.fix = Some(id);
                self.time.focus = Some("time-fix");
            }
            SaveFix => self.save_fix(),
            More(id) => {
                let items = self.time_items(&id);
                self.menu(About::Nothing, "", &format!("time-more-{id}"), items);
            }
            Billable(id, on) => {
                self.ov = None;
                let Some(w) = self.work(&id) else { return };
                let msg = if on {
                    t!("time.billable")
                } else {
                    t!("time.not_billable")
                };
                self.save_work(&w, msg, json!({ "billable": on }), |w| w.billable = on);
            }
            Take(id) => {
                self.ov = None;
                let Some(w) = self.work(&id) else { return };
                let paid = self.db.worth(&w.project).billable;
                let price = self.db.price(&w.project);
                let now = self.now();
                self.save_work(
                    &w,
                    t!("time.counts_as_yours"),
                    json!({ "agent": false }),
                    |w| {
                        (w.agent, w.billable, w.rate) = (false, paid, price);
                        w.end = w.end.or(Some(now));
                    },
                );
            }
            Remove(id) => {
                self.ov = None;
                let Some(w) = self.work(&id) else { return };
                self.change(t!("time.removed"), |db| db.work.retain(|w| w.id != id));
                self.send_work(&w, json!({ "archived": true }));
            }
            FilterMenu => {
                let only = |o: self::Only| (self.time.only == o, TimeAct::Only(o));
                let all = only(self::Only::All);
                let mut items = vec![item(
                    Glyph::None,
                    t!("time.everything").into(),
                    all.0,
                    all.1,
                )];
                for p in &self.db.projects {
                    let (on, act) = only(self::Only::Project(p.id.clone()));
                    items.push(item(Glyph::Bead(p.bead), p.name.clone(), on, act));
                }
                let names = self.db.contacts.iter().map(|c| c.company.as_str());
                let names: std::collections::BTreeSet<_> =
                    names.filter(|n| !n.is_empty()).collect();
                for name in names {
                    let (on, act) = only(self::Only::Company(name.into()));
                    items.push(item(Glyph::Icon(&icons::USERS), name.into(), on, act));
                }
                self.menu(About::Nothing, t!("time.show"), "time-filter", items);
            }
            Only(only) => {
                self.ov = None;
                self.time.only = only;
            }
            ExportMenu => {
                let week = self.time_week();
                let first = week[0].with_day0(0).unwrap_or(week[0]);
                let next = first + chrono::Months::new(1);
                let before = first - chrono::Months::new(1);
                let end = |d: NaiveDate| d - Days::new(1);
                let icon = Glyph::Icon(&icons::CALENDAR);
                let month = |d: NaiveDate| zack_i18n::month(d);
                let mut items = vec![
                    item(
                        icon.clone(),
                        t!("time.export_this_week").into(),
                        false,
                        Export(week[0], week[6]),
                    ),
                    item(
                        icon.clone(),
                        t!("time.export_month", month = month(first)),
                        false,
                        Export(first, end(next)),
                    ),
                    item(
                        icon,
                        t!("time.export_month", month = month(before)),
                        false,
                        Export(before, end(first)),
                    ),
                ];
                let icon = Glyph::Icon(&icons::PLUS);
                items.push(item(
                    icon,
                    t!("time.import_a_csv_file").into(),
                    false,
                    Import,
                ));
                self.menu(
                    About::Nothing,
                    t!("time.import_or_export"),
                    "time-export",
                    items,
                );
            }
            Export(from, to) => {
                self.ov = None;
                self.export_time(from, to);
            }
            Paid(project, on) => {
                let patch = json!({ "billable": on });
                self.save_worth(&project, patch, |w| w.billable = on);
            }
            // The window asks for the file, see `run_from`.
            Import => {
                self.ov = None;
                self.time.brought = None;
            }
            Bring => self.bring(),
            BringNot => self.time.brought = None,
            WhoseMenu(at) => self.whose_menu(at),
            Assign(at, whose) => {
                self.ov = None;
                self.assign(at, whose);
            }
            DayFirst(first) => self.day_comes_first(first),
            Place => self.place_table(),
            HandIn => self.hand_in(),
            TakeBack(id) => {
                if let Some(c) = self.closed(&id) {
                    self.say_closed(c, true, t!("time.the_week_is_open_again"));
                }
            }
            Look(id) => {
                let Some(c) = self.closed(&id) else { return };
                self.leave_time();
                self.time.only = self::Only::All;
                self.time.day = c.from.filter(|d| *d != self.today());
            }
            Settle(id) => {
                self.time.back = None;
                if let Some(mut c) = self.closed(&id) {
                    c.state = LockState::Settled;
                    self.say_closed(c, false, t!("time.week_settled"));
                }
            }
            Why(id) => {
                self.time.why.clear();
                self.time.focus = id.is_some().then_some("time-why");
                self.time.back = id;
            }
            SendBack(id) => {
                self.time.back = None;
                if let Some(mut c) = self.closed(&id) {
                    c.state = LockState::Returned;
                    c.note = self.time.why.text.trim().chars().take(1000).collect();
                    self.say_closed(c, false, t!("time.week_sent_back"));
                }
            }
            SaveWorth(project) => self.save_worth_fields(&project),
        }
    }
}
