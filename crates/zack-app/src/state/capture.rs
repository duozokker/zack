//! New issues: the dialog, dates as words, the global shortcut.
use super::*;
use crate::actions::{On, Row};
use chrono::{Datelike, NaiveDate};
use zack_proto::when::{self, Found};

/// Brings up one line from any program.
pub const SHORTCUT: &str = "ctrl+alt+z";

/// Drafts kept on this device, over a restart.
const LINE: &str = "capture";
const PLACE: &str = "capture.place";
/// The words of the line that were said to be no day.
const PLAIN: &str = "capture.plain";
/// The offered words that were taken as the day.
const TOOK: &str = "capture.took";

/// Fields of the New issue and New project dialogs.
#[derive(Clone, Debug)]
pub struct Draft {
    /// The refused issue this one is made from. It goes once this one is on disk.
    pub(super) replaces: Option<String>,
    pub title: TextEdit,
    pub desc: TextEdit,
    pub project: String,
    pub prio: u8,
    pub who: String,
    pub lead: String,
    pub target: String,
    pub private: bool,
    /// Who may see it is not known, so it is asked for before anything is created.
    pub ask: bool,
    /// A day picked by hand. It wins over the words of the title.
    pub due: Option<NaiveDate>,
    /// Words of the title that stay words, because their chip was closed.
    pub plain: String,
    /// Words of the title that were offered as a day and taken.
    pub took: String,
    /// Ids, so that a label renamed or not yet here is not lost. The demo has no ids: names.
    pub labels: Vec<String>,
    /// Source and note of a refused write, so that its evidence is not typed twice.
    pub(super) proof: Option<(String, String)>,
}

pub(super) fn draft() -> Draft {
    Draft {
        replaces: None,
        title: TextEdit::default(),
        desc: TextEdit::default(),
        project: String::new(),
        prio: 2,
        who: String::new(),
        lead: String::new(),
        target: String::new(),
        private: false,
        ask: false,
        due: None,
        plain: String::new(),
        took: String::new(),
        labels: vec![],
        proof: None,
    }
}

/// Where the create that waits for its evidence was written. That form stays as it is until the
/// evidence is sent.
pub(super) enum Form {
    Dialog,
    /// The dialog stays open for the next one.
    More,
    /// The one line, with what it said.
    Line(String),
}

/// Whether the fields of a create do not say who may see it.
pub(super) fn unsaid(fields: &Value) -> bool {
    !matches!(fields["scope"].as_str(), Some("private" | "workspace"))
}

/// The source and note a write carried.
pub(super) fn proof(input: &Value) -> Option<(String, String)> {
    let said = |name: &str| input["evidence"][name].as_str().unwrap_or_default().into();
    input
        .get("evidence")
        .map(|_| (said("source_ref"), said("note")))
}

/// The day a line names, unless nothing but its words is there. Taken where the line asks for it or
/// the offer was accepted, else only offered. `plain` and `took` are the person's word on it.
pub fn day_in(text: &str, plain: &str, took: &str, today: NaiveDate) -> Option<Found> {
    let mut found =
        when::find(text, today).filter(|f| f.rest.chars().any(char::is_alphanumeric))?;
    let said = text[found.range.clone()].trim();
    found.taken = said != plain && (found.taken || said == took);
    Some(found)
}

/// "Fri 9 Jan", with the year when it is far enough away to be doubted.
pub fn chip_label(day: NaiveDate, today: NaiveDate) -> String {
    let far = (day - today).num_days() > 300 && day.year() != today.year();
    day.format(if far { "%a %-d %b %Y" } else { "%a %-d %b" })
        .to_string()
}

/// Every action of this part. `Act::Capture` carries it.
#[derive(Clone, Debug)]
pub enum Do {
    /// The one line, inside the main window.
    Open,
    /// Save what stands in the line.
    Save,
    /// Show or hide the places the line can go.
    Places(bool),
    /// Move in that list.
    Step(i32),
    /// Where the line goes: a project, or empty for Private.
    Place(String),
    /// The day in the line is not a day.
    Plain,
    /// The day offered for the line is its day.
    Take,
    /// The same for the title of the dialog.
    TakeDay,
    /// Keep the typed line on this device.
    Keep,
    /// The dialog's day chip is closed.
    NoDay,
    DayMenu,
    Day(Option<NaiveDate>),
    Private,
    /// The answer where [`Draft::ask`] stands: only me, or everyone.
    Visible(bool),
    LabelMenu,
    Label(String),
    /// Create what the dialog holds and keep it open for the next one.
    CreateMore,
    /// Collections are made in the browser, which `State::run` opens.
    NewCollection,
}

