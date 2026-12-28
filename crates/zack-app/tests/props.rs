//! Properties of an issue, changed the way a person does it: by key and by mouse, for one and for
//! several. The same against a real server is in `zack-server/tests/desktop/props.rs`.
use rune::{ElementInfo, Env, Key, KeyEvent, Mods, Runtime};
use zack_app::actions::{self, On};
use zack_app::model::{Due, Label, St, Stored};
use zack_app::state::props::{Do, Kind, Link};
use zack_app::state::{Act, Overlay, Screen, State, ToastAct};
use zack_app::{keys, views};

const ONE: &str = "Z-40";
const THREE: [&str; 3] = ["Z-39", "Z-40", "Z-50"];

struct Ui(Runtime<State>);
impl Ui {
    /// The list of all issues, after `change` to the sample data.
    fn with(change: impl FnOnce(&mut State)) -> Self {
        Self::sized((1440.0, 900.0), change)
    }
    fn sized(size: (f32, f32), change: impl FnOnce(&mut State)) -> Self {
        let mut s = State::mock();
        s.apply(Act::Go(Screen::Issues));
        // Nothing holds it and it holds nothing.
        for i in &mut s.db.issues {
            i.blocks.retain(|x| x != ONE);
            i.subs.retain(|x| x != ONE);
        }
        let i = s.db.issue_mut(ONE).unwrap();
        (i.blocks, i.subs, i.parent) = (vec![], vec![], String::new());
        change(&mut s);
        s.db.derive();
        let mut rt = Runtime::new(s, views::view, size, Env::new(true, 1.0));
        rt.hooks.on_key_capture = Some(keys::capture);
        rt.enable_key_warnings();
        let mut ui = Self(rt);
        ui.draw();
        ui
    }
    /// The inspector of one plain issue.
    fn open(change: impl FnOnce(&mut State)) -> Self {
        let mut ui = Self::with(change);
        ui.act(Act::Open(ONE.into()));
        ui
    }
    fn picked() -> Self {
        let mut ui = Self::with(|_| ());
        for id in THREE {
            ui.act(Act::Pick(id.into()));
        }
        ui
    }
    fn draw(&mut self) {
        for _ in 0..3 {
            self.0.frame(1.0 / 60.0);
        }
    }
    fn act(&mut self, act: Act) {
        self.0.update(|s, tx| s.run(act, tx));
        self.draw();
    }
    fn ask(&mut self, kind: Kind) {
        let ids = match self.s().sel.is_empty() {
            true => vec![ONE.to_string()],
            false => self.s().sel.iter().cloned().collect(),
        };
        self.act(Act::Props(Do::Open(kind, ids)));
    }
    fn key(&mut self, key: Key) {
        let mods = Mods::default();
        self.0.key(KeyEvent { key, mods });
        self.draw();
    }
    /// Cmd K, then these letters.
    fn find(&mut self, text: &str) {
        let mods = Mods {
            cmd: true,
            ..Mods::default()
        };
        let key = Key::Command('k');
        self.0.key(KeyEvent { key, mods });
        self.draw();
        self.keys(text);
    }
    fn right_click(&mut self, key: &str) {
        let (x, y) = self.0.find(key).unwrap();
        self.0.secondary_down(x, y);
        self.0.secondary_up(x, y);
        self.draw();
    }
    fn keys(&mut self, text: &str) {
        for c in text.chars() {
            self.key(Key::Text(c.to_string()));
        }
    }
    fn click(&mut self, key: &str) {
        let at = self.0.find(key);
        let (x, y) = at.unwrap_or_else(|| panic!("{key} is not on screen: {:?}", self.shown("")));
        self.0.pointer_down(x, y);
        self.0.pointer_up(x, y);
        self.draw();
    }
    /// Keys of everything on screen that start like this.
    fn shown(&self, start: &str) -> Vec<String> {
        let all = self.0.elements();
        let keys = all
            .iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| e.key.clone());
        keys.filter(|k| k.starts_with(start)).collect()
    }
    fn el(&self, key: &str) -> ElementInfo {
        let mut all = self.0.elements().into_iter();
        all.find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen: {:?}", self.shown("")))
    }
    fn label(&self, key: &str) -> String {
        self.el(key).label.unwrap_or_default()
    }
    fn has(&self, key: &str) -> bool {
        self.shown(key).iter().any(|k| k == key)
    }
    fn s(&self) -> &State {
        &self.0.state
    }
    fn issue(&self, id: &str) -> &zack_app::model::Issue {
        self.s().db.issue(id).unwrap()
    }
    fn toast(&self) -> &str {
        self.s().toast.as_ref().map_or("", |t| &t.text)
    }
    fn undo(&mut self) {
        assert_eq!(self.s().toast.as_ref().unwrap().act, ToastAct::Undo);
        self.act(Act::Undo { sure: false });
    }
}
fn bare(s: &mut State) {
    let i = s.db.issue_mut(ONE).unwrap();
    (i.prio, i.due) = (0, None);
    for x in [&mut i.who, &mut i.project, &mut i.milestone, &mut i.cycle] {
        x.clear();
    }
    i.labels.clear();
}
fn day(label: &str, day: i32) -> Option<Due> {
    Some(Due {
        label: label.into(),
        day,
    })
}

#[test]
fn only_what_is_set_is_shown_and_the_plus_has_the_rest() {
    let mut ui = Ui::open(bare);
    assert_eq!(ui.shown("prop-"), ["prop-Status", "prop-more"]);
    ui.click("prop-more");
    let offered = ui.shown("choice-");
    for id in ["priority", "who", "project", "due", "labels", "cycle"] {
        assert!(offered.contains(&format!("choice-{id}")), "{offered:?}");
    }
    // All of it is in sight, down to the last row.
    let [_, y, _, h] = ui.el("props-sheet").rect;
    let last = ui.el(offered.last().unwrap()).rect;
    assert!(last[1] + last[3] <= y + h, "{last:?} {y} {h}");
    // Without a project there is no milestone, so nothing offers one.
    assert!(!offered.contains(&"choice-milestone".into()));
    // Not one of them leads nowhere.
    for id in offered {
        if ui.s().ov.is_none() {
            ui.click("prop-more");
        }
        ui.act(Act::Props(Do::Open(Kind::More, vec![ONE.into()])));
        let before = ui.s().db.clone();
        ui.click(&id);
        let next = match &ui.s().ov {
            Some(Overlay::Props(x)) => x.kind != Kind::More,
            _ => ui.s().props.adding.is_some() || ui.s().db != before,
        };
        assert!(next, "{id} does nothing");
        ui.act(Act::CloseOverlay);
    }
    // What was set is a chip now and not offered again.
    assert!(ui.has("prop-Private"));
    ui.ask(Kind::More);
    assert!(!ui.has("choice-private"));
}

