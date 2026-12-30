//! Projects, milestones and cycles as a person changes them, in the window without a server.
use chrono::NaiveDate;
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use std::sync::Arc;
use zack_app::actions::{self, On};
use zack_app::model::*;
use zack_app::state::plan::{Do, End, Part, Sheet, Tier, read_day, read_days};
use zack_app::state::{Act, Overlay, PTab, Screen, State};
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
/// The day that the timeline counts as `day`.
fn on(ui: &Ui, day: i32) -> NaiveDate {
    ui.s().db.timeline.date(day)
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
fn a_project_prefix_is_set_and_cleared_where_it_stands() {
    let mut ui = Ui::page("checkout");
    for (text, expected) in [("mar", Some("MAR")), ("ZCK", Some("MAR")), ("", None)] {
        ui.click("plan-prefix-text");
        ui.write(text);
        ui.key(Key::Enter);
        assert_eq!(ui.project("checkout").prefix.as_deref(), expected);
    }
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
    let p = ui.project("checkout");
    assert!(p.started);
    assert_eq!(on(&ui, p.from), date(2027, 1, 20));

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
    assert_eq!(on(&ui, beta.day), date(2027, 1, 1));
    let id = beta.id.clone();

    ui.click(&format!("milestone-{id}"));
    ui.choose("Change day");
    ui.write("jan 15");
    ui.key(Key::Enter);
    let day = ui.s().milestone(&id).unwrap().1.day;
    assert_eq!(on(&ui, day), date(2027, 1, 15));

    ui.click(&format!("milestone-{id}"));
    ui.choose("Rename");
    ui.write("Public beta");
    ui.key(Key::Enter);
    assert_eq!(ui.s().milestone(&id).unwrap().1.name, "Public beta");

    ui.click(&format!("milestone-{id}"));
    ui.choose("Close milestone");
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
    assert_eq!(s.plan.text.text, "Cycle 29");
    assert_eq!(
        read_days(&s.plan.days.text, s.db.timeline.date(s.db.timeline.today)),
        Some((date(2027, 1, 18), date(2027, 1, 31)))
    );
    ui.key(Key::Enter);
    let c = ui.s().db.cycles.last().unwrap();
    assert_eq!((c.name.as_str(), c.project.as_str()), ("Cycle 29", ""));
    assert_eq!((c.from, c.to), (78, 91));

    // A project counts its own.
    ui.plan(Do::NewCycle("infra".into()));
    assert_eq!(ui.s().plan.text.text, "Cycle 1");
    ui.key(Key::Enter);
    let own = |s: &State| {
        let mut all = s.db.cycles.iter().filter(|c| c.project == "infra");
        all.next().cloned().unwrap()
    };
    let c = own(ui.s());
    assert_eq!(on(&ui, c.from), date(2026, 12, 28));
    assert!(ui.has(&format!("cycle-{}", c.id)));
    // From there one for everybody.
    ui.plan(Do::NewCycle("infra".into()));
    ui.plan(Do::Own(false));
    assert_eq!(ui.s().plan.text.text, "Cycle 30");

    ui.run(Act::CloseOverlay);
    ui.click(&format!("cycle-{}", c.id));
    ui.choose("Change days");
    ui.write("jan 9 to jan 2");
    ui.key(Key::Enter);
    assert!(ui.text("plan-said").contains("is before the start"));
    assert_eq!(own(ui.s()).from, c.from);
}

#[test]
fn what_is_typed_in_a_form_outlives_whatever_opens_over_it() {
    let mut ui = Ui::page("infra");
    ui.click("new-milestone");
    ui.write("Launch on friday");
    ui.run(Act::Palette);
    assert!(matches!(ui.s().ov, Some(Overlay::Palette { .. })));
    ui.run(Act::CloseOverlay);
    ui.click("new-milestone");
    assert_eq!(ui.s().plan.text.text, "Launch on friday");
    ui.key(Key::Enter);
    assert!(ui.s().ov.is_none());
    let new = ui.project("infra").milestones();
    assert_eq!(new.filter(|m| m.name == "Launch").count(), 1);
    // It was saved, so it is not offered again.
    ui.click("new-milestone");
    assert_eq!(ui.s().plan.text.text, "");
    ui.run(Act::CloseOverlay);

    // Whose cycle it is changes the proposal, not what somebody typed.
    ui.plan(Do::NewCycle("infra".into()));
    ui.write("Hardening");
    ui.plan(Do::Own(false));
    assert_eq!(ui.s().plan.text.text, "Hardening");
    ui.key(Key::Enter);
    let c = ui.s().db.cycles.last().unwrap();
    assert_eq!((c.name.as_str(), c.project.as_str()), ("Hardening", ""));
}

#[test]
fn a_new_name_of_somebody_else_is_not_overwritten_unseen() {
    let mut ui = Ui::page("infra");
    let id = ui.project("infra").ms[0].id.clone();
    let theirs = |ui: &mut Ui, name: &str| {
        let (id, name) = (id.clone(), name.to_string());
        ui.0.update(move |s, _| {
            let p = s.db.projects.row(|p| p.id == "infra").unwrap();
            let m = p.ms.iter_mut().find(|m| m.id == id).unwrap();
            m.name = name;
        });
    };
    let name = |ui: &Ui| ui.s().milestone(&id).unwrap().1.name.clone();
    let rename = || Do::EditMilestone(id.clone(), Part::Name);

    // Enter without a new word says nothing about the name.
    ui.plan(rename());
    theirs(&mut ui, "Theirs");
    ui.key(Key::Enter);
    assert!(ui.s().ov.is_none());
    assert_eq!(name(&ui), "Theirs");

    // Two new names: it asks first.
    ui.plan(rename());
    ui.write("Mine");
    theirs(&mut ui, "Theirs again");
    ui.key(Key::Enter);
    assert!(ui.s().ov.is_some());
    assert_eq!(name(&ui), "Theirs again");
    assert!(ui.toast().contains("Theirs again"));
    ui.key(Key::Enter);
    assert_eq!(name(&ui), "Mine");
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
    assert_eq!(c.dates, "Dec 20 to Jan 9");
    assert!(ui.says("13 days left"));
}

#[test]
fn earlier_cycles_fold_and_count_what_is_done() {
    let mut s = State::mock();
    for i in s.db.issues.iter_mut().map(Arc::make_mut) {
        i.cycle.clear();
    }
    for (n, i) in
        s.db.issues
            .iter_mut()
            .filter(|i| !i.draft)
            .map(Arc::make_mut)
            .take(4)
            .enumerate()
    {
        i.cycle = "c-26".into();
        i.stored = if n < 3 { Stored::Done } else { Stored::Todo };
    }
    // No cycle runs, so the others stand at the top.
    s.db.cycle = None;
    s.db.in_cycle.clear();
    s.db.derive();
    let mut ui = Ui::of(s, 1440.0);
    ui.run(Act::Go(Screen::Projects));
    ui.run(Act::ProjectTab(PTab::Cycles));
    assert!(ui.has("cycles-earlier") && !ui.has("cycle-c-26"));
    ui.click("cycles-earlier");
    assert!(ui.text("cycle-c-26").contains("3 of 4 done"));
}

#[test]
fn a_product_asks_before_it_clears_the_sides() {
    let mut ui = Ui::page("checkout");
    let sided = ui.s().sided("checkout");
    assert!(sided.len() > 1);
    let before = ui.s().db.clone();
    ui.click("plan-kind");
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

/// A project without a milestone has no list of them, and the form hangs on its menu.
#[test]
fn the_first_milestone_and_the_first_cycle_come_from_the_menu() {
    let mut s = State::mock();
    let infra = s.db.projects.iter_mut().find(|p| p.id == "infra").unwrap();
    infra.ms.clear();
    s.db.cycles.clear();
    let mut ui = Ui::of(s, 1440.0);
    ui.run(Act::OpenProject("infra".into()));
    assert!(!ui.has("new-milestone") && !ui.has("own-cycle"));
    ui.click("project-menu");
    ui.choose("New milestone");
    ui.write("Beta friday");
    assert_eq!(ui.text("plan-said"), "Beta, Fri, Jan 1");
    ui.key(Key::Enter);
    assert!(ui.has("new-milestone"), "now there is a list of them");
    ui.click("project-menu");
    ui.choose("New cycle");
    assert!(ui.has("plan-said"), "the form is on screen");
    ui.key(Key::Enter);
    assert!(ui.has("own-cycle"));
}

#[test]
fn every_row_does_something() {
    let ui = Ui::page("infra");
    let m = ui.project("infra").ms[0].id.clone();
    let c = ui.s().db.cycle.clone().unwrap().id;
    for on in [On::Project("infra".into()), On::Milestone(m), On::Cycle(c)] {
        // The first group opens the thing, and here it is open already.
        for r in actions::rows(ui.s(), &on).iter().filter(|r| r.group > 0) {
            let mut ui = Ui::page("infra");
            let seen = |s: &State| {
                (
                    s.db.clone(),
                    format!("{:?} {:?}", s.ov, s.plan.below),
                    s.screen,
                )
            };
            let was = seen(ui.s());
            ui.run(r.act.clone());
            let typing = ui.s().plan.typing.is_some() || ui.s().contacts.on;
            assert!(typing || seen(ui.s()) != was, "{} does nothing", r.name);
        }
    }
}

/// The room between two months is made for the longest name in both languages.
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
    let p = ui.project("infra");
    assert_eq!(on(&ui, p.from), date(2026, 10, 5));
}
