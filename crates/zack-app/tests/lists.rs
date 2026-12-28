//! Groups, order, filters, saved views, and issues moved by hand or by key.
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use std::sync::Arc;
use zack_app::actions::{self, On};
use zack_app::model::*;
use zack_app::state::contacts::ContactAct;
use zack_app::state::lists::{Do, Group, Over, Part, Place, Soon, Sort};
use zack_app::state::{Act, Overlay, Screen, State};
use zack_app::{keys, views};

#[global_allocator]
static ALLOC: procwatch::alloc::Counting = procwatch::alloc::Counting::system();

const DT: f64 = 1.0 / 60.0;
const SIZE: (f32, f32) = (1440.0, 900.0);

/// The demo workspace with `n` more issues. Everything a list can be divided by varies.
fn workspace(n: usize) -> State {
    let mut s = State::mock();
    let stored = [
        Stored::Todo,
        Stored::InProgress,
        Stored::Backlog,
        Stored::Done,
        Stored::Todo,
    ];
    let people: Vec<String> = s.db.who.iter().map(|w| w.id.clone()).collect();
    let projects: Vec<Project> = s.db.projects.clone();
    let today = s.db.timeline.today;
    for k in 0..n {
        let mut i = Issue::new(
            &format!("Z-{}", 1000 + k),
            &format!("Issue {k}"),
            stored[k % stored.len()],
        );
        if k % 7 != 0 {
            i.who = people[k % people.len()].clone();
        }
        if k % 11 != 0 {
            let p = &projects[k % projects.len()];
            i.project = p.id.clone();
            i.milestone = p.ms.get(k % 3).map_or_else(String::new, |m| m.id.clone());
        }
        i.prio = (k % 5) as u8;
        i.changed = 1_700_000_000 + ((k * 7919) % 100_000) as i64;
        i.due = (k % 3 == 0).then(|| Due {
            label: "Dec 30".into(),
            day: today - 10 + (k % 25) as i32,
        });
        s.db.issues.push(i);
    }
    s.db.derive();
    s.apply(Act::Go(Screen::Issues));
    s.apply(Act::View("All".into()));
    s
}
/// A list of its own: `n` issues with the same priority and status, all in one project.
fn plain(n: usize) -> State {
    let mut s = State::mock();
    s.db.issues.clear();
    s.db.inbox.clear();
    for k in 0..n {
        let mut i = Issue::new(&format!("Z-{}", k + 1), &format!("Step {k}"), Stored::Todo);
        i.prio = 2;
        i.who = "leo".into();
        i.project = "checkout".into();
        s.db.issues.push(i);
    }
    s.db.derive();
    s.apply(Act::Go(Screen::Issues));
    s.apply(Act::View("All".into()));
    s
}
fn how(s: &mut State, group: Group, sort: Sort) {
    s.apply(Act::Lists(Do::Group(group)));
    s.apply(Act::Lists(Do::Sort(sort)));
}
fn ids(s: &State) -> Vec<&str> {
    s.ordered().into_iter().map(|i| i.id.as_str()).collect()
}
/// The action of a row, also inside a submenu.
fn act(s: &State, on: &On, id: &str) -> Option<Act> {
    let rows = actions::rows(s, on);
    let more = rows.iter().flat_map(|r| &r.more);
    rows.iter()
        .chain(more)
        .find(|r| r.id == id)
        .map(|r| r.act.clone())
}
fn one(id: &str) -> On {
    On::Issues(vec![id.into()])
}

struct Ui(Runtime<State>);
impl Ui {
    fn new(s: State) -> Self {
        let mut rt = Runtime::new(s, views::view, SIZE, Env::new(true, 1.0));
        rt.hooks.on_key_capture = Some(keys::capture);
        rt.enable_key_warnings();
        let mut ui = Self(rt);
        ui.settle();
        ui
    }
    fn settle(&mut self) {
        for _ in 0..240 {
            if !self.0.frame(DT) {
                break;
            }
        }
    }
    fn press(&mut self, key: Key, alt: bool) {
        let mods = Mods {
            alt,
            ..Mods::default()
        };
        self.0.key(KeyEvent { key, mods });
        self.settle();
    }
    fn run(&mut self, act: Act) {
        self.0.update(|s, tx| s.run(act, tx));
        self.settle();
    }
    fn at(&self, key: &str) -> (f32, f32) {
        self.0.find(key).unwrap_or_else(|| panic!("no {key}"))
    }
    /// Picks `from` up and holds it over the upper or lower quarter of `to`.
    fn drag(&mut self, from: &str, to: &str, low: bool) -> (f32, f32) {
        let (x, y) = self.at(from);
        self.0.pointer_move(x, y);
        self.0.pointer_down(x, y);
        self.0.frame(DT);
        self.0.pointer_move(x + 12.0, y + 6.0);
        self.0.frame(DT);
        let (x, y) = self.at(to);
        let y = if low { y + 9.0 } else { y - 9.0 };
        self.0.pointer_move(x, y);
        self.0.frame(DT);
        (x, y)
    }
    fn drop(&mut self, from: &str, to: &str, low: bool) {
        let (x, y) = self.drag(from, to, low);
        self.0.pointer_up(x, y);
        self.settle();
    }
    fn has(&self, key: &str) -> bool {
        let all = self.0.elements();
        all.iter().any(|e| e.key.as_deref() == Some(key))
    }
    fn s(&self) -> &State {
        &self.0.state
    }
}