/// What this part remembers while the window is open.
#[derive(Clone, Debug, Default)]
pub struct Local {
    /// The one line.
    pub text: TextEdit,
    /// Where it goes: a project, or empty for Private.
    pub place: String,
    pub plain: String,
    pub took: String,
    /// The row under the pointer of the keys while the list of places is open.
    pub list: Option<usize>,
    /// The small window of the shortcut is open.
    pub window: bool,
    /// Another program holds [`SHORTCUT`].
    pub taken: bool,
}

/// The rows for right-click, Cmd K and keys.
pub fn rows(s: &State, on: &On) -> Vec<Row> {
    if !matches!(on, On::Nothing) {
        return vec![];
    }
    let add = |id, name: &str, words, keys, act| Row {
        id,
        name: name.into(),
        words,
        keys,
        group: 2,
        danger: false,
        act: Act::Capture(act),
        more: vec![],
    };
    vec![
        add(
            "capture.quick",
            "Quick capture",
            &["todo", "note", "notiz"],
            (!s.capture.taken).then_some(SHORTCUT),
            Do::Open,
        ),
        add(
            "key.collection",
            "New collection ↗",
            &["key", "sammlung"],
            None,
            Do::NewCollection,
        ),
    ]
}

/// What a new issue is made of.
struct New {
    title: String,
    body: String,
    project: String,
    prio: Option<u8>,
    who: String,
    private: bool,
    due: Option<NaiveDate>,
    labels: Vec<String>,
}

impl State {
    pub(super) fn capture(&mut self, act: Do) {
        match act {
            Do::Open => self.open_line(),
            Do::Save => {
                if self.save_line() && matches!(self.ov, Some(Overlay::Capture)) {
                    self.ov = None;
                }
            }
            Do::Places(open) => {
                let to = self.destination();
                let at = self.places().iter().position(|p| p.0 == to);
                self.capture.list = open.then(|| at.unwrap_or(0));
            }
            Do::Step(by) => {
                let n = self.places().len() as i32;
                if let Some(at) = &mut self.capture.list {
                    *at = (*at as i32 + by).rem_euclid(n) as usize;
                }
            }
            Do::Place(place) => {
                self.keep_draft(PLACE, &place);
                self.capture.place = place;
                self.capture.list = None;
            }
            Do::Plain => {
                if let Some(f) = self.line_day() {
                    let said = self.capture.text.text[f.range].trim().to_string();
                    self.say_of_line(said, String::new());
                }
            }
            Do::Take => {
                if let Some(f) = self.line_day() {
                    let said = self.capture.text.text[f.range].trim().to_string();
                    self.say_of_line(String::new(), said);
                }
            }
            Do::TakeDay => {
                if let Some(f) = self.title_day() {
                    self.draft.took = self.draft.title.text[f.range].trim().into();
                    self.draft.plain.clear();
                }
            }
            Do::Keep => {
                let text = self.capture.text.text.clone();
                self.keep_draft(LINE, &text);
            }
            Do::NoDay => {
                // A picked day goes, and the words under it do not take its place.
                self.draft.due = None;
                if let Some(f) = self.title_day() {
                    self.draft.plain = self.draft.title.text[f.range].trim().into();
                }
            }
            Do::DayMenu => self.day_menu(),
            Do::Day(day) => {
                if day.is_none() {
                    self.capture(Do::NoDay);
                }
                self.draft.due = day;
            }
            Do::Private => self.visible(!self.draft.private),
            Do::Visible(private) => self.visible(private),
            Do::NewCollection => self.say(
                if self.offline {
                    "Needs a connection. Collections are made in your browser."
                } else {
                    "Make it in your browser"
                },
                ToastAct::None,
            ),
            Do::LabelMenu => self.label_menu(),
            Do::Label(name) => {
                let key = self.label_key(&name);
                let had = self.draft.labels.len();
                self.draft.labels.retain(|l| *l != key);
                if self.draft.labels.len() == had {
                    self.draft.labels.push(key);
                }
            }
            Do::CreateMore => {
                if self.create_from_dialog() {
                    if self.waits_for_proof() {
                        self.proving = Some(Form::More);
                    } else {
                        self.next_issue();
                    }
                }
            }
        }
    }

    // ── The one line ───────────────────────────────────────────────────────

    /// What the person says of the words that name a day, kept with the line.
    fn say_of_line(&mut self, plain: String, took: String) {
        let text = self.capture.text.text.clone();
        self.keep_draft(LINE, &text);
        self.keep_draft(PLAIN, &plain);
        self.keep_draft(TOOK, &took);
        (self.capture.plain, self.capture.took) = (plain, took);
    }

