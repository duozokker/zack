//! Projects, milestones and cycles as a person changes them, in the window without a server.
use chrono::{Days, NaiveDate};
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use zack_app::actions::{self, On};
use zack_app::model::*;
use zack_app::state::plan::{Do, End, Sheet, Tier, Zoom, read_day, read_days};
use zack_app::state::{Act, Overlay, PTab, Screen, State};
use zack_app::theme::Bead;
use zack_app::{keys, views};

struct Ui(Runtime<State>);
impl Ui {
    fn new() -> Self {
        Self::of(State::mock(), 1440.0)
    }
    fn of(s: State, w: f32) -> Self {
        let mut rt = Runtime::new(s, views::view, (w, 900.0), Env::new(true, 1.0));
        rt.hooks.on_key_capture = Some(keys::capture);
        rt.frame(0.0);
        rt.frame(0.0);
        Self(rt)
    }
    fn page(project: &str) -> Self {
        let mut ui = Self::new();
        ui.run(Act::OpenProject(project.into()));
        ui
    }
    fn frame(&mut self) {
        self.0.frame(1.0 / 60.0);
        self.0.frame(1.0 / 60.0);
    }
    fn run(&mut self, act: Act) {
        self.0.update(|s, tx| s.run(act, tx));
        self.frame();
    }
    fn plan(&mut self, act: Do) {
        self.run(Act::Plan(act));
    }
    fn press(&mut self, key: Key, mods: Mods) {
        self.0.key(KeyEvent { key, mods });
        self.frame();
    }
    fn key(&mut self, key: Key) {
        self.press(key, Mods::default());
    }
    fn cmd(&mut self, c: char) {
        let mods = Mods {
            cmd: true,
            ..Mods::default()
        };
        self.press(Key::Command(c), mods);
    }
    /// Everything in the focused field gives way to `text`.
    fn write(&mut self, text: &str) {
        self.cmd('a');
        self.key(Key::Backspace);
        for c in text.chars() {
            self.key(Key::Text(c.to_string()));
        }
    }
    fn click(&mut self, key: &str) {
        let at = self.0.find(key);
        let (x, y) = at.unwrap_or_else(|| panic!("{key} is not on screen"));
        self.0.pointer_down(x, y);
        self.0.pointer_up(x, y);
        self.frame();
    }
    /// The line of the open menu with this text.
    fn choose(&mut self, text: &str) {
        let Some(Overlay::Menu(menu)) = &self.s().ov else {
            panic!("no menu for {text}");
        };
        let at = menu.items.iter().position(|i| i.text == text);
        let at = at.unwrap_or_else(|| panic!("{text} is not in the menu"));
        self.run(Act::MenuRun(at));
    }
    fn has(&self, key: &str) -> bool {
        self.0.find(key).is_some()
    }
    fn text(&self, key: &str) -> String {
        let all = self.0.elements();
        let e = all.iter().find(|e| e.key.as_deref() == Some(key));
        let e = e.unwrap_or_else(|| panic!("{key} is not on screen"));
        e.text.clone().or(e.label.clone()).unwrap_or_default()
    }
    fn says(&self, words: &str) -> bool {
        let all = self.0.elements();
        all.iter().any(|e| {
            let texts = [e.text.as_deref(), e.label.as_deref()];
            texts.into_iter().flatten().any(|t| t.contains(words))
        })
    }
    fn s(&self) -> &State {
        &self.0.state
    }
    fn project(&self, id: &str) -> &Project {
        self.s().db.project(id).unwrap()
    }
    fn toast(&self) -> &str {
        self.s().toast.as_ref().map_or("", |t| &t.text)
    }
}
fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

#[test]
fn name_and_goal_are_typed_where_they_stand() {
    let mut ui = Ui::page("checkout");
    ui.click("plan-name-text");
    let all = ui.0.elements();
    let field = all.iter().find(|e| e.focused).and_then(|e| e.key.clone());
    assert_eq!(field.as_deref(), Some("plan-name"));
    ui.write("Card checkout");
    ui.key(Key::Enter);
    let p = ui.project("checkout");
    assert_eq!(p.name, "Card checkout");
    assert_eq!(p.id, "checkout", "the address stays");
    assert_eq!(ui.toast(), "Card checkout renamed");

    ui.click("plan-goal-text");
    ui.write("Pay with one press.");
    // Leaving the field keeps it as well.
    ui.click("plan-lead");
    assert_eq!(ui.project("checkout").goal, "Pay with one press.");
    ui.key(Key::Escape);

    ui.run(Act::Undo { sure: true });
    assert!(ui.project("checkout").goal.starts_with("Take card"));
    ui.run(Act::Undo { sure: true });
    assert_eq!(ui.project("checkout").name, "Checkout");

    // A project always has a name.
    ui.click("plan-name-text");
    ui.write("");
    ui.key(Key::Enter);
    assert_eq!(ui.project("checkout").name, "Checkout");
}