// ── Groups and order ───────────────────────────────────────────────────────

#[test]
fn every_group_holds_every_issue_once_in_every_order() {
    let mut s = workspace(600);
    let number = |i: &Issue| i.id[2..].parse::<i64>().unwrap_or(i64::MAX);
    for group in Group::ALL {
        for sort in Sort::ALL {
            how(&mut s, group, sort);
            let all = s.arrange();
            let mut seen: Vec<usize> = all.parts.iter().flat_map(|p| p.1.clone()).collect();
            seen.sort_unstable();
            let whole: Vec<usize> = (0..s.db.issues.len()).collect();
            assert_eq!(seen, whole, "{group:?} {sort:?}");

            for (part, list) in &all.parts {
                let list: Vec<&Issue> = list.iter().map(|n| &s.db.issues[*n]).collect();
                let fits = |i: &&Issue| match part {
                    Part::Status(st) => i.st == *st,
                    Part::Person(w) => i.who == *w,
                    Part::Project(p) => i.project == *p,
                    Part::Priority(p) => i.prio == *p,
                    Part::Milestone(m) => i.milestone == *m,
                    Part::All => true,
                };
                assert!(list.iter().all(fits), "{part:?}");
                let kept = list.windows(2).all(|w| {
                    let (a, b) = (w[0], w[1]);
                    if a.draft || b.draft {
                        return true;
                    }
                    let day = |i: &Issue| i.due.as_ref().map_or(i32::MAX, |d| d.day);
                    match sort {
                        Sort::Priority => (b.prio, number(a)) < (a.prio, number(b)),
                        Sort::Due => day(a) <= day(b),
                        Sort::Newest => number(a) > number(b),
                        Sort::Changed => a.changed >= b.changed,
                    }
                });
                assert!(kept, "{group:?} {sort:?} {part:?}");
            }

            // Without a value comes after everybody who has one, and what is done ends the list.
            let parts: Vec<&Part> = all.parts.iter().map(|p| &p.0).collect();
            let empty = |p: &&Part| match p {
                Part::Person(x) | Part::Project(x) | Part::Milestone(x) => x.is_empty(),
                _ => false,
            };
            assert_eq!(parts.last(), Some(&&Part::Status(St::Done)));
            if matches!(group, Group::Person | Group::Project | Group::Milestone) {
                assert!(empty(&parts[parts.len() - 2]), "{parts:?}");
                assert_eq!(parts.iter().filter(|p| empty(p)).count(), 1);
            }
        }
    }
}

#[test]
fn an_empty_group_is_a_column_but_no_heading() {
    let mut ui = Ui::new(plain(3));
    assert!(ui.has("group-Todo") && !ui.has("group-Backlog"));
    ui.run(Act::Board(true));
    assert!(ui.has("col-Todo") && ui.has("col-Backlog"));
    // No column could show a board without groups.
    ui.run(Act::Lists(Do::Group(Group::None)));
    assert_eq!(ui.s().how().0, Group::Status);
}

#[test]
fn asking_for_done_shows_it_in_groups() {
    let mut s = workspace(100);
    how(&mut s, Group::Project, Sort::Priority);
    s.apply(Act::SetFilter(Filter {
        st: Some(St::Done),
        ..Filter::default()
    }));
    let all = s.arrange();
    let first = &all.parts[0];
    assert!(matches!(first.0, Part::Project(_)) && !first.1.is_empty());
}

#[test]
fn a_list_is_sorted_once_per_change_and_not_per_frame() {
    let mut ui = Ui::new(workspace(5000));
    let before = ui.s().arrange();
    for _ in 0..5 {
        ui.press(Key::Down, false);
    }
    assert!(Arc::ptr_eq(&before, &ui.s().arrange()));
    let id = ui.s().cur.clone();
    ui.run(Act::Priority(vec![id], 4));
    let after = ui.s().arrange();
    assert!(!Arc::ptr_eq(&before, &after));
    // The old data is back, and so is its order.
    ui.run(Act::Undo { sure: false });
    assert_eq!(ui.s().arrange().parts, before.parts);
}

/// Sorting, grouping, scrolling and dragging in a long list draw what a short one draws. The times go
/// to the log past the capture of the test: unoptimized, so the app itself is well below them.
#[test]
fn two_thousand_issues_cost_what_fifty_do() {
    type Step = fn(&mut Ui, usize);
    let steps: [(&str, Step); 5] = [
        ("sort", |ui, k| {
            let sort = [Sort::Newest, Sort::Due, Sort::Changed, Sort::Priority][k % 4];
            ui.0.update(|s, tx| s.run(Act::Lists(Do::Sort(sort)), tx));
        }),
        ("group", |ui, k| {
            let group = [
                Group::Person,
                Group::Project,
                Group::Priority,
                Group::Status,
            ][k % 4];
            ui.0.update(|s, tx| s.run(Act::Lists(Do::Group(group)), tx));
        }),
        ("scroll", |ui, _| ui.0.wheel(800.0, 500.0, -180.0)),
        ("arrow key", |ui, _| {
            let mods = Mods::default();
            ui.0.key(KeyEvent {
                key: Key::Down,
                mods,
            });
        }),
        ("drag", |ui, k| {
            if k == 0 {
                ui.0.pointer_move(800.0, 300.0);
                ui.0.pointer_down(800.0, 300.0);
                ui.0.frame(DT);
            }
            ui.0.pointer_move(812.0, 330.0 + 23.0 * k as f32);
        }),
    ];
    let mut table = String::new();
    let mut worst = vec![];
    for (name, step) in steps {
        let [few, _, many, _] = [50, 1000, 2000, 5000].map(|n| {
            let mut ui = Ui::new(workspace(n));
            let (mut elements, mut times) = (0, vec![]);
            for k in 0..12 {
                let start = std::time::Instant::now();
                step(&mut ui, k);
                ui.0.frame(DT);
                times.push(start.elapsed().as_secs_f64() * 1000.0);
                elements = elements.max(ui.0.elements().len());
            }
            times.sort_by(f64::total_cmp);
            table += &format!(
                "{name}, {n} issues: {elements} elements, {:.1} ms, at most {:.1} ms\n",
                times[6], times[11]
            );
            elements
        });
        if many > few * 2 {
            worst.push(name);
        }
    }
    std::io::Write::write_all(&mut std::io::stderr(), table.as_bytes()).unwrap();
    assert!(worst.is_empty(), "{worst:?}\n{table}");
}

