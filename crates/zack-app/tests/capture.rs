//! The one line, the dates it reads, and what the New issue dialog gained.
use chrono::NaiveDate;
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use serde_json::json;
use zack_app::actions::{self, On};
use zack_app::model::Issue;
use zack_app::state::capture::{Do, SHORTCUT};
use zack_app::state::{Act, Overlay, Prop, State};
use zack_app::{keys, views};

struct Ui(Runtime<State>);
impl Ui {
    /// The demo workspace, which stands on Sunday 27 December 2026.
    fn new() -> Self {
        Self::of(State::mock())
    }
    fn of(state: State) -> Self {
        let mut rt = Runtime::new(state, views::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.hooks.on_key_capture = Some(keys::capture);
        rt.enable_key_warnings();
        rt.frame(0.0);
        rt.frame(0.0);
        Self(rt)
    }
    fn run(&mut self, act: Act) {
        self.0.update(|s, tx| s.run(act, tx));
        self.settle();
    }
    fn capture(&mut self, act: Do) {
        self.run(Act::Capture(act));
    }
    fn settle(&mut self) {
        self.0.frame(1.0 / 60.0);
        self.0.frame(1.0);
    }
    fn press(&mut self, key: Key, mods: Mods) {
        self.0.key(KeyEvent { key, mods });
        self.settle();
    }
    fn key(&mut self, key: Key) {
        self.press(key, Mods::default());
    }
    fn keys(&mut self, text: &str) {
        for c in text.chars() {
            self.0.key(KeyEvent {
                key: Key::Text(c.to_string()),
                mods: Mods::default(),
            });
            self.0.frame(1.0 / 60.0);
        }
        self.settle();
    }
    fn click(&mut self, key: &str) {
        let (x, y) = self
            .0
            .find(key)
            .unwrap_or_else(|| panic!("{key} is not on screen"));
        self.0.pointer_down(x, y);
        self.0.pointer_up(x, y);
        self.settle();
    }
    fn shows(&mut self, key: &str) -> bool {
        self.0.find(key).is_some()
    }
    fn state(&self) -> &State {
        &self.0.state
    }
    fn count(&self) -> usize {
        self.state().db.issues.len()
    }
    /// The issue made last.
    fn made(&self) -> &Issue {
        &self.state().db.issues[0]
    }
    fn due(&self) -> Option<&str> {
        self.made().due.as_ref().map(|d| d.label.as_str())
    }
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

#[test]
fn one_key_turns_the_day_back_into_words() {
    let mut ui = Ui::new();
    ui.capture(Do::Open);
    ui.keys("Call the printer friday");
    assert!(ui.state().line_day().is_some());
    ui.press(
        Key::Command('d'),
        Mods {
            cmd: true,
            ctrl: !cfg!(target_os = "macos"),
            ..Mods::default()
        },
    );
    let offered = ui.state().line_day().is_some_and(|f| !f.taken);
    assert!(offered && ui.shows("capture-offer") && !ui.shows("capture-day"));
    assert_eq!(ui.state().capture.text.text, "Call the printer friday");
    ui.key(Key::Enter);
    assert_eq!(ui.made().title, "Call the printer friday");
    assert_eq!(ui.due(), None);
}

#[test]
fn closing_the_chip_gives_back_the_exact_text() {
    let mut ui = Ui::new();
    ui.capture(Do::Open);
    ui.keys("Call the printer friday");
    let found = ui.state().line_day().expect("a day");
    assert_eq!(found.day, day(2027, 1, 1));
    assert_eq!(found.rest, "Call the printer");
    ui.click("capture-day");
    assert!(ui.state().line_day().is_some_and(|f| !f.taken) && !ui.shows("capture-day"));
    assert_eq!(ui.state().capture.text.text, "Call the printer friday");
    // The caret is still in the line.
    ui.key(Key::Enter);
    assert_eq!(ui.made().title, "Call the printer friday");
    assert_eq!(ui.due(), None);
}

#[test]
fn enter_saves_a_private_issue_of_mine_and_a_second_enter_does_nothing() {
    let mut ui = Ui::new();
    let before = ui.count();
    ui.capture(Do::Open);
    ui.keys("Call the printer friday");
    ui.key(Key::Enter);
    assert!(ui.state().ov.is_none());
    let made = ui.made();
    assert_eq!(made.title, "Call the printer");
    assert!(made.private && made.project.is_empty());
    assert_eq!(made.who, ui.state().db.me);
    assert_eq!(ui.due(), Some("Jan 1"));
    ui.key(Key::Enter);
    assert_eq!(ui.count(), before + 1);
    assert!(ui.state().capture.text.text.is_empty());
}

#[test]
fn a_day_alone_is_a_title_and_an_empty_line_saves_nothing() {
    let mut ui = Ui::new();
    let before = ui.count();
    ui.capture(Do::Open);
    ui.key(Key::Enter);
    assert!(matches!(ui.state().ov, Some(Overlay::Capture)) && ui.count() == before);
    ui.keys("tomorrow");
    assert!(ui.state().line_day().is_none());
    ui.key(Key::Enter);
    assert_eq!(ui.made().title, "tomorrow");
    assert_eq!(ui.due(), None);
}

#[test]
fn escape_keeps_the_text_and_the_last_place_is_remembered() {
    let mut ui = Ui::new();
    let before = ui.count();
    ui.capture(Do::Open);
    ui.keys("Order paper");
    let (project, name) = ui.state().places()[1].clone();
    ui.key(Key::Tab);
    assert!(ui.shows("place-0"), "Tab goes to the places");
    ui.key(Key::Down);
    ui.key(Key::Enter);
    assert!(!ui.shows("place-0"));
    assert_eq!(ui.state().capture.place, project);
    ui.key(Key::Escape);
    assert!(ui.state().ov.is_none() && ui.count() == before);
    ui.capture(Do::Open);
    assert_eq!(ui.state().capture.text.text, "Order paper");
    assert_eq!(ui.state().capture.place, project, "{name}");
    ui.key(Key::Enter);
    let made = ui.made();
    assert_eq!((made.project.as_str(), made.private), (&*project, false));
    ui.capture(Do::Open);
    assert_eq!(ui.state().capture.place, project);
}

#[test]
fn the_dialog_reads_a_day_and_creates() {
    let mut ui = Ui::new();
    ui.run(Act::New(String::new()));
    ui.keys("Send the invoice tomorrow");
    assert_eq!(ui.state().draft_day(), Some(day(2026, 12, 28)));
    assert!(ui.shows("new-no-day"));
    ui.key(Key::Enter);
    assert_eq!(ui.made().title, "Send the invoice");
    assert_eq!(ui.due(), Some("Dec 28"));
    assert!(!ui.made().private);
}

#[test]
fn the_dialog_day_can_be_picked_or_taken_away() {
    let mut ui = Ui::new();
    ui.run(Act::New(String::new()));
    ui.keys("Send it friday");
    ui.press(
        Key::Command('d'),
        Mods {
            cmd: true,
            ctrl: !cfg!(target_os = "macos"),
            ..Mods::default()
        },
    );
    assert_eq!(ui.state().draft_day(), None);
    assert!(!ui.shows("new-no-day"));
    // A day picked by hand leaves the title as typed.
    ui.capture(Do::DayMenu);
    assert!(matches!(ui.state().ov, Some(Overlay::Menu(_))));
    ui.key(Key::Text("2".into()));
    assert!(matches!(ui.state().ov, Some(Overlay::NewIssue)));
    assert_eq!(ui.state().draft_day(), Some(day(2026, 12, 27)));
    ui.capture(Do::Day(Some(day(2027, 1, 4))));
    ui.run(Act::Create);
    assert_eq!(ui.made().title, "Send it friday");
    assert_eq!(ui.due(), Some("Jan 4"));
}

#[test]
fn a_private_issue_goes_only_to_me_or_my_agents() {
    let mut ui = Ui::new();
    let s = ui.state();
    let me = s.db.me.clone();
    let other =
        s.db.who
            .iter()
            .find(|w| w.human && w.id != me)
            .expect("a colleague")
            .id
            .clone();
    let before = ui.count();
    ui.run(Act::New("Salary talk".into()));
    ui.run(Act::DraftSet(Prop::Who, other.clone()));
    ui.click("new-private");
    assert_eq!(ui.state().draft.who, me, "switching it on takes it back");
    ui.run(Act::DraftSet(Prop::Who, other));
    ui.run(Act::Create);
    assert!(matches!(ui.state().ov, Some(Overlay::NewIssue)) && ui.count() == before);
    ui.run(Act::DraftSet(Prop::Who, me));
    ui.run(Act::Create);
    assert!(ui.made().private && ui.count() == before + 1);
}

/// A day that was not asked for is offered: Enter leaves the words, one click takes it.
#[test]
fn an_offered_day_is_taken_only_when_asked() {
    let mut ui = Ui::new();
    ui.capture(Do::Open);
    ui.keys("Shipped it friday");
    assert!(ui.shows("capture-offer") && !ui.shows("capture-day"));
    ui.key(Key::Enter);
    assert_eq!(ui.made().title, "Shipped it friday");
    assert_eq!(ui.due(), None);

    ui.capture(Do::Open);
    ui.keys("Shipped it friday");
    ui.click("capture-offer");
    assert!(ui.shows("capture-day") && !ui.shows("capture-offer"));
    ui.key(Key::Enter);
    assert_eq!(ui.made().title, "Shipped it");
    assert_eq!(ui.due(), Some("Jan 1"));

    ui.run(Act::New("Paket am 5. Januar abholen".into()));
    assert_eq!(ui.state().draft_day(), None);
    ui.click("new-offer");
    assert_eq!(ui.state().draft_day(), Some(day(2027, 1, 5)));
    ui.run(Act::Create);
    assert_eq!(ui.made().title, "Paket abholen");
}

/// A draft that comes back keeps who may see it, its day, and which words are no day.
#[test]
fn a_refused_draft_comes_back_as_it_was_sent() {
    let ui = Ui::new();
    for (scope, private) in [("private", true), ("workspace", false)] {
        let d = ui.state().refused_issue(
            &json!({"scope": scope, "title": "Send it friday", "body": "Both pages", "priority": "high"}),
        );
        assert_eq!((d.private, d.ask), (private, false), "{scope}");
        assert_eq!((d.due, d.plain.as_str()), (None, "friday"));
        assert_eq!(
            (&*d.title.text, &*d.desc.text),
            ("Send it friday", "Both pages")
        );
    }
    let d = ui
        .state()
        .refused_issue(&json!({"scope": "private", "due_on": "2027-01-04"}));
    assert_eq!(d.due, Some(day(2027, 1, 4)));
}

#[test]
fn an_unknown_audience_is_asked_for_and_never_assumed() {
    let mut ui = Ui::new();
    let before = ui.count();
    ui.run(Act::New("Salary talk".into()));
    let d = ui.state().refused_issue(&json!({"title": "Salary talk"}));
    assert!(d.ask && d.private);
    ui.0.state.draft = d;
    ui.run(Act::Create);
    assert!(matches!(ui.state().ov, Some(Overlay::NewIssue)) && ui.count() == before);
    ui.click("new-shared");
    assert!(!ui.state().draft.ask && !ui.state().draft.private);
    ui.run(Act::Create);
    assert!(!ui.made().private && ui.count() == before + 1);
}

#[test]
fn a_dismissed_day_stays_dismissed() {
    let mut ui = Ui::new();
    ui.capture(Do::Open);
    ui.keys("Send it friday");
    ui.capture(Do::Plain);
    // As after a restart: only what was kept on the device is left.
    ui.0.state.capture = Default::default();
    ui.capture(Do::Open);
    assert_eq!(ui.state().capture.text.text, "Send it friday");
    assert!(ui.state().line_day().is_some_and(|f| !f.taken));

    // Picked by hand, then "No day": the words do not take its place.
    ui.run(Act::New("Send it friday".into()));
    ui.capture(Do::Day(Some(day(2026, 12, 27))));
    ui.capture(Do::Day(None));
    assert_eq!(ui.state().draft_day(), None);
    ui.run(Act::New("Send it friday".into()));
    ui.capture(Do::Day(Some(day(2026, 12, 27))));
    ui.capture(Do::NoDay);
    assert_eq!(ui.state().draft_day(), None);
}

#[test]
fn labels_are_chips_in_the_dialog() {
    let mut ui = Ui::new();
    let label = ui.state().label_names()[0].clone();
    ui.run(Act::New("Tidy up".into()));
    ui.click("new-labels");
    ui.key(Key::Text("1".into()));
    assert_eq!(ui.state().draft.labels, std::slice::from_ref(&label));
    ui.run(Act::Create);
    assert_eq!(ui.made().labels, [label]);
}

#[test]
fn create_and_more_keeps_the_dialog_and_its_choices() {
    let mut ui = Ui::new();
    let before = ui.count();
    ui.run(Act::New("First tomorrow".into()));
    ui.capture(Do::Private);
    ui.capture(Do::CreateMore);
    assert!(matches!(ui.state().ov, Some(Overlay::NewIssue)) && ui.count() == before + 1);
    let d = &ui.state().draft;
    assert!(d.title.text.is_empty() && d.private && d.due.is_none());
    ui.keys("Second");
    ui.key(Key::Enter);
    assert_eq!(
        (ui.count(), ui.made().title.as_str()),
        (before + 2, "Second")
    );
}

#[test]
fn signed_out_the_line_keeps_its_words_and_saves_nothing() {
    let mut ui = Ui::of(State::welcome(None, None));
    ui.0.state.capture.text = rune::TextEdit::new("Call the printer");
    ui.capture(Do::Save);
    assert_eq!(ui.count(), 0);
    assert_eq!(ui.state().capture.text.text, "Call the printer");
}

#[test]
fn quick_capture_is_a_command_and_says_once_when_its_key_is_taken() {
    let mut s = State::mock();
    let row = |s: &State| {
        actions::rows(s, &On::Nothing)
            .into_iter()
            .find(|r| r.id == "capture.quick")
            .expect("the row")
    };
    assert_eq!(row(&s).keys, Some(SHORTCUT));
    assert!(
        ["todo", "note", "notiz"]
            .iter()
            .all(|w| row(&s).words.contains(w))
    );
    s.shortcut_taken();
    assert_eq!(s.toast.as_ref().unwrap().text, "Ctrl+Alt+Z is taken");
    assert_eq!(row(&s).keys, None, "the row stays, without the key");
    s.toast = None;
    s.shortcut_taken();
    assert!(s.toast.is_none());
}

#[test]
fn a_new_collection_is_made_in_the_browser() {
    let mut ui = Ui::new();
    let row = actions::rows(ui.state(), &On::Nothing)
        .into_iter()
        .find(|r| r.id == "key.collection")
        .expect("the row");
    assert_eq!(row.name, "New collection ↗");
    // The demo has no server, so there is no page to open and the words say where.
    ui.run(row.act);
    let toast = ui.state().toast.as_ref().map(|t| t.text.as_str());
    assert_eq!(toast, Some("Make it in your browser"));
}

#[test]
fn typing_closes_the_list_of_places_and_goes_into_the_line() {
    let mut ui = Ui::new();
    ui.capture(Do::Open);
    ui.keys("Order");
    ui.key(Key::Tab);
    assert!(ui.shows("place-0"));
    ui.keys("s");
    assert!(!ui.shows("place-0"));
    assert_eq!(ui.state().capture.text.text, "Orders");
}
