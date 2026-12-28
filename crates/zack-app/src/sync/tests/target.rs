//! A menu changes only what it stands at, and a key only reaches what the last frame drew. The same
//! window as for the questions: real keys, news at the worst moment, every write that leaves the app.
use super::shown::Desk;
use super::*;
use crate::model::{Filter, Note, Remote, Side, Stage};
use crate::state::{Overlay, Prop, Screen};
use rune::{Key, Mods, PhysicalInput, PhysicalKeyCode, TextEdit};

const LOST: &str = "no longer here";
const OTHER: &str = "just changed";
const UNDRAWN: &str = "not in sight yet";
const UNSEEN: &str = "out of sight";

impl Desk {
    /// All Issues with 80 more to do than fit, and the contacts of a project.
    fn issues(board: bool) -> Self {
        let mut d = Self::new("i1");
        d.sync(|db| {
            for n in 0..80 {
                let mut i = Issue::new(
                    &format!("Z-{}", 200 + n),
                    &format!("More work {n}"),
                    Stored::Todo,
                );
                i.project = "checkout".into();
                db.issues.push(i);
            }
            let first = db.contacts[0].clone();
            for n in 0..80 {
                let mut c = first.clone();
                (c.id, c.name) = (format!("c{n}"), format!("Person {n:02}"));
                (c.stage, c.project) = (Stage::Lead, "checkout".into());
                db.contacts.push(c);
            }
            let known = |id: &str| {
                Some(Remote {
                    id: id.into(),
                    rev: "1".into(),
                })
            };
            db.issues.iter_mut().for_each(|i| i.remote = known(&i.id));
            db.contacts.iter_mut().for_each(|c| c.remote = known(&c.id));
        });
        d.act(Act::Go(Screen::Issues));
        d.act(Act::Board(board));
        d.wait(0.5);
        d.sent();
        d
    }
    fn act(&mut self, a: Act) {
        self.ui.update(|s, tx| {
            s.pointer = false;
            tx.instant();
            s.run(a, tx);
        });
        self.next(1.0 / 60.0);
    }
    /// The cursor goes there, as with the arrow keys.
    fn at(&mut self, id: &str) {
        let id = id.to_string();
        self.ui.update(|s, tx| {
            tx.instant();
            let kind = if s.on_contacts() { "contact" } else { "row" };
            tx.scroll_into_view(format!("{kind}-{id}"));
            if s.on_contacts() {
                s.contacts.cur = id;
            } else {
                s.go_to(id);
            }
        });
        self.wait(0.0);
    }
    fn pane(&mut self, key: &str, y: f32) {
        let key = key.to_string();
        self.ui.update(|_, tx| {
            tx.instant();
            tx.scroll_to_y(key, y);
        });
        self.wait(0.0);
    }
    fn title(&self) -> &str {
        match &self.ui.state.ov {
            Some(Overlay::Menu(m)) => &m.title,
            _ => "",
        }
    }
    /// What was written, and to what.
    fn writes(&mut self) -> Vec<(String, String)> {
        let id = |v: Value| v["id"].as_str().unwrap_or_default().to_string();
        self.sent().into_iter().map(|(o, v)| (o, id(v))).collect()
    }
    fn wrote(&mut self, op: &str, ids: &[&str]) {
        let want: Vec<_> = ids.iter().map(|i| (op.into(), i.to_string())).collect();
        assert_eq!(self.writes(), want);
    }
    /// What a screen reader hears of a row.
    fn heard(&self, id: &str) -> String {
        let issue = self.ui.state.db.issue(id).unwrap();
        let name = format!("{id} {}, {}", issue.title, issue.st.name());
        let all = self.ui.accessibility_json().to_string();
        let at = all.find(&name).unwrap_or_else(|| panic!("no {name}"));
        let from = all[..at].rfind('{').unwrap();
        let to = at + all[at..].find('}').unwrap();
        all[from..to].to_string()
    }
    fn selected(&self) -> Vec<&str> {
        self.ui.state.sel.iter().map(String::as_str).collect()
    }
}
fn issue<'a>(db: &'a mut Db, id: &str) -> &'a mut Issue {
    db.issue_mut(id).unwrap()
}

#[test]
fn a_menu_changes_what_is_marked_and_stands_there() {
    for board in [true, false] {
        let mut d = Desk::issues(board);
        d.at("Z-200");
        d.keys("x");
        for _ in 0..5 {
            d.key(Key::Down);
        }
        assert_eq!(d.ui.state.cur, "Z-205");
        let (marked, other) = (d.heard("Z-200"), d.heard("Z-205"));
        assert!(marked.contains("\"selected\""), "{marked}");
        assert!(other.contains("\"unselected\""), "{other}");
        d.keys("p");
        assert_eq!(d.title(), "Priority, Z-200");
        let menu = d.ui.find("menu").unwrap();
        let bar = d.ui.find("capsule").unwrap();
        assert!(
            (menu.0 - bar.0).abs() < 300.0 && menu.1 > 400.0,
            "{menu:?} {bar:?}"
        );
        d.keys("1");
        d.wrote("issue.update", &["Z-200"]);
        assert!(d.selected().is_empty());

        // Two of them, and the title says so.
        d.keys("x");
        d.key(Key::Down);
        d.keys("xp");
        assert_eq!(d.title(), "Priority, 2 issues");
        d.enter();
        d.wrote("issue.update", &["Z-205", "Z-206"]);

        // Nothing is marked: the row under the cursor.
        d.keys("s");
        assert_eq!(d.title(), "Status, Z-206");
        d.keys("3");
        d.wrote("issue.transition", &["Z-206"]);
    }
}