#[test]
fn another_order_starts_at_its_top() {
    let mut ui = Ui::new(workspace(600));
    let top = |ui: &Ui| ui.at(&format!("row-{}", ui.s().order()[0])).1;
    let was = top(&ui);
    for _ in 0..60 {
        ui.press(Key::Down, false);
    }
    assert_ne!(ui.s().cur, ui.s().order()[0]);
    ui.run(Act::Lists(Do::Group(Group::Person)));
    assert_eq!(ui.s().cur, ui.s().order()[0]);
    assert!((top(&ui) - was).abs() < 4.0, "{} and {was}", top(&ui));
}

#[test]
fn each_list_remembers_its_own_order_on_this_device() {
    let dir = std::env::temp_dir().join(format!("zack-lists-{}", std::process::id()));
    let theme = dir.join("theme");
    let mut s = workspace(20).with_prefs(theme.clone());
    how(&mut s, Group::Person, Sort::Due);
    s.apply(Act::Go(Screen::My));
    assert_eq!(s.how(), (Group::Status, Sort::Priority));
    s.apply(Act::Lists(Do::Sort(Sort::Newest)));
    let mut again = workspace(20).with_prefs(theme);
    assert_eq!(again.how(), (Group::Person, Sort::Due));
    again.apply(Act::Go(Screen::My));
    assert_eq!(again.how(), (Group::Status, Sort::Newest));
    std::fs::remove_dir_all(dir).unwrap();
}

// ── Moving ─────────────────────────────────────────────────────────────────

#[test]
fn the_hand_and_the_keys_ask_for_the_same() {
    let s = plain(6);
    let held = vec!["Z-3".to_string()];
    let by = |over| format!("{:?}", s.aim(&held, &over).unwrap().act);
    let key = |id| format!("{:?}", act(&s, &one("Z-3"), id).unwrap());
    assert_eq!(by(Over::Issue("Z-4".into(), true)), key("issue.down"));
    assert_eq!(by(Over::Issue("Z-5".into(), false)), key("issue.down"));
    assert_eq!(by(Over::Issue("Z-2".into(), false)), key("issue.up"));
    assert_eq!(by(Over::Issue("Z-1".into(), true)), key("issue.up"));

    // The same through the window.
    let mut hand = Ui::new(plain(6));
    hand.drop("row-Z-3", "row-Z-4", true);
    let mut keys = Ui::new(plain(6));
    keys.0.update(|s, _| s.cur = "Z-3".into());
    keys.press(Key::Down, true);
    let want = ["Z-1", "Z-2", "Z-4", "Z-3", "Z-5", "Z-6"];
    assert_eq!(ids(hand.s()), want);
    assert_eq!(ids(keys.s()), want);
    let at = |ui: &Ui| ui.s().db.issue("Z-3").unwrap().position;
    assert_eq!(at(&hand), at(&keys));
    // One undo step each.
    hand.run(Act::Undo { sure: false });
    assert_eq!(ids(hand.s()), ids(&plain(6)));
}

#[test]
fn the_ends_of_a_priority_are_the_ends_of_the_way() {
    let mut s = plain(4);
    s.db.issue_mut("Z-1").unwrap().prio = 3;
    s.db.derive();
    assert!(act(&s, &one("Z-1"), "issue.up").is_none());
    assert!(act(&s, &one("Z-1"), "issue.down").is_none(), "alone");
    assert!(act(&s, &one("Z-2"), "issue.up").is_none(), "Z-1 is higher");
    assert!(act(&s, &one("Z-4"), "issue.down").is_none());
    let held = vec!["Z-3".to_string()];
    // Above the higher one is no place for it, right below it is.
    assert!(s.aim(&held, &Over::Issue("Z-1".into(), false)).is_none());
    assert!(s.aim(&held, &Over::Issue("Z-1".into(), true)).is_some());
    // Where it already is, nothing happens.
    for over in [("Z-2", true), ("Z-3", false), ("Z-3", true), ("Z-4", false)] {
        let over = Over::Issue(over.0.into(), over.1);
        assert!(s.aim(&held, &over).is_none(), "{over:?}");
    }
    // Any other order is not set by hand.
    s.apply(Act::Lists(Do::Sort(Sort::Newest)));
    assert!(act(&s, &one("Z-3"), "issue.up").is_none());
    assert!(s.aim(&held, &Over::Issue("Z-4".into(), true)).is_none());
}