#[test]
fn the_lead_is_picked_on_the_lead() {
    let mut ui = Ui::page("checkout");
    ui.click("plan-lead");
    ui.choose("No lead");
    assert_eq!(ui.project("checkout").lead, "");
    assert!(ui.says("No lead"));
    ui.run(Act::Undo { sure: true });
    assert_eq!(ui.project("checkout").lead, "jonas");
}

#[test]
fn an_end_before_the_start_is_refused_with_both_days() {
    let mut ui = Ui::page("checkout");
    ui.click("plan-start");
    ui.write("jan 20");
    assert!(ui.text("plan-said").contains("Jan 20"));
    ui.key(Key::Enter);
    assert!(ui.s().ov.is_none());
    assert_eq!(ui.project("checkout").start, "Jan 20 2027");

    ui.click("plan-target");
    ui.write("jan 12");
    assert_eq!(
        ui.text("plan-said"),
        "The end, Jan 12, is before the start, Jan 20"
    );
    ui.key(Key::Enter);
    assert!(ui.s().ov.is_some(), "the form stays with the reason");
    assert_eq!(ui.project("checkout").target, "Jan 30");
    ui.write("feb 5");
    ui.key(Key::Enter);
    assert_eq!(ui.project("checkout").target, "Feb 5 2027");

    ui.click("plan-target");
    ui.click("plan-none");
    assert_eq!(ui.project("checkout").target, "");
    assert!(ui.says("No target"));
}

#[test]
fn a_milestone_is_a_name_and_a_day_in_one_line() {
    let mut ui = Ui::page("infra");
    ui.click("new-milestone");
    for c in "Beta friday".chars() {
        ui.key(Key::Text(c.to_string()));
    }
    assert_eq!(ui.text("plan-said"), "Beta, Fri, Jan 1");
    ui.key(Key::Enter);
    let p = ui.project("infra");
    let beta = p.ms.iter().find(|m| m.name == "Beta").unwrap();
    assert_eq!(ui.s().date_at(beta.day), date(2027, 1, 1));
    let id = beta.id.clone();

    ui.click(&format!("milestone-{id}"));
    ui.choose("Change day");
    ui.write("jan 15");
    ui.key(Key::Enter);
    let day = ui.s().milestone(&id).unwrap().1.day;
    assert_eq!(ui.s().date_at(day), date(2027, 1, 15));

    ui.click(&format!("milestone-{id}"));
    ui.choose("Rename");
    ui.write("Public beta");
    ui.key(Key::Enter);
    assert_eq!(ui.s().milestone(&id).unwrap().1.name, "Public beta");

    ui.click(&format!("milestone-{id}"));
    ui.choose("Archive");
    assert!(ui.s().milestone(&id).is_none());
    ui.run(Act::Undo { sure: true });
    assert_eq!(ui.s().milestone(&id).unwrap().1.name, "Public beta");

    // Without a day it goes behind the others.
    ui.click("new-milestone");
    ui.write("Someday");
    ui.key(Key::Enter);
    assert_eq!(ui.project("infra").undated[0].name, "Someday");
    // A day alone is no milestone.
    ui.click("new-milestone");
    ui.write("friday");
    ui.key(Key::Enter);
    assert!(ui.s().ov.is_some());
    assert_eq!(ui.text("plan-said"), "Give it a name as well");
}

