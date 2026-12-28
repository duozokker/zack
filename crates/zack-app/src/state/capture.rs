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
    pub labels: Vec<String>,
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
        labels: vec![],
    }
}

/// The day a line names, unless its words were made plain text again or nothing but them is there.
pub fn day_in(text: &str, plain: &str, today: NaiveDate) -> Option<Found> {
    when::find(text, today)
        .filter(|f| !f.rest.trim().is_empty() && text[f.range.clone()].trim() != plain)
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
    /// "New collection…" in the Add key sheet, then its Create.
    NewCollection,
    CreateCollection,
}

/// What this part remembers while the window is open.
#[derive(Clone, Debug, Default)]
pub struct Local {
    /// The one line.
    pub text: TextEdit,
    /// Where it goes: a project, or empty for Private.
    pub place: String,
    pub plain: String,
    /// The row under the pointer of the keys while the list of places is open.
    pub list: Option<usize>,
    /// The name being typed for a new collection.
    pub collection: Option<TextEdit>,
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
    vec![Row {
        id: "capture.quick",
        name: "Quick capture".into(),
        words: &["todo", "note", "notiz"],
        keys: (!s.capture.taken).then_some(SHORTCUT),
        group: 2,
        danger: false,
        act: Act::Capture(Do::Open),
        more: vec![],
    }]
}