/// A thousand times into the same gap, and to both ends: the order asked for is the order shown, and
/// zero, which means "nobody moved it", never comes out.
#[test]
fn there_is_always_room() {
    let mut s = plain(5);
    for n in 0..40 {
        let id = if n % 2 == 0 { "Z-4" } else { "Z-5" };
        let over = Over::Issue("Z-2".into(), false);
        if let Some(aim) = s.aim(&[id.to_string()], &over) {
            s.apply(aim.act);
        }
        let now = ids(&s);
        let at = now.iter().position(|x| *x == "Z-2").unwrap();
        assert_eq!(now[at - 1], id, "round {n}: {now:?}");
    }
    let mut s = plain(5);
    for id in ["Z-5", "Z-4", "Z-3", "Z-2"].repeat(5) {
        let first = ids(&s)[0].to_string();
        if let Some(aim) = s.aim(&[id.to_string()], &Over::Issue(first, false)) {
            s.apply(aim.act);
        }
        assert_eq!(ids(&s)[0], id);
        assert!(s.db.issue(id).unwrap().position != 0.0);
    }
}

#[test]
fn several_go_together_with_one_undo() {
    let mut s = plain(6);
    let before = s.db.clone();
    s.sel.extend(["Z-5".to_string(), "Z-2".to_string()]);
    let held = s.grip("Z-5");
    assert_eq!(held, ["Z-2", "Z-5"], "in the order shown");
    let aim = s.aim(&held, &Over::Issue("Z-1".into(), false)).unwrap();
    s.apply(aim.act);
    assert_eq!(ids(&s), ["Z-2", "Z-5", "Z-1", "Z-3", "Z-4", "Z-6"]);
    assert_eq!(s.toast.as_ref().unwrap().text, "2 issues moved");
    assert_eq!(s.sel.len(), 2, "the next step moves the same ones");
    s.apply(Act::Undo { sure: false });
    assert!(s.db == before);

    s.sel.extend(["Z-5".to_string(), "Z-2".to_string()]);
    let aim = s.aim(&s.grip("Z-2"), &Over::Part(Part::Status(St::Working)));
    s.apply(aim.unwrap().act);
    let working = |s: &State| s.db.issues.iter().filter(|i| i.st == St::Working).count();
    assert_eq!(working(&s), 2);
    s.apply(Act::Undo { sure: false });
    assert_eq!(working(&s), 0);
}

#[test]
fn a_drop_on_another_group_sets_what_the_group_stands_for() {
    let mut s = plain(3);
    s.db.issue_mut("Z-3").unwrap().stored = Stored::Backlog;
    s.db.derive();
    let held = vec!["Z-1".to_string()];
    let aim = |s: &State, over| s.aim(&held, &over);
    let a = aim(&s, Over::Issue("Z-3".into(), true)).unwrap();
    assert_eq!(a.into, Some(Part::Status(St::Backlog)));
    // Not where the pointer is, but where the order puts it.
    assert_eq!(a.line, Some(("Z-3".into(), false)));
    s.apply(a.act);
    assert_eq!(s.db.issue("Z-1").unwrap().st, St::Backlog);

    how(&mut s, Group::Priority, Sort::Priority);
    let a = aim(&s, Over::Part(Part::Priority(4))).unwrap();
    s.apply(a.act);
    assert_eq!(s.db.issue("Z-1").unwrap().prio, 4);

    s.db.issue_mut("Z-2").unwrap().who.clear();
    s.db.derive();
    how(&mut s, Group::Person, Sort::Priority);
    let a = aim(&s, Over::Issue("Z-2".into(), false)).unwrap();
    s.apply(a.act);
    assert_eq!(s.db.issue("Z-1").unwrap().who, "");
    assert_eq!(s.toast.as_ref().unwrap().text, "Z-1 assigned to nobody");

    let to = Over::Place(Place::Project("import".into()));
    let to = s.db.project("import").map(|_| to).unwrap_or_else(|| {
        let other = s.db.active().find(|p| p.id != "checkout").unwrap();
        Over::Place(Place::Project(other.id.clone()))
    });
    s.db.issue_mut("Z-1").unwrap().milestone = "gone-with-it".into();
    let a = aim(&s, to).unwrap();
    s.apply(a.act);
    assert_ne!(s.db.issue("Z-1").unwrap().project, "checkout");
    let said = s.toast.as_ref().unwrap().text.clone();
    assert!(said.ends_with(", milestone cleared"), "{said}");
}

#[test]
fn an_impossible_drop_is_no_drop() {
    let mut s = plain(4);
    s.db.issue_mut("Z-1").unwrap().private = true;
    s.db.issue_mut("Z-2").unwrap().subs = vec!["Z-3".into()];
    s.db.issue_mut("Z-4").unwrap().stored = Stored::Done;
    s.db.derive();
    let other = s.db.who.iter().find(|w| w.human && w.id != s.db.me);
    let other = other.unwrap().id.clone();
    s.db.issue_mut("Z-3").unwrap().who = other.clone();
    s.db.derive();
    how(&mut s, Group::Person, Sort::Priority);
    let aim = |s: &State, id: &str, over| s.aim(&[id.to_string()], &over).is_some();
    assert!(
        !aim(&s, "Z-1", Over::Part(Part::Person(other.clone()))),
        "private"
    );
    assert!(aim(&s, "Z-2", Over::Part(Part::Person(other.clone()))));
    assert!(!aim(&s, "Z-4", Over::Part(Part::Person(other))), "done");
    let project =
        s.db.active()
            .find(|p| p.id != "checkout")
            .unwrap()
            .id
            .clone();
    let to = Over::Place(Place::Project(project));
    assert!(!aim(&s, "Z-2", to.clone()), "its sub-issue would stay");
    assert!(aim(&s, "Z-3", to));
    let home = Over::Place(Place::Project("checkout".into()));
    assert!(!aim(&s, "Z-3", home), "it is there already");
    // One question belongs to one issue.
    let two = ["Z-1".to_string(), "Z-3".to_string()];
    how(&mut s, Group::Status, Sort::Priority);
    assert!(s.aim(&two, &Over::Part(Part::Status(St::Needs))).is_none());
    assert!(aim(&s, "Z-1", Over::Part(Part::Status(St::Needs))));
}