    /// The desktop did not give us [`SHORTCUT`]: say so once. Cmd K keeps `Quick capture`.
    pub fn shortcut_taken(&mut self) {
        if !std::mem::replace(&mut self.capture.taken, true) {
            self.say("Ctrl+Alt+Z is taken", ToastAct::None);
        }
    }
    /// Show the line in the main window.
    fn open_line(&mut self) {
        self.load_line();
        self.ov = Some(Overlay::Capture);
    }
    /// Bring back what was typed and where the last one went.
    pub fn load_line(&mut self) {
        self.capture.list = None;
        if self.capture.text.text.is_empty()
            && let Some(text) = self.draft(LINE)
        {
            self.capture.text = TextEdit::new(text);
            self.capture.plain = self.draft(PLAIN).unwrap_or_default();
            self.capture.took = self.draft(TOOK).unwrap_or_default();
        }
        let place = self.draft(PLACE).unwrap_or_default();
        self.capture.place = place;
        // A project that is gone must not turn a private thought into a shared one.
        self.capture.place = self.destination();
    }
    /// The project the line goes to: the chosen one while it runs, else none, which is Private.
    /// What the chip says and what is saved both come from here.
    pub fn destination(&self) -> String {
        self.db
            .active()
            .find(|p| p.id == self.capture.place)
            .map_or_else(String::new, |p| p.id.clone())
    }
    /// The places a line can go: Private first, then every running project.
    pub fn places(&self) -> Vec<(String, String)> {
        std::iter::once((String::new(), "Private".into()))
            .chain(self.db.active().map(|p| (p.id.clone(), p.name.clone())))
            .collect()
    }
    /// The day the line names.
    pub fn line_day(&self) -> Option<Found> {
        let c = &self.capture;
        day_in(&c.text.text, &c.plain, &c.took, self.today())
    }
    /// False if there is nothing to save.
    fn save_line(&mut self) -> bool {
        // Signed out there is nowhere to save to, so the words stay.
        // One at a time: the line that waits for its evidence is still on screen.
        if self.welcome.is_some() || self.waits_for_proof() {
            return false;
        }
        // An offer nobody took stays words.
        let found = self.line_day().filter(|f| f.taken);
        let title = found.as_ref().map_or(&self.capture.text.text, |f| &f.rest);
        let title = title.trim().to_string();
        if title.is_empty() {
            return false;
        }
        let project = self.destination();
        // A refused draft that waits in the dialog is not what this line replaces.
        let held = (self.draft.replaces.take(), self.draft.proof.take());
        self.add_issue(New {
            title,
            body: String::new(),
            private: project.is_empty(),
            project,
            prio: None,
            who: self.db.me.clone(),
            due: found.map(|f| f.day),
            labels: vec![],
        });
        (self.draft.replaces, self.draft.proof) = held;
        if self.waits_for_proof() {
            self.proving = Some(Form::Line(self.capture.text.text.clone()));
            return false;
        }
        self.clear_line();
        true
    }
    fn clear_line(&mut self) {
        self.capture.text.clear();
        self.capture.plain.clear();
        self.capture.took.clear();
        self.capture.list = None;
        self.keep_draft(LINE, "");
        self.keep_draft(PLAIN, "");
        self.keep_draft(TOOK, "");
    }

    // ── Evidence ───────────────────────────────────────────────────────────

    /// An agent's write stands in front of the person, not yet sent.
    pub fn waits_for_proof(&self) -> bool {
        !self.awaiting_proof.is_empty()
    }
    /// The evidence went out, so the form it came from can make room.
    pub(super) fn proof_sent(&mut self) {
        match self.proving.take() {
            Some(Form::More) => self.next_issue(),
            // Unless something else was typed in the small window meanwhile.
            Some(Form::Line(said)) if said == self.capture.text.text => self.clear_line(),
            _ => {}
        }
    }
    /// No evidence after all: back to the form as it was. `create`: an issue was waiting.
    pub(super) fn proof_dropped(&mut self, create: bool) -> Option<Overlay> {
        let form = self.proving.take();
        if !create || matches!(form, Some(Form::Line(_))) {
            self.refused_proof = None;
            return create.then_some(Overlay::Capture);
        }
        self.draft.replaces = self.refused_proof.take();
        self.draft.proof = Some((self.source_ref.text.clone(), self.evidence.text.clone()));
        Some(Overlay::NewIssue)
    }
    /// The same choices, no words.
    fn next_issue(&mut self) {
        self.draft = Draft {
            replaces: None,
            title: TextEdit::default(),
            desc: TextEdit::default(),
            due: None,
            plain: String::new(),
            took: String::new(),
            proof: None,
            ..self.draft.clone()
        };
        self.ov = Some(Overlay::NewIssue);
    }