#[test]
fn a_status_by_its_digit_reads_as_what_was_chosen() {
    for (key, stored, word) in [
        ("1", Stored::InProgress, "Working"),
        ("3", Stored::InReview, "In review"),
        ("4", Stored::Backlog, "Backlog"),
        ("5", Stored::Done, "Done"),
        ("6", Stored::Canceled, "Canceled"),
    ] {
        let mut ui = Ui::open(|_| ());
        let old = ui.issue(ONE).stored;
        ui.keys("s");
        assert_eq!(ui.shown("choice-").len(), 6);
        ui.keys(key);
        assert_eq!(ui.issue(ONE).stored, stored);
        assert_eq!(ui.label("prop-Status"), format!("Status: {word}"));
        ui.keys("z");
        assert_eq!(ui.issue(ONE).stored, old);
    }
}

#[test]
fn a_blocked_issue_does_not_offer_to_be_worked_on() {
    let mut ui = Ui::open(|s| s.db.issue_mut("Z-39").unwrap().blocks = vec![ONE.into()]);
    ui.keys("s");
    let row = ui.el("choice-in_progress");
    assert!(row.disabled);
    assert_eq!(row.label.unwrap(), "Working, Blocked by Z-39");
    let before = ui.issue(ONE).stored;
    ui.keys("1");
    ui.click("choice-in_progress");
    assert_eq!(ui.issue(ONE).stored, before);
    // Dropped on Working from a board it says the same.
    ui.act(Act::Props(Do::Status(vec![ONE.into()], Stored::InProgress)));
    assert_eq!(ui.issue(ONE).stored, before);
    assert_eq!(ui.toast(), "Z-40 is blocked by Z-39");
}

#[test]
fn half_ticked_means_some_and_one_press_gives_it_to_all() {
    let mut ui = Ui::picked();
    ui.0.state.db.issue_mut("Z-39").unwrap().labels = vec!["backend".into()];
    ui.0.state.db.issue_mut("Z-40").unwrap().labels = vec!["ci".into()];
    ui.keys("l");
    let names = |ui: &Ui, n: usize| ui.issue(THREE[n]).labels.join(" ");
    let at = ui.el("props-sheet").rect;
    ui.click("choice-backend");
    assert_eq!(names(&ui, 0), "backend");
    assert_eq!(names(&ui, 1), "ci backend");
    assert_eq!(names(&ui, 2), "backend");
    assert_eq!(ui.toast(), "2 issues labeled backend");
    // The list is still there, in the same place, for the same issues.
    assert_eq!(ui.el("props-sheet").rect, at);
    assert_eq!(ui.s().sel.len(), 3);
    ui.click("choice-backend");
    assert!(
        THREE
            .iter()
            .all(|id| !ui.issue(id).labels.contains(&"backend".into()))
    );
    assert_eq!(ui.toast(), "backend removed from 3 issues");
    assert_eq!(ui.el("props-sheet").rect, at);
    ui.undo();
    assert!(
        THREE
            .iter()
            .all(|id| ui.issue(id).labels.contains(&"backend".into()))
    );
}

#[test]
fn the_list_of_labels_stays_where_it_opened() {
    let mut ui = Ui::open(bare);
    ui.keys("l");
    let at = ui.el("props-sheet").rect;
    // The first label makes a chip, which moves the `+` the list was opened from.
    ui.click("choice-backend");
    assert!(ui.has("prop-Labels"));
    ui.click("choice-security");
    assert_eq!(ui.el("props-sheet").rect, at);
    assert_eq!(ui.label("prop-Labels"), "Labels: backend, security");
    // Typing goes on after a press.
    ui.keys("perf");
    assert_eq!(ui.shown("choice-"), ["choice-perf"]);
}

#[test]
fn a_window_at_the_edge_stays_inside_and_keeps_its_field_in_place() {
    // Opened from the lowest row, the full list would not fit below it.
    let mut ui = Ui::with(|_| ());
    let rows = ui.shown("row-");
    let low = |k: &&String| {
        let [_, y, _, h] = ui.el(k).rect;
        y + h <= 890.0 && !k.contains("draft")
    };
    let last = rows.iter().rfind(low).unwrap();
    assert!(ui.el(last).rect[1] > 600.0);
    let id = last.trim_start_matches("row-").to_string();
    ui.act(Act::Props(Do::Open(Kind::Labels, vec![id])));
    let [_, y, _, h] = ui.el("props-sheet").rect;
    assert!(y >= 0.0 && y + h <= 900.0, "{y} {h}");
    let field = ui.el("props-labels").rect;
    ui.keys("secur");
    assert_eq!(ui.el("props-labels").rect[1], field[1]);

    // Wide as it is, it stays beside the list and does not lie on it.
    let mut ui = Ui::open(|_| ());
    ui.ask(Kind::Blocks);
    let [x, _, w, _] = ui.el("props-sheet").rect;
    assert!(
        x >= ui.el("inspector").rect[0] && x + w <= 1440.0,
        "{x} {w}"
    );
}