#[test]
fn escape_puts_it_back() {
    let mut ui = Ui::new(plain(6));
    let before = ui.s().db.clone();
    let (x, y) = ui.drag("row-Z-2", "row-Z-5", true);
    assert!(ui.has("landing"), "the thin line");
    assert_eq!(ui.s().lists.held, ["Z-2"]);
    ui.press(Key::Escape, false);
    assert!(!ui.has("landing"));
    ui.0.pointer_up(x, y);
    ui.settle();
    assert!(ui.s().db == before && ui.s().toast.is_none());
    assert!(ui.s().lists.held.is_empty() && ui.s().lists.aim.is_none());
    assert!(ui.s().screen == Screen::Issues && ui.s().open.is_none());

    // With a selection Esc means something else, but not before the hand is empty.
    let mut s = plain(6);
    s.sel.extend(["Z-2".to_string(), "Z-3".to_string()]);
    let (before, sel) = (s.db.clone(), s.sel.clone());
    let mut ui = Ui::new(s);
    let (x, y) = ui.drag("row-Z-2", "row-Z-5", true);
    assert_eq!(ui.s().lists.held, ["Z-2", "Z-3"]);
    ui.press(Key::Escape, false);
    assert!(ui.s().lists.held.is_empty());
    ui.0.pointer_up(x, y);
    ui.settle();
    assert!(ui.s().db == before && ui.s().sel == sel);
}

#[test]
fn a_row_falls_on_a_project_in_the_sidebar_and_a_card_on_a_column() {
    let mut s = plain(4);
    let to =
        s.db.active()
            .find(|p| p.id != "checkout")
            .unwrap()
            .id
            .clone();
    s.db.derive();
    let mut ui = Ui::new(s);
    ui.drop("row-Z-2", &format!("nav-project-{to}"), false);
    assert_eq!(ui.s().db.issue("Z-2").unwrap().project, to);
    ui.run(Act::Board(true));
    ui.drop("row-Z-3", "col-Working", false);
    assert_eq!(ui.s().db.issue("Z-3").unwrap().st, St::Working);
    // Two cards in one column change places.
    ui.drop("row-Z-4", "row-Z-1", false);
    let todo: Vec<&str> = ids(ui.s()).into_iter().filter(|i| *i != "Z-3").collect();
    assert_eq!(todo, ["Z-4", "Z-1", "Z-2"]);
}

#[test]
fn a_row_dropped_among_those_without_a_project_leaves_its_project() {
    let mut s = plain(4);
    let i = s.db.issues.iter_mut().find(|i| i.id == "Z-4").unwrap();
    i.project.clear();
    s.db.derive();
    how(&mut s, Group::Project, Sort::Priority);
    let mut ui = Ui::new(s);
    ui.drop("row-Z-2", "row-Z-4", true);
    let project = |ui: &Ui, id: &str| ui.s().db.issue(id).unwrap().project.clone();
    assert_eq!(project(&ui, "Z-2"), "");
    assert_eq!(project(&ui, "Z-1"), "checkout");
    ui.run(Act::Undo { sure: false });
    assert_eq!(project(&ui, "Z-2"), "checkout");
}

/// What a frame costs while something is in the hand, with fifty issues and with five thousand.
#[test]
fn dragging_costs_what_is_on_screen() {
    let cost = |n: usize| {
        let mut ui = Ui::new(plain(n));
        let mut worst = (0, 0);
        ui.drag("row-Z-2", "row-Z-6", true);
        for k in 0..12 {
            let (x, y) = ui.at("row-Z-8");
            let from = procwatch::alloc::thread_allocations();
            ui.0.pointer_move(x, y + if k % 2 == 0 { 9.0 } else { -9.0 });
            ui.0.frame(DT);
            let allocations = procwatch::alloc::thread_allocations() - from;
            worst = (worst.0.max(ui.0.elements().len()), worst.1.max(allocations));
        }
        worst
    };
    let (few, many) = (cost(50), cost(5000));
    println!("dragging, 50 issues {few:?}, 5000 issues {many:?}");
    assert!(many.0 <= few.0 + 40, "elements: {few:?} {many:?}");
    assert!(many.1 <= few.1 * 2, "allocations: {few:?} {many:?}");
}

// ── Filter and views ───────────────────────────────────────────────────────

