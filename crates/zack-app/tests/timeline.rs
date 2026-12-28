//! The roadmap from quarters down to days, driven with real pinches, wheels, keys and drags.
use rune::{Env, Key, KeyEvent, MagnifyEvent, Mods, Runtime, WheelEvent};
use zack_app::model::*;
use zack_app::state::{Act, PTab, Screen, State};
use zack_app::{keys, views};

const SIZES: [(f32, f32); 3] = [(960.0, 600.0), (1280.0, 800.0), (1440.0, 900.0)];

struct Ui(Runtime<State>, f64);
impl Ui {
    fn new(size: (f32, f32)) -> Self {
        Self::with(size, |_| {})
    }
    fn with(size: (f32, f32), change: impl FnOnce(&mut State)) -> Self {
        let mut s = State::mock();
        s.apply(Act::Go(Screen::Projects));
        s.apply(Act::ProjectTab(PTab::Roadmap));
        change(&mut s);
        let mut rt = Runtime::new(s, views::view, size, Env::new(true, 1.0));
        rt.hooks.on_key_capture = Some(keys::capture);
        let mut ui = Self(rt, 0.0);
        ui.frames();
        ui
    }
    fn frames(&mut self) {
        for _ in 0..3 {
            self.1 += 1.0 / 60.0;
            self.0.frame(self.1);
        }
    }
    fn key(&mut self, key: Key) {
        let mods = Mods::default();
        self.0.key(KeyEvent { key, mods });
        self.frames();
    }
    fn keys(&mut self, text: &str) {
        text.chars().for_each(|c| self.key(Key::Text(c.into())));
    }
    fn rect(&self, key: &str) -> [f32; 4] {
        let all = self.0.elements();
        let e = all.iter().find(|e| e.key.as_deref() == Some(key));
        e.unwrap_or_else(|| panic!("no {key}")).rect
    }
    fn labels(&self) -> Vec<String> {
        self.0
            .elements()
            .iter()
            .filter_map(|e| e.label.clone())
            .collect()
    }
    /// Where a day is in the window.
    fn at(&self, day: i32) -> f32 {
        let ([x, _, w, _], span) = (self.rect("chart"), self.0.state.span);
        x + w * (day as f32 - span.from) / span.days
    }
    /// The names on the scale and today, from left to right.
    fn scale(&self) -> Vec<(String, [f32; 4])> {
        let [x, y, w, _] = self.rect("chart");
        let all = self.0.elements();
        let on = |r: [f32; 4]| r[1] < y + 28.0 && r[1] >= y && r[0] >= x && r[0] < x + w;
        let named = all.iter().filter(|e| on(e.rect));
        let mut names: Vec<_> = named
            .filter_map(|e| Some((e.text.clone()?, e.rect)))
            .collect();
        names.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
        names
    }
    fn target(&self) -> (Option<i32>, String) {
        let p = self.0.state.db.project("checkout").unwrap();
        (p.to, p.target.clone())
    }
    /// Takes the end of the bar of Checkout to another day and holds it there.
    fn pull(&mut self, day: i32) -> (f32, f32) {
        let [x, y, w, _] = self.rect("end-checkout");
        // Above the milestone that stands on the same day.
        let (from, y) = (x + w / 2.0, y + 3.0);
        let to = from + self.at(day) - self.at(self.target().0.unwrap());
        self.0.pointer_move(from, y);
        self.0.pointer_down(from, y);
        for n in 1..=4 {
            self.0.pointer_move(from + (to - from) * n as f32 / 4.0, y);
            self.frames();
        }
        (to, y)
    }
}

#[test]
fn a_pinch_keeps_the_day_under_the_pointer() {
    for size in SIZES {
        let mut ui = Ui::new(size);
        let (before, y) = (ui.at(74), ui.rect("chart")[1] + 60.0);
        for delta in [0.5, 0.5, 0.5, -0.3, 0.2] {
            ui.0.magnify_event(MagnifyEvent::new(delta).at(before, y));
            ui.frames();
            assert!((ui.at(74) - before).abs() < 0.5, "{size:?} {}", ui.at(74));
        }
        assert!(ui.0.state.span.days < 60.0);
    }
}

#[test]
fn plus_and_minus_go_from_quarters_to_days() {
    for size in SIZES {
        let mut ui = Ui::new(size);
        ui.keys("----------");
        assert_eq!(ui.0.state.span.days, 731.0);
        let names: Vec<String> = ui.scale().into_iter().map(|n| n.0).collect();
        assert!(
            names.iter().any(|n| n == "2027" || n == "2026"),
            "{names:?}"
        );
        assert!(names.iter().any(|n| n.starts_with('Q')), "{names:?}");
        ui.keys("++++++++++++++++");
        assert_eq!(ui.0.state.span.days, 7.0);
        assert!(ui.scale().len() >= 5, "{size:?}: {:?}", ui.scale());
    }
}