#[test]
fn typing_finds_a_label_or_makes_it() {
    let mut ui = Ui::open(bare);
    ui.keys("l");
    ui.keys("SECUR");
    assert_eq!(ui.shown("choice-"), ["choice-security", "choice-new"]);
    ui.key(Key::Enter);
    assert_eq!(ui.issue(ONE).labels, ["security"]);
    for _ in 0..5 {
        ui.key(Key::Backspace);
    }
    ui.keys("infra");
    assert_eq!(ui.shown("choice-"), ["choice-new"]);
    assert_eq!(ui.label("choice-new"), "New label “infra”");
    ui.key(Key::Enter);
    assert_eq!(ui.issue(ONE).labels, ["security", "infra"]);
    // The field is free for the next one, and the same name is not made twice.
    assert!(ui.s().props.find.text.is_empty());
    ui.keys("Infra");
    assert!(!ui.has("choice-new"));
}

#[test]
fn a_label_is_renamed_from_its_row() {
    let mut ui = Ui::open(|_| ());
    ui.keys("l");
    ui.keys("back");
    ui.key(Key::Function(2));
    assert_eq!(ui.s().props.find.text, "backend");
    ui.keys("s");
    ui.key(Key::Enter);
    let db = &ui.s().db;
    assert!(db.labels.iter().any(|l| l.name == "backends"));
    assert!(db.labels.iter().all(|l| l.name != "backend"));
    assert!(
        db.issues
            .iter()
            .any(|i| i.labels.contains(&"backends".into()))
    );
    assert!(
        db.issues
            .iter()
            .all(|i| !i.labels.contains(&"backend".into()))
    );
    // Back in the list it came from.
    assert!(ui.has("props-labels"));
}

#[test]
fn a_due_day_is_understood_before_it_is_taken() {
    let mut ui = Ui::open(bare);
    ui.keys("d");
    // The sample day is a Sunday, so next week starts tomorrow and is not said twice.
    assert_eq!(ui.shown("choice-"), ["choice-today", "choice-tomorrow"]);
    ui.keys("morgen");
    assert_eq!(ui.label("choice-typed"), "Mon, Dec 28");
    ui.key(Key::Enter);
    assert_eq!(ui.label("prop-Due"), "Due: Dec 28");
    assert_eq!(ui.toast(), "Z-40 due Dec 28");

    ui.click("prop-Due");
    ui.keys("9.1.");
    assert_eq!(ui.label("choice-typed"), "Sat, Jan 9, 2027");
    ui.key(Key::Enter);
    assert_eq!(ui.label("prop-Due"), "Due: Jan 9");

    // Nonsense changes nothing and says so. A day that is over is no nonsense.
    let says = |ui: &Ui, what: &str| {
        let all = ui.0.elements();
        all.iter()
            .any(|e| e.text.as_deref().is_some_and(|t| t.starts_with(what)))
    };
    ui.click("prop-Due");
    ui.keys("2026-12-01");
    assert!(ui.shown("choice-").is_empty() && says(&ui, "That day is over"));
    ui.key(Key::Escape);
    ui.click("prop-Due");
    ui.keys("xyz");
    assert!(ui.shown("choice-").is_empty() && says(&ui, "No day in that"));
    ui.key(Key::Enter);
    assert_eq!(ui.label("prop-Due"), "Due: Jan 9");
    ui.key(Key::Escape);
    // A press right after the window opens counts, while it still grows.
    ui.click("prop-Due");
    ui.click("choice-none");
    assert!(!ui.has("prop-Due"));
    assert_eq!(ui.toast(), "Due date of Z-40 cleared");
}

#[test]
fn overdue_is_said_once_the_day_is_over() {
    let label = |day_: i32, done: bool| {
        let ui = Ui::open(|s| {
            let today = s.db.timeline.today;
            let i = s.db.issue_mut(ONE).unwrap();
            i.due = day("Dec 26", today + day_);
            if done {
                i.stored = Stored::Done;
            }
        });
        ui.label("prop-Due")
    };
    assert_eq!(label(-1, false), "Overdue since: Dec 26");
    assert_eq!(label(0, false), "Due: Dec 26");
    assert_eq!(label(-1, true), "Due: Dec 26");
}

#[test]
fn backlog_says_that_it_runs_out_three_days_before() {
    let ui = |left: i32| {
        Ui::open(|s| {
            let today = s.db.timeline.today;
            s.db.me = "leo".into();
            let i = s.db.issue_mut(ONE).unwrap();
            i.stored = Stored::Backlog;
            i.creator = "leo".into();
            i.expires = day("Jan 1", today + left);
        })
    };
    assert!(!ui(4).has("runs-out"));
    let mut ui = ui(3);
    assert!(ui.has("runs-out"));
    ui.click("keep");
    assert!(!ui.has("runs-out"));
    let left = ui.issue(ONE).expires.as_ref().unwrap().day - ui.s().db.timeline.today;
    assert_eq!((left, ui.toast()), (7, "Z-40 kept for 7 days"));
}

#[test]
fn private_says_what_stands_in_the_way() {
    let mut ui = Ui::open(|s| {
        s.db.me = "leo".into();
        let i = s.db.issue_mut(ONE).unwrap();
        (i.creator, i.who) = ("leo".into(), "jonas".into());
    });
    ui.click("prop-more");
    let row = ui.el("choice-private");
    assert!(row.disabled);
    // The reason takes its own line, the name stays readable.
    assert!(row.rect[3] > 40.0, "{:?}", row.rect);
    assert_eq!(
        row.label.unwrap(),
        "Private, Assign it to yourself or your agent first"
    );
    ui.act(Act::CloseOverlay);
    ui.act(Act::Props(Do::Private(vec![ONE.into()], true)));
    assert!(!ui.issue(ONE).private);
    assert_eq!(ui.toast(), "Assign it to yourself or your agent first");

    ui.act(Act::Assign(vec![ONE.into()], "leo".into()));
    ui.click("prop-more");
    ui.click("choice-private");
    assert!(ui.issue(ONE).private);
    // Nobody else can get it now.
    ui.keys("a");
    assert!(ui.el("choice-jonas").disabled);
    ui.act(Act::CloseOverlay);
    ui.click("prop-Private");
    ui.click("choice-share");
    assert!(!ui.issue(ONE).private);
    assert_eq!(ui.toast(), "Everyone in the workspace can see Z-40");
}

