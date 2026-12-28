//! Cmd K, right-click and the shortcuts sheet: three doors to the same rows.
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};
use zack_app::actions::{self, On, Row as Action};
use zack_app::model::*;
use zack_app::state::palette::{Entry, Line, PalItem, PalRow, entries};
use zack_app::state::{Act, Overlay, Screen, State};
use zack_app::{keys, views};

struct Ui(Runtime<State>);
impl Ui {
    fn of(s: State, w: f32, h: f32) -> Self {
        let mut rt = Runtime::new(s, views::view, (w, h), Env::new(true, 1.0));
        rt.hooks.on_key_capture = Some(keys::capture);
        rt.frame(0.0);
        // A question takes an answer once it has been in sight for a moment.
        rt.frame(0.0);
        rt.frame(0.5);
        Self(rt)
    }
    fn new() -> Self {
        Self::of(State::mock(), 1440.0, 900.0)
    }
    fn at(screen: Screen) -> Self {
        let mut s = State::mock();
        s.apply(Act::Go(screen));
        Self::of(s, 1440.0, 900.0)
    }
    fn press(&mut self, key: Key, mods: Mods) {
        self.0.key(KeyEvent { key, mods });
        self.0.frame(1.0 / 60.0);
    }
    fn key(&mut self, key: Key) {
        self.press(key, Mods::default());
    }
    fn keys(&mut self, text: &str) {
        for c in text.chars() {
            let shift = c.is_uppercase();
            let mods = Mods {
                shift,
                ..Mods::default()
            };
            self.press(Key::Text(c.to_string()), mods);
        }
    }
    fn open(&mut self) {
        let mods = Mods {
            cmd: true,
            ..Mods::default()
        };
        self.press(Key::Command('k'), mods);
        self.0.frame(1.0 / 60.0);
    }
    fn s(&self) -> &State {
        &self.0.state
    }
    fn sel(&self) -> usize {
        match self.s().ov {
            Some(Overlay::Palette { sel }) => sel,
            _ => panic!("Cmd K is not open"),
        }
    }
    /// The key of what has the focus.
    fn focus(&self) -> Option<String> {
        let mut all = self.0.elements().into_iter();
        all.find(|e| e.focused)?.key
    }
    fn label(&self, key: &str) -> String {
        let all = self.0.elements();
        let e = all.iter().find(|e| e.key.as_deref() == Some(key));
        e.and_then(|e| e.label.clone()).unwrap_or_default()
    }
}
fn items(s: &State) -> Vec<PalItem> {
    s.results().into_iter().flatten().collect()
}
fn names(s: &State) -> Vec<String> {
    items(s).into_iter().map(|i| i.text).collect()
}
fn titles(rows: &[PalRow]) -> Vec<String> {
    let line = |r: &PalRow| match r {
        Err(Line::Title(t)) => Some(t.clone()),
        _ => None,
    };
    rows.iter().filter_map(line).collect()
}
fn note(s: &State) -> bool {
    let rows = s.results();
    rows.iter().any(|r| matches!(r, Err(Line::Note(_))))
}
fn typed(s: &mut State, text: &str) {
    s.query = rune::TextEdit::new(text);
    s.palette_typed(0.0);
}
fn open_on(s: &mut State, text: &str) {
    s.apply(Act::OpenPalette);
    typed(s, text);
}
fn hit(kind: &str, id: &str, title: &str, excerpt: &str) -> Value {
    json!({"source": {"ref": format!("{kind}:{id}"), "rev": "1"}, "title": title,
        "excerpt": excerpt, "rrf": 0.1, "at": "2026-12-28T00:00:00Z"})
}
fn found(hits: Vec<Value>) -> Result<Value, String> {
    Ok(json!({"total_count": hits.len(), "items": hits}))
}
/// The sample data with ids as a server gives them.
fn served() -> State {
    let mut s = State::mock();
    let remote = |id: &str| {
        Some(Remote {
            id: format!("r-{id}"),
            rev: "1".into(),
        })
    };
    s.db.issues
        .iter_mut()
        .for_each(|i| i.remote = remote(&i.id));
    s.db.pages.iter_mut().for_each(|p| p.remote = remote(&p.id));
    s
}
fn flat(rows: &[Action]) -> Vec<Action> {
    let mut out = vec![];
    for r in rows {
        out.push(r.clone());
        out.extend(flat(&r.more));
    }
    out
}