#[test]
fn enter_takes_the_next_two_weeks_as_a_cycle() {
    let mut ui = Ui::new();
    ui.run(Act::Go(Screen::Projects));
    ui.run(Act::ProjectTab(PTab::Cycles));
    ui.click("new-cycle");
    let s = ui.s();
    assert_eq!(s.plan.text.text, "Cycle 28");
    assert_eq!(
        read_days(&s.plan.days.text, s.today()),
        Some((date(2027, 1, 4), date(2027, 1, 17)))
    );
    ui.key(Key::Enter);
    let c = ui.s().db.cycles.last().unwrap();
    assert_eq!((c.name.as_str(), c.project.as_str()), ("Cycle 28", ""));
    assert_eq!((c.from, c.to), (64, 77));

    // A project counts its own.
    ui.plan(Do::NewCycle("infra".into()));
    assert_eq!(ui.s().plan.text.text, "Cycle 1");
    ui.key(Key::Enter);
    let own = |s: &State| {
        let mut all = s.db.cycles.iter().filter(|c| c.project == "infra");
        all.next().cloned().unwrap()
    };
    let c = own(ui.s());
    assert_eq!(ui.s().date_at(c.from), date(2026, 12, 28));
    assert!(ui.has(&format!("cycle-{}", c.id)));
    // From there one for everybody.
    ui.plan(Do::NewCycle("infra".into()));
    ui.plan(Do::Own(false));
    assert_eq!(ui.s().plan.text.text, "Cycle 29");

    ui.run(Act::CloseOverlay);
    ui.click(&format!("cycle-{}", c.id));
    ui.choose("Change days");
    ui.write("jan 9 to jan 2");
    ui.key(Key::Enter);
    assert!(ui.text("plan-said").contains("is before the start"));
    assert_eq!(own(ui.s()).from, c.from);
}

#[test]
fn a_cycle_over_new_year_runs_on_both_sides_of_it() {
    let today = date(2026, 12, 27);
    let days = read_days("dec 28 to jan 10", today).unwrap();
    assert_eq!(days, (date(2026, 12, 28), date(2027, 1, 10)));
    // The start has passed by then, and still means last year.
    let days = read_days("Dec 28 to Jan 10", date(2027, 1, 5)).unwrap();
    assert_eq!(days, (date(2026, 12, 28), date(2027, 1, 10)));
    assert_eq!(read_day("28.12.", today), Some(date(2026, 12, 28)));

    let mut ui = Ui::new();
    let id = ui.s().db.cycle.clone().unwrap().id;
    ui.run(Act::Go(Screen::Projects));
    ui.run(Act::ProjectTab(PTab::Cycles));
    ui.click(&format!("cycle-{id}"));
    ui.choose("Change days");
    ui.write("dec 20 to jan 9");
    ui.key(Key::Enter);
    let c = ui.s().db.cycle.clone().unwrap();
    assert_eq!(
        (c.dates.as_str(), c.note.as_str()),
        ("Dec 20 to Jan 9", "13 days left")
    );
}

#[test]
fn earlier_cycles_fold_and_count_what_is_done() {
    let mut s = State::mock();
    for (n, i) in
        s.db.issues
            .iter_mut()
            .filter(|i| !i.draft)
            .take(4)
            .enumerate()
    {
        i.cycle = "cycle-26".into();
        i.stored = if n < 3 { Stored::Done } else { Stored::Todo };
    }
    // No cycle runs, so the others stand at the top.
    s.db.cycle = None;
    s.db.in_cycle.clear();
    s.db.derive();
    let mut ui = Ui::of(s, 1440.0);
    ui.run(Act::Go(Screen::Projects));
    ui.run(Act::ProjectTab(PTab::Cycles));
    assert!(ui.has("cycles-earlier") && !ui.has("cycle-cycle-26"));
    ui.click("cycles-earlier");
    assert!(ui.text("cycle-cycle-26").contains("3 of 4 done"));
}

#[test]
fn a_product_asks_before_it_clears_the_sides() {
    let mut ui = Ui::page("checkout");
    let sided = ui.s().sided("checkout");
    assert!(sided.len() > 1);
    let before = ui.s().db.clone();
    ui.click("project-menu");
    ui.choose("Kind…");
    ui.choose("Company");
    let Some(Overlay::Plan(Sheet::Sides { .. })) = ui.s().ov else {
        panic!("it has to ask")
    };
    let asked = format!(
        "{} issues are marked Sales or Product. Clear them?",
        sided.len()
    );
    assert_eq!(ui.text("plan-said"), asked);
    assert_eq!(ui.project("checkout").tier, "produkt");
    ui.key(Key::Enter);
    assert_eq!(ui.project("checkout").tier, "firma");
    assert!(ui.s().sided("checkout").is_empty() && !ui.project("checkout").product);
    // One Undo for both.
    ui.run(Act::Undo { sure: true });
    assert_eq!(ui.s().db, before);

    // Nothing stands in the way of the others.
    ui.plan(Do::Kind("infra".into(), Tier::Consulting));
    assert!(ui.s().ov.is_none());
    assert_eq!(ui.project("infra").tier, "beratung");
}