/// Extra rows of the collection choice in the Add key sheet.
pub fn key_rows(s: &State) -> Vec<Row> {
    if s.capture.collection.is_some() {
        return vec![];
    }
    vec![Row {
        id: "key.collection",
        name: "New collection…".into(),
        words: &[],
        keys: None,
        group: 2,
        danger: false,
        act: Act::Capture(Do::NewCollection),
        more: vec![],
    }]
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
                let at = self.places().iter().position(|p| p.0 == self.capture.place);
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
                    self.capture.plain = self.capture.text.text[f.range].trim().into();
                    let (text, plain) =
                        (self.capture.text.text.clone(), self.capture.plain.clone());
                    self.keep_draft(LINE, &text);
                    self.keep_draft(PLAIN, &plain);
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
            Do::LabelMenu => self.label_menu(),
            Do::Label(name) => {
                let had = self.draft.labels.len();
                self.draft.labels.retain(|l| *l != name);
                if self.draft.labels.len() == had {
                    self.draft.labels.push(name);
                }
            }
            Do::CreateMore => {
                let again = self.draft.clone();
                if self.create_from_dialog() {
                    self.draft = Draft {
                        replaces: None,
                        title: TextEdit::default(),
                        desc: TextEdit::default(),
                        due: None,
                        plain: String::new(),
                        ..again
                    };
                    self.ov = Some(Overlay::NewIssue);
                }
            }
            Do::NewCollection => {
                self.capture.collection = Some(TextEdit::default());
                self.focus = Some("collection-name");
            }
            Do::CreateCollection => self.create_collection(),
        }
    }

    // ── The one line ───────────────────────────────────────────────────────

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
        }
        let place = self.draft(PLACE).unwrap_or_default();
        // A project that is gone must not turn a private thought into a shared one.
        self.capture.place = match self.db.project(&place) {
            Some(_) => place,
            None => String::new(),
        };
    }
    /// The places a line can go: Private first, then every running project.
    pub fn places(&self) -> Vec<(String, String)> {
        std::iter::once((String::new(), "Private".into()))
            .chain(self.db.active().map(|p| (p.id.clone(), p.name.clone())))
            .collect()
    }
    /// The day the line names.
    pub fn line_day(&self) -> Option<Found> {
        day_in(&self.capture.text.text, &self.capture.plain, self.today())
    }
    /// False if there is nothing to save.
    fn save_line(&mut self) -> bool {
        let found = self.line_day();
        let title = found.as_ref().map_or(&self.capture.text.text, |f| &f.rest);
        let title = title.trim().to_string();
        if title.is_empty() {
            return false;
        }
        let place = self.capture.place.clone();
        let project = if self.db.project(&place).is_some() {
            place
        } else {
            String::new()
        };
        // A refused draft that waits in the dialog is not what this line replaces.
        let held = self.draft.replaces.take();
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
        self.draft.replaces = held;
        self.capture.text.clear();
        self.capture.plain.clear();
        self.capture.list = None;
        self.keep_draft(LINE, "");
        self.keep_draft(PLAIN, "");
        true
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
        day_in(&self.draft.title.text, &self.draft.plain, self.today())
    }
    /// The day the issue of the dialog will be due.
    pub fn draft_day(&self) -> Option<NaiveDate> {
        self.draft.due.or_else(|| Some(self.title_day()?.day))
    }
    pub(super) fn create_issue(&mut self) {
        self.create_from_dialog();
    }
    /// False if the dialog stays as it is.
    fn create_from_dialog(&mut self) -> bool {
        let d = self.draft.clone();
        // A day picked by hand leaves the title as typed.
        let found = d.due.is_none().then(|| self.title_day()).flatten();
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
            labels: n.labels.clone(),
            ..Issue::new(&id, &n.title, Stored::Todo)
        };
        let msg = if self.live.is_some() {
            "Issue added locally".into()
        } else {
            format!("{id} created")
        };
        self.change(msg, |db| db.issues.insert(0, issue));
        let labels: Vec<&String> = n
            .labels
            .iter()
            .filter_map(|l| self.db.label_ids.get(l))
            .collect();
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
    /// Every label there is, by name.
    pub fn label_names(&self) -> Vec<String> {
        if self.db.labels.is_empty() {
            return self.db.labels();
        }
        self.db.labels.iter().map(|l| l.name.clone()).collect()
    }
    fn label_menu(&mut self) {
        let items = self
            .label_names()
            .into_iter()
            .map(|name| MenuItem {
                glyph: Glyph::None,
                on: self.draft.labels.contains(&name),
                act: Act::Capture(Do::Label(name.clone())),
                text: name,
            })
            .collect();
        self.menu("Labels", "new-labels", items);
    }
    /// The draft a refused `issue.create` came from: all of it, not only its words. A field that
    /// is missing never gives it a wider audience.
    pub fn refused_issue(&self, fields: &Value) -> Draft {
        let text = |name: &str| TextEdit::new(fields[name].as_str().unwrap_or_default());
        let scope = fields["scope"].as_str();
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
            private: scope != Some("workspace"),
            ask: !matches!(scope, Some("private" | "workspace")),
            due: fields["due_on"].as_str().and_then(|s| s.parse().ok()),
            labels: self
                .db
                .label_ids
                .iter()
                .filter(|(_, id)| {
                    fields["labels"]
                        .as_array()
                        .is_some_and(|l| l.iter().any(|x| x == id.as_str()))
                })
                .map(|(name, _)| name.clone())
                .collect(),
            ..draft()
        };
        // Sent without a day: the words that name one were said to be words.
        let read = d
            .due
            .is_none()
            .then(|| day_in(&d.title.text, "", self.today()));
        d.plain = read
            .flatten()
            .map_or_else(String::new, |f| d.title.text[f.range].trim().into());
        d
    }

    // ── Key collections ────────────────────────────────────────────────────

    /// The name as the server takes it: small letters, digits and dashes.
    pub fn collection_name(&self) -> String {
        let typed = self.capture.collection.as_ref();
        let mut out = String::new();
        for c in typed.map_or("", |t| &t.text).to_lowercase().chars() {
            if c.is_ascii_alphanumeric() {
                out.push(c);
            } else if !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
        }
        out.trim_end_matches('-').chars().take(180).collect()
    }
    fn create_collection(&mut self) {
        let name = self.collection_name();
        if name.is_empty() || !self.bound {
            return;
        }
        if !self.db.vault.iter().any(|c| c.name == name) {
            self.secure(|db| {
                db.vault.push(Collection {
                    name: name.clone(),
                    keys: vec![],
                    last: String::new(),
                });
            });
            let input = json!({"id": uuid::Uuid::new_v4(), "expected": "0", "slug": name,
                "purpose": "", "visible_to": [], "writers": [], "approvers": []});
            self.send("key.collection", None, input);
        }
        self.capture.collection = None;
        if let Some(Overlay::AddKey { col }) = &mut self.ov {
            *col = name;
        }
    }
}