#[test]
fn a_menu_goes_with_its_target() {
    let gone = |d: &mut Db| d.issues.retain(|i| i.id != "Z-200");
    let moved = |d: &mut Db| {
        let i = issue(d, "Z-200");
        (i.stored, i.st) = (Stored::Backlog, St::Backlog);
    };
    let done = |d: &mut Db| {
        let i = issue(d, "Z-200");
        (i.stored, i.st) = (Stored::Done, St::Done);
    };
    let ranked = |d: &mut Db| issue(d, "Z-200").prio = 4;
    let given = |d: &mut Db| issue(d, "Z-200").who = "jonas".into();
    type Case = (&'static str, fn(&mut Db), &'static str);
    let cases: [Case; 7] = [
        ("s", gone, LOST),
        ("s", moved, OTHER),
        ("p", ranked, OTHER),
        ("a", given, OTHER),
        // Done is folded, so nobody can see it any more.
        ("p", done, LOST),
        ("a", done, LOST),
        ("p", gone, LOST),
    ];
    for board in [true, false] {
        for (n, (menu, news, why)) in cases.into_iter().enumerate() {
            for key in [Key::Text("2".into()), Key::Enter] {
                let what = format!("case {n}, board {board}, {key:?}");
                let mut d = Desk::issues(board);
                d.at("Z-200");
                d.keys(menu);
                assert!(d.title().ends_with("Z-200"), "{what}");
                // The key is on its way when the news arrive.
                d.down(key.clone());
                d.sync(news);
                d.next(1.0 / 60.0);
                assert_eq!(d.writes(), [], "{what}");
                assert_eq!(d.title(), "", "{what}");
                assert!(d.toast().contains(why), "{what}: {}", d.toast());
                assert!(
                    d.ui.state.open.is_none() && d.ui.state.ov.is_none(),
                    "{what}"
                );
            }
        }
    }

    // The next key was meant for the menu, the one after that is for the list.
    let mut d = Desk::issues(false);
    d.at("Z-200");
    d.keys("s");
    d.sync(moved);
    d.wait(0.0);
    d.enter();
    assert!(d.ui.state.open.is_none());
    d.at("Z-201");
    d.enter();
    assert_eq!(d.ui.state.open.as_deref(), Some("Z-201"));

    // One of several is enough.
    let mut d = Desk::issues(true);
    d.at("Z-200");
    d.keys("x");
    d.key(Key::Down);
    d.keys("xs");
    d.down(Key::Text("2".into()));
    d.sync(gone);
    d.next(1.0 / 60.0);
    assert_eq!(d.writes(), []);
    assert_eq!(d.selected(), ["Z-201"]);

    // News about anything else leave it open.
    let mut d = Desk::issues(false);
    d.at("Z-200");
    d.keys("p");
    d.sync(|db| {
        issue(db, "Z-200").title = "Renamed".into();
        issue(db, "Z-201").prio = 4;
    });
    d.wait(0.0);
    d.keys("1");
    d.wrote("issue.update", &["Z-200"]);
}

#[test]
fn a_menu_nobody_can_see_takes_no_key() {
    // Both keys in one frame: the menu was never drawn.
    let mut d = Desk::issues(false);
    d.at("Z-200");
    d.down(Key::Text("s".into()));
    d.down(Key::Text("4".into()));
    d.next(1.0 / 60.0);
    assert_eq!(d.writes(), []);
    d.keys("4");
    d.wrote("issue.transition", &["Z-200"]);

    // Its row is scrolled away. The digit only brings it back.
    for board in [false, true] {
        let mut d = Desk::issues(board);
        let pane = if board { "cards-Todo" } else { "issues" };
        d.at("Z-200");
        d.keys("p");
        d.pane(pane, 5000.0);
        d.keys("1");
        assert_eq!(d.writes(), [], "board {board}");
        assert!(d.toast().contains(UNDRAWN), "{}", d.toast());
        d.wait(0.0);
        d.keys("1");
        d.wrote("issue.update", &["Z-200"]);
    }

    // S on a row that is out of sight brings it into view, then the menu takes a key.
    let mut d = Desk::issues(false);
    d.at("Z-200");
    d.pane("issues", 5000.0);
    d.keys("p");
    d.wait(0.0);
    d.keys("1");
    d.wrote("issue.update", &["Z-200"]);
}