    // ── The dialog ─────────────────────────────────────────────────────────

    pub(super) fn new_issue(&mut self, title: String) {
        if title.is_empty()
            && let Some(draft) = self.refused_drafts.pop()
        {
            self.draft = draft;
            self.ov = Some(Overlay::NewIssue);
            return;
        }
        self.draft = draft();
        self.draft.title = TextEdit::new(title);
        self.draft.project = self
            .proj
            .clone()
            .or_else(|| self.db.active().next().map(|p| p.id.clone()))
            .unwrap_or_default();
        self.draft.who = self.db.me.clone();
        self.ov = Some(Overlay::NewIssue);
    }
    /// The day the dialog's title names.
    pub fn title_day(&self) -> Option<Found> {
        let d = &self.draft;
        day_in(&d.title.text, &d.plain, &d.took, self.today())
    }
    /// The day the issue of the dialog will be due.
    pub fn draft_day(&self) -> Option<NaiveDate> {
        let read = || self.title_day().filter(|f| f.taken);
        self.draft.due.or_else(|| Some(read()?.day))
    }
    pub(super) fn create_issue(&mut self) {
        self.create_from_dialog();
    }
    /// False if the dialog stays as it is.
    fn create_from_dialog(&mut self) -> bool {
        let d = self.draft.clone();
        // A day picked by hand leaves the title as typed.
        let found = d.due.is_none().then(|| self.title_day()).flatten();
        let found = found.filter(|f| f.taken);
        let title = found.as_ref().map_or(&d.title.text, |f| &f.rest);
        let title = title.trim().to_string();
        if title.is_empty() {
            return false;
        }
        if d.ask {
            self.say("Choose who can see it", ToastAct::None);
            return false;
        }
        if d.private && !self.mine(&d.who) {
            self.say("A private issue is for you or your agents", ToastAct::None);
            return false;
        }
        self.ov = None;
        let id = self.add_issue(New {
            title,
            body: d.desc.text.trim().to_string(),
            project: d.project,
            prio: Some(d.prio),
            who: d.who,
            private: d.private,
            due: d.due.or(found.map(|f| f.day)),
            labels: d.labels,
        });
        self.cur = id;
        if self.waits_for_proof() {
            self.proving = Some(Form::Dialog);
        }
        true
    }
    fn visible(&mut self, private: bool) {
        (self.draft.private, self.draft.ask) = (private, false);
        // Nobody else can take a private issue.
        if private && !self.mine(&self.draft.who) {
            self.draft.who = self.db.me.clone();
        }
    }
    /// Me, one of my agents, or nobody.
    fn mine(&self, who: &str) -> bool {
        who.is_empty()
            || who == self.db.me
            || self.db.person(who).is_some_and(|p| p.boss == self.db.me)
    }
    /// One issue on this device and one write. Returns its id here.
    fn add_issue(&mut self, n: New) -> String {
        self.seq += 1;
        let id = if self.live.is_some() {
            format!("New {}", self.seq)
        } else {
            format!("Z-{}", self.seq)
        };
        let due = n.due.map(|d| Due {
            label: d.format("%b %-d").to_string(),
            day: self.db.timeline.today + (d - self.today()).num_days() as i32,
        });
        let issue = Issue {
            project: n.project.clone(),
            prio: n.prio.unwrap_or(0),
            who: n.who.clone(),
            up: "now".into(),
            desc: if n.body.is_empty() {
                "No details yet.".into()
            } else {
                n.body.clone()
            },
            side: self.side,
            private: n.private,
            due,
            labels: n
                .labels
                .iter()
                .filter_map(|key| self.label_of(key))
                .collect(),
            ..Issue::new(&id, &n.title, Stored::Todo)
        };
        let msg = if self.live.is_some() {
            "Issue added locally".into()
        } else {
            format!("{id} created")
        };
        self.change(msg, |db| db.issues.insert(0, issue));
        let labels = &n.labels;
        let mut fields = json!({
            "title": n.title, "body": n.body, "project": self.project_id(&n.project),
            "priority": n.prio.map(|p| PRIORITY_WIRE[p as usize]),
            "assignee": self.person_id(&n.who),
            // Always said, so that nothing has to be guessed when the server sends it back.
            "scope": if n.private { "private" } else { "workspace" },
            "due_on": n.due.map(|d| d.to_string()),
            "labels": (!labels.is_empty()).then_some(labels),
        });
        // Unlike a patch, absent create fields must be omitted.
        fields.as_object_mut().unwrap().retain(|_, v| !v.is_null());
        let input =
            json!({"id": uuid::Uuid::new_v4(), "mode": zack_proto::Mode::Commit, "fields": fields});
        self.send("issue.create", None, input);
        id
    }
    fn day_menu(&mut self) {
        use chrono::{Days, Weekday};
        let today = self.today();
        let ahead = |n: u64| today.checked_add_days(Days::new(n)).unwrap_or(today);
        let next = |w: Weekday| {
            let n = (7 + w.num_days_from_monday() - today.weekday().num_days_from_monday()) % 7;
            ahead(if n == 0 { 7 } else { n.into() })
        };
        let now = self.draft_day();
        let item = |text: &str, day: Option<NaiveDate>| MenuItem {
            glyph: Glyph::Icon(&icons::CALENDAR),
            text: match day {
                Some(d) => format!("{text}, {}", chip_label(d, today)),
                None => text.into(),
            },
            on: now == day,
            act: Act::Capture(Do::Day(day)),
        };
        let items = vec![
            item("No day", None),
            item("Today", Some(today)),
            item("Tomorrow", Some(ahead(1))),
            item("End of the week", when::end_of_week(today)),
            item("Next week", Some(next(Weekday::Mon))),
            item("In two weeks", Some(ahead(14))),
        ];
        self.menu("Due", "new-day", items);
    }
    fn label_key(&self, name: &str) -> String {
        let id = self.db.label_ids.get(name);
        id.map_or_else(|| name.into(), Clone::clone)
    }
    /// The name of a chosen label, if this device knows it.
    fn label_of(&self, key: &str) -> Option<String> {
        let by_id = self.db.label_ids.iter().find(|(_, id)| *id == key);
        by_id
            .map(|(name, _)| name.clone())
            .or_else(|| self.label_names().into_iter().find(|n| n == key))
    }
    /// What the dialog calls a chosen label.
    pub fn label_text(&self, key: &str) -> String {
        self.label_of(key).unwrap_or_else(|| "Unknown label".into())
    }
    /// Every label there is, by name.
    pub fn label_names(&self) -> Vec<String> {
        if self.db.labels.is_empty() {
            return self.db.labels();
        }
        self.db.labels.iter().map(|l| l.name.clone()).collect()
    }
    fn label_menu(&mut self) {
        let item = |text: String, value: String, on| MenuItem {
            glyph: Glyph::None,
            on,
            act: Act::Capture(Do::Label(value)),
            text,
        };
        let mut items: Vec<MenuItem> = self
            .label_names()
            .into_iter()
            .map(|name| {
                let on = self.draft.labels.contains(&self.label_key(&name));
                item(name.clone(), name, on)
            })
            .collect();
        // A chosen one this device does not know can still be taken off.
        let unknown = self.draft.labels.iter();
        items.extend(
            unknown
                .filter(|key| self.label_of(key).is_none())
                .map(|key| item(self.label_text(key), key.clone(), true)),
        );
        self.menu("Labels", "new-labels", items);
    }
    /// The draft a refused `issue.create` came from: all of it, not only its words. A field that
    /// is missing never gives it a wider audience.
    pub fn refused_issue(&self, fields: &Value) -> Draft {
        let text = |name: &str| TextEdit::new(fields[name].as_str().unwrap_or_default());
        let mut d = Draft {
            title: text("title"),
            desc: text("body"),
            prio: PRIORITY_WIRE
                .iter()
                .position(|v| fields["priority"] == *v)
                .unwrap_or(0) as u8,
            who: self
                .db
                .who
                .iter()
                .find(|w| {
                    w.remote
                        .as_ref()
                        .is_some_and(|r| fields["assignee"] == r.id)
                })
                .map(|w| w.id.clone())
                .unwrap_or_default(),
            project: self
                .db
                .projects
                .iter()
                .find(|p| p.remote.as_ref().is_some_and(|r| fields["project"] == r.id))
                .map(|p| p.id.clone())
                .unwrap_or_default(),
            private: fields["scope"].as_str() != Some("workspace"),
            ask: unsaid(fields),
            due: fields["due_on"].as_str().and_then(|s| s.parse().ok()),
            labels: fields["labels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| id.as_str().map(Into::into))
                .collect(),
            ..draft()
        };
        // Sent without a day: the words that name one were said to be words.
        let read = d
            .due
            .is_none()
            .then(|| day_in(&d.title.text, "", "", self.today()));
        d.plain = read
            .flatten()
            .filter(|f| f.taken)
            .map_or_else(String::new, |f| d.title.text[f.range].trim().into());
        d
    }
}

#[cfg(test)]
mod tests;