#[test]
fn only_the_owner_is_asked_about_private() {
    let mut ui = Ui::open(|s| {
        s.db.me = "leo".into();
        s.db.issue_mut(ONE).unwrap().creator = "jonas".into();
    });
    ui.click("prop-more");
    assert!(!ui.has("choice-private"));
    let rows = actions::rows(ui.s(), &On::Issues(vec![ONE.into()]));
    assert!(rows.iter().all(|r| r.id != "issue.private"));
}

#[test]
fn sub_issues_are_typed_one_after_the_other() {
    let mut ui = Ui::open(|_| ());
    ui.click("prop-more");
    ui.click("choice-sub");
    ui.keys("Ask first");
    ui.key(Key::Enter);
    ui.keys("Then do it");
    ui.key(Key::Enter);
    let subs = ui.issue(ONE).subs.clone();
    let title = |id: &String| ui.issue(id).title.clone();
    assert_eq!(
        subs.iter().map(title).collect::<Vec<_>>(),
        ["Ask first", "Then do it"]
    );
    let project = ui.issue(ONE).project.clone();
    assert!(
        subs.iter()
            .all(|x| ui.issue(x).project == project && ui.issue(x).parent == ONE)
    );
    // In the order they were typed, however the replica lists them.
    ui.0.update(|s, _| s.db.issue_mut(ONE).unwrap().subs.reverse());
    ui.draw();
    let all = ui.0.elements();
    let at = |x: &str| all.iter().rposition(|e| e.text.as_deref() == Some(x));
    assert!(at("Ask first").unwrap() < at("Then do it").unwrap());
    ui.act(Act::Status(vec![subs[0].clone()], St::Done));
    let texts: Vec<_> = ui.0.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(texts.contains(&"1 of 2".to_string()), "{texts:?}");
}

#[test]
fn a_parent_is_never_a_child_or_from_somewhere_else() {
    let mut ui = Ui::open(|s| {
        let project = s.db.issue(ONE).unwrap().project.clone();
        let near: Vec<String> = (s.db.issues.iter())
            .filter(|i| i.project == project && !i.draft && i.id != ONE && i.st != St::Done)
            .map(|i| i.id.clone())
            .collect();
        assert!(near.len() > 1, "{near:?}");
        // ONE is above the first of them.
        s.db.issue_mut(ONE).unwrap().subs = vec![near[0].clone()];
        s.db.issue_mut(&near[0]).unwrap().parent = ONE.into();
    });
    let child = ui.issue(ONE).subs[0].clone();
    ui.ask(Kind::Parent);
    let offered = ui.shown("choice-");
    assert!(!offered.is_empty());
    for x in &offered {
        let id = x.trim_start_matches("choice-");
        assert!(id != ONE && id != child, "{id}");
        assert_eq!(ui.issue(id).project, ui.issue(ONE).project);
    }
    let to = offered[0].trim_start_matches("choice-").to_string();
    ui.keys(to.trim_start_matches("Z-"));
    ui.key(Key::Enter);
    assert_eq!(ui.issue(ONE).parent, to);
    assert!(ui.issue(&to).subs.contains(&ONE.into()));
    ui.click(&format!("unlink-parent-{to}"));
    assert_eq!(
        (&*ui.issue(ONE).parent, ui.toast()),
        ("", &*format!("Z-40 removed from {to}"))
    );
    assert!(!ui.issue(&to).subs.contains(&ONE.into()));
}

#[test]
fn every_relation_can_be_made_and_removed() {
    for (kind, key) in [
        (Kind::BlockedBy, "blocked-by"),
        (Kind::Blocks, "blocks"),
        (Kind::Duplicate, "duplicate-of"),
    ] {
        let mut ui = Ui::open(|_| ());
        let before = ui.s().db.clone();
        ui.ask(kind);
        ui.keys("50");
        ui.key(Key::Enter);
        let x = format!("unlink-{key}-Z-50");
        assert!(ui.has(&x), "{:?}", ui.shown("unlink"));
        assert!(ui.el(&x).label.unwrap().contains("Z-50"));
        let all = ui.0.elements();
        let titles = all
            .iter()
            .filter(|e| e.text.as_deref() == Some("Relations"));
        assert_eq!(titles.count(), 1, "one list of relations");
        // A circle is not offered.
        if key != "duplicate-of" {
            ui.ask(Kind::Blocks);
            assert!(!ui.has("choice-Z-50"));
            ui.act(Act::CloseOverlay);
        }
        ui.click(&x);
        assert!(!ui.has(&x));
        assert_eq!(ui.issue(ONE).blocks, before.issue(ONE).unwrap().blocks);
        assert_eq!(
            ui.issue("Z-50").blocks,
            before.issue("Z-50").unwrap().blocks
        );
        assert!(ui.issue(ONE).duplicate.is_empty());
    }
}

/// Every change, once for one issue and once for three: one toast, and one undo for all of it.
#[test]
fn one_undo_takes_back_the_whole_selection() {
    type Make = fn(Vec<String>) -> Do;
    let changes: [(&str, Make); 9] = [
        ("moved to In review", |x| Do::Status(x, Stored::InReview)),
        ("canceled", |x| Do::Status(x, Stored::Canceled)),
        ("due Jan 4", |x| {
            Do::Due(x, chrono::NaiveDate::from_ymd_opt(2027, 1, 4))
        }),
        ("labeled perf", |x| Do::Label(x, "perf".into())),
        ("labeled infra", |x| Do::NewLabel(x, "infra".into())),
        ("private now", |x| Do::Private(x, true)),
        ("assigned to nobody", Do::Unassign),
        ("Z-56", |x| Do::Relate {
            link: Link::Blocks,
            from: vec!["Z-56".into()],
            to: x,
            remove: false,
        }),
        ("Z-56", |x| Do::Relate {
            link: Link::Duplicate,
            from: x,
            to: vec!["Z-56".into()],
            remove: false,
        }),
    ];
    for ids in [&THREE[1..2], &THREE[..]] {
        for (n, (said, make)) in changes.iter().enumerate() {
            let mut ui = Ui::with(|s| {
                s.db.me = "leo".into();
                for id in THREE {
                    let i = s.db.issue_mut(id).unwrap();
                    (i.creator, i.who, i.parent) = ("leo".into(), "leo".into(), String::new());
                    (i.stored, i.labels) = (Stored::Todo, vec![]);
                }
            });
            let before = ui.s().db.clone();
            ui.act(Act::Props(make(
                ids.iter().map(|x| x.to_string()).collect(),
            )));
            assert!(ui.toast().contains(said), "{said}: {}", ui.toast());
            let many = ui.toast().contains("3 issues");
            assert_eq!(many, ids.len() == 3, "{}", ui.toast());
            for id in ids {
                assert!(ui.issue(id) != before.issue(id).unwrap(), "{n} {id}");
            }
            ui.undo();
            assert!(ui.s().db == before, "{n}: {said}");
        }
    }
}