#[test]
fn every_filter_is_a_chip_that_goes_away() {
    let mut s = workspace(200);
    s.db.issues[3].private = true;
    let (who, milestone, cycle) = (
        s.db.who[0].id.clone(),
        s.db.projects[0].ms[0].id.clone(),
        s.db.cycles[0].id.clone(),
    );
    s.db.derive();
    let filters = [
        Filter {
            who: Some(who),
            ..Filter::default()
        },
        Filter {
            milestone: Some(milestone),
            ..Filter::default()
        },
        Filter {
            cycle: Some(cycle),
            ..Filter::default()
        },
        Filter {
            private: true,
            ..Filter::default()
        },
    ];
    let whole = s.pool().len();
    for f in filters {
        s.apply(Act::Lists(Do::Filter(f, Some(Soon::Overdue))));
        let parts = s.filter_parts();
        assert_eq!(parts.len(), 2, "{:?}", s.filter_names());
        assert_eq!(parts[1].1, "Overdue");
        for (_, _, without) in parts {
            s.apply(without);
        }
        // Each chip was drawn with the filter of that moment, so clear what the last one kept.
        s.apply(Act::ClearFilter);
        assert_eq!(s.pool().len(), whole);
    }
}

/// Chips, the name field and the buttons come and go beside each other. Each keeps its own identity.
#[test]
fn what_comes_and_goes_beside_the_chips_has_a_name() {
    let mut ui = Ui::new(workspace(20));
    let filter = |f: Filter, soon| Act::Lists(Do::Filter(f, soon));
    let high = Filter {
        high: true,
        private: true,
        ..Filter::default()
    };
    let person = Filter {
        who: Some(ui.s().db.who[0].id.clone()),
        ..high.clone()
    };
    let steps = [
        filter(high, None),
        Act::Lists(Do::Name(None)),
        Act::Lists(Do::Named),
        filter(person, Some(Soon::Week)),
        Act::Lists(Do::Name(None)),
        Act::Lists(Do::Named),
        filter(Filter::default(), Some(Soon::Week)),
        Act::ClearFilter,
    ];
    for (n, step) in steps.into_iter().enumerate() {
        ui.run(step);
        let bad = ui.0.key_warnings().unwrap_or_default();
        assert_eq!(bad, &[] as &[String], "step {n}");
    }
}

#[test]
fn days_are_counted_here() {
    let mut s = workspace(200);
    let today = s.db.timeline.today;
    s.apply(Act::Lists(Do::Filter(
        Filter::default(),
        Some(Soon::Overdue),
    )));
    let pool = s.pool();
    assert!(!pool.is_empty());
    let late = |i: &&Issue| i.due.as_ref().unwrap().day < today && i.st != St::Done;
    assert!(pool.iter().all(late));
    s.apply(Act::Lists(Do::Filter(Filter::default(), Some(Soon::Week))));
    let days: Vec<i32> = s
        .pool()
        .iter()
        .map(|i| i.due.as_ref().unwrap().day)
        .collect();
    let (min, max) = (days.iter().min().unwrap(), days.iter().max().unwrap());
    assert!(max - min < 7 && (*min..=*max).contains(&today), "{days:?}");
}

#[test]
fn a_view_keeps_what_it_can_and_the_button_says_so() {
    let mut s = workspace(50);
    let f = Filter {
        high: true,
        private: true,
        ..Filter::default()
    };
    s.apply(Act::Lists(Do::Filter(f.clone(), Some(Soon::Week))));
    let mut ui = Ui::new(s);
    let tree = ui.0.accessibility_json().to_string();
    assert!(tree.contains("Save view without “Due this week”"));
    ui.run(Act::Lists(Do::Name(None)));
    assert_eq!(ui.s().lists.name.text, "Private, High and urgent");
    ui.settle();
    assert!(ui.has("view-name"));
    ui.0.update(|s, _| s.lists.name = rune::TextEdit::new("Mine"));
    ui.run(Act::Lists(Do::Named));
    let v = &ui.s().db.views[0];
    assert_eq!((v.name.as_str(), &v.filter), ("Mine", &f));
    assert_eq!(ui.s().view, v.id);
    assert!(ui.s().lists.naming.is_none());
    // Only days: nothing a view could hold.
    let days = Do::Filter(Filter::default(), Some(Soon::Week));
    ui.run(Act::Lists(days));
    assert!(!ui.s().can_save_view());
}

#[test]
fn a_view_is_renamed_updated_hidden_and_archived_each_with_a_way_back() {
    let mut s = workspace(20);
    let id = s.db.views[2].id.clone();
    let on = On::View(id.clone());
    let undo = |s: &mut State| s.apply(Act::Undo { sure: false });
    let view = |s: &State| s.saved(&id).cloned();
    let old = view(&s).unwrap();
    s.apply(Act::View(id.clone()));

    s.apply(act(&s, &on, "view.rename").unwrap());
    s.lists.name = rune::TextEdit::new("Hot");
    s.apply(Act::Lists(Do::Named));
    assert_eq!(view(&s).unwrap().name, "Hot");
    assert_eq!(s.toast.as_ref().unwrap().text, "View renamed to “Hot”");
    undo(&mut s);
    assert_eq!(view(&s).unwrap(), old);

    assert!(act(&s, &on, "view.update").is_none(), "nothing to update");
    let more = Filter {
        private: true,
        ..old.filter.clone()
    };
    s.apply(Act::SetFilter(more.clone()));
    assert_eq!(s.view, id, "still this view");
    s.apply(act(&s, &on, "view.update").unwrap());
    assert_eq!(view(&s).unwrap().filter, more);
    undo(&mut s);
    assert_eq!(view(&s).unwrap(), old);

    let name = |s: &State| {
        let rows = actions::rows(s, &on);
        let row = rows.into_iter().find(|r| r.id == "view.private");
        row.unwrap().name
    };
    assert_eq!(name(&s), "Only me");
    s.apply(act(&s, &on, "view.private").unwrap());
    assert!(view(&s).unwrap().private);
    assert_eq!(name(&s), "Everyone");
    undo(&mut s);
    assert!(!view(&s).unwrap().private);
    let mine = |s: &mut State, on: bool| {
        let v = s.db.views.iter_mut().find(|v| v.id == id);
        v.unwrap().mine = on;
    };
    mine(&mut s, false);
    assert!(act(&s, &on, "view.private").is_none(), "not mine to share");
    mine(&mut s, true);

    s.apply(act(&s, &on, "view.archive").unwrap());
    assert!(view(&s).is_none());
    assert_eq!((s.view.as_str(), s.filter.is_empty()), ("All", true));
    undo(&mut s);
    assert_eq!(view(&s).unwrap(), old);
}

