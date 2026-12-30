//! One list of actions behind the keys, Cmd K and a right-click, and what the new ones do.
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use zack_app::actions::{self, On};
use zack_app::model::*;
use zack_app::state::lists::{By, Group, When};
use zack_app::state::{Act, Glyph, Overlay, Screen, State};
use zack_app::{keys, views};

struct Ui(Runtime<State>);
impl Ui {
    fn new() -> Self {
        let mut s = State::mock();
        s.apply(Act::Go(Screen::Issues));
        let mut rt = Runtime::new(s, views::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.hooks.on_key_capture = Some(keys::capture);
        rt.frame(0.0);
        rt.frame(0.5);
        Self(rt)
    }
    fn key(&mut self, key: Key) {
        let mods = Mods::default();
        self.0.key(KeyEvent { key, mods });
        self.0.frame(1.0 / 60.0);
        self.0.frame(1.0 / 60.0);
    }
    fn keys(&mut self, text: &str) {
        text.chars().for_each(|c| self.key(Key::Text(c.into())));
    }
    fn act(&mut self, act: Act) {
        self.0.update(|s, tx| s.run(act, tx));
        self.0.frame(0.5);
        self.0.frame(0.5);
    }
    fn s(&self) -> &State {
        &self.0.state
    }
    fn issue(&self, id: &str) -> &Issue {
        self.s().db.issue(id).unwrap()
    }
}
fn names(s: &State, on: &On) -> Vec<String> {
    actions::rows(s, on).into_iter().map(|r| r.name).collect()
}
fn one(id: &str) -> On {
    On::Issues(vec![id.into()])
}

#[test]
fn everything_that_can_be_opened_can_be_taken_away() {
    let ui = Ui::new();
    let s = ui.s();
    let last = |on: On| names(s, &on).pop().unwrap();
    assert_eq!(last(one("Z-38")), "Cancel issue");
    assert_eq!(
        last(On::Issues(vec!["Z-38".into(), "Z-42".into()])),
        "Cancel 2 issues"
    );
    assert_eq!(last(On::Project("checkout".into())), "Archive project");
    assert_eq!(last(On::Page("payments".into())), "Archive");
    let ott = s.db.companies[3].id.clone();
    assert_eq!(last(On::Customers(vec![ott])), "Remove");
    let done = s.db.issues.iter().find(|i| i.st == St::Done).unwrap();
    assert!(!names(s, &one(&done.id)).contains(&"Cancel issue".into()));
}

#[test]
fn a_canceled_issue_and_an_archived_project_come_back_with_z() {
    let mut ui = Ui::new();
    let was = ui.issue("Z-38").stored;
    ui.act(Act::Cancel(vec!["Z-38".into()]));
    assert_eq!(ui.issue("Z-38").stored, Stored::Canceled);
    ui.keys("z");
    assert_eq!(ui.issue("Z-38").stored, was);
    ui.act(Act::ArchiveProject("checkout".into()));
    assert!(ui.s().db.project("checkout").is_none());
    ui.keys("z");
    assert!(ui.s().db.project("checkout").is_some());
}

#[test]
fn the_palette_reads_either_spelling_without_a_server() {
    let mut s = State::mock();
    s.db.issue_mut("Z-42").unwrap().title = "Отчёт за март".into();
    s.db.page_mut("payments").unwrap().name = "Отчет за апрель".into();
    for query in ["отчет за", "ОТЧЁТ за"] {
        s.query = rune::TextEdit::new(query);
        let rows = s.results();
        let found = |title| rows.iter().flatten().any(|item| item.text == title);
        assert!(found("Отчёт за март"));
        assert!(found("Отчет за апрель"));
    }
    let first = s.db.contacts[0].id.clone();
    let second = s.db.contacts[1].id.clone();
    s.db.contact_mut(&first).unwrap().company = "Фёдор".into();
    let contact = s.db.contact_mut(&second).unwrap();
    contact.name = "Фёдор".into();
    contact.company.clear();
    for query in ["Фёдор", "Федор"] {
        s.query = rune::TextEdit::new(query);
        assert_eq!(s.results().iter().flatten().next().unwrap().text, "Фёдор");
    }
}

#[test]
fn cmd_k_finds_the_same_actions_and_runs_them_on_the_selection() {
    let mut ui = Ui::new();
    let first = ui.s().cur.clone();
    ui.keys("xjx");
    let two: Vec<String> = ui.s().sel.iter().cloned().collect();
    assert!(two.len() == 2 && two.contains(&first));
    ui.act(Act::Palette);
    ui.keys("cancel");
    let found = ui.s().results();
    let found: Vec<&str> = found.iter().flatten().map(|i| i.text.as_str()).collect();
    assert_eq!(found[0], "Cancel 2 issues");
    ui.key(Key::Enter);
    assert!(two.iter().all(|id| ui.issue(id).canceled()));
}

#[test]
fn a_due_date_is_set_with_one_key_typed_and_taken_away() {
    let mut ui = Ui::new();
    let id = ui.s().cur.clone();
    let today = ui.s().db.timeline.today;
    let due = |ui: &Ui| {
        ui.issue(&id)
            .due
            .as_ref()
            .map(|d| (d.day - today, d.label.clone()))
    };
    ui.keys("d2");
    assert_eq!(due(&ui), Some((1, "Dec 28".into())));
    // The menu says what is set, so its last entries are always the same.
    ui.keys("d5");
    assert!(matches!(ui.s().ov, Some(Overlay::Palette { .. })));
    ui.keys("jan 8");
    ui.key(Key::Enter);
    assert_eq!(due(&ui), Some((12, "Jan 8".into())));
    ui.keys("d6");
    assert_eq!(due(&ui), None);
}

#[test]
fn another_date_goes_to_everything_selected_while_one_of_it_is_open() {
    let mut ui = Ui::new();
    let ids = vec!["Z-38".to_string(), "Z-42".to_string()];
    ui.act(Act::Open(ids[0].clone()));
    ids.iter().for_each(|id| ui.act(Act::Pick(id.clone())));
    ui.act(Act::OtherDay(ids.clone()));
    ui.keys("fridai");
    ui.key(Key::Enter);
    assert!(matches!(ui.s().ov, Some(Overlay::Palette { .. })));
    ui.act(Act::OtherDay(ids.clone()));
    ui.keys("jan 8");
    ui.key(Key::Enter);
    for id in &ids {
        let due = ui.issue(id).due.as_ref();
        assert_eq!(due.map(|d| d.label.as_str()), Some("Jan 8"), "{id}");
    }
}

#[test]
fn sorted_by_priority_an_edited_issue_moves_to_its_place() {
    let mut ui = Ui::new();
    ui.act(Act::GroupBy(By::Project));
    ui.act(Act::Priority(vec!["Z-48".into()], 4));
    ui.act(Act::SortBy(By::Who));
    ui.act(Act::SortBy(By::Priority));
    for (g, list) in ui.s().groups() {
        let prio = |n: &usize| ui.s().db.issues[*n].prio;
        assert!(list.iter().map(prio).is_sorted_by(|a, b| a >= b), "{g:?}");
    }
}

#[test]
fn a_list_and_a_board_are_grouped_and_sorted_by_a_field() {
    let mut ui = Ui::new();
    ui.act(Act::GroupBy(By::Priority));
    let prio = |ui: &Ui| -> Vec<u8> {
        let order = ui.s().order();
        order.iter().map(|id| ui.issue(id).prio).collect()
    };
    assert!(prio(&ui).is_sorted_by(|a, b| a >= b));
    // The board has a column for each, and the arrows walk along them.
    ui.keys("v");
    let columns = ui.0.elements();
    let columns = columns.iter().filter_map(|e| e.key.as_deref());
    assert_eq!(columns.filter(|k| k.starts_with("col-")).count(), 5);
    let first = ui.s().order()[0].clone();
    ui.act(Act::Pick(first.clone()));
    ui.act(Act::Unselect);
    ui.key(Key::Right);
    assert!(ui.issue(&ui.s().cur).prio < ui.issue(&first).prio);

    ui.act(Act::GroupBy(By::Due));
    ui.act(Act::SortBy(By::Who));
    let groups = ui.s().groups();
    let week = groups.iter().find(|(g, _)| *g == Group::Due(When::Week));
    assert!(
        week.unwrap()
            .1
            .iter()
            .any(|n| ui.s().db.issues[*n].id == "Z-58")
    );
    for (_, list) in &groups {
        let who = |n: &usize| ui.s().db.name(&ui.s().db.issues[*n].who).to_lowercase();
        assert!(list.iter().map(who).is_sorted());
    }
}

#[test]
fn enter_takes_the_name_after_an_at_and_sends_nothing() {
    let mut ui = Ui::new();
    ui.act(Act::Open("Z-38".into()));
    let said = ui.issue("Z-38").act.len();
    ui.0.update(|_, tx| tx.focus("comment", false));
    ui.0.frame(0.5);
    ui.keys("Ask @mar");
    ui.0.frame(0.5);
    assert!(ui.0.find("mentions").is_some());
    ui.key(Key::Enter);
    let name = ui.s().db.name("mara").to_string();
    assert_eq!(ui.s().comment.text, format!("Ask @{name} "));
    assert!(ui.0.find("mentions").is_none());
    assert_eq!(ui.issue("Z-38").act.len(), said);
    // Esc only puts the names away, and a name that is written offers no longer one.
    ui.keys("@");
    ui.key(Key::Escape);
    assert!(ui.s().mentions().is_none() && ui.s().comment.focused);
    ui.0.update(|s, _| {
        let long = Who {
            name: format!("{name} Lee"),
            ..s.db.who[0].clone()
        };
        s.db.who.push(long);
    });
    ui.keys(&name);
    assert!(ui.s().mentions().unwrap().1.len() > 1);
    ui.keys(" l");
    assert!(ui.s().mentions().is_none());
}

/// How lists are shown is a setting of this device, like the theme. A workspace that closes or
/// comes back changes nothing about it.
#[test]
fn the_list_comes_back_as_it_was_left() {
    let dir = std::env::temp_dir().join(format!("zack-list-{}", uuid::Uuid::new_v4()));
    let again = || State::mock().with_prefs(dir.join("theme"));
    let shown = |s: &State| (s.shape().board, s.shape().group, s.shape().sort);
    let mut ui = Ui::new();
    ui.0.state = again();
    for (act, want) in [
        (Act::SortBy(By::Due), (false, By::Status, By::Due)),
        (Act::GroupBy(By::Project), (false, By::Project, By::Due)),
        (Act::Board(true), (true, By::Project, By::Due)),
        (Act::Sample, (true, By::Project, By::Due)),
        (Act::Sounds, (true, By::Project, By::Due)),
        (Act::SortBy(By::Priority), (true, By::Project, By::Priority)),
    ] {
        ui.act(act);
        assert_eq!(shown(ui.s()), want);
        assert_eq!(shown(&again()), want, "after a restart");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_private_issue_has_its_lock_in_the_list_and_on_its_card() {
    let mut ui = Ui::new();
    let locks = |ui: &Ui| {
        let all = ui.0.elements();
        all.iter()
            .filter(|e| e.key.as_deref() == Some("lock"))
            .count()
    };
    for board in [false, true] {
        ui.act(Act::Board(board));
        let before = locks(&ui);
        ui.0.update(|s, _| s.db.issue_mut("Z-38").unwrap().private = true);
        ui.0.frame(0.5);
        assert_eq!(locks(&ui), before + 1, "board: {board}");
        ui.0.update(|s, _| s.db.issue_mut("Z-38").unwrap().private = false);
        ui.0.frame(0.5);
    }
}

#[test]
fn a_project_in_the_sidebar_answers_a_right_click_like_its_row() {
    let mut ui = Ui::new();
    let mut claim = |key: &str| {
        let all = ui.0.elements();
        let e = all.iter().find(|e| e.key.as_deref() == Some(key));
        let [x, y, w, h] = e.expect(key).rect;
        ui.0.secondary_down(x + w / 2.0, y + h / 2.0);
        ui.0.secondary_claim()
    };
    assert_eq!(claim("nav-project-checkout"), "app");
    assert_ne!(claim("nav-Views"), "app");
}

/// The menu, its keys and Cmd K offer the steps the server takes, from every status there is.
#[test]
fn the_status_menu_offers_what_the_server_takes() {
    use Stored::*;
    use zack_app::state::Prop;
    let offered = |ui: &mut Ui, ids: &[&str]| {
        let ids = ids.iter().map(|i| i.to_string()).collect();
        ui.act(Act::PropMenu(Prop::Status, ids));
        let Some(Overlay::Menu(m)) = &ui.s().ov else {
            panic!("no menu");
        };
        let names = m.items.iter().map(|i| i.text.clone()).collect::<Vec<_>>();
        ui.act(Act::Close);
        names
    };
    let open = ["Working", "Todo", "Backlog", "Done"];
    for blocked in [false, true] {
        for stored in [Triage, Backlog, Todo, InProgress, InReview, Done, Canceled] {
            let mut ui = Ui::new();
            ui.0.update(|s, _| {
                let i = s.db.issue_mut("Z-38").unwrap();
                (i.stored, i.held) = (stored, blocked);
                s.db.derive();
            });
            let want = match stored {
                Done => vec!["Todo", "Done"],
                Canceled => vec!["Todo"],
                // It says what it is, also while something blocks it.
                InProgress => open.to_vec(),
                _ if blocked => open[1..].to_vec(),
                _ => open.to_vec(),
            };
            assert_eq!(offered(&mut ui, &["Z-38"]), want, "{stored:?} {blocked}");
            let row = names(ui.s(), &one("Z-38")).contains(&"Cancel issue".into());
            assert_eq!(row, !matches!(stored, Done | Canceled), "{stored:?}");
        }
    }
    // Several have the steps that all of them take.
    let mut ui = Ui::new();
    ui.0.update(|s, _| {
        s.db.issue_mut("Z-38").unwrap().stored = Done;
        s.db.issue_mut("Z-42").unwrap().stored = InProgress;
        s.db.derive();
    });
    assert_eq!(offered(&mut ui, &["Z-38", "Z-42"]), ["Todo", "Done"]);
}

/// Six issues with the word in their title hid the page that has exactly this title.
#[test]
fn a_page_with_the_typed_title_comes_before_issues_that_contain_it() {
    let mut ui = Ui::new();
    ui.0.update(|s, _| {
        s.db.page_mut("payments").unwrap().name = "Refund rules".into();
        for i in s.db.issues.iter_mut().take(8) {
            Arc::make_mut(i).title = "Write down the refund rules".into();
        }
    });
    let groups = |ui: &mut Ui, typed: &str| -> Vec<&'static str> {
        ui.act(Act::Palette);
        ui.keys(typed);
        let found = ui.s().results();
        ui.act(Act::CloseOverlay);
        found.into_iter().filter_map(Result::err).collect()
    };
    let all = groups(&mut ui, "refund rules");
    let at = |g: &str| all.iter().position(|x| *x == g);
    assert!(at("Pages") < at("Issues"), "{all:?}");
    assert_eq!(all.iter().filter(|g| **g == "Pages").count(), 1);
    // A part of the title is no reason to go first.
    let all = groups(&mut ui, "refund");
    assert!(all.iter().position(|g| *g == "Issues") < all.iter().position(|g| *g == "Pages"));
}

#[test]
fn the_assign_menu_has_you_then_people_then_your_agents_then_others_by_name() {
    let mut ui = Ui::new();
    ui.0.update(|s, _| s.db.who.reverse());
    ui.keys("a");
    let Some(Overlay::Menu(m)) = &ui.s().ov else {
        panic!("no menu")
    };
    let d = &ui.s().db;
    let shown: Vec<_> = m
        .items
        .iter()
        .filter_map(|i| match &i.glyph {
            Glyph::Badge(id) => d.person(id),
            _ => None,
        })
        .map(|w| {
            let others = !w.human && !d.is_mine(&w.id);
            (w.id != d.me, !w.human, others, w.name.to_lowercase())
        })
        .collect();
    assert!(shown.len() > 3 && !shown[0].0);
    assert!(shown.is_sorted(), "{shown:?}");
}

/// What the panel of an issue says about its end, and about words of somebody who is gone.
#[test]
fn an_issue_says_when_it_leaves_the_backlog_and_asks_nothing_once_done() {
    let mut ui = Ui::new();
    let words = |ui: &Ui, text: &str| {
        let all = ui.0.elements();
        all.iter()
            .any(|e| e.text.as_ref().is_some_and(|t| t.contains(text)))
    };
    let stand = Stand {
        done: "The table exists".into(),
        next: "Fill it".into(),
        needs: "Who owns it?".into(),
        ..Stand::default()
    };
    for (stored, asks) in [(Stored::Backlog, true), (Stored::Done, false)] {
        ui.0.update(|s, _| {
            let i = s.db.issue_mut("Z-38").unwrap();
            (i.stored, i.stand) = (stored, Some(stand.clone()));
            i.ends = (stored == Stored::Backlog).then(|| "2027-01-12".parse().unwrap());
            i.act = vec![Activity {
                text: "This is what I found".into(),
                say: true,
                ..Activity::default()
            }];
            s.db.derive();
        });
        ui.act(Act::Open("Z-38".into()));
        assert_eq!(words(&ui, "Who owns it?"), asks, "{stored:?}");
        assert_eq!(words(&ui, "Leaves the backlog on Jan 12, 2027"), asks);
        assert!(words(&ui, "Someone who left"));
        ui.act(Act::Close);
    }
}