/// The words of this part, for one plain issue: each has a row, so it is in Cmd K and on right-click.
#[test]
fn everything_is_a_row_too() {
    let mut s = State::mock();
    s.db.me = "leo".into();
    let today = s.db.timeline.today;
    let i = s.db.issue_mut(ONE).unwrap();
    (i.creator, i.who, i.stored) = ("leo".into(), "leo".into(), Stored::Backlog);
    i.expires = day("Dec 29", today + 2);
    s.db.derive();
    let rows = actions::rows(&s, &On::Issues(vec![ONE.into()]));
    let ids: Vec<_> = rows.iter().map(|r| r.id).collect();
    for id in [
        "issue.status",
        "issue.labels",
        "issue.due",
        "issue.milestone",
        "issue.cycle",
        "issue.keep",
        "issue.private",
        "issue.sub",
        "issue.parent",
        "issue.blocked_by",
        "issue.blocks",
        "issue.duplicate",
    ] {
        assert!(ids.contains(&id), "{id} is missing: {ids:?}");
    }
    for (key, id) in [
        ("s", "issue.status"),
        ("l", "issue.labels"),
        ("d", "issue.due"),
    ] {
        assert_eq!(rows.iter().find(|r| r.id == id).unwrap().keys, Some(key));
    }
}

/// Another language is a third longer. Every name of the sample data grows by more than that.
#[test]
fn a_third_more_text_still_fits_beside_the_list() {
    let long = |s: &str| format!("{s} {}", "mehrundmehr ".repeat(s.len() / 12 + 2));
    let mut ui = Ui::open(|s| {
        let today = s.db.timeline.today;
        for w in &mut s.db.who {
            w.name = long(&w.name);
        }
        for p in &mut s.db.projects {
            p.name = long(&p.name);
            for m in &mut p.ms {
                (m.id, m.name) = (m.name.clone(), long(&m.name));
            }
        }
        for c in &mut s.db.cycles {
            c.name = long(&c.name);
        }
        let names: Vec<String> = ["backend", "security", "ci"].map(long).into();
        s.db.labels = (names.iter())
            .map(|n| Label {
                id: n.clone(),
                name: n.clone(),
                remote: None,
            })
            .collect();
        let project = s.db.issue(ONE).unwrap().project.clone();
        let ms = s.db.project(&project).unwrap().ms[0].id.clone();
        let cycle = s.db.cycles.last().unwrap().id.clone();
        s.db.me = "leo".into();
        let i = s.db.issue_mut(ONE).unwrap();
        (i.milestone, i.cycle, i.labels, i.prio) = (ms, cycle, names, 4);
        (i.private, i.creator, i.who) = (true, "leo".into(), "leo".into());
        (i.due, i.expires) = (day("Dec 26", today - 1), day("Dec 29", today + 2));
        i.stored = Stored::Backlog;
        i.blocks = vec!["Z-39".into(), "Z-50".into()];
        i.duplicate = "Z-56".into();
        let titles: Vec<String> = s.db.issues.iter().map(|i| i.title.clone()).collect();
        for (i, title) in s.db.issues.iter_mut().zip(titles) {
            i.title = long(&title);
        }
    });
    let [left, _, width, _] = ui.el("inspector").rect;
    assert_eq!(width, 480.0);
    let mut chips = vec![];
    for key in ui.shown("prop-").into_iter().chain(ui.shown("unlink-")) {
        let [x, y, w, h] = ui.el(&key).rect;
        assert!(
            x >= left && x + w <= left + width,
            "{key} sticks out: {x} {w}"
        );
        assert!(w >= 20.0 && h >= 20.0, "{key} is squeezed: {w} x {h}");
        chips.push((key, [x, y, w, h]));
    }
    assert!(chips.len() > 12, "{chips:?}");
    for (n, (a, r)) in chips.iter().enumerate() {
        for (b, q) in &chips[n + 1..] {
            let apart = r[0] + r[2] <= q[0]
                || q[0] + q[2] <= r[0]
                || r[1] + r[3] <= q[1]
                || q[1] + q[3] <= r[1];
            assert!(apart, "{a} lies on {b}");
        }
    }
    for kind in [
        Kind::Labels,
        Kind::Milestone,
        Kind::Who,
        Kind::Blocks,
        Kind::More,
    ] {
        ui.ask(kind.clone());
        let [x, y, w, h] = ui.el("props-sheet").rect;
        assert!(
            x >= 0.0 && x + w <= 1440.0 && y >= 0.0 && y + h <= 900.0,
            "{kind:?}"
        );
        for key in ui.shown("choice-") {
            let row = ui.el(&key).rect;
            assert!(row[0] >= x && row[0] + row[2] <= x + w, "{kind:?} {key}");
        }
        ui.act(Act::CloseOverlay);
    }
}

#[test]
fn a_draft_waits_for_its_yes() {
    let mut ui = Ui::with(|_| ());
    let id = ui
        .s()
        .db
        .issues
        .iter()
        .find(|i| i.draft)
        .unwrap()
        .id
        .clone();
    ui.act(Act::Open(id.clone()));
    assert!(!ui.has("prop-more"));
    for kind in [Kind::Labels, Kind::Status] {
        ui.act(Act::Props(Do::Open(kind, vec![id.clone()])));
        assert!(ui.s().ov.is_none());
        assert_eq!(ui.toast(), "Approve the draft first");
    }
}