/// The smallest window, folded sidebar or not, with an open issue or not. What has no room is behind
/// the "…", and the small windows open from there as they do from their buttons.
#[test]
fn the_bar_of_a_selection_fits_and_hides_nothing() {
    use zack_app::state::props::Kind;
    let all = [
        "bulk-Status",
        "bulk-Who",
        "bulk-Priority",
        "bulk-Project",
        "bulk-issue.labels",
        "bulk-issue.due",
    ];
    for (width, open) in [(1440.0, false), (960.0, false), (960.0, true)] {
        let mut s = workspace(20);
        let ids = s.ordered().into_iter().filter(|i| !i.draft).take(12);
        let ids: Vec<String> = ids.map(|i| i.id.clone()).collect();
        s.sel.extend(ids.iter().cloned());
        s.open = open.then(|| ids[0].clone());
        let mut ui = Ui::new(s);
        ui.0.set_viewport((width, 600.0), 1.0);
        ui.settle();
        let rect = |ui: &Ui, key: &str| {
            let all = ui.0.elements();
            let it = all.iter().find(|e| e.key.as_deref() == Some(key));
            it.unwrap_or_else(|| panic!("no {key} at {width}")).rect
        };
        let [x, _, w, _] = rect(&ui, "capsule");
        let end = width - if open { 480.0 } else { 0.0 };
        assert!(x >= 220.0 && x + w <= end, "{x} {w} at {width}");
        for key in all {
            let [bx, _, bw, _] = rect(&ui, key);
            assert!(bx >= x && bx + bw <= x + w, "{key} sticks out at {width}");
        }
        // The button is what one sees of its place in the bar.
        let shown = ui.0.elements().into_iter().any(|e| {
            e.key.as_deref() == Some("bulk-issue.due") && e.label.as_deref() == Some("Due date")
        });
        assert_eq!(shown, !open, "at {width}");
        let window = |ui: &Ui, kind: Kind| {
            let Some(Overlay::Props(sheet)) = &ui.s().ov else {
                panic!("no window at {width}");
            };
            assert_eq!((&sheet.kind, sheet.ids.len()), (&kind, 12));
            let [_, top, _, _] = rect(ui, "capsule");
            let [sx, sy, sw, sh] = rect(ui, "props-sheet");
            assert!(sy >= 0.0 && sy + sh <= top, "{sy} {sh} over {top}");
            assert!(sx >= 0.0 && sx + sw <= width, "{sx} {sw} at {width}");
        };
        // "More" is always there and has every action, also those without a button.
        let (x, y) = ui.at("bulk-more");
        ui.0.pointer_move(x, y);
        ui.0.pointer_down(x, y);
        ui.0.pointer_up(x, y);
        ui.settle();
        window(&ui, Kind::Menu);
        let Some(Overlay::Props(menu)) = &ui.s().ov else {
            unreachable!();
        };
        let rows = ui.s().choices(menu);
        for id in ["issue.status", "issue.labels", "issue.due"] {
            assert!(rows.iter().any(|c| c.id == id), "no {id} at {width}");
        }
        ui.run(Act::CloseOverlay);
        let last = ui.s().bar().into_iter().next_back().unwrap().2;
        ui.run(last);
        window(&ui, Kind::Due);
    }
}

/// What scrolls or closes under a resting mouse leaves the cursor where the keys have put it.
#[test]
fn only_a_mouse_that_moves_takes_the_cursor() {
    // Issues, as a list and as a board.
    for board in [false, true] {
        let mut ui = Ui::new(plain(9));
        ui.run(Act::Board(board));
        let (x, y) = ui.at("row-Z-5");
        ui.0.pointer_move(x, y);
        ui.settle();
        assert_eq!(ui.s().cur, "Z-5");
        for _ in 0..3 {
            ui.press(Key::Up, false);
        }
        assert_eq!(ui.s().cur, "Z-2");
        ui.press(Key::Text(" ".into()), false);
        assert!(matches!(&ui.s().ov, Some(Overlay::Peek { id }) if id == "Z-2"));
        ui.press(Key::Escape, false);
        assert!(ui.s().ov.is_none());
        assert_eq!(ui.s().cur, "Z-2", "board: {board}");
        ui.0.pointer_move(x + 2.0, y);
        ui.settle();
        assert_eq!(ui.s().cur, "Z-5", "board: {board}");
    }

    // A list that scrolls below the mouse, by key and by wheel.
    let mut ui = Ui::new(plain(200));
    let (x, y) = ui.at("row-Z-5");
    ui.0.pointer_move(x, y);
    ui.settle();
    for _ in 0..60 {
        ui.press(Key::Down, false);
    }
    assert_eq!(ui.s().cur, "Z-65");
    ui.0.wheel(x, y, -72.0);
    ui.settle();
    assert_eq!(ui.s().cur, "Z-65");

    // Cmd K opens below the mouse with its first row, and the arrows count from there.
    let sel = |ui: &Ui| match ui.s().ov {
        Some(Overlay::Palette { sel }) => sel,
        _ => panic!("no palette"),
    };
    let mut ui = Ui::new(plain(9));
    ui.run(Act::OpenPalette);
    let (x, y) = ui.at("pal-4");
    ui.run(Act::CloseOverlay);
    ui.0.pointer_move(x, y);
    ui.settle();
    ui.run(Act::OpenPalette);
    assert_eq!(sel(&ui), 0);
    ui.press(Key::Down, false);
    assert_eq!(sel(&ui), 1);
    ui.0.pointer_move(x + 2.0, y);
    ui.settle();
    assert_eq!(sel(&ui), 4);
}