#[test]
fn an_archived_project_leaves_the_lists_and_comes_back() {
    let mut ui = Ui::page("importer");
    let place = |ui: &Ui| ui.s().db.active().position(|p| p.id == "importer");
    let (was, before) = (place(&ui), ui.s().db.issues.clone());
    let held = |ui: &Ui| ui.s().pool().iter().any(|i| i.project == "importer");
    ui.plan(Do::Archive("importer".into()));
    assert_eq!(
        (ui.s().screen, ui.s().proj.clone()),
        (Screen::Projects, None)
    );
    assert_eq!(ui.toast(), "Importer archived");
    assert!(!ui.has("project-importer"));
    assert_eq!(ui.s().db.issues, before, "its issues stay as they are");
    ui.run(Act::Go(Screen::Issues));
    assert!(!held(&ui));

    ui.run(Act::Go(Screen::Projects));
    assert_eq!(ui.text("projects-archived"), "1 archived");
    ui.click("projects-archived");
    ui.click("project-importer");
    assert!(ui.has("plan-restore") && !ui.has("new-milestone") && !ui.has("plan-name-text"));
    ui.click("plan-restore");
    assert_eq!(place(&ui), was);
    ui.run(Act::Go(Screen::Issues));
    assert!(held(&ui));
}

#[test]
fn a_project_that_stepped_aside_says_since_when() {
    let mut s = State::mock();
    s.db.projects[1].archived = true;
    s.db.projects[1].quiet = true;
    s.db.projects[1].quiet_since = "Dec 12".into();
    let mut ui = Ui::of(s, 1200.0);
    ui.run(Act::Go(Screen::Projects));
    ui.click("projects-archived");
    assert!(ui.says("quiet since Dec 12"));
    ui.click("restore-importer");
    let p = ui.project("importer");
    assert!(!p.archived && !p.quiet && p.quiet_since.is_empty());
}

#[test]
fn an_open_question_comes_before_the_archive() {
    let mut ui = Ui::page("checkout");
    let issue = ui.s().db.inbox.iter().map(|a| a.issue.clone());
    let issue = issue.into_iter().find(|i| {
        let i = ui.s().db.issue(i);
        i.is_some_and(|i| i.project == "checkout")
    });
    let issue = issue.unwrap();
    ui.click("project-menu");
    ui.choose(&format!("Answer the question on {issue} first"));
    assert!(!ui.project("checkout").archived);
    assert_eq!(ui.s().screen, Screen::Inbox);
}

#[test]
fn every_row_does_something() {
    let ids = |ui: &Ui, on: On| -> Vec<&'static str> {
        let rows = actions::rows(ui.s(), &on);
        rows.iter().map(|r| r.id).collect()
    };
    let ui = Ui::page("infra");
    let m = ui.project("infra").ms[0].id.clone();
    let all = ids(&ui, On::Project("infra".into()));
    for id in ["edit", "kind", "milestone", "cycle", "archive"] {
        assert!(all.contains(&&*format!("project.{id}")), "{id} in {all:?}");
    }
    assert_eq!(
        ids(&ui, On::Milestone(m)),
        ["milestone.rename", "milestone.day", "milestone.archive"]
    );
    assert_eq!(
        ids(&ui, On::Cycle("cycle-27".into())),
        ["cycle.rename", "cycle.days", "cycle.archive"]
    );
    for on in [On::Project("infra".into()), On::Cycle("cycle-27".into())] {
        // The first group opens the thing, and here it is open already.
        for r in actions::rows(ui.s(), &on).iter().filter(|r| r.group > 0) {
            let mut ui = Ui::page("infra");
            let seen = |s: &State| (s.db.clone(), format!("{:?}", s.ov), s.screen);
            let was = seen(ui.s());
            ui.run(r.act.clone());
            let typing = ui.s().plan.typing.is_some() || ui.s().contacts.on;
            assert!(typing || seen(ui.s()) != was, "{} does nothing", r.id);
        }
    }
}