/// The bar of a selection is at the bottom, so every window opens above it.
#[test]
fn no_window_hides_behind_the_bar_of_the_selection() {
    for key in ["s", "a", "p", "l", "d"] {
        let mut ui = Ui::picked();
        ui.keys(key);
        let [_, y, _, h] = ui.el("props-sheet").rect;
        let bar = ui.el("capsule").rect;
        assert!(y >= 0.0 && y + h <= bar[1], "{key}: {y} {h} {bar:?}");
        // Fewer rows, and the field is still where it was.
        ui.keys("b");
        if ui.has("props-sheet") {
            assert_eq!(ui.el("props-sheet").rect[1], y, "{key}");
        }
    }
}

// ── From the review: everything by key, by click and in Cmd K ──────────────

/// Three issues of one project that has milestones, and nothing on them.
fn alike(s: &mut State) {
    s.db.me = "leo".into();
    for id in THREE {
        let i = s.db.issue_mut(id).unwrap();
        (i.creator, i.who) = ("leo".into(), "leo".into());
        (i.parent, i.duplicate) = (String::new(), String::new());
        (i.project, i.milestone) = ("checkout".into(), String::new());
        (i.prio, i.due, i.stored) = (0, None, Stored::Todo);
        i.labels.clear();
    }
    // Every issue as long as one of them is not picked.
    for i in &mut s.db.issues {
        i.subs.retain(|x| !THREE.contains(&x.as_str()));
        i.blocks.retain(|x| !THREE.contains(&x.as_str()));
    }
}

/// One issue under the cursor and three picked ones, by typing alone.
#[test]
fn cmd_k_sets_every_property_of_one_and_of_many() {
    for ids in [&THREE[1..2], &THREE[..]] {
        let start = || {
            let mut ui = Ui::with(alike);
            match ids {
                [one] => ui.act(Act::Open(one.to_string())),
                many => {
                    for id in many {
                        ui.act(Act::Pick(id.to_string()));
                    }
                }
            }
            ui
        };
        let all = |ui: &Ui, f: &dyn Fn(&zack_app::model::Issue) -> bool| {
            THREE.iter().all(|id| f(ui.issue(id)) == ids.contains(id))
        };
        let mut ui = start();
        ui.find("urgent");
        // It says for what.
        let head = match ids {
            [one] => format!("{one} {}", ui.issue(one).title),
            many => format!("{} issues", many.len()),
        };
        let texts: Vec<_> = ui.0.elements().into_iter().filter_map(|e| e.text).collect();
        assert!(texts.contains(&head), "{head}: {texts:?}");
        assert_eq!(ui.label("pal-0"), "Priority › Urgent");
        ui.key(Key::Enter);
        assert!(ui.s().ov.is_none() && all(&ui, &|i| i.prio == 4));

        let tomorrow = ui.s().db.timeline.today + 1;
        let mut ui = start();
        ui.find("tomorrow");
        ui.key(Key::Enter);
        assert!(all(&ui, &|i| i
            .due
            .as_ref()
            .is_some_and(|d| d.day == tomorrow)));

        // By the name of the property, then one of its values.
        let first = ui.s().db.project("checkout").unwrap().ms[0].id.clone();
        let mut ui = start();
        ui.find("milestone");
        assert_eq!(ui.label("pal-0"), "Milestone");
        ui.key(Key::Enter);
        ui.key(Key::Enter);
        assert!(ui.s().ov.is_none() && all(&ui, &|i| i.milestone == first));

        let mut ui = start();
        ui.find("backend");
        assert_eq!(ui.label("pal-0"), "Labels › backend");
        ui.key(Key::Enter);
        assert!(all(&ui, &|i| i.labels == ["backend"]));

        let mut ui = start();
        ui.find("private");
        ui.key(Key::Enter);
        assert!(all(&ui, &|i| i.private));

        // What needs a sentence opens its window on the same issues.
        for (text, kind) in [("another day", Kind::Due), ("blocked by", Kind::BlockedBy)] {
            let mut ui = start();
            ui.find(text);
            ui.key(Key::Enter);
            let Some(Overlay::Props(x)) = &ui.s().ov else {
                panic!("{text} opens nothing");
            };
            assert_eq!((&x.kind, x.ids.len()), (&kind, ids.len()));
        }
    }
}

#[test]
fn a_right_click_and_more_offer_everything_for_the_whole_selection() {
    // The same menu by both ways. A right-click beside the selection is about that row alone.
    let mut ui = Ui::with(alike);
    for id in THREE {
        ui.act(Act::Pick(id.into()));
    }
    ui.click("bulk-more");
    let menu = ui.shown("choice-");
    let bar = ui.el("capsule").rect;
    let [_, y, _, h] = ui.el("props-sheet").rect;
    assert!(y >= 0.0 && y + h <= bar[1], "{y} {h} {bar:?}");
    ui.key(Key::Escape);
    ui.right_click("row-Z-40");
    assert_eq!(ui.shown("choice-"), menu);
    assert_eq!(ui.label("props-sheet"), "Actions, 3 issues");
    ui.key(Key::Escape);
    let other = ui.shown("row-").into_iter().find(|k| {
        let id = &k["row-".len()..];
        !THREE.contains(&id) && !ui.issue(id).draft
    });
    let other = other.unwrap();
    ui.right_click(&other);
    let id = &other["row-".len()..];
    assert_eq!(ui.label("props-sheet"), format!("Actions, {id}"));
    assert_eq!(ui.s().sel.len(), 3);
    ui.key(Key::Escape);

    // By mouse alone, each on three issues at once: the window, then the value.
    for (row, value) in [
        ("issue.status", "choice-in_review"),
        ("issue.priority", "choice-4"),
        ("issue.assign", "choice-"),
        ("issue.move", "choice-importer"),
        ("issue.labels", "choice-backend"),
        ("issue.due", "choice-tomorrow"),
        ("issue.milestone", "choice-m"),
        ("issue.cycle", "choice-c"),
        ("issue.private", ""),
        ("issue.parent", "choice-Z"),
        ("issue.blocked_by", "choice-Z"),
        ("issue.blocks", "choice-Z"),
        ("issue.duplicate", "choice-Z"),
    ] {
        let mut ui = Ui::with(|s| {
            alike(s);
            for id in THREE {
                s.db.issue_mut(id).unwrap().cycle.clear();
            }
        });
        for id in THREE {
            ui.act(Act::Pick(id.into()));
        }
        let before = ui.s().db.clone();
        ui.right_click("row-Z-40");
        ui.click(&format!("choice-{row}"));
        if !value.is_empty() {
            let rows = ui.shown("choice-");
            let exact = rows.iter().find(|k| *k == value);
            let hit = exact.or_else(|| rows.iter().find(|k| k.starts_with(value)));
            let hit = hit.unwrap_or_else(|| panic!("{row}: {value} not in {rows:?}"));
            ui.click(&hit.clone());
        }
        for id in THREE {
            assert!(ui.issue(id) != before.issue(id).unwrap(), "{row}: {id}");
        }
        ui.undo();
        assert!(ui.s().db == before, "{row}: one undo for all");
    }
}