#[test]
fn contacts_follow_the_same_rule() {
    for board in [false, true] {
        let open = || {
            let mut d = Desk::issues(false);
            d.act(Act::OpenProject("checkout".into()));
            d.act(Act::Contact(ContactAct::Tab(true)));
            d.act(Act::Contact(ContactAct::Board(board)));
            d.wait(0.5);
            d.sent();
            d.at("c3");
            d
        };
        // News push it far down while its menu is open. Both stay in sight.
        let mut d = open();
        d.keys("s");
        assert_eq!(d.title(), "Stage, Person 03");
        d.sync(|db| {
            let first = db.contact("c3").unwrap().clone();
            for n in 0..60 {
                let mut c = first.clone();
                (c.id, c.name) = (format!("a{n}"), format!("Another {n:02}"));
                db.contacts.insert(0, c);
            }
        });
        d.wait(0.0);
        assert!(d.ui.find("contact-c3").is_some(), "board {board}");
        d.keys("3");
        d.wrote("contact.save", &["c3"]);

        for (menu, news) in [
            (
                "s",
                (|c: &mut Contact| c.stage = Stage::Won) as fn(&mut Contact),
            ),
            ("a", |c| c.owner = "nobody".into()),
            ("s", |c| c.stage = Stage::Lost),
        ] {
            let mut d = open();
            d.keys(menu);
            assert!(!d.title().is_empty());
            d.down(Key::Text("2".into()));
            d.sync(|db| news(db.contact_mut("c3").unwrap()));
            d.next(1.0 / 60.0);
            assert_eq!(d.writes(), []);
            assert_eq!(d.title(), "");
        }

        // Enter on a contact nobody can see only shows it. Not on the board: there this scroll stops
        // debug builds of Rune fe9b5cf with "clean span own mismatch". Release builds go on.
        if board {
            continue;
        }
        let mut d = open();
        d.pane("contacts", 600.0);
        d.enter();
        assert!(d.ui.state.contacts.open.is_none());
        assert!(d.toast().contains(UNSEEN));
        d.wait(0.0);
        d.enter();
        assert_eq!(d.ui.state.contacts.open.as_deref(), Some("c3"));
    }
}

#[test]
fn a_key_acts_only_on_a_row_in_view() {
    for board in [false, true] {
        let pane = if board { "cards-Todo" } else { "issues" };
        for key in [Key::Enter, Key::Text(" ".into()), Key::Text("x".into())] {
            let mut d = Desk::issues(board);
            d.at("Z-200");
            d.pane(pane, 5000.0);
            let idle = |d: &Desk| {
                let s = &d.ui.state;
                s.open.is_none() && s.ov.is_none() && s.sel.is_empty()
            };
            d.key(key.clone());
            assert!(idle(&d), "{key:?}");
            assert!(d.toast().contains(UNSEEN), "{}", d.toast());
            d.wait(0.0);
            d.key(key.clone());
            assert!(!idle(&d), "{key:?}");
        }
    }

    // A new filter starts at the top, and the cursor with it.
    let mut d = Desk::issues(false);
    d.at("Z-279");
    d.keys("f14");
    d.wait(0.0);
    let cur = d.ui.state.cur.clone();
    d.enter();
    let open = d.ui.state.open.clone();
    assert_eq!(open.as_deref(), Some(cur.as_str()), "{}", d.toast());
}

#[test]
fn nothing_stays_marked_that_nobody_sees() {
    let marked = |board| {
        let mut d = Desk::issues(board);
        d.at("Z-200");
        d.keys("x");
        assert_eq!(d.selected(), ["Z-200"]);
        d
    };
    let high = Filter {
        high: true,
        ..Default::default()
    };
    for act in [
        Act::Fold(St::Todo),
        Act::SetFilter(high),
        Act::Go(Screen::My),
        Act::Go(Screen::Inbox),
        Act::OpenPage("payments".into()),
        Act::OpenProject("importer".into()),
    ] {
        let mut d = marked(false);
        d.act(act.clone());
        let s = &d.ui.state;
        assert!(s.sel.is_empty(), "{act:?}");
        assert!(!s.is_list() || s.cur != "Z-200", "{act:?}");
    }
    // The board shows the same column, so it stays.
    let mut d = marked(false);
    d.act(Act::Board(true));
    assert_eq!(d.selected(), ["Z-200"]);
    // Another view that shows the row keeps its mark, and so does an edit of another issue.
    for view in ["Active", "All"] {
        d.act(Act::View(view.into()));
        assert_eq!(d.selected(), ["Z-200"], "{view}");
    }
    d.act(Act::Open("Z-203".into()));
    d.sent();
    d.keys("p1");
    d.wrote("issue.update", &["Z-203"]);
    d.act(Act::Close);
    assert_eq!(d.selected(), ["Z-200"]);
    // Somebody else finishes it.
    d.sync(|db| {
        let i = issue(db, "Z-200");
        (i.stored, i.st) = (Stored::Done, St::Done);
    });
    assert!(d.selected().is_empty());

    // The cursor stays at its place, and the next menu is for a row that is there.
    let mut d = Desk::issues(false);
    d.at("Z-205");
    d.sync(|db| db.issues.retain(|i| i.id != "Z-205"));
    assert_eq!(d.ui.state.cur, "Z-206");

    // On the page of a project the selection has its bar too.
    let mut d = Desk::issues(false);
    d.act(Act::OpenProject("checkout".into()));
    d.act(Act::Side(Side::Product));
    d.at("Z-200");
    d.keys("xp");
    d.wait(0.0);
    d.keys("1");
    d.wrote("issue.update", &["Z-200"]);
}

#[test]
fn a_menu_in_the_inspector_is_for_the_issue_it_shows() {
    let mut d = Desk::issues(false);
    d.at("Z-200");
    d.keys("x");
    d.key(Key::Down);
    d.enter();
    assert_eq!(d.ui.state.open.as_deref(), Some("Z-201"));
    d.wait(0.5);
    d.click("prop-Priority");
    assert_eq!(d.title(), "Priority, Z-201");
    d.wait(0.5);
    d.keys("1");
    d.wrote("issue.update", &["Z-201"]);
}