#[test]
fn no_two_names_on_the_scale_touch() {
    for size in SIZES {
        let mut ui = Ui::new(size);
        ui.keys("----------");
        for step in 0..60 {
            let names = ui.scale();
            assert!(names.len() > 1, "{size:?} step {step}: {names:?}");
            let [x, _, w, _] = ui.rect("panel");
            let last = names.last().unwrap();
            let ends = last.1[0] + last.1[2];
            assert!(ends <= x + w, "{size:?} step {step}: {last:?} is cut");
            for pair in names.windows(2) {
                let (a, b) = (&pair[0], &pair[1]);
                assert!(
                    a.1[0] + a.1[2] <= b.1[0],
                    "{size:?} step {step}: {a:?} {b:?}"
                );
            }
            // Around today, where its own name is in the way.
            let (x, y) = (ui.at(56), ui.rect("chart")[1] + 60.0);
            ui.0.magnify_event(MagnifyEvent::new(0.08).at(x, y));
            ui.frames();
        }
    }
}

#[test]
fn a_wheel_to_the_side_and_the_arrows_move_the_days() {
    let mut ui = Ui::new(SIZES[1]);
    let [x, y, w, _] = ui.rect("chart");
    let (at, x, y) = (ui.at(74), x + w / 2.0, y + 60.0);
    ui.0.wheel_event(WheelEvent::new(-40.0, 0.0).at(x, y));
    ui.frames();
    assert!((ui.at(74) - at + 40.0).abs() < 1.0, "{}", ui.at(74));
    // Up and down belong to the page.
    let span = ui.0.state.span;
    ui.0.wheel_event(WheelEvent::new(0.0, -40.0).at(x, y));
    ui.frames();
    assert_eq!(ui.0.state.span, span);
    ui.key(Key::Left);
    assert!(ui.0.state.span.from < span.from);
    // Nobody gets lost in years without anything.
    (0..60).for_each(|_| ui.key(Key::Right));
    let span = ui.0.state.span;
    assert!(span.from + span.days / 2.0 <= 151.5, "{span:?}");
}

#[test]
fn the_end_of_a_bar_sets_the_date_and_undo_brings_it_back() {
    for size in SIZES {
        let mut ui = Ui::new(size);
        let before = ui.target();
        let (x, y) = ui.pull(100);
        assert_eq!(ui.target(), before, "nothing is saved while it is held");
        let all = ui.0.elements();
        assert!(all.iter().any(|e| e.text.as_deref() == Some("Feb 9")));
        ui.0.pointer_up(x, y);
        ui.frames();
        assert_eq!(ui.target(), (Some(100), "Feb 9 2027".into()));
        assert!(ui.0.state.proj.is_none(), "it opens nothing");
        ui.keys("z");
        assert_eq!(ui.target(), before);
    }
}

#[test]
fn escape_leaves_the_date_alone() {
    let mut ui = Ui::new(SIZES[1]);
    let before = ui.target();
    let (x, y) = ui.pull(100);
    ui.key(Key::Escape);
    ui.0.pointer_up(x, y);
    ui.frames();
    assert_eq!((ui.target(), &ui.0.state.drag), (before, &None));
}

#[test]
fn due_issues_of_one_day_stand_apart_and_open() {
    let mut ui = Ui::with(SIZES[1], |s| {
        let due = s.db.issue("Z-58").unwrap().due.clone();
        let project = s.db.issue("Z-58").unwrap().project.clone();
        let more = s.db.issues.iter_mut().filter(|i| i.st == St::Todo).take(2);
        more.for_each(|i| (i.due, i.project) = (due.clone(), project.clone()));
        s.show_span(Span {
            from: 55.0,
            days: 7.0,
        });
    });
    let all = ui.0.elements();
    let dots = all
        .iter()
        .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("due-")));
    let mut dots: Vec<_> = dots.map(|e| e.rect).collect();
    dots.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert!(dots.len() > 1, "{dots:?}");
    assert!(dots.windows(2).all(|d| d[0][0] + d[0][2] <= d[1][0] + 0.5));
    let [x, y, w, h] = ui.rect("due-Z-58");
    ui.0.pointer_down(x + w / 2.0, y + h / 2.0);
    ui.0.pointer_up(x + w / 2.0, y + h / 2.0);
    ui.frames();
    assert_eq!(ui.0.state.open.as_deref(), Some("Z-58"));
}

#[test]
fn a_gap_ends_where_something_is_due() {
    let gap = "Nothing due, Jan 23 to Feb 20";
    let mut ui = Ui::new(SIZES[1]);
    assert!(ui.labels().iter().any(|l| l == gap), "{:?}", ui.labels());
    ui.0.update(|s, tx| {
        tx.instant();
        let i = s.db.issue_mut("Z-58").unwrap();
        i.project = "mobile".into();
        i.due.as_mut().unwrap().day = 97;
    });
    ui.frames();
    assert!(!ui.labels().iter().any(|l| l == gap));
}