#[test]
fn the_menu_says_why_something_does_not_fit_all() {
    let mut ui = Ui::with(|s| {
        alike(s);
        s.db.issue_mut("Z-50").unwrap().project = "importer".into();
    });
    for id in THREE {
        ui.act(Act::Pick(id.into()));
    }
    ui.right_click("row-Z-40");
    for (row, why) in [
        (
            "issue.milestone",
            "Milestone, They are in different projects",
        ),
        (
            "issue.parent",
            "Make sub-issue of…, They are in different projects",
        ),
        ("issue.sub", "Add sub-issue, Only for one issue at a time"),
    ] {
        let e = ui.el(&format!("choice-{row}"));
        assert!(e.disabled, "{row}");
        assert_eq!(e.label.unwrap(), why);
    }
    // Its place is the same as when it can be chosen, and a press on it does nothing.
    let rows = ui.shown("choice-");
    let at = |id: &str| rows.iter().position(|k| *k == format!("choice-{id}"));
    assert_eq!(at("issue.milestone"), at("issue.due").map(|n| n + 1));
    ui.click("choice-issue.milestone");
    assert!(matches!(&ui.s().ov, Some(Overlay::Props(x)) if x.kind == Kind::Menu));
    // The letters of the keys work in here too.
    ui.keys("p");
    assert!(matches!(&ui.s().ov, Some(Overlay::Props(x)) if x.kind == Kind::Priority));
    ui.keys("1");
    assert!(THREE.iter().all(|id| ui.issue(id).prio == 4));
    // Nothing of that is in Cmd K, because there is no dead entry in it.
    let rows = actions::rows(ui.s(), &On::Issues(THREE.map(String::from).into()));
    assert!(rows.iter().all(|r| r.id != "issue.milestone"));
}

#[test]
fn the_menu_fits_every_window_and_copies_the_link() {
    // From every row, also where it is too long to stand below or above.
    for (wide, high) in [(960.0, 600.0), (1440.0, 900.0)] {
        let mut ui = Ui::sized((wide, high), |_| ());
        for row in ui.shown("row-").into_iter().step_by(4) {
            let [_, y, _, h] = ui.el(&row).rect;
            if y + h > high - 20.0 {
                continue;
            }
            ui.right_click(&row);
            let [x, y, w, h] = ui.el("props-sheet").rect;
            let inside = x >= 0.0 && y >= 0.0 && x + w <= wide && y + h <= high;
            assert!(inside, "{row}: {x} {y} {w} {h} in {wide} x {high}");
            ui.key(Key::Escape);
        }
    }
    let mut ui = Ui::sized((960.0, 600.0), |_| ());
    ui.right_click("row-Z-53");
    ui.key(Key::Up);
    let Some(Overlay::Props(x)) = &ui.s().ov else {
        panic!("no menu, but {:?}", ui.s().ov);
    };
    assert_eq!(
        x.sel.as_deref(),
        Some("issue.link"),
        "{:?}",
        ui.shown("choice-")
    );
    ui.key(Key::Enter);
    assert!(ui.s().ov.is_none());
    assert_eq!(ui.toast(), "Link copied", "open: {:?}", ui.s().open);
    let copied = ui.0.take_copy_request().map(|w| w.to_string());
    assert_eq!(copied.as_deref(), Some("zack://issue/Z-53"));
}

/// The menu at the pointer can reach over the bar of the selection. Then it is the one on top.
#[test]
fn the_bar_never_covers_the_menu() {
    let mut ui = Ui::sized((1200.0, 900.0), |_| ());
    // Of three projects, so the menu has a reason in many rows and is as long as it gets.
    for id in ["Z-39", "Z-55", "Z-59"] {
        ui.act(Act::Pick(id.into()));
    }
    let bar = ui.el("capsule").rect;
    // Again and again, as it is a new menu every time.
    for _ in 0..3 {
        ui.right_click("row-Z-39");
        let under = ui.shown("choice-").into_iter().filter(|k| {
            let [x, y, w, h] = ui.el(k).rect;
            let (x, y) = (x + w / 2.0, y + h / 2.0);
            x > bar[0] && x < bar[0] + bar[2] && y > bar[1] && y < bar[1] + bar[3]
        });
        let under: Vec<_> = under.collect();
        assert!(!under.is_empty());
        for k in under {
            assert!(ui.0.find(&k).is_some(), "{k} is under the bar");
        }
        ui.key(Key::Escape);
    }
}