#[test]
fn contacts_keep_their_cursor_under_a_resting_mouse_too() {
    let mut ui = Ui::new(State::mock());
    ui.run(Act::OpenProject("checkout".into()));
    if !ui.has("contact-sofia") {
        ui.run(Act::Contact(ContactAct::Tab(true)));
    }
    let order = ui.s().contact_order();
    assert!(order.len() > 2);
    let (x, y) = ui.at(&format!("contact-{}", order[2]));
    ui.0.pointer_move(x, y);
    ui.settle();
    assert_eq!(ui.s().contacts.cur, order[2]);
    ui.press(Key::Up, false);
    ui.press(Key::Up, false);
    assert_eq!(ui.s().contacts.cur, order[0]);
    ui.run(Act::OpenPalette);
    ui.run(Act::CloseOverlay);
    assert_eq!(ui.s().contacts.cur, order[0]);
    ui.0.pointer_move(x + 2.0, y);
    ui.settle();
    assert_eq!(ui.s().contacts.cur, order[2]);
}

#[test]
fn every_checkbox_says_which_issue_it_picks() {
    let mut ui = Ui::new(State::mock());
    ui.run(Act::Go(Screen::Issues));
    let all = ui.0.elements();
    let names = all.iter().filter(|e| e.role == "checkbox");
    let mut names: Vec<String> = names.filter_map(|e| e.label.clone()).collect();
    let all = names.len();
    names.sort_unstable();
    names.dedup();
    assert!(all > 5 && names.len() == all, "{names:?}");
}

/// More views than fit: the open one is in sight, whichever way it was opened.
#[test]
fn the_tab_of_the_open_view_is_in_sight() {
    let mut s = workspace(5);
    for n in 0..12 {
        let mut v = s.db.views[0].clone();
        v.id = format!("more-{n}");
        v.name = format!("Everything the payments team still has to finish {n}");
        s.db.views.push(v);
    }
    let mut ui = Ui::new(s);
    let seen = |ui: &Ui, id: &str| {
        let all = ui.0.elements();
        let rect = |key: &str| {
            let it = all.iter().find(|e| e.key.as_deref() == Some(key));
            it.unwrap_or_else(|| panic!("no {key}")).rect
        };
        let (tab, bar, filter) = (rect(&format!("view-{id}")), rect("views"), rect("filter"));
        assert!(
            bar[0] + bar[2] <= filter[0],
            "{bar:?} runs under {filter:?}"
        );
        tab[0] >= bar[0] - 0.5 && tab[0] + tab[2] <= bar[0] + bar[2] + 0.5
    };
    assert!(seen(&ui, "All") && !seen(&ui, "more-11"));
    ui.run(Act::View("more-11".into()));
    assert!(seen(&ui, "more-11") && !seen(&ui, "All"));
    ui.run(Act::View("All".into()));
    assert!(seen(&ui, "All"));
}

#[test]
fn escape_leaves_the_name_as_it_was() {
    let mut s = workspace(5);
    let id = s.db.views[0].id.clone();
    s.apply(Act::View(id.clone()));
    let mut ui = Ui::new(s);
    let rename = act(ui.s(), &On::View(id.clone()), "view.rename").unwrap();
    ui.0.update(|s, tx| s.run(rename, tx));
    ui.settle();
    assert!(ui.has("view-name"));
    ui.press(Key::Text("x".into()), false);
    ui.press(Key::Escape, false);
    assert!(ui.s().lists.naming.is_none() && !ui.has("view-name"));
    assert_eq!(ui.s().saved(&id).unwrap().name, "Agent drafts");
}

#[test]
fn the_filter_menu_offers_what_can_match() {
    let mut s = plain(2);
    s.apply(Act::FilterMenu);
    let texts = |s: &State| match &s.ov {
        Some(Overlay::Menu(m)) => m.items.iter().map(|i| i.text.clone()).collect(),
        _ => Vec::<String>::new(),
    };
    let few = texts(&s);
    assert_eq!(few[..2], ["Group by", "Sort by"]);
    assert!(!few.iter().any(|t| t == "Overdue" || t == "Private"));
    s.db.issue_mut("Z-1").unwrap().private = true;
    s.db.derive();
    s.apply(Act::FilterMenu);
    assert!(texts(&s).iter().any(|t| t == "Private"));
}
