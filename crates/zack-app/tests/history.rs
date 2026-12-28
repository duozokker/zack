//! The history under an issue, the comment field and its `@` list.
use chrono::{DateTime, Local, Utc};
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use serde_json::json;
use zack_app::actions::On;
use zack_app::model::{Activity, Db, Issue, Remote};
use zack_app::state::history::{self, Do, SHOWN, lines};
use zack_app::state::{Act, State};
use zack_app::{keys, views};
use zack_proto::{Change, Event, Id, Ref, Seq};

struct Ui(Runtime<State>);
impl Ui {
    fn of(state: State) -> Self {
        let mut rt = Runtime::new(state, views::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.hooks.on_key_capture = Some(keys::capture);
        rt.enable_key_warnings();
        rt.frame(0.0);
        rt.frame(0.0);
        Self(rt)
    }
    fn open(id: &str) -> Self {
        let mut ui = Self::of(State::mock());
        ui.run(Act::Open(id.into()));
        ui
    }
    /// One frame more: what an element reports when it comes on screen arrives with the next one.
    fn draw(&mut self) {
        self.0.frame(1.0 / 60.0);
    }
    fn run(&mut self, act: Act) {
        self.0.update(|s, tx| s.run(act, tx));
        self.0.frame(1.0 / 60.0);
        self.0.frame(1.0);
    }
    fn press(&mut self, key: Key, mods: Mods) {
        self.0.key(KeyEvent { key, mods });
        self.0.frame(1.0 / 60.0);
    }
    fn key(&mut self, key: Key) {
        self.press(key, Mods::default());
    }
    fn send(&mut self) {
        let mac = cfg!(target_os = "macos");
        self.press(
            Key::Enter,
            Mods {
                cmd: mac,
                ctrl: !mac,
                ..Mods::default()
            },
        );
    }
    fn keys(&mut self, text: &str) {
        for c in text.chars() {
            self.press(Key::Text(c.to_string()), Mods::default());
        }
    }
    fn click(&mut self, key: &str) {
        let (x, y) = self
            .0
            .find(key)
            .unwrap_or_else(|| panic!("{key} is not on screen"));
        self.0.pointer_down(x, y);
        self.0.pointer_up(x, y);
        self.0.frame(1.0 / 60.0);
    }
    fn state(&self) -> &State {
        &self.0.state
    }
    fn issue(&self) -> &Issue {
        let s = self.state();
        let open = s.open.as_ref().expect("an issue is open");
        s.db.issue(open).expect("it exists")
    }
}

fn first() -> String {
    State::mock().db.issues[0].id.clone()
}

fn comments(i: &Issue) -> Vec<String> {
    let say = i.act.iter().filter(|a| a.say);
    say.map(|a| a.text.clone()).collect()
}

#[test]
fn enter_makes_a_line_and_the_primary_key_with_enter_sends() {
    let mut ui = Ui::open(&first());
    let before = comments(ui.issue());
    ui.click("comment");
    ui.keys("one");
    ui.key(Key::Enter);
    ui.keys("two");
    assert_eq!(ui.state().comment.text, "one\ntwo");
    assert_eq!(comments(ui.issue()), before);
    ui.send();
    assert_eq!(ui.state().comment.text, "");
    assert_eq!(comments(ui.issue())[0], "one\ntwo");
}

#[test]
fn the_at_list_takes_digits_arrows_and_still_sends() {
    let mut ui = Ui::open(&first());
    let db = &ui.state().db;
    let others = db.who.iter().filter(|w| w.id != db.me);
    let names: Vec<String> = others.map(|w| w.name.clone()).collect();
    ui.click("comment");
    ui.keys("@");
    assert_eq!(ui.state().mentions().len(), names.len().min(9));
    ui.keys("2");
    assert_eq!(ui.state().comment.text, format!("@{} ", names[1]));

    ui.keys("@");
    ui.key(Key::Down);
    ui.key(Key::Down);
    ui.key(Key::Up);
    ui.key(Key::Enter);
    let both = format!("@{} @{} ", names[1], names[1]);
    assert_eq!(
        ui.state().comment.text,
        both,
        "Enter takes, it does not send"
    );

    ui.keys("@");
    assert!(!ui.state().mentions().is_empty());
    ui.send();
    assert_eq!(ui.state().comment.text, "");
    assert_eq!(comments(ui.issue())[0], format!("{both}@"));
}

#[test]
fn an_at_inside_a_word_opens_no_list() {
    let mut ui = Ui::open(&first());
    ui.click("comment");
    ui.keys("mail@");
    assert!(ui.state().mentions().is_empty());
}

fn id(n: u128) -> Id {
    Id::from_u128(n)
}

const ISSUE: u128 = 1;
const ME: u128 = 2;
const OTHER: u128 = 3;

/// Two people and one issue the server knows.
fn workspace() -> (Db, Issue) {
    let mut db = State::mock().db;
    for (at, n) in [(0, ME), (1, OTHER)] {
        db.who[at].remote = Some(Remote {
            id: id(n).to_string(),
            rev: "1".into(),
        });
    }
    let mut issue = db.issues[0].clone();
    issue.act.clear();
    issue.remote = Some(Remote {
        id: id(ISSUE).to_string(),
        rev: "1".into(),
    });
    db.issues[0] = issue.clone();
    (db, issue)
}

fn at(minute: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(1_800_000_000 + minute * 60, 0).expect("a time")
}

fn change(subject: (&str, u128), field: &str, after: &str) -> Change {
    Change {
        subject: Ref::Object {
            kind: subject.0.into(),
            id: id(subject.1),
        },
        field: field.into(),
        before: None,
        after: Some(json!(after)),
    }
}

fn event(n: u64, minute: i64, actor: u128, op: &str, changes: Vec<Change>) -> Event {
    Event {
        id: id(100 + u128::from(n)),
        seq: Seq::new(n as i64).expect("a sequence"),
        actor: id(actor),
        op: op.into(),
        subjects: vec![],
        at: at(minute),
        changes,
        undoable: true,
        inverse_of: None,
    }
}

fn title(n: u64, minute: i64, actor: u128) -> Event {
    let changes = vec![change(("issue", ISSUE), "title", "New")];
    event(n, minute, actor, "issue.update", changes)
}

fn comment(n: u64, minute: i64, text: &str) -> Event {
    let changes = vec![change(("comment", 50 + u128::from(n)), "body", text)];
    event(n, minute, ME, "issue.comment", changes)
}

fn said(db: &Db, text: &str) -> Activity {
    Activity {
        who: db.who[0].id.clone(),
        text: text.into(),
        at: "now".into(),
        say: true,
        ..Activity::default()
    }
}

fn texts(db: &Db, issue: &Issue, oldest_first: Vec<Event>) -> Vec<String> {
    let newest_first: Vec<Event> = oldest_first.into_iter().rev().collect();
    let now = at(0).with_timezone(&Local);
    let all = lines(db, issue, &newest_first, now);
    all.into_iter().map(|l| l.text).collect()
}

#[test]
fn comments_stand_where_they_were_written() {
    let (db, mut issue) = workspace();
    // The replica keeps the newest first. The last one is not on the server yet.
    issue.act = vec![said(&db, "queued"), said(&db, "second"), said(&db, "first")];
    let got = texts(
        &db,
        &issue,
        vec![
            title(1, 0, OTHER),
            comment(2, 1, "first"),
            title(3, 2, OTHER),
            comment(4, 3, "second"),
            title(5, 4, OTHER),
        ],
    );
    assert_eq!(got.len(), 6, "{got:?}");
    assert_eq!(got[1], "first");
    assert_eq!(got[3], "second");
    assert_eq!(got[5], "queued", "not sent yet, so the newest");
}

#[test]
fn a_comment_without_an_event_stays_between_its_neighbours() {
    let (db, mut issue) = workspace();
    issue.act = vec![
        said(&db, "last"),
        said(&db, "moved over"),
        said(&db, "first"),
    ];
    let got = texts(
        &db,
        &issue,
        vec![
            comment(1, 0, "first"),
            title(2, 1, OTHER),
            comment(3, 2, "last"),
        ],
    );
    assert_eq!(got[..2], ["first".to_string(), "moved over".to_string()]);
    assert_eq!(got[3], "last");
}

#[test]
fn a_typed_comment_stays_with_its_issue() {
    let mut ui = Ui::open(&first());
    let other = ui.state().db.issues[1].id.clone();
    ui.click("comment");
    ui.keys("half a thought");
    ui.draw();
    ui.run(Act::Open(other));
    assert_eq!(ui.state().comment.text, "");
    ui.run(Act::Close);
    ui.run(Act::Open(first()));
    assert_eq!(ui.state().comment.text, "half a thought");
}

#[test]
fn an_emptied_comment_stays_empty() {
    let mut ui = Ui::open(&first());
    let other = ui.state().db.issues[1].id.clone();
    ui.click("comment");
    ui.keys("no");
    ui.key(Key::Backspace);
    ui.key(Key::Backspace);
    assert_eq!(ui.state().comment.text, "");
    ui.draw();
    ui.run(Act::Open(other));
    ui.run(Act::Open(first()));
    assert_eq!(ui.state().comment.text, "");
}

#[test]
fn a_comment_that_was_sent_is_not_kept() {
    let mut ui = Ui::open(&first());
    ui.click("comment");
    ui.keys("done");
    ui.send();
    ui.draw();
    ui.run(Act::Close);
    ui.run(Act::Open(first()));
    assert_eq!(ui.state().comment.text, "");
}

#[test]
fn a_line_offers_its_own_rows() {
    let mut ui = Ui::open(&first());
    ui.click("comment");
    ui.keys("copy me");
    ui.send();
    let timeline = ui.state().timeline(ui.issue());
    let comment = timeline.lines.iter().find(|l| l.say && l.text == "copy me");
    let on = On::Line {
        issue: first(),
        line: comment.expect("it was just sent").key.clone(),
    };
    let names: Vec<String> = history::rows(ui.state(), &on)
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert_eq!(names, ["Copy comment"]);
}

#[test]
fn a_comment_the_history_does_not_know_yet_comes_last() {
    let (db, mut issue) = workspace();
    issue.act = vec![said(&db, "queued")];
    let got = texts(&db, &issue, vec![title(1, 0, OTHER)]);
    assert_eq!(got.last().map(String::as_str), Some("queued"));
}

#[test]
fn changes_close_together_by_one_actor_are_one_line() {
    let (db, issue) = workspace();
    let events = vec![
        title(1, 0, OTHER),
        title(2, 3, OTHER),
        title(3, 5, OTHER),
        title(4, 6, OTHER),
        title(5, 7, ME),
    ];
    let newest_first: Vec<Event> = events.into_iter().rev().collect();
    let all = lines(&db, &issue, &newest_first, at(0).with_timezone(&Local));
    let parts: Vec<usize> = all.iter().map(|l| l.parts.len()).collect();
    assert_eq!(parts, [3, 0, 0], "five minutes from the first one");
    assert!(all[0].text.starts_with("3 events by "), "{}", all[0].text);
    assert!(
        all[0].undo.is_none(),
        "one takes back a change, not a bundle"
    );
    assert!(all[0].parts.iter().all(|p| p.undo.is_some()));
}

/// The badge and the bold name come from the sentence's actor, not from how it begins.
#[test]
fn only_a_sentence_with_an_actor_has_a_badge_and_a_bold_name() {
    let (db, issue) = workspace();
    let line = |events: &[Event]| lines(&db, &issue, events, at(0).with_timezone(&Local)).remove(0);
    // Zack did this, although the event carries the person who answers for it.
    let swept = line(&[event(1, 0, ME, "sweep.lease", vec![])]);
    assert_eq!(
        (swept.who.as_str(), swept.strong),
        ("", 0..0),
        "{}",
        swept.text
    );
    // In a line for several changes the name stands at the end.
    let folded = line(&[title(3, 1, OTHER), title(2, 0, OTHER)]);
    assert_eq!(folded.who, db.who[1].id);
    assert!(folded.text.ends_with(&folded.name), "{}", folded.text);
    assert_eq!(folded.text[folded.strong.clone()], folded.name);
}

#[test]
fn a_change_taken_back_offers_no_undo() {
    let (db, issue) = workspace();
    let mut first = title(1, 0, OTHER);
    first.undoable = false;
    let mut back = event(2, 30, ME, "event.undo", first.changes.clone());
    back.inverse_of = Some(first.id);
    let all = lines(&db, &issue, &[back, first], at(0).with_timezone(&Local));
    assert!(all[0].undone && all[0].undo.is_none());
    assert!(!all[1].undone);
}

#[test]
fn an_answer_about_one_issue_never_shows_on_another() {
    let mut s = State::mock();
    for (n, issue) in s.db.issues.iter_mut().take(2).enumerate() {
        issue.remote = Some(Remote {
            id: id(10 + n as u128).to_string(),
            rev: "1".into(),
        });
    }
    let (a, b) = (s.db.issues[0].id.clone(), s.db.issues[1].id.clone());
    let mut ui = Ui::of(s);
    ui.run(Act::Open(a.clone()));
    assert_eq!(ui.state().history.issue, a, "it asks when the issue opens");
    let asked = ui.state().history.asked.clone();
    assert_eq!(asked.len(), 1);
    // Nothing moved, so nothing is asked again.
    ui.run(Act::Open(a.clone()));
    assert_eq!(ui.state().history.asked, asked);
    ui.run(Act::Open(b.clone()));
    assert_eq!(ui.state().history.issue, b);
    assert_ne!(ui.state().history.asked, asked);
    assert!(ui.state().history.before.is_empty());
}

#[test]
fn without_an_answer_the_comments_stay_and_one_line_says_why() {
    let mut s = State::mock();
    s.db.issues[0].remote = Some(Remote {
        id: id(ISSUE).to_string(),
        rev: "1".into(),
    });
    let open = s.db.issues[0].id.clone();
    let mut ui = Ui::of(s);
    ui.run(Act::Open(open));
    ui.run(Act::History(Do::Load));
    let timeline = ui.state().timeline(ui.issue());
    assert_eq!(timeline.note, Some("History needs a connection"));
    assert!(timeline.lines.iter().all(|l| l.say));
    assert_eq!(timeline.lines.len(), comments(ui.issue()).len().min(SHOWN));
}

#[test]
fn a_long_history_shows_the_newest_and_counts_the_rest() {
    let mut s = State::mock();
    let me = s.db.me.clone();
    s.db.issues[0].act = (0..SHOWN + 34)
        .map(|n| Activity {
            who: me.clone(),
            text: format!("step {n}"),
            at: "1h".into(),
            ..Activity::default()
        })
        .collect();
    let open = s.db.issues[0].id.clone();
    let mut ui = Ui::of(s);
    ui.run(Act::Open(open));
    let timeline = ui.state().timeline(ui.issue());
    assert_eq!((timeline.lines.len(), timeline.earlier), (SHOWN, 34));
    ui.run(Act::History(Do::Earlier));
    let timeline = ui.state().timeline(ui.issue());
    assert_eq!((timeline.lines.len(), timeline.earlier), (SHOWN + 34, 0));
}