#[test]
fn the_roadmap_fits_at_every_zoom() {
    let full = || {
        let mut s = State::mock();
        let far = s.today() + Days::new(730);
        s.db.projects[1].target = far.format("%b %-d %Y").to_string();
        s.db.projects[1].to = s.day_at(far);
        for n in 0..40 {
            // Without a date.
            let name = format!("A project with quite a long name {n}");
            let p = Project::new(&format!("p{n}"), &name, Bead::Slate);
            s.db.projects.push(p);
        }
        s
    };
    for w in [960.0, 1200.0, 1440.0] {
        let mut ui = Ui::of(full(), w);
        ui.run(Act::Go(Screen::Projects));
        ui.run(Act::ProjectTab(PTab::Roadmap));
        for z in Zoom::ALL {
            ui.plan(Do::Zoom(z));
            assert_eq!(ui.s().months().0.len(), z.months() as usize);
            // Until everything has found its new place.
            for _ in 0..60 {
                ui.0.frame(1.0 / 30.0);
            }
            let all = ui.0.elements();
            let of = |start: &str| {
                let found = all.iter().filter(|e| !e.exiting).filter(|e| {
                    let key = e.key.as_deref().unwrap_or_default();
                    key.starts_with(start)
                });
                found.map(|e| e.rect).collect::<Vec<_>>()
            };
            let months = of("month-");
            assert!(months.len() >= 2, "{z:?} at {w}");
            for m in months.windows(2) {
                let room = m[1][0] - m[0][0];
                assert!(
                    room >= views::projects::MONTH_W - 0.5,
                    "{z:?} at {w}: {months:?} in {:?}",
                    of("chart")
                );
            }
            for r in months.iter().chain(&of("band-")) {
                assert!(r[0] >= 0.0 && r[0] + r[2] <= w + 0.5, "{z:?} at {w}: {r:?}");
            }
        }
    }
}

/// The room between two months is made for the longest name in both languages.
#[test]
fn german_month_names_fit_as_well() {
    const NAMES: [&str; 12] = [
        "Jan.", "Febr.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.",
        "Dez.",
    ];
    fn view(_: &(), _: &mut rune::Cx<()>) -> rune::El {
        use views::widgets::{META, txt};
        let ink = rune::Color::BLACK;
        rune::row().children(NAMES.map(|n| txt(n, META, ink).key(n)))
    }
    let mut rt = Runtime::new((), view, (1200.0, 100.0), Env::new(true, 1.0));
    rt.frame(0.0);
    for n in NAMES {
        let all = rt.elements();
        let e = all.iter().find(|e| e.key.as_deref() == Some(n)).unwrap();
        // 8 stand before the name.
        assert!(
            e.rect[2] + 8.0 <= views::projects::MONTH_W,
            "{n}: {}",
            e.rect[2]
        );
    }
}

#[test]
fn the_zoom_is_remembered() {
    let dir = std::env::temp_dir().join(format!("zack-plan-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let prefs = || State::mock().with_prefs(dir.join("prefs.json"));
    let mut s = prefs();
    assert_eq!(s.zoom(), Zoom::Half);
    s.apply(Act::Plan(Do::Zoom(Zoom::Year)));
    assert_eq!(prefs().zoom(), Zoom::Year);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_empty_workspace_says_what_to_do() {
    let mut s = State::mock();
    s.db.projects.clear();
    s.db.cycles.clear();
    s.db.cycle = None;
    let mut ui = Ui::of(s, 1200.0);
    ui.run(Act::Go(Screen::Projects));
    assert!(ui.says("No projects yet") && ui.has("new-project"));
    ui.run(Act::ProjectTab(PTab::Roadmap));
    assert!(ui.has("new-project"));
    ui.run(Act::ProjectTab(PTab::Cycles));
    assert!(ui.says("No cycles yet") && ui.has("new-cycle"));
}

#[test]
fn days_that_passed_are_read_too() {
    let today = date(2026, 12, 27);
    assert_eq!(read_day("oct 5", today), Some(date(2026, 10, 5)));
    assert_eq!(read_day("2026-03-01", today), Some(date(2026, 3, 1)));
    assert_eq!(read_day("someday", today), None);
    assert_eq!(read_day("beta friday", today), None);
    let mut ui = Ui::page("infra");
    ui.plan(Do::Day("infra".into(), End::Start));
    ui.write("oct 5");
    ui.key(Key::Enter);
    assert_eq!(ui.project("infra").start, "Oct 5 2026");
}

#[test]
fn a_year_stands_only_where_a_day_could_be_another() {
    let mut ui = Ui::page("infra");
    let day = |ui: &Ui, n: i64| ui.s().say_day(ui.s().today() + chrono::Duration::days(n));
    // Today is Dec 27 2026.
    assert_eq!(day(&ui, 18), "Jan 14");
    assert_eq!(day(&ui, -60), "Oct 28");
    assert_eq!(day(&ui, 365), "Dec 27 2027");
    assert_eq!(day(&ui, -300), "Mar 2 2026");
    // Nothing to count is said in words.
    ui.0.update(|s, _| s.db.issues.clear());
    ui.0.frame(1.0 / 30.0);
    assert!(ui.says("No issues") && !ui.says("0 of 0 done"));
}