/// An issue that has the value already is left alone: no line in its history, nothing to undo.
#[test]
fn who_has_the_value_already_is_left_alone() {
    let mut ui = Ui::with(|s| {
        alike(s);
        s.db.issue_mut("Z-39").unwrap().prio = 2;
        s.db.issue_mut("Z-50").unwrap().who.clear();
    });
    let lines = |ui: &Ui| THREE.map(|id| ui.issue(id).act.len());
    let pick = |ui: &mut Ui| {
        for id in THREE {
            ui.act(Act::Pick(id.into()));
        }
    };
    let [a, b, c] = lines(&ui);
    pick(&mut ui);
    ui.keys("p");
    ui.click("choice-2");
    assert_eq!(lines(&ui), [a, b + 1, c + 1]);
    assert_eq!(ui.toast(), "2 issues set to Medium");
    ui.keys("z");
    pick(&mut ui);
    ui.keys("a");
    ui.click("choice-leo");
    assert_eq!(lines(&ui), [a, b, c + 1]);
    assert_eq!(ui.toast(), "Z-50 assigned to Leo");
}

/// The list and the open issue can be two different ones.
#[test]
fn a_window_names_the_issue_it_is_for() {
    let mut ui = Ui::with(|_| ());
    ui.act(Act::Pick("Z-39".into()));
    ui.act(Act::Open(ONE.into()));
    ui.keys("p");
    assert_eq!(ui.label("props-sheet"), "Priority, Z-39");
    ui.key(Key::Escape);
    ui.click("prop-Status");
    assert_eq!(ui.label("props-sheet"), "Status, Z-40");
    let texts: Vec<_> = ui.0.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(texts.contains(&"Z-40".into()));
}

#[test]
fn a_window_closes_with_the_last_issue_it_is_for() {
    let mut ui = Ui::with(|_| ());
    for id in THREE {
        ui.act(Act::Pick(id.into()));
    }
    ui.keys("p");
    let gone = |ui: &mut Ui, ids: &[&str]| {
        ui.0.update(|s, tx| {
            s.db.issues.retain(|i| !ids.contains(&i.id.as_str()));
            s.poll(tx.clock(), tx);
        });
        ui.draw();
    };
    gone(&mut ui, &THREE[..2]);
    assert_eq!(ui.label("props-sheet"), "Priority, Z-50");
    gone(&mut ui, &THREE[2..]);
    assert!(ui.s().ov.is_none());
    let before = ui.s().db.clone();
    ui.keys("4");
    assert!(ui.s().db == before, "a late key goes nowhere");
}

#[test]
fn half_a_title_waits_under_its_own_issue() {
    let mut ui = Ui::with(|_| ());
    let text = |ui: &Ui| ui.s().props.sub.text.clone();
    ui.act(Act::Open(ONE.into()));
    ui.click("prop-more");
    ui.click("choice-sub");
    ui.keys("Ask first");
    // No Enter. Another issue, and another half title.
    ui.act(Act::Open("Z-50".into()));
    ui.click("prop-more");
    ui.click("choice-sub");
    assert_eq!(text(&ui), "");
    ui.keys("Later");
    ui.act(Act::Open(ONE.into()));
    assert_eq!(ui.label("sub-add"), "Go on with Ask first, not added yet");
    ui.click("sub-add");
    assert_eq!(text(&ui), "Ask first");
    ui.keys(" of all");
    ui.key(Key::Enter);
    let sub = ui.issue(ONE).subs[0].clone();
    assert_eq!(ui.issue(&sub).title, "Ask first of all");
    // Added, so nothing waits here. The other one still does.
    ui.act(Act::Open("Z-50".into()));
    ui.click("sub-add");
    assert_eq!(text(&ui), "Later");
    ui.act(Act::Open(ONE.into()));
    assert_eq!(ui.label("sub-add"), "Add sub-issue");
}

#[test]
fn half_a_label_waits_too_but_a_search_does_not() {
    let mut ui = Ui::open(bare);
    ui.keys("l");
    ui.keys("infra");
    ui.key(Key::Escape);
    ui.keys("l");
    // Out of the way: the field is empty and every label is there.
    assert!(ui.has("choice-backend") && ui.s().props.find.text.is_empty());
    assert_eq!(ui.label("choice-new"), "New label “infra”");
    ui.click("choice-new");
    assert_eq!(ui.issue(ONE).labels, ["infra"]);
    ui.key(Key::Escape);
    ui.keys("l");
    assert!(!ui.has("choice-new"));
    ui.keys("back");
    ui.key(Key::Escape);
    ui.keys("l");
    assert!(!ui.has("choice-new"));
}

/// Beside a short title there is room, also in a small window and with a pull request.
#[test]
fn a_short_title_leaves_the_label_its_room() {
    for title in ["Short", "Show VAT per line on receipts"] {
        let ui = Ui::sized((960.0, 600.0), |s| {
            let i = s.db.issue_mut("Z-45").unwrap();
            assert!(i.pr.is_some());
            (i.title, i.labels) = (title.into(), vec!["design".into()]);
        });
        let all = ui.0.elements();
        let row = ui.el("row-Z-45").rect;
        let inside = |e: &&ElementInfo| e.rect[1] >= row[1] && e.rect[1] < row[1] + row[3];
        let width = |text: &str| {
            let mut found = all.iter().filter(inside);
            let e = found.find(|e| e.text.as_deref() == Some(text)).unwrap();
            e.rect[2]
        };
        assert!(width("design") > 30.0, "{title}: {}", width("design"));
    }
}

/// A label may be as long as a sentence. The title keeps its part of the row.
#[test]
fn long_labels_leave_the_title_its_room() {
    let long = "A label that somebody wrote like a whole sentence, all of it";
    for width in [960.0, 1200.0, 1440.0] {
        let ui = Ui::sized((width, 900.0), |s| {
            let i = s.db.issue_mut(ONE).unwrap();
            i.title = "A title that is long enough to need all the room it can get here".into();
            i.labels = (1..6).map(|n| format!("{n} {long}")).collect();
        });
        let title = ui.issue(ONE).title.clone();
        let all = ui.0.elements();
        let e = all.iter().find(|e| e.text.as_ref() == Some(&title));
        let row = ui.el("row-Z-40").rect;
        let title = e.unwrap().rect;
        assert!(title[2] >= row[2] * 0.38, "{width}: {title:?} in {row:?}");
        let end = all.iter().filter(|e| e.text.as_deref() == Some("+2"));
        let end = end.map(|e| e.rect[0] + e.rect[2]).next().unwrap();
        assert!(end <= row[0] + row[2], "{width}");
    }
}