/// A contact is open, or an issue on the board, and a dialog about the contact closes by itself. With
/// `note`, somebody was writing a note there, or had selected the title of the issue.
fn dialog_closed(board: bool, note: bool) -> Desk {
    let frame = |s: &str| {
        let row = Row {
            kind: "contact".into(),
            id: "c3".into(),
            rev: "2".into(),
            data: json!({"stage": s}),
        };
        Frame {
            confirmed: true,
            rows: HashMap::from([("c3".to_string(), Arc::new(row))]),
            restores: None,
        }
    };
    let mut d = Desk::issues(board);
    if board {
        d.act(Act::Open("Z-203".into()));
    } else {
        d.act(Act::OpenProject("checkout".into()));
        d.act(Act::Contact(ContactAct::Tab(true)));
        d.at("c3");
        d.act(Act::Contact(ContactAct::Open("c3".into())));
    }
    d.rest();
    if note && board {
        d.click("issue-title");
        d.key(Key::Command('a'));
    } else if note {
        d.click("contact-note");
        d.keys("be");
    }
    let write = Pending {
        key: "one".into(),
        op: "contact.save".into(),
        input: json!({"id": "c3", "stage": "offer"}),
        base_rev: "1".into(),
    };
    let refused = News::Rejected {
        write,
        before: Some(json!({"stage": "lead"})),
        stale: true,
        restored: false,
        text: "Somebody was faster".into(),
    };
    let news = |d: &mut Desk, stage: &str| {
        let db = News::Db(Box::new(d.ui.state.db.clone()));
        d.tell_at(db, frame(stage));
        d.ui.update(|s, tx| {
            s.poll(tx.clock(), tx);
        });
        d.rest();
    };
    d.tell_at(refused, Frame::default());
    news(&mut d, "won");
    assert!(matches!(d.ui.state.ov, Some(Overlay::Conflict(_))));
    // Somebody sets the same stage while the dialog is open.
    news(&mut d, "offer");
    assert!(d.ui.state.ov.is_none());
    assert!(d.toast().contains("Dialog closed"), "“{}”", d.toast());
    d.sent();
    d
}
#[test]
fn a_dialog_that_closes_by_itself_takes_its_key_along() {
    // All four arrows alike: on a board, left and right go somewhere too.
    for (board, key) in [
        (false, Key::Enter),
        (false, Key::Down),
        (true, Key::Escape),
        (true, Key::Up),
        (true, Key::Left),
        (true, Key::Right),
    ] {
        let mut d = dialog_closed(board, false);
        let what = format!("board {board}, {key:?}");
        let open = |d: &Desk| (d.ui.state.open.clone(), d.ui.state.contacts.open.clone());
        let before = open(&d);
        d.key(key);
        assert_eq!(open(&d), before, "{what}");
        assert_eq!(d.writes(), [], "{what}");
        // The next one counts.
        d.key(if board { Key::Right } else { Key::Down });
        assert_ne!(open(&d), before, "{what}");
        d.key(Key::Escape);
        assert_eq!(open(&d), (None, None), "{what}");
    }
}
#[test]
fn a_dialog_that_closes_by_itself_loses_nothing_that_is_typed() {
    // Whoever was writing goes on, or clicks into the field first. The first key may be any.
    for (writing, text) in [
        (true, "st 1"),
        (true, "1st"),
        (false, "1st"),
        (false, "st 1"),
    ] {
        let mut d = dialog_closed(false, writing);
        if !writing {
            d.click("contact-note");
        }
        d.keys(text);
        let all = format!("{}{text}", if writing { "be" } else { "" });
        assert_eq!(d.ui.state.contacts.note.text, all);
        d.enter();
        let sent = d.sent();
        assert_eq!(sent.len(), 1, "{all}: {sent:?}");
        assert!(sent[0].1.to_string().contains(&all), "{sent:?}");
        assert!(d.ui.state.ov.is_none(), "{all}");
    }
    // Enter may be the very next key.
    let mut d = dialog_closed(false, true);
    d.enter();
    let sent = d.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
}
#[test]
fn a_key_still_held_is_not_the_one_that_was_meant() {
    let mut d = Desk::new("i3");
    d.keys("h");
    assert!(matches!(d.ui.state.ov, Some(Overlay::Menu(_))));
    d.sync(|d| d.inbox[0].cx = "For production.".into());
    assert!(d.ui.state.ov.is_none());
    d.wait(0.5);
    let two = || Key::Text("2".into());
    for _ in 0..10 {
        d.held(PhysicalKeyCode::Digit2, two(), true);
    }
    d.held(PhysicalKeyCode::Digit2, two(), false);
    assert_eq!(d.sent(), []);
    d.held(PhysicalKeyCode::Digit2, two(), false);
    d.answered("i3");
}

#[test]
fn a_text_selected_before_a_dialog_is_still_replaced_after_it() {
    let mut d = dialog_closed(true, true);
    d.keys("p3");
    assert_eq!(d.ui.state.title_edit.text, "p3");
    assert_eq!(d.writes(), []);
}