/// Every kind of thing, and the way to stand on it so that Cmd K is about it.
fn targets(s: &State) -> Vec<On> {
    let d = &s.db;
    let mut v = vec![
        On::Issues(vec!["Z-42".into()]),
        On::Issues(vec!["Z-42".into(), "Z-45".into()]),
        On::Project(d.projects[0].id.clone()),
        On::View(d.views[0].id.clone()),
        On::Page("payments".into()),
        On::Agent(d.agents[0].id.clone()),
        On::Key("Deploy/GITHUB_APP_KEY".into()),
        On::Key("Payments/LEDGER_SIGNING_KEY".into()),
    ];
    v.extend(
        d.issues
            .iter()
            .find(|i| i.draft)
            .map(|i| On::Issues(vec![i.id.clone()])),
    );
    v
}

// ── The same rows behind every door ────────────────────────────────────────

#[test]
fn right_click_lists_the_rows_with_their_groups_keys_and_order() {
    fn acts(all: Vec<Entry>, out: &mut Vec<(String, Option<&'static str>, bool)>) {
        for e in all {
            match e {
                Entry::Act {
                    name, keys, danger, ..
                } => out.push((name, keys, danger)),
                Entry::More(name, inner) => {
                    out.push((name, None, false));
                    acts(inner, out);
                }
                _ => {}
            }
        }
    }
    let s = State::mock();
    for on in targets(&s) {
        let rows = actions::rows(&s, &on);
        assert!(!rows.is_empty(), "a right-click on {on:?} would do nothing");
        let menu = entries(&s, &on);
        let lines = menu.iter().filter(|e| matches!(e, Entry::Line)).count();
        let head = usize::from(matches!(menu[0], Entry::Head(_)));
        let groups: BTreeSet<u8> = rows.iter().map(|r| r.group).collect();
        assert_eq!(lines, groups.len() - 1 + head, "{on:?}");
        assert!(!matches!(menu.last(), Some(Entry::Line)));

        let mut got = vec![];
        acts(menu, &mut got);
        let want: Vec<_> = flat(&rows)
            .into_iter()
            .map(|r| match r.more.is_empty() {
                true => (r.name, r.keys, r.danger),
                false => (r.name, None, false),
            })
            .collect();
        assert_eq!(got, want, "{on:?}");
    }
}

#[test]
fn cmd_k_starts_with_the_rows_of_a_right_click() {
    let go = |acts: Vec<Act>| {
        let mut s = State::mock();
        acts.into_iter().for_each(|a| s.apply(a));
        s
    };
    let project = State::mock().db.projects[0].id.clone();
    for (mut s, on, title) in [
        (
            go(vec![Act::Go(Screen::Issues), Act::Open("Z-42".into())]),
            On::Issues(vec!["Z-42".into()]),
            None,
        ),
        (
            go(vec![
                Act::Go(Screen::Issues),
                Act::Pick("Z-42".into()),
                Act::Pick("Z-45".into()),
            ]),
            On::Issues(vec!["Z-42".into(), "Z-45".into()]),
            Some("2 issues"),
        ),
        (
            go(vec![Act::OpenPage("payments".into())]),
            On::Page("payments".into()),
            None,
        ),
        (
            {
                // No issue under the cursor.
                let mut s = go(vec![Act::OpenProject(project.clone())]);
                s.cur.clear();
                s
            },
            On::Project(project.clone()),
            None,
        ),
    ] {
        let want: Vec<&str> = actions::rows(&s, &on).iter().map(|r| r.id).collect();
        s.apply(Act::OpenPalette);
        let rows = s.results();
        if want.is_empty() {
            assert_eq!(rows[0].as_ref().err(), Some(&Line::Title("Places".into())));
            continue;
        }
        let title = title.map_or_else(|| s.heading(&on), String::from);
        assert_eq!(rows[0].as_ref().err(), Some(&Line::Title(title)));
        let first = rows[1..].iter().take_while(|r| r.is_ok()).flatten();
        let got: Vec<&str> = first.map(|i| &*i.id).collect();
        assert_eq!(got, want, "{on:?}");
    }
}

#[test]
fn on_a_project_page_the_project_is_there_too() {
    let mut s = State::mock();
    let p = s.db.projects[0].clone();
    s.apply(Act::OpenProject(p.id.clone()));
    assert!(!s.cur.is_empty(), "an issue is under the cursor");
    s.apply(Act::OpenPalette);
    let titles = titles(&s.results());
    assert!(titles[0].starts_with("Z-"), "{titles:?}");
    // Right-click on the project in the sidebar offers these rows, so they are here as well.
    let rows = actions::rows(&s, &On::Project(p.id));
    assert_eq!(titles.contains(&p.name), !rows.is_empty());
}

#[test]
fn open_is_offered_only_where_it_leads_somewhere() {
    use zack_app::state::contacts::ContactAct;
    let mut s = State::mock();
    let project = On::Project("checkout".into());
    let page = On::Page("payments".into());
    let open = |s: &State, on: &On| actions::rows(s, on).iter().any(|r| r.name == "Open");
    assert!(open(&s, &project) && open(&s, &page));
    s.apply(Act::OpenProject("checkout".into()));
    assert!(!open(&s, &project));
    s.apply(Act::Contact(ContactAct::Tab(true)));
    assert!(open(&s, &project), "back from the contacts");
    s.apply(Act::OpenProject("checkout".into()));
    s.apply(Act::Open("Z-42".into()));
    assert!(open(&s, &project), "back from the issue");
    s.apply(Act::OpenPage("payments".into()));
    assert!(!open(&s, &page));
    s.apply(Act::Open("Z-42".into()));
    assert!(open(&s, &page), "back from the issue");
}

#[test]
fn a_right_click_beside_the_selection_leaves_the_selection_alone() {
    let mut s = State::mock();
    s.apply(Act::Go(Screen::Issues));
    let others = ["Z-42", "Z-45"].map(String::from);
    s.sel.extend(others.clone());
    let one = On::Issues(vec!["Z-49".into()]);
    for r in flat(&actions::rows(&s, &one)) {
        let act = format!("{:?}", r.act);
        assert!(
            !others.iter().any(|o| act.contains(o.as_str())),
            "{} is about the selection: {act}",
            r.id
        );
        // An action that names no issue at all would fall back on the selection.
        assert!(act.contains("Z-49"), "{}: {act}", r.id);
    }
    assert!(!matches!(entries(&s, &one)[0], Entry::Head(_)));
    let many = On::Issues(others.to_vec());
    assert!(matches!(&entries(&s, &many)[0], Entry::Head(t) if t == "2 issues"));
}

// ── Finding ────────────────────────────────────────────────────────────────

#[test]
fn other_words_find_an_action() {
    let mut s = State::mock();
    let draft = s.db.issues.iter().find(|i| i.draft).unwrap().id.clone();
    s.apply(Act::Go(Screen::Issues));
    s.apply(Act::Open(draft));
    for (text, id) in [
        ("delete", "issue.discard"),
        ("löschen", "issue.discard"),
        ("LOSCHEN", "issue.discard"),
        ("schlüssel", "go.agents"),
        ("rückg", "undo"),
        ("dark", "look"),
    ] {
        s.apply(Act::Fold(St::Todo));
        if id == "undo" {
            s.apply(Act::Priority(vec!["Z-45".into()], 1));
        }
        open_on(&mut s, text);
        assert!(
            items(&s).iter().any(|i| i.id == id),
            "{text}: {:?}",
            names(&s)
        );
    }
}

#[test]
fn the_exact_number_is_first_then_the_beginning_of_a_word() {
    let mut s = State::mock();
    s.apply(Act::Go(Screen::Inbox));
    s.db.issues[0].title = "Ship 45 parcels".into();
    for text in ["45", "z-45", "Z-45"] {
        open_on(&mut s, text);
        assert_eq!(items(&s)[0].number, "Z-45", "{text}");
    }
    for (n, title) in ["Reprint labels", "A new print run", "Printer on floor two"]
        .into_iter()
        .enumerate()
    {
        s.db.issues[n].title = title.into();
    }
    open_on(&mut s, "print");
    let all = s.results();
    let at = all
        .iter()
        .position(|r| r.as_ref().err() == Some(&Line::Title("Issues".into())));
    let issues: Vec<String> = all[at.unwrap() + 1..]
        .iter()
        .map_while(|r| r.as_ref().ok())
        .map(|i| i.text.clone())
        .take(3)
        .collect();
    let want = ["Printer on floor two", "A new print run", "Reprint labels"];
    assert_eq!(issues, want);
}

#[test]
fn everything_is_searched_and_nothing_stands_there_twice() {
    let mut s = State::mock();
    let has = |s: &State, title: &str| titles(&s.results()).iter().any(|t| t == title);
    let page = s.db.pages.iter().find(|p| !p.facts.is_empty()).unwrap();
    let fact = page.facts.iter().find(|f| f.superseded.is_none()).unwrap();
    let (fact, project) = (fact.text.clone(), s.db.projects[0].name.clone());
    let (page, view) = (page.name.clone(), s.db.views[0].name.clone());
    for (text, group) in [
        (&*fact, "Facts"),
        (&*project, "Projects"),
        (&*page, "Pages"),
        (&*view, "Views"),
        ("Obsidian", "Commands"),
    ] {
        open_on(&mut s, text);
        assert!(has(&s, group), "{text}: {:?}", titles(&s.results()));
        let ids: Vec<String> = items(&s).into_iter().map(|i| i.id).collect();
        let ids: Vec<_> = ids.iter().filter(|i| i.contains(':')).collect();
        assert_eq!(ids.len(), ids.iter().collect::<BTreeSet<_>>().len());
    }
}

#[test]
fn nothing_found_says_so_and_offers_the_issue() {
    let mut ui = Ui::new();
    ui.open();
    ui.keys("prinetr");
    let rows = ui.s().results();
    assert_eq!(titles(&rows), ["Nothing found for “prinetr”"]);
    assert_eq!(names(ui.s()), ["New issue “prinetr”"]);
    ui.key(Key::Enter);
    assert!(matches!(ui.s().ov, Some(Overlay::NewIssue)));
    assert_eq!(ui.s().draft.title.text, "prinetr");
}

#[test]
fn used_last_comes_first_the_next_time() {
    let mut s = State::mock();
    s.apply(Act::Go(Screen::Inbox));
    let run = |s: &mut State, text: &str, id: &str| {
        open_on(s, text);
        let n = items(s).iter().position(|i| i.id == id);
        s.apply(Act::PaletteRun(
            n.unwrap_or_else(|| panic!("{text}: {:?}", names(s))),
        ));
    };
    run(&mut s, "sidebar", "look.sidebar");
    run(&mut s, "Z-49", "issue:Z-49");
    s.apply(Act::Go(Screen::Inbox));
    s.apply(Act::OpenPalette);
    let rows = s.results();
    assert_eq!(
        rows[0].as_ref().err(),
        Some(&Line::Title("Used last".into()))
    );
    let ids: Vec<String> = items(&s).into_iter().take(2).map(|i| i.id).collect();
    assert_eq!(ids, ["issue:Z-49", "look.sidebar"]);
    // Two that match equally well: the one used recently wins.
    for (n, title) in ["Fix the gate", "Fix the gate"].into_iter().enumerate() {
        s.db.issues[n].title = title.into();
    }
    let later = s.db.issues[1].id.clone();
    run(&mut s, &later, &format!("issue:{later}"));
    s.apply(Act::Go(Screen::Inbox));
    open_on(&mut s, "fix the gate");
    let first = items(&s).into_iter().find(|i| i.id.starts_with("issue:"));
    assert_eq!(first.unwrap().number, later);
}

// ── A row never moves ──────────────────────────────────────────────────────

#[test]
fn an_answer_between_reading_and_enter_does_not_change_what_runs() {
    let mut ui = Ui::of(served(), 1440.0, 900.0);
    ui.open();
    ui.keys("stripe");
    let before = ui.s().results();
    let seen: Vec<String> = items(ui.s()).into_iter().map(|i| i.text).collect();
    let last = seen.len() - 1;
    for _ in 0..last {
        ui.key(Key::Down);
    }
    let old = |ui: &Ui| ui.0.find(&format!("pal-{last}"));
    let at = old(&ui);

    let page = ui
        .s()
        .db
        .pages
        .iter()
        .find(|p| !seen.contains(&p.name))
        .unwrap()
        .id
        .clone();
    let (issue, title) = {
        let i = &ui.s().db.issues;
        let i = i
            .iter()
            .find(|i| !i.draft && !seen.contains(&i.title))
            .unwrap();
        (i.id.clone(), i.title.clone())
    };
    // The server ranks something else first, and a colleague adds a better match on top.
    ui.0.update(|s, _| {
        s.palette_answer(found(vec![
            hit(
                "issue",
                &format!("r-{issue}"),
                &title,
                "Paid with **Stripe** in March",
            ),
            hit("page", &format!("r-{page}"), "Page", "how **stripe** sends"),
        ]));
        let mut db = s.db.clone();
        db.issues
            .insert(0, Issue::new("Z-900", "Stripe", Stored::Todo));
        s.replace_db(db);
    });
    ui.0.frame(1.0 / 60.0);
    let after = ui.s().results();
    let line = |r: &PalRow| format!("{r:?}");
    assert_eq!(
        before.iter().map(line).collect::<Vec<_>>(),
        after
            .iter()
            .take(before.len())
            .map(line)
            .collect::<Vec<_>>()
    );
    assert_eq!(titles(&after).last().unwrap(), "In the text");
    assert_eq!(names(ui.s()).len(), seen.len() + 2);
    assert_eq!(
        (ui.sel(), old(&ui)),
        (last, at),
        "the row stands where it stood"
    );
    ui.key(Key::Enter);
    assert!(
        matches!(ui.s().ov, Some(Overlay::NewIssue)),
        "{}",
        seen[last]
    );
}

#[test]
fn what_the_server_found_too_shows_once() {
    let mut s = served();
    open_on(&mut s, "z-42");
    let before = items(&s).len();
    let title = s.db.issue("Z-42").unwrap().title.clone();
    s.palette_answer(found(vec![
        hit("issue", "r-Z-42", &title, "**z-42**"),
        hit("comment", "c-1", &title, "see **z-42**"),
    ]));
    assert_eq!(items(&s).len(), before);
    // Twice in the answer is once as well, and what this device cannot open is left out.
    let page = s.db.pages[0].clone();
    s.palette_answer(found(vec![
        hit("page", &format!("r-{}", page.id), &page.name, "a **b**"),
        hit("page", &format!("r-{}", page.id), &page.name, "c **d**"),
        hit("issue", "gone", "Unknown here", ""),
        hit("milestone", "m", "From a newer server", ""),
        json!({"title": 7}),
    ]));
    let rows = items(&s);
    assert_eq!(rows.len(), before + 1);
    assert_eq!(rows.last().unwrap().excerpt, "a **b**");
}

#[test]
fn the_sentence_is_shown_without_what_is_no_sentence() {
    let mut ui = Ui::of(served(), 1440.0, 900.0);
    let page = ui.s().db.pages[0].clone();
    ui.open();
    ui.keys("qqq");
    for (excerpt, shown) in [
        (
            format!(
                "--- portable: true --- # {} The **gate** opens at",
                page.name
            ),
            "The gate opens at…",
        ),
        ("week **settles** daily.".into(), "…week settles daily."),
    ] {
        ui.0.update(|s, _| {
            s.palette_typed(0.0);
            let id = format!("r-{}", page.id);
            s.palette_answer(found(vec![hit("page", &id, &page.name, &excerpt)]));
        });
        ui.0.frame(1.0 / 60.0);
        let all = ui.0.elements();
        let texts: Vec<_> = all.iter().filter_map(|e| e.text.as_deref()).collect();
        assert!(texts.contains(&shown), "{shown}: {texts:?}");
    }
}

#[test]
fn hits_stay_while_they_fit_and_go_when_they_do_not() {
    let mut s = served();
    s.db.issue_mut("Z-49").unwrap().title = "Quarterly numbers".into();
    open_on(&mut s, "led");
    let hits = found(vec![hit(
        "issue",
        "r-Z-49",
        "Quarterly numbers",
        "from the **ledger** export",
    )]);
    s.palette_answer(hits);
    let last = |s: &State| items(s).last().unwrap().number.clone();
    assert_eq!(last(&s), "Z-49");
    typed(&mut s, "ledger");
    assert_eq!(
        last(&s),
        "Z-49",
        "still fits, so it stays until the next answer"
    );
    typed(&mut s, "ledgerx");
    assert_ne!(last(&s), "Z-49");
}

#[test]
fn an_error_leaves_what_is_on_this_device() {
    let mut s = served();
    open_on(&mut s, "stripe");
    let before = names(&s);
    assert!(!note(&s));
    s.palette_answer(Err("Unavailable".into()));
    assert!(note(&s));
    assert_eq!(names(&s), before);
    // Offline it says so at once, from the first letter.
    s.offline = true;
    open_on(&mut s, "s");
    assert!(note(&s));
}

// ── Submenus ───────────────────────────────────────────────────────────────

#[test]
fn a_submenu_opens_in_the_same_window_and_backspace_goes_back() {
    let mut ui = Ui::at(Screen::Inbox);
    ui.open();
    ui.keys("theme");
    let n = items(ui.s())
        .iter()
        .position(|i| i.id == "look.theme")
        .unwrap();
    for _ in 0..n {
        ui.key(Key::Down);
    }
    let before = ui.s().t.theme;
    ui.key(Key::Enter);
    // `sel` panics when the window is closed.
    let path: Vec<_> = ui.s().palette_path().collect();
    assert_eq!((path, ui.sel()), (vec!["Theme"], 0));
    assert_eq!(ui.s().t.theme, before, "a submenu runs nothing by itself");
    assert_eq!(names(ui.s()).len(), 4);
    assert!(
        titles(&ui.s().results()).is_empty(),
        "the name stands in the field"
    );
    ui.keys("bl");
    assert_eq!(names(ui.s()), ["True Black"]);
    ui.key(Key::Backspace);
    ui.key(Key::Backspace);
    assert_eq!(
        ui.s().palette_path().count(),
        1,
        "the field is only empty now"
    );
    ui.key(Key::Backspace);
    assert_eq!(ui.s().palette_path().count(), 0);
    assert_eq!(
        (&*ui.s().query.text, ui.sel()),
        ("theme", n),
        "back where it was"
    );
    ui.key(Key::Enter);
    ui.keys("light");
    ui.key(Key::Enter);
    assert!(ui.s().ov.is_none());
    assert_eq!(ui.s().t.theme, zack_app::theme::Theme::Light);
}

#[test]
fn a_choice_inside_a_submenu_is_found_from_outside() {
    let mut s = State::mock();
    open_on(&mut s, "cobalt");
    assert_eq!(names(&s)[0], "Accent › Cobalt");
    s.apply(Act::PaletteRun(0));
    assert_eq!(s.t.accent_name, zack_app::theme::Accent::Cobalt);
}

// ── Without a mouse ────────────────────────────────────────────────────────

#[test]
fn focus_returns_to_where_it_was() {
    let mut ui = Ui::new();
    ui.keys("r");
    ui.0.frame(1.0 / 60.0);
    ui.keys("Half a sen");
    ui.open();
    ui.keys("stripe");
    ui.key(Key::Escape);
    ui.0.frame(1.0 / 60.0);
    ui.keys("tence");
    let item = ui.s().item.clone().unwrap();
    assert_eq!(ui.s().reply[&item].text, "Half a sentence");
    // Also after a row that changed something.
    ui.open();
    ui.keys("hide sidebar");
    ui.key(Key::Enter);
    ui.0.frame(1.0 / 60.0);
    assert!(ui.s().mini);
    ui.keys(" more");
    assert_eq!(ui.s().reply[&item].text, "Half a sentence more");
}

#[test]
fn no_focus_is_left_on_the_field_that_is_gone() {
    for row in [None, Some("hide sidebar")] {
        let mut ui = Ui::at(Screen::Issues);
        assert_eq!(ui.focus(), None);
        ui.open();
        assert_eq!(ui.focus().as_deref(), Some("palette-input"));
        if let Some(row) = row {
            ui.keys(row);
            ui.key(Key::Enter);
        } else {
            ui.key(Key::Escape);
        }
        ui.0.frame(1.0 / 60.0);
        assert!(ui.s().ov.is_none());
        ui.keys("c");
        assert!(matches!(ui.s().ov, Some(Overlay::NewIssue)), "{row:?}");
    }
}

#[test]
fn a_row_that_opens_the_sheet_leaves_the_field_behind_it_alone() {
    let mut ui = Ui::new();
    ui.keys("r");
    ui.0.frame(1.0 / 60.0);
    ui.keys("Half");
    ui.open();
    ui.keys("keyboard shortcuts");
    ui.key(Key::Enter);
    ui.0.frame(1.0 / 60.0);
    assert!(matches!(ui.s().ov, Some(Overlay::Keys)));
    ui.keys("xy");
    let item = ui.s().item.clone().unwrap();
    assert_eq!(ui.s().reply[&item].text, "Half");
    ui.key(Key::Escape);
    assert!(ui.s().ov.is_none());
}

/// The window hangs on the row, the property or the selection bar behind Cmd K. Rows with a few
/// values open them inside Cmd K, so this is one that looks through all issues.
#[test]
fn a_menu_out_of_cmd_k_is_on_the_screen_and_picks_with_a_key() {
    let mock = State::mock();
    let free = |i: &&Issue| !i.draft && !i.project.is_empty() && i.subs.is_empty();
    let mut s = State::mock();
    s.apply(Act::Go(Screen::Issues));
    let order = s.order();
    let all = order.iter().filter_map(|id| mock.db.issue(id)).filter(free);
    let ids: Vec<String> = all.take(2).map(|i| i.id.clone()).collect();
    let one = ids[0].clone();
    let project = mock.db.issue(&one).unwrap().project.clone();
    let list = vec![Act::Go(Screen::Issues), Act::Board(false)];
    for (place, acts, ids) in [
        ("list", list.clone(), &ids[..1]),
        (
            "several",
            [list.clone(), ids.iter().cloned().map(Act::Pick).collect()].concat(),
            &ids[..],
        ),
        (
            "open",
            vec![Act::Go(Screen::Issues), Act::Open(one.clone())],
            &ids[..1],
        ),
        (
            "board",
            vec![Act::Go(Screen::Issues), Act::Board(true)],
            &ids[..1],
        ),
        ("project", vec![Act::OpenProject(project)], &ids[..1]),
    ] {
        let mut s = State::mock();
        acts.into_iter().for_each(|a| s.apply(a));
        s.cur.clone_from(&one);
        let mut ui = Ui::of(s, 1440.0, 900.0);
        ui.open();
        ui.keys("blocked by");
        assert_eq!(items(ui.s())[0].id, "issue.blocked_by", "{place}");
        ui.key(Key::Enter);
        ui.0.frame(0.2);
        ui.0.frame(0.2);
        let Some(Overlay::Props(m)) = &ui.s().ov else {
            panic!("{place}: no menu");
        };
        let first = ui.s().choices(m)[0].id.clone();
        let (x, y) = ui.0.find(&format!("choice-{first}")).expect(place);
        assert!(
            (0.0..1440.0).contains(&x) && (0.0..900.0).contains(&y),
            "{place}: the menu stands at {x}, {y}"
        );
        ui.key(Key::Enter);
        assert!(ui.s().ov.is_none(), "{place}");
        let blocks = &ui.s().db.issue(&first).unwrap().blocks;
        assert!(ids.iter().all(|id| blocks.contains(id)), "{place}");
        // The keyboard belongs to the screen again.
        ui.keys("c");
        assert!(matches!(ui.s().ov, Some(Overlay::NewIssue)), "{place}");
    }
}

#[test]
fn copying_from_cmd_k_really_copies() {
    let mut ui = Ui::at(Screen::Issues);
    let copied = |ui: &mut Ui| ui.0.take_copy_request().map(|w| w.to_string());
    ui.open();
    ui.keys("copy link");
    ui.key(Key::Enter);
    let cur = ui.s().cur.clone();
    assert_eq!(copied(&mut ui), Some(format!("zack://issue/{cur}")));
}

// ── The sheet ──────────────────────────────────────────────────────────────

fn event(k: &str) -> KeyEvent {
    let mut mods = Mods::default();
    let mut key = Key::Escape;
    for part in k.split('+') {
        key = match part {
            "shift" => {
                mods.shift = true;
                continue;
            }
            "mod" => {
                mods.cmd = true;
                continue;
            }
            "alt" => {
                mods.alt = true;
                continue;
            }
            "enter" => Key::Enter,
            "escape" => Key::Escape,
            "space" => Key::Text(" ".into()),
            "backspace" => Key::Backspace,
            "up" => Key::Up,
            "down" => Key::Down,
            c if mods.shift => Key::Text(c.to_uppercase()),
            c if mods.cmd => Key::Command(c.chars().next().unwrap()),
            c => Key::Text(c.into()),
        };
    }
    KeyEvent { key, mods }
}
/// What a person could tell apart after a key.
fn look(s: &State) -> String {
    let ov = format!("{:?}", s.ov);
    format!(
        "{:?} {:?} {} {:?} {:?} {} {} {} {:?} {:?} {}",
        s.screen,
        s.open,
        s.cur,
        s.sel,
        s.item,
        s.board,
        s.mini,
        s.contacts.board,
        s.contacts.open,
        s.toast.as_ref().map(|t| &t.text),
        // Texts with a counter or a caret in them differ by nothing a person sees.
        ov.split("text").next().unwrap_or_default()
    )
}

#[test]
fn every_key_on_the_sheet_does_what_stands_beside_it() {
    let project = State::mock().db.projects[0].id.clone();
    let places: Vec<(&str, Vec<Act>)> = vec![
        ("inbox", vec![Act::Go(Screen::Inbox)]),
        ("issues", vec![Act::Go(Screen::Issues)]),
        (
            "open",
            vec![Act::Go(Screen::Issues), Act::Open("Z-42".into())],
        ),
        ("project", vec![Act::OpenProject(project)]),
        ("wiki", vec![Act::OpenPage("payments".into())]),
        ("agents", vec![Act::Go(Screen::Agents)]),
    ];
    for (place, acts) in places {
        let start = || {
            let mut s = State::mock();
            acts.iter().for_each(|a| s.apply(a.clone()));
            Ui::of(s, 1440.0, 900.0)
        };
        let ui = start();
        let sheet = ui.s().sheet();
        let on = actions::current(ui.s());
        let rows: Vec<Action> = [&on, &On::Nothing]
            .iter()
            .flat_map(|on| flat(&actions::rows(ui.s(), on)))
            .collect();
        for (title, keys) in sheet {
            // What works everywhere is pressed in one place.
            let mine = title == "On this screen";
            if !mine && (place != "issues" || !["Everywhere", "Places"].contains(&title)) {
                continue;
            }
            for (name, keys) in keys {
                // `g i` is one shortcut, `1 2 3` are three.
                let presses: Vec<Vec<&str>> = match keys.starts_with("g ") {
                    true => vec![keys.split(' ').collect()],
                    false => keys.split(' ').map(|k| vec![k]).collect(),
                };
                let row = rows.iter().find(|r| r.keys == Some(keys));
                let mut works = false;
                for press in presses {
                    let mut ui = start();
                    let before = look(ui.s());
                    let focus = ui.focus();
                    for k in press {
                        ui.0.key(event(k));
                        ui.0.frame(1.0 / 60.0);
                    }
                    if let Some(r) = row {
                        assert_eq!(r.name, name, "{place}: {keys}");
                        let mut other = start();
                        other.0.update(|s, tx| s.run(r.act.clone(), tx));
                        other.0.frame(1.0 / 60.0);
                        assert_eq!(look(ui.s()), look(other.s()), "{place}: {name}, {keys}");
                    }
                    works |= look(ui.s()) != before || ui.focus() != focus;
                }
                // Esc has nothing to close on an empty screen, and you can go where you are.
                let idle = keys == "escape" || keys.starts_with("g ");
                assert!(works || idle, "{place}: {name}, {keys} does nothing");
            }
        }
    }
}

#[test]
fn the_sheet_begins_with_this_screen() {
    let mut s = State::mock();
    let first = |s: &State| {
        let sheet = s.sheet();
        let (title, keys) = &sheet[0];
        assert_eq!(*title, "On this screen");
        keys.iter().map(|k| k.0.clone()).collect::<Vec<_>>()
    };
    assert!(first(&s).contains(&"Snooze".into()));
    s.apply(Act::Go(Screen::Issues));
    let issues = first(&s);
    assert!(issues.contains(&"Peek".into()) && !issues.contains(&"Snooze".into()));
    let rest = s.sheet();
    let filters = |g: &(&str, Vec<_>)| {
        g.0 != "In the Inbox" && g.1.iter().any(|k: &(String, &str)| k.1 == "f")
    };
    assert_eq!(rest.iter().filter(|g| filters(g)).count(), 1);
    assert!(rest.iter().any(|g| g.0 == "In the Inbox"));
    assert!(!rest.iter().any(|g| g.0 == "On an issue"));
}

// ── Long words, small windows, many issues ─────────────────────────────────

#[test]
fn german_and_long_words_stay_inside() {
    let long = "Zahlungsdienstleisterbenachrichtigungseinstellungen für die Buchhaltung ".repeat(3);
    for size in [(960.0, 600.0), (1200.0, 800.0), (1440.0, 900.0)] {
        let mut s = served();
        s.apply(Act::Go(Screen::Issues));
        for i in &mut s.db.issues {
            i.title = format!("{long}{}", i.id);
        }
        s.db.pages[0].name = long.clone();
        let mut ui = Ui::of(s, size.0, size.1);
        ui.open();
        let check = |ui: &Ui, what: &str| {
            let all = ui.0.elements();
            let find = |k: &str| all.iter().find(|e| e.key.as_deref() == Some(k)).unwrap();
            let [x, y, w, h] = find("dialog").rect;
            assert!(
                x >= 0.0 && x + w <= size.0 && y + h <= size.1,
                "{what} {size:?}"
            );
            for e in all
                .iter()
                .filter(|e| e.path.contains("dialog/") && !e.path.contains("list"))
            {
                let [ex, _, ew, _] = e.rect;
                assert!(
                    ex >= x - 0.5 && ex + ew <= x + w + 0.5,
                    "{what} {}: {:?}",
                    e.path,
                    e.rect
                );
            }
        };
        check(&ui, "empty");
        ui.keys("zahlung");
        let page = ui.s().db.pages[1].clone();
        ui.0.update(|s, _| {
            let id = format!("r-{}", page.id);
            let text = format!("{long} **Zahlung** {long}");
            s.palette_answer(found(vec![hit("page", &id, &page.name, &text)]));
        });
        ui.0.frame(1.0 / 60.0);
        check(&ui, "found");
        assert!(ui.label("pal-0").contains("Zahlung"));
        ui.key(Key::Escape);
        ui.keys("?");
        ui.0.frame(1.0 / 60.0);
        check(&ui, "sheet");
    }
}

#[test]
fn the_first_hits_of_5000_issues_come_within_a_frame() {
    let mut s = State::mock();
    s.db.issues = (0..5000)
        .map(|n| {
            let title = format!("Prüfe Rechnung {n} for the quarterly export of Marin Books");
            Issue::new(&format!("Z-{n}"), &title, Stored::Todo)
        })
        .collect();
    s.apply(Act::OpenPalette);
    for text in ["q", "qu", "rechnung 49", "z-4999", "marin"] {
        // The best of some, because this machine does other things as well.
        let mut best = Duration::MAX;
        for _ in 0..8 {
            s.query = rune::TextEdit::new(text);
            let start = Instant::now();
            s.palette_typed(0.0);
            best = best.min(start.elapsed());
        }
        assert!(items(&s).len() > 1, "{text}");
        // Without optimization everything takes a multiple of what a person waits for.
        let frame = if cfg!(debug_assertions) { 48 } else { 16 };
        println!("{text}: {best:?}");
        assert!(best < Duration::from_millis(frame), "{text}: {best:?}");
    }
    // Drawing does not search again.
    let start = Instant::now();
    for _ in 0..100 {
        assert!(s.results().len() < 60);
    }
    assert!(
        start.elapsed() < Duration::from_millis(400),
        "{:?}",
        start.elapsed()
    );
}