type Field = (&'static str, fn(&mut Desk), fn(&mut Db), fn(&State) -> &str);
/// Every field that shows a saved text: its key, how to get there, somebody else changing that very
/// text, and what the field says.
fn saved_texts() -> [Field; 8] {
    fn contact(d: &mut Desk) {
        d.act(Act::OpenProject("checkout".into()));
        d.act(Act::Contact(ContactAct::Tab(true)));
        d.act(Act::Contact(ContactAct::Open("c3".into())));
    }
    fn wiki(d: &mut Desk) {
        d.act(Act::OpenPage("payments".into()));
    }
    let on_wiki = |d: &mut Desk| {
        wiki(d);
        d.act(Act::Open("Z-203".into()));
    };
    [
        (
            "issue-title",
            |d| d.act(Act::Open("Z-203".into())),
            |db| issue(db, "Z-203").title = "Renamed".into(),
            |s| &s.title_edit.text,
        ),
        (
            "issue-desc",
            |d| d.act(Act::Open("Z-203".into())),
            |db| issue(db, "Z-203").desc = "Said anew".into(),
            |s| &s.desc_edit.text,
        ),
        (
            "issue-title",
            on_wiki,
            |db| issue(db, "Z-203").title = "Renamed".into(),
            |s| &s.title_edit.text,
        ),
        (
            "issue-desc",
            on_wiki,
            |db| issue(db, "Z-203").desc = "Said anew".into(),
            |s| &s.desc_edit.text,
        ),
        (
            "contact-name",
            contact,
            |db| db.contact_mut("c3").unwrap().name = "Renamed".into(),
            |s| &s.contacts.name.text,
        ),
        (
            "contact-email",
            contact,
            |db| db.contact_mut("c3").unwrap().email = "new@example.com".into(),
            |s| &s.contacts.email.text,
        ),
        (
            "wiki-title",
            wiki,
            |db| db.page_mut("payments").unwrap().name = "Renamed".into(),
            |s| &s.wiki.title.text,
        ),
        (
            "first block",
            wiki,
            |db| {
                let page = db.page_mut("payments").unwrap();
                page.md = page
                    .md
                    .replacen("Shops take cards", "Everybody takes cards", 1);
            },
            |s| &s.wiki.ed.doc.blocks[0].text,
        ),
    ]
}
/// A colleague renames some other issue.
fn elsewhere(db: &mut Db) {
    issue(db, "Z-204").title = "Something else".into();
}
#[test]
fn news_leave_the_caret_in_its_field() {
    for (n, (key, open, this, text)) in saved_texts().into_iter().enumerate() {
        for (news, what) in [
            (elsewhere as fn(&mut Db), "another issue"),
            (this, "this very text"),
        ] {
            let what = format!("{n}, {key}, news about {what}");
            let mut d = Desk::issues(false);
            d.sync(|db| issue(db, "Z-203").desc = "What it is about".into());
            open(&mut d);
            d.rest();
            into(&mut d, key);
            d.key(Key::Command('a'));
            d.sent();
            d.sync(news);
            // One key before the next frame, one after it.
            d.keys("p");
            d.rest();
            d.keys("3");
            assert_eq!(text(&d.ui.state), "p3", "{what}");
            assert_eq!(d.writes(), [], "{what}");
            assert!(d.ui.state.ov.is_none(), "{what}");
            // News while something is typed leave it alone as well.
            d.sync(elsewhere);
            d.rest();
            d.keys("!");
            assert_eq!(text(&d.ui.state), "p3!", "{what}");
            // A page is saved by its own timer.
            if n < 6 {
                d.key(Key::Escape);
                assert_eq!(d.writes().len(), 1, "{what}");
            }
        }
    }
}
/// Blocks have numbers for names.
fn into(d: &mut Desk, key: &str) {
    let block = format!("text-{}", d.ui.state.wiki.ed.doc.blocks[0].id);
    d.click(if key == "first block" { &block } else { key });
}
#[test]
fn a_caret_in_a_block_moves_with_the_block() {
    let mut d = Desk::issues(false);
    d.act(Act::OpenPage("payments".into()));
    d.rest();
    into(&mut d, "first block");
    d.key(Key::End);
    d.sync(|db| {
        let page = db.page_mut("payments").unwrap();
        page.md.insert_str(0, "Read this first.\n\n");
    });
    d.keys("p");
    d.rest();
    d.keys("3");
    let blocks = &d.ui.state.wiki.ed.doc.blocks;
    assert_eq!(blocks[0].text, "Read this first.");
    let text = &blocks[1].text;
    assert!(text.starts_with("Shops take"), "{text}");
    // End goes to the end of the line on screen, and both letters stand there together.
    assert!(text.contains("p3"), "{text}");
    assert_eq!(d.writes(), []);
}
#[test]
fn what_is_typed_into_a_field_that_went_away_is_no_command() {
    type News = fn(&mut Db);
    let gone: [(usize, News); 4] = [
        (0, |db| db.issues.retain(|i| i.id != "Z-203")),
        (4, |db| db.contacts.retain(|c| c.id != "c3")),
        (6, |db| db.pages.retain(|p| p.id != "payments")),
        (7, |db| {
            let page = db.page_mut("payments").unwrap();
            page.md = page.md.split_once("\n\n").unwrap().1.into();
        }),
    ];
    for (n, news) in gone {
        let (key, open, ..) = saved_texts()[n];
        let mut d = Desk::issues(false);
        open(&mut d);
        d.rest();
        into(&mut d, key);
        d.sent();
        d.sync(news);
        d.rest();
        d.keys("p3cx 1");
        d.enter();
        assert_eq!(d.writes(), [], "{key}");
        assert!(d.ui.state.ov.is_none(), "{key}");
        assert!(d.ui.state.open.is_none(), "{key}");
        assert!(d.toast().contains("Press Esc"), "{key}: {}", d.toast());
        d.key(Key::Escape);
        d.keys("c");
        assert!(matches!(d.ui.state.ov, Some(Overlay::NewIssue)), "{key}");
    }
    // The line for the next step goes when somebody else writes one.
    let (_, open, ..) = saved_texts()[4];
    let mut d = Desk::issues(false);
    d.sync(|db| db.contact_mut("c3").unwrap().next.clear());
    open(&mut d);
    d.rest();
    d.click("contact-step");
    d.sent();
    d.sync(|db| db.contact_mut("c3").unwrap().next = "Z-203".into());
    d.rest();
    d.keys("s3");
    assert_eq!(d.writes(), []);
    assert!(d.ui.state.ov.is_none());
}

/// The pointer passes over the left part of a row, which nothing covers.
fn passes_over(d: &mut Desk, key: &str) {
    let all = d.ui.elements();
    let row = all.iter().find(|e| e.key.as_deref() == Some(key));
    let [x, y, _, h] = row.unwrap_or_else(|| panic!("no {key}")).rect;
    for (x, y) in [(1.0, 1.0), (x + 70.0, y + h / 2.0)] {
        d.ui.pointer_move(x, y);
        d.next(1.0 / 60.0);
    }
}
#[test]
fn a_key_is_for_what_is_open_and_not_for_what_the_pointer_passes() {
    for board in [false, true] {
        let mut d = Desk::issues(false);
        d.act(Act::OpenProject("checkout".into()));
        d.act(Act::Contact(ContactAct::Tab(true)));
        d.act(Act::Contact(ContactAct::Board(board)));
        d.at("c3");
        d.act(Act::Contact(ContactAct::Open("c3".into())));
        d.wait(0.5);
        d.sent();
        for (keys, title) in [("s", "Stage, Person 03"), ("a", "Owner, Person 03")] {
            passes_over(&mut d, "contact-c5");
            assert_eq!(d.ui.state.contacts.cur, "c5");
            d.keys(keys);
            assert_eq!(d.title(), title, "board {board}");
            d.key(Key::Escape);
        }
        d.keys("s3");
        d.wrote("contact.save", &["c3"]);
        d.act(Act::Contact(ContactAct::Open("c6".into())));
        passes_over(&mut d, "contact-c9");
        d.key(Key::Down);
        assert_eq!(d.ui.state.contacts.open.as_deref(), Some("c7"));

        let mut d = Desk::issues(board);
        d.at("Z-205");
        d.act(Act::Open("Z-203".into()));
        d.wait(0.5);
        d.sent();
        for (keys, title) in [
            ("s", "Status, Z-203"),
            ("p", "Priority, Z-203"),
            ("a", "Assign to, Z-203"),
        ] {
            passes_over(&mut d, "row-Z-205");
            assert_eq!(d.ui.state.cur, "Z-205", "board {board}");
            d.keys(keys);
            assert_eq!(d.title(), title, "board {board}");
            d.key(Key::Escape);
        }
        d.keys("p1");
        d.wrote("issue.update", &["Z-203"]);
        passes_over(&mut d, "row-Z-205");
        d.key(Key::Down);
        assert_eq!(d.ui.state.open.as_deref(), Some("Z-204"));
    }
    // An issue opened from the search lies over any other screen.
    for (screen, row) in [
        (Screen::Wiki, "page-payments"),
        (Screen::Projects, "project-checkout"),
        (Screen::Inbox, "item-i2"),
    ] {
        let mut d = Desk::issues(false);
        d.act(Act::Go(screen));
        d.act(Act::Open("Z-203".into()));
        d.wait(0.5);
        d.sent();
        passes_over(&mut d, row);
        d.keys("p1");
        d.wrote("issue.update", &["Z-203"]);
    }
}

/// Shift is held while the pointer presses a row.
fn shift_click(d: &mut Desk, key: &str) {
    let all = d.ui.elements();
    let row = all.iter().find(|e| e.key.as_deref() == Some(key));
    let [x, y, _, h] = row.unwrap_or_else(|| panic!("no {key}")).rect;
    let shift = |shift| {
        PhysicalInput::Modifiers(Mods {
            shift,
            ..Mods::default()
        })
    };
    d.ui.physical_input(shift(true));
    d.click_at(x + 70.0, y + h / 2.0);
    d.ui.physical_input(shift(false));
}
/// What is marked is what a change is written to.
#[track_caller]
fn changes_exactly(d: &mut Desk, ids: &[&str], why: &str) {
    assert_eq!(d.selected(), ids, "{why}");
    // While an issue is open its menus are for that one alone.
    if d.ui.state.open.is_some() {
        d.key(Key::Escape);
    }
    d.sent();
    d.keys("p1");
    let mut wrote = d.writes();
    wrote.sort();
    let want = ids.iter().map(|i| ("issue.update".into(), i.to_string()));
    assert_eq!(wrote, want.collect::<Vec<_>>(), "{why}");
}
#[test]
fn a_range_starts_at_what_is_open_and_not_where_the_pointer_is() {
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    let text = |c: &str| Key::Text(c.into());
    let (down, up) = (["Z-203", "Z-204"], ["Z-202", "Z-203"]);
    for (board, keys) in [
        (false, [(Key::Down, down), (text("K"), up)]),
        (true, [(text("J"), down), (Key::Up, up)]),
    ] {
        for (key, ids) in keys {
            let why = format!("board {board}, {key:?}");
            let mut d = Desk::issues(board);
            d.at("Z-205");
            d.act(Act::Open("Z-203".into()));
            d.rest();
            passes_over(&mut d, "row-Z-205");
            assert_eq!(d.ui.state.cur, "Z-205", "{why}");
            d.press(key, shift);
            d.next(1.0 / 60.0);
            changes_exactly(&mut d, &ids, &why);
        }
        // With the mouse alone. On its way to the last row the pointer passes the others.
        let why = format!("board {board}, mouse");
        for open in [true, false] {
            let mut d = Desk::issues(board);
            d.at("Z-205");
            d.act(match open {
                true => Act::Open("Z-202".into()),
                false => Act::Pick("Z-202".into()),
            });
            d.rest();
            for row in ["row-Z-203", "row-Z-204"] {
                passes_over(&mut d, row);
            }
            shift_click(&mut d, "row-Z-204");
            changes_exactly(&mut d, &["Z-202", "Z-203", "Z-204"], &why);
        }
    }
}

#[test]
fn menus_without_a_row_keep_working() {
    // From the dialog for a new issue and back.
    let mut d = Desk::issues(false);
    d.act(Act::New(String::new()));
    d.wait(0.5);
    d.click(&format!("new-{:?}", Prop::Priority));
    d.wait(0.5);
    d.keys("1");
    assert_eq!(d.ui.state.draft.prio, 4, "{}", d.toast());
    assert!(matches!(d.ui.state.ov, Some(Overlay::NewIssue)));
}

#[test]
fn a_result_is_meant_by_name_not_by_place() {
    let ask = |typed: &str| {
        let mut d = Desk::issues(false);
        d.act(Act::Palette);
        d.wait(0.0);
        d.keys(typed);
        d
    };
    let add = |db: &mut Db, id: &str, title: &str| {
        db.issues.insert(0, Issue::new(id, title, Stored::Todo));
    };
    // The news and Enter wait together. Somebody else's new issue is first now.
    let mut d = ask("more work 4");
    assert_eq!(d.marked(), Some(0));
    d.down(Key::Enter);
    d.sync(|db| add(db, "Z-900", "More work 4 and 5"));
    d.next(1.0 / 60.0);
    assert_eq!(d.ui.state.open.as_deref(), Some("Z-204"));

    // One frame later the mark went down with its row, and a click takes the row it is on.
    let mut d = ask("more work 4");
    d.sync(|db| add(db, "Z-900", "More work 4 and 5"));
    d.wait(0.0);
    assert_eq!(d.marked(), Some(1));
    d.click("pal-Open(\"Z-204\")");
    assert_eq!(d.ui.state.open.as_deref(), Some("Z-204"));

    // A pointer that rests marks nothing by itself, one that moves does.
    let mut d = ask("more work 4");
    let (x, y) = d.ui.find("pal-Open(\"Z-214\")").unwrap();
    d.ui.pointer_move(x, y);
    d.wait(0.0);
    assert_eq!(d.marked(), Some(1));
    d.sync(|db| add(db, "Z-900", "More work 4 and 5"));
    d.wait(0.0);
    assert_eq!(d.marked(), Some(2));
    d.enter();
    assert_eq!(d.ui.state.open.as_deref(), Some("Z-214"));

    // It went away: Enter runs nothing until something is marked again.
    let mut d = ask("more work 4");
    d.down(Key::Enter);
    d.sync(|db| db.issues.retain(|i| i.id != "Z-204"));
    d.next(1.0 / 60.0);
    d.wait(0.0);
    d.enter();
    assert_eq!(d.ui.state.open, None);
    assert!(d.toast().contains("result is no longer here"));
    assert_eq!(d.marked(), None);
    d.key(Key::Down);
    assert_eq!(d.marked(), Some(0));
    d.enter();
    assert_eq!(d.ui.state.open.as_deref(), Some("Z-214"));

    // Every result has a name of its own, with nothing typed too.
    for typed in ["", "a", "o"] {
        let ids = ask(typed).ui.state.result_ids();
        let all: std::collections::HashSet<_> = ids.iter().collect();
        assert_eq!(all.len(), ids.len(), "{ids:?}");
    }
}

#[test]
fn a_press_beside_the_box_of_a_card_picks_and_never_opens() {
    let mut d = Desk::issues(true);
    d.at("Z-200");
    d.keys("x");
    d.at("Z-201");
    let (x, y) = d.ui.find("pick-Z-201").unwrap();
    for (dx, dy) in [(-13.0, -13.0), (13.0, -13.0), (-13.0, 13.0), (13.0, 13.0)] {
        d.click_at(x + dx, y + dy);
        assert_eq!(d.selected(), ["Z-200", "Z-201"], "{dx} {dy}");
        d.click_at(x + dx, y + dy);
        assert_eq!(d.selected(), ["Z-200"], "{dx} {dy}");
        assert_eq!(d.ui.state.open, None);
    }
}

/// Contacts, issues, questions, projects, pages and notes, `n` of each. Contacts stand by name, so
/// the numbers have leading zeros.
fn fill(db: &mut Db, n: usize) {
    fn copies<T: Clone>(all: &mut Vec<T>, n: usize, name: impl Fn(&mut T, String)) {
        let first = all[0].clone();
        *all = (0..n)
            .map(|n| {
                let mut x = first.clone();
                name(&mut x, format!("n{n:02}"));
                x
            })
            .collect();
    }
    copies(&mut db.contacts, n, |c, id| {
        (c.name, c.id) = (id.clone(), id);
        (c.stage, c.project) = (Stage::Lead, "n00".into());
    });
    if let Some(c) = db.contacts.first_mut() {
        let note = Note {
            id: String::new(),
            rev: "1".into(),
            meeting: false,
            at: "1d".into(),
            text: "Called.".into(),
            with: vec![],
            who: db.me.clone(),
        };
        c.notes = vec![note];
        copies(&mut c.notes, n, |x, id| x.id = id);
    }
    db.issues = (0..n)
        .map(|n| {
            let mut i = Issue::new(&format!("n{n:02}"), "Work", Stored::Todo);
            // Every second one is for the filter.
            i.draft = n % 2 == 1;
            i
        })
        .collect();
    copies(&mut db.inbox, n, |a, id| a.id = id);
    db.quiet.clear();
    copies(&mut db.projects, n, |p, id| {
        (p.name, p.id) = (id.clone(), id)
    });
    copies(&mut db.pages, n, |p, id| {
        (p.name, p.id) = (id.clone(), id);
        p.parent = None;
    });
}
impl Desk {
    /// Both ends of a list can be reached, and the row there is drawn whole.
    #[track_caller]
    fn ends(&mut self, pane: &str, first: &str, last: &str, why: &str) {
        for (y, key) in [(1e6, last), (0.0, first)] {
            self.pane(pane, y);
            let all = self.ui.elements();
            let find = |key: &str| all.iter().find(|e| e.key.as_deref() == Some(key));
            let outer = find(pane).unwrap().rect;
            let Some(inner) = find(key).map(|e| e.rect) else {
                panic!("{pane}, {why}: no {key}")
            };
            let ([_, y, _, h], [_, top, _, room]) = (inner, outer);
            let whole = y >= top - 1.0 && y + h <= top + room + 1.0;
            assert!(whole, "{pane}, {why}: {key} at {inner:?} in {outer:?}");
        }
    }
    fn rest(&mut self) {
        for _ in 0..8 {
            self.next(0.05);
        }
    }
}
/// Rows arrive one by one and many at once, and go away, with the reader at the far end of the list.
fn changes_while_open(pane: &str, row: &str, steps: &[usize], open: fn(&mut Desk)) {
    let mut d = Desk::new("i1");
    d.sync(|db| fill(db, 12));
    open(&mut d);
    d.rest();
    for &n in steps {
        d.pane(pane, 1e6);
        d.sync(|db| fill(db, n));
        d.rest();
        let (first, last) = (format!("{row}-n00"), format!("{row}-n{:02}", n - 1));
        d.ends(pane, &first, &last, &format!("{n} rows"));
    }
}
fn people(d: &mut Desk, board: bool) {
    d.act(Act::OpenProject("n00".into()));
    d.act(Act::Contact(ContactAct::Tab(true)));
    d.act(Act::Contact(ContactAct::Board(board)));
}

/// The only lists that build no more than what is near the window.
#[test]
fn contacts_that_arrive_can_all_be_reached() {
    let steps = [13, 72, 5, 72];
    changes_while_open("contacts", "contact", &steps, |d| people(d, false));
    changes_while_open("stage-cards-Lead", "contact", &steps, |d| people(d, true));
}
#[test]
fn every_other_list_ends_at_its_last_row() {
    type Open = fn(&mut Desk);
    let lists: [(&str, &str, Open); 6] = [
        ("contact-body-n00", "note-more", |d| {
            people(d, false);
            d.act(Act::Contact(ContactAct::Open("n00".into())));
        }),
        ("issues", "row", |d| d.act(Act::Go(Screen::Issues))),
        ("cards-Todo", "row", |d| {
            d.act(Act::Go(Screen::Issues));
            d.act(Act::Board(true));
        }),
        ("inbox-list", "item", |d| d.act(Act::Go(Screen::Inbox))),
        ("projects", "project", |d| d.act(Act::Go(Screen::Projects))),
        ("tree", "page", |d| d.act(Act::Go(Screen::Wiki))),
    ];
    for (pane, row, open) in lists {
        changes_while_open(pane, row, &[72, 5], open);
    }
}
#[test]
fn a_filter_that_changes_leaves_both_ends_in_reach() {
    for (board, pane) in [(false, "issues"), (true, "cards-Todo")] {
        let mut d = Desk::new("i1");
        d.sync(|db| fill(db, 72));
        d.act(Act::Go(Screen::Issues));
        d.act(Act::Board(board));
        for y in [0.0, 1e6] {
            for draft in [true, false] {
                d.pane(pane, y);
                let filter = Filter {
                    draft,
                    ..Filter::default()
                };
                d.act(Act::SetFilter(filter));
                d.rest();
                let first = if draft { "row-n01" } else { "row-n00" };
                d.ends(pane, first, "row-n71", &format!("drafts {draft}"));
            }
        }
    }
    // The words in the search are its filter.
    let mut d = Desk::new("i1");
    d.sync(|db| fill(db, 3));
    d.act(Act::Palette);
    for (n, words) in [(3, "work"), (72, "n"), (72, "work"), (4, "n"), (72, "")] {
        d.sync(|db| fill(db, n));
        d.ui.update(|s, _| s.query = TextEdit::new(words));
        d.rest();
        let ids = d.ui.state.result_ids();
        let key = |id: Option<&String>| format!("pal-{}", id.unwrap());
        let (first, last) = (key(ids.first()), key(ids.last()));
        d.ends("palette-list", &first, &last, &format!("“{words}”, {n}"));
    }
}
