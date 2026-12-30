//! The map: what stands on it, what a press opens, and that nothing moves without something having
//! happened.
use chrono::{TimeDelta, Utc};
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use zack_app::map::{End, Gate, Kind, Plan, Row, World};
use zack_app::model::*;
use zack_app::scenes::map::{company, long};
use zack_app::state::map::{MapAct, Runs};
use zack_app::state::{AccessTab, Act, AgentTab, Overlay, Screen, State};
use zack_app::sync::News;
use zack_app::{demo, keys, views};
use zack_proto::access::{self, Access, End as Ends, Receiver, Stands, Thing, What};
use zack_proto::{Id, Level};

const DT: f64 = 1.0 / 60.0;
const SIZES: [usize; 5] = [0, 3, 12, 60, 200];

struct Ui(Runtime<State>);
impl Ui {
    fn new(db: Db) -> Self {
        Self::sized(db, 1440.0, 900.0)
    }
    fn sized(db: Db, w: f32, h: f32) -> Self {
        let mut s = State::mock();
        s.freeze();
        s.replace_db(db);
        // What the server says about computers and services has its own tests below.
        s.allowed = Some(Default::default());
        let mut rt = Runtime::new(s, views::view, (w, h), Env::new(true, 1.0));
        rt.hooks.on_key_capture = Some(keys::capture);
        rt.poll = Some(State::poll);
        rt.enable_key_warnings();
        // As in a window: what no input asked for shows at once, unless it says otherwise.
        rt.core_mut().enable_motion_needs_cause();
        let mut ui = Self(rt);
        ui.act(Act::AccessTab(AccessTab::Map));
        ui.settle();
        ui
    }
    fn act(&mut self, act: Act) {
        self.0.update(|s, tx| s.run(act, tx));
        self.0.frame(DT);
    }
    fn settle(&mut self) {
        for _ in 0..240 {
            if !self.0.frame(DT) {
                return;
            }
        }
        panic!("something never stops moving");
    }
    /// News from the server, as the app hears them.
    fn news(&mut self, change: impl FnOnce(&mut Db)) {
        let mut db = self.0.state.db.clone();
        change(&mut db);
        self.0.state.replace_db(db);
        self.0.update(|s, tx| {
            let now = tx.clock();
            s.poll(now, tx);
        });
        self.0.frame(DT);
    }
    fn key(&mut self, key: Key) {
        let mods = Mods::default();
        self.0.key(KeyEvent { key, mods });
        self.0.frame(DT);
    }
    fn has(&self, key: &str) -> bool {
        self.0.find(key).is_some()
    }
    fn click(&mut self, key: &str) {
        let at = self.0.find(key);
        let (x, y) = at.unwrap_or_else(|| panic!("{key} is not on screen"));
        self.0.pointer_down(x, y);
        self.0.pointer_up(x, y);
        self.0.frame(DT);
    }
    fn says(&self, words: &str) -> bool {
        let all = self.0.elements();
        all.iter().any(|e| e.text.as_deref() == Some(words))
    }
    fn focus(&self) -> Option<String> {
        let all = self.0.elements();
        all.iter().find(|e| e.focused)?.key.clone()
    }
    fn world(&self) -> World {
        World::of(&self.0.state.db, &[])
    }
    /// The server's clock goes on, and nothing comes in.
    fn pass(&mut self, seconds: i64) {
        self.0.state.db.clock.0.as_mut().unwrap().0 += TimeDelta::seconds(seconds);
        self.0.frame(seconds as f64);
    }
    /// What goes stays for a moment.
    fn gone(&mut self) {
        self.0.frame(0.5);
        self.settle();
    }
    fn hears(&mut self, news: Vec<News>) {
        self.0.update(|s, tx| {
            let now = tx.clock();
            if s.receive(news, now) {
                tx.instant();
            }
            s.poll(now, tx);
        });
        self.0.frame(DT);
    }
    /// Something whose words contain this.
    fn tells(&self, words: &str) -> bool {
        let all = self.0.elements();
        let has = |t: &Option<String>| t.as_ref().is_some_and(|t| t.contains(words));
        all.iter().any(|e| has(&e.text))
    }
    fn name(&self, key: &str) -> String {
        let all = self.0.elements();
        let e = all.iter().find(|e| e.key.as_deref() == Some(key));
        e.and_then(|e| e.accessible_name.clone())
            .unwrap_or_default()
    }
    /// Pieces of light in the picture.
    fn lights(&self) -> usize {
        let all = self.0.elements();
        let key =
            |e: &&rune::ElementInfo| e.key.as_deref().is_some_and(|k| k.starts_with("light-"));
        all.iter().filter(key).count()
    }
}
/// An agent that works says something.
fn speak(db: &mut Db, id: &str) {
    let now = db.now();
    let a = db.agent_mut(id).unwrap();
    (a.heard, a.moved) = (Some(now), Some(now));
}
/// Nothing is on its way but this one key, for so many seconds.
fn one_key(seconds: i64) -> Db {
    let mut db = company(12);
    (db.inbox, db.handed) = (vec![].into(), vec![]);
    let ids: Vec<String> = db.agents.iter().map(|a| a.id.clone()).collect();
    for id in ids {
        db.agent_mut(&id).unwrap().state = AgentState::Idle;
    }
    let mut lease = db.leases[0].clone();
    lease.until = Some(db.now() + TimeDelta::seconds(seconds));
    lease.used = None;
    db.leases = vec![lease].into();
    db
}

#[test]
fn an_idle_map_draws_no_frame() {
    for points in SIZES {
        let mut ui = Ui::new(company(points));
        let before = ui.0.stats.commits;
        for n in 0..100 {
            assert!(
                !ui.0.frame(0.1),
                "{points} points still draw after {n} tenths"
            );
        }
        assert_eq!(ui.0.stats.commits, before, "{points} points");
        assert_eq!(ui.lights(), 0, "{points} points");
    }
}

#[test]
fn one_event_is_one_light_and_then_nothing_moves() {
    let mut ui = Ui::new(company(12));
    let who = ui.0.state.db.agents[1].id.clone();
    ui.news(|db| speak(db, &who));
    let road = ui.0.state.map.lights.iter().map(|l| l.road.clone());
    let road: Vec<String> = road.collect();
    assert_eq!(road.len(), 1, "{road:?}");
    assert!(road[0].contains(&who));
    assert_eq!(ui.lights(), 10);
    // More of the same while it runs only sets the time again.
    ui.news(|db| speak(db, &who));
    assert_eq!(ui.0.state.map.lights.len(), 1);
    // A round that brings nothing new.
    ui.news(|_| {});
    assert_eq!(ui.0.state.map.lights.len(), 1);
    ui.settle();
    ui.0.frame(2.0);
    ui.settle();
    assert_eq!((ui.0.state.map.lights.len(), ui.lights()), (0, 0));
    ui.news(|_| {});
    assert_eq!(ui.lights(), 0, "old news lit a road");
    ui.news(|db| speak(db, &who));
    assert_eq!(ui.lights(), 10, "the next event has a light of its own");
}

#[test]
fn what_happened_while_nobody_looked_is_no_news() {
    let mut ui = Ui::new(company(12));
    let who = ui.0.state.db.agents[1].id.clone();
    ui.act(Act::AccessTab(AccessTab::List));
    ui.news(|db| speak(db, &who));
    ui.act(Act::AccessTab(AccessTab::Map));
    assert_eq!(ui.lights(), 0);
    // The connection was gone, and now everything comes at once.
    ui.0.state.offline = true;
    ui.news(|_| {});
    ui.0.state.offline = false;
    ui.news(|db| speak(db, &who));
    assert_eq!(ui.lights(), 0);
    // Something from this morning that only now arrives.
    ui.news(|db| {
        let a = db.agents[2].id.clone();
        db.agent_mut(&a).unwrap().moved = Some(Utc::now() - TimeDelta::hours(3));
    });
    assert_eq!(ui.lights(), 0);
}

#[test]
fn with_less_motion_the_same_picture_has_no_light() {
    let mut ui = Ui::new(company(12));
    ui.0.set_system_reduced_motion(true);
    ui.settle();
    let who = ui.0.state.db.agents[1].id.clone();
    ui.news(|db| speak(db, &who));
    assert_eq!(ui.lights(), 0);
    assert!(!ui.0.frame(DT), "something moves");
    assert_eq!(
        ui.0.state.map.lights.len(),
        0,
        "a light nobody sees has no timer either"
    );
}

#[test]
fn a_released_key_is_there_in_the_next_frame_and_gone_when_it_ends() {
    let mut ui = Ui::new(company(12));
    let (who, from) = (ui.0.state.db.agents[2].id.clone(), "Postgres".to_string());
    let road = format!("keys:{who}:{from}");
    assert!(!ui.has(&road));
    let lease = Lease {
        id: "new".into(),
        key: "POSTGRES_KEY".into(),
        who,
        from,
        min: 60,
        until: Some(Utc::now() + TimeDelta::seconds(3630)),
        given: Some(60),
        ..Lease::default()
    };
    ui.news(|db| db.leases.push(lease));
    assert!(ui.has(&road) && ui.has(&format!("gate-{road}")));
    assert!(ui.says("1 h"));
    let new = &ui.0.state.map.lights;
    assert!(matches!(new[0].runs, Runs::Opens), "nobody used it yet");
    assert_eq!(new.len(), 1);
    ui.settle();
    ui.news(|db| db.leases.retain(|l| l.id != "new"));
    assert!(!ui.has(&road) && !ui.has(&format!("gate-{road}")));
}

#[test]
fn everything_has_a_name_and_can_be_pressed() {
    for points in [3, 12, 60] {
        let ui = Ui::new(company(points));
        let w = ui.world();
        let all = ui.0.elements();
        let gates = w.roads.iter().filter(|r| r.gate != Gate::Free);
        let keys = w.spots.iter().map(|s| s.id.clone());
        let keys = keys.chain(w.roads.iter().map(|r| r.id.clone()));
        for key in keys.chain(gates.map(|r| format!("gate-{}", r.id))) {
            // A long column folds what is quiet.
            let Some(e) = all.iter().find(|e| e.key.as_ref() == Some(&key)) else {
                assert!(points == 60 && w.spot(&key).is_some(), "{key} is missing");
                continue;
            };
            assert!(e.focusable, "{key}");
            let name = e.accessible_name.clone().unwrap_or_default();
            assert!(name.len() > 3, "{key} is called “{name}”");
        }
        assert!(ui.0.duplicate_keys().is_empty());
    }
}

#[test]
fn leo_decides_opens_exactly_that_question_and_comes_back() {
    let mut db = company(12);
    // Another question lies on top of the list.
    let mut other = db.inbox[0].clone();
    (other.id, other.kind) = ("other".into(), AskKind::Notice);
    db.inbox.insert(0, other);
    for way in ["ask:map-ask", "gate-ask:map-ask", "map-waiting"] {
        let mut ui = Ui::new(db.clone());
        ui.click(way);
        let s = &ui.0.state;
        assert_eq!(
            (s.screen, s.item.as_deref()),
            (Screen::Inbox, Some("map-ask")),
            "{way}"
        );
        assert!(ui.has("decision"));
        ui.key(Key::Escape);
        assert!(ui.0.state.on_map(), "{way}: Escape goes back");
        ui.click(way);
        // An answer counts once the question was in sight for a moment.
        ui.settle();
        ui.0.frame(0.5);
        ui.act(Act::Dismiss("map-ask".into()));
        assert!(ui.0.state.on_map(), "{way}: answered, so back");
        assert!(!ui.has("ask:map-ask"));
    }
    // Whoever leafs on in the Inbox stays there.
    let mut ui = Ui::new(db);
    ui.act(Act::Map(MapAct::Decide("map-ask".into())));
    ui.act(Act::Item("other".into()));
    ui.act(Act::Dismiss("other".into()));
    assert_eq!(ui.0.state.screen, Screen::Inbox);
}

#[test]
fn a_way_opens_its_issue_and_a_ring_its_key() {
    let mut ui = Ui::new(company(12));
    let w = ui.world();
    let work = w.roads.iter().find(|r| r.id.starts_with("work:")).unwrap();
    ui.click(&work.id);
    let open = &ui.0.state.ov;
    assert!(matches!(open, Some(Overlay::Peek { id }) if *id == work.issue));
    ui.key(Key::Escape);
    assert!(ui.0.state.on_map());
    let key = w.roads.iter().find(|r| r.id.starts_with("keys:")).unwrap();
    ui.click(&format!("gate-{}", key.id));
    assert_eq!(ui.0.state.access_tab, AccessTab::List);
    assert_eq!(ui.0.state.screen, Screen::Access);
}

#[test]
fn a_press_keeps_a_point_lit_until_the_next_one() {
    let mut ui = Ui::new(company(12));
    let id = Kind::Agents.of(&ui.0.state.db.agents[0].id);
    ui.click(&id);
    assert_eq!(ui.0.state.map.pin.as_ref(), Some(&id));
    ui.key(Key::Escape);
    assert_eq!(ui.0.state.map.pin, None);
    assert!(ui.0.state.on_map());
}

#[test]
fn the_arrows_walk_and_enter_presses() {
    let mut ui = Ui::new(company(12));
    let w = ui.world();
    ui.key(Key::Down);
    let first = ui.focus();
    assert_eq!(first.as_ref(), Some(&w.spots[0].id));
    ui.key(Key::Down);
    assert_eq!(ui.focus().as_ref(), Some(&w.spots[1].id));
    ui.key(Key::Right);
    let road = ui.focus().unwrap();
    assert!(w.road(&road).is_some(), "{road} is no way");
    ui.key(Key::Right);
    let right = ui.focus().unwrap();
    assert!(w.spot(&right).is_some_and(|s| !s.kind.left()), "{right}");
    ui.key(Key::Enter);
    assert_eq!(ui.0.state.map.pin, Some(right));
}

/// Every point is on the map: in its own line, or in the one that stands for the quiet ones.
#[test]
fn only_quiet_points_fold() {
    let w = World::of(&company(200), &[]);
    let plan = Plan::new(&w, [1210.0, 836.0], false);
    let lines: Vec<&Row> = plan.lines.iter().flatten().map(|l| &l.what).collect();
    let mut folded = 0;
    for line in &lines {
        if let Row::Folded(_, n) = line {
            folded += n;
        }
    }
    let own = |id: &str| lines.contains(&&Row::Spot(id.into()));
    let shown = w.spots.iter().filter(|s| own(&s.id)).count();
    assert!(folded > 0);
    assert_eq!(shown + folded, w.spots.len());
    for r in &w.roads {
        assert!(own(&r.from), "{} moves and is folded", r.from);
        assert!(
            r.end.spot().is_none_or(own),
            "{:?} moves and is folded",
            r.end
        );
    }
    let open = Plan::new(&w, [1210.0, 836.0], true);
    let any = open.lines.iter().flatten();
    assert!(!any.into_iter().any(|l| matches!(l.what, Row::Folded(..))));

    let mut ui = Ui::new(company(200));
    let line = zack_app::map::folded(Kind::Agents);
    ui.click(&line);
    assert!(ui.0.state.map.open);
    assert_eq!(ui.name(&line), "Fold the quiet agents");
    let idle = {
        let hidden = |id: &String| !own(id);
        let agents = w.spots.iter().filter(|s| s.kind == Kind::Agents);
        agents.map(|s| s.id.clone()).find(hidden).unwrap()
    };
    assert!(ui.has(&idle));
    ui.click(&line);
    ui.settle();
    ui.gone();
    assert!(!ui.0.state.map.open && !ui.has(&idle), "folded again");
}

#[test]
fn no_line_of_words_lies_on_another() {
    for (points, w, h) in [
        (3, 1440.0, 900.0),
        (12, 1440.0, 900.0),
        (60, 1440.0, 900.0),
        (200, 1440.0, 900.0),
        (12, 1000.0, 700.0),
        (60, 1000.0, 700.0),
        (60, 1920.0, 1080.0),
    ] {
        for db in [company(points), long(points)] {
            let ui = Ui::sized(db, w, h);
            let all = ui.0.elements();
            let panel = all.iter().find(|e| e.key.as_deref() == Some("panel"));
            let [left, _, wide, _] = panel.unwrap().rect;
            let map = |path: &str| path.split('/').any(|p| p == "map");
            let words = all.iter().filter(|e| map(&e.path));
            let words = words.filter(|e| e.text.as_ref().is_some_and(|t| t.len() > 1));
            let words: Vec<_> = words.map(|e| (e.text.clone().unwrap(), e.rect)).collect();
            assert!(words.len() > points.min(12), "{points}: {words:?}");
            for (n, (a, [ax, ay, aw, ah])) in words.iter().enumerate() {
                let inside = *ax >= left && ax + aw <= left + wide + 0.5;
                assert!(inside, "{points} at {w}: “{a}” leaves the panel");
                for (b, [bx, by, bw, bh]) in &words[n + 1..] {
                    let x = (ax + aw).min(bx + bw) - ax.max(*bx);
                    // Boxes are higher than their letters by some points.
                    let y = (ay + ah).min(by + bh) - ay.max(*by);
                    assert!(x < 1.0 || y < 5.0, "{points} at {w}: “{a}” on “{b}”");
                }
            }
        }
    }
}

#[test]
fn a_narrow_window_has_the_ways_as_a_list() {
    let mut ui = Ui::sized(company(12), 700.0, 800.0);
    let w = ui.world();
    assert!(ui.has("map-list") && !ui.has(&w.spots[0].id));
    for r in &w.roads {
        assert!(ui.has(&r.id), "{}", r.id);
    }
    let who = ui.0.state.db.agents[1].id.clone();
    ui.news(|db| speak(db, &who));
    assert!(!ui.0.frame(DT), "a list has no light");
    ui.click("ask:map-ask");
    assert_eq!(ui.0.state.item.as_deref(), Some("map-ask"));
}

#[test]
fn an_empty_company_gets_a_sentence_and_the_press_that_changes_it() {
    let mut ui = Ui::new(company(0));
    assert!(ui.says("Nobody is on the map yet") && !ui.has("map"));
    ui.click("map-connect");
    assert_eq!(
        (ui.0.state.agent_tab, ui.0.state.conn),
        (AgentTab::Agents, 1)
    );
}

/// The server says less to some than to others. What it leaves out leaves no trace here.
#[test]
fn a_road_without_an_issue_you_may_see_is_not_drawn() {
    let mut db = company(12);
    let who = db.agents[0].id.clone();
    let roads = World::of(&db, &[]).roads.len();
    db.agent_mut(&who).unwrap().on = "Z-9999".into();
    let w = World::of(&db, &[]);
    assert_eq!(w.roads.len(), roads - 1);
    let hidden = |r: &zack_app::map::Road| r.id.starts_with("work:") && r.id.contains(&who);
    assert!(!w.roads.iter().any(hidden));
    // Neither is a way to somebody this person does not see.
    db.handed[0].to = "nobody-here".into();
    let back = |r: &zack_app::map::Road| matches!(r.end, End::Back(_));
    assert!(!World::of(&db, &[]).roads.iter().any(back));
}

#[test]
fn the_time_on_the_map_goes_on_by_itself() {
    let mut ui = Ui::new(company(12));
    assert!(ui.says("42 min"));
    ui.0.state.db.clock.0.as_mut().unwrap().0 += TimeDelta::seconds(61);
    ui.0.frame(61.0);
    ui.settle();
    assert!(ui.says("41 min"));
}

#[test]
fn a_key_that_is_open_twice_is_one_key() {
    let mut db = company(12);
    let title = |db: &Db| {
        let w = World::of(db, &[]);
        let road = w.roads.iter().find(|r| r.id.starts_with("keys:"));
        road.unwrap().title.clone()
    };
    let mut again = db.leases[0].clone();
    let one = again.key.clone();
    assert_eq!(title(&db), one);
    again.id = "again".into();
    db.leases.push(again.clone());
    assert_eq!(title(&db), one);
    (again.id, again.key) = ("other".into(), format!("{one}, OTHER_KEY"));
    db.leases.push(again);
    assert_eq!(title(&db), "2 keys");
}

/// What a change and a frame cost with a thousand points. Run it alone and with `--release`:
/// `cargo test --release -p zack-app --test map -- --ignored --nocapture what_a_thousand`.
#[test]
#[ignore = "measures, and proves nothing"]
fn what_a_thousand_points_cost() {
    let took = |what: &str, times: usize, f: &mut dyn FnMut()| {
        let mut all: Vec<f64> = (0..times)
            .map(|_| {
                let start = std::time::Instant::now();
                f();
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        all.sort_by(f64::total_cmp);
        println!(
            "{what}: {:.2} ms, worst {:.2}",
            all[times / 2],
            all[times - 1]
        );
    };
    let db = company(1000);
    took("world", 5, &mut || drop(World::of(&db, &[])));
    let world = World::of(&db, &[]);
    println!("{} quiet pairs", world.quiet.len());
    for open in [false, true] {
        println!("open: {open}");
        took("plan", 3, &mut || {
            Plan::new(&world, [1210.0, 836.0], open);
        });
        let mut ui = Ui::new(db.clone());
        if open {
            ui.act(Act::Map(MapAct::Unfold));
            ui.settle();
        }
        let who = db.agents[1].id.clone();
        took("news and its frame", 3, &mut || {
            ui.news(|db| speak(db, &who))
        });
        took("a frame of the light", 5, &mut || {
            ui.0.frame(DT);
        });
        ui.settle();
        let ids = [db.agents[3].id.clone(), db.agents[4].id.clone()];
        let mut n = 0;
        took("a hover and its frame", 4, &mut || {
            n += 1;
            let id = Kind::Agents.of(&ids[n % 2]);
            ui.0.update(|s, tx| {
                tx.instant();
                s.map.over = Some(id);
            });
            ui.0.frame(DT);
        });
    }
}

/// Nobody has to say that the time of a key is over.
#[test]
fn a_key_that_ran_out_goes_without_any_news() {
    let mut ui = Ui::new(one_key(30));
    let road = ui.world().roads[0].id.clone();
    assert!(ui.says("<1 min") && ui.has(&format!("gate-{road}")));
    ui.pass(31);
    ui.gone();
    assert!(!ui.has(&road) && !ui.has(&format!("gate-{road}")));
    assert!(!ui.tells("0 min"), "an ended key has no time");
}

/// A session that ends without a word sends nothing, so its last sign decides.
#[test]
fn work_without_a_sign_is_not_called_work() {
    let mut db = company(12);
    let now = db.now();
    let who = db.agents[0].id.clone();
    let other = db.agents[1].id.clone();
    db.agent_mut(&who).unwrap().seen = Some(now);
    db.agent_mut(&other).unwrap().seen = Some(now + TimeDelta::seconds(60));
    db.handed = vec![];
    let mut ui = Ui::new(db);
    let w = ui.world();
    let road = |w: &World, who: &str| {
        let mut all = w.roads.iter();
        all.find(|r| r.id.starts_with(&format!("work:{who}:")))
            .cloned()
    };
    let (before, _) = w.count();
    assert!(road(&w, &who).unwrap().silent.is_none());
    ui.pass(91);
    let w = ui.world();
    assert!(road(&w, &who).unwrap().silent.is_some());
    assert!(road(&w, &other).unwrap().silent.is_none(), "still beating");
    assert_eq!(w.count().0, before - 1);
    assert!(ui.says("No sign for 1m"));
    assert_eq!(
        w.spot(&Kind::Agents.of(&who)).unwrap().state,
        AgentState::Idle
    );
    // The server says it is idle: there is no way any more.
    ui.news(|db| db.agent_mut(&who).unwrap().state = AgentState::Idle);
    assert!(road(&ui.world(), &who).is_none() && !ui.says("No sign for 1m"));
}

/// One failed read is no closure, and the next answer is no new key.
#[test]
fn a_key_list_that_failed_says_so_and_replays_nothing() {
    let known = one_key(3000);
    let mut ui = Ui::new(known.clone());
    let road = ui.world().roads[0].id.clone();
    let mut lost = known.clone();
    (lost.leases, lost.leases_read) = (vec![].into(), false);
    ui.hears(vec![News::VaultUnavailable(true), News::Db(Box::new(lost))]);
    assert!(ui.has("map-keys-unavailable") && !ui.has(&road));
    ui.hears(vec![
        News::VaultUnavailable(false),
        News::Db(Box::new(known.clone())),
    ]);
    assert!(!ui.has("map-keys-unavailable") && ui.has(&road));
    assert_eq!(ui.0.state.map.lights.len(), 0, "an old key opened again");
    // One that really comes after that has its light.
    let mut more = known;
    let mut lease = more.leases[0].clone();
    (lease.id, lease.from) = ("new".into(), "Sentry".into());
    lease.from = more
        .vault
        .iter()
        .map(|c| c.name.clone())
        .find(|n| *n != more.leases[0].from)
        .unwrap();
    more.leases.push(lease);
    ui.hears(vec![News::Db(Box::new(more))]);
    assert_eq!(ui.0.state.map.lights.len(), 1);
}

/// The first answer of a visit is not news either, however late it comes.
#[test]
fn keys_that_were_open_before_the_visit_open_without_a_light() {
    let known = one_key(3000);
    let mut first = known.clone();
    (first.leases, first.leases_read) = (vec![].into(), false);
    let mut ui = Ui::new(first);
    ui.hears(vec![News::Db(Box::new(known))]);
    assert!(ui.has(&ui.world().roads[0].id));
    assert_eq!(ui.0.state.map.lights.len(), 0);
}

/// The issue of a key is the one it was given for, whatever its agent does by now.
#[test]
fn a_key_belongs_to_the_work_it_was_given_for() {
    let mut db = company(12);
    db.handed = vec![];
    let lease = db.leases[0].clone();
    let on = db.agent(&lease.who).unwrap().on.clone();
    let id = format!("keys:{}:{}", lease.who, lease.from);
    let road = |db: &Db| World::of(db, &[]).road(&id).unwrap().clone();
    let none = road(&db);
    assert_eq!((none.issue.as_str(), none.bead), ("", None));
    let other = db
        .issues
        .iter()
        .find(|i| i.id != on && !i.draft && !i.project.is_empty());
    let other = other.unwrap().id.clone();
    db.leases.row(|l| l.id == lease.id).unwrap().issue = other.clone();
    assert_eq!(road(&db).issue, other);
    let mut second = lease.clone();
    (second.id, second.issue) = ("second".into(), on);
    db.leases.push(second);
    assert_eq!(road(&db).issue, "", "two issues, so none");
    // Without one it opens the list.
    db.leases = vec![lease].into();
    let mut ui = Ui::new(db);
    ui.click(&id);
    assert_eq!(ui.0.state.access_tab, AccessTab::List);
    assert_eq!(ui.0.state.screen, Screen::Access);
}

#[test]
fn a_question_for_a_key_leads_to_its_collections() {
    let mut db = company(12);
    let ui = Ui::new(db.clone());
    let w = ui.world();
    let place = Kind::Keys.of(&db.vault[1].name);
    assert_eq!(w.road("ask:map-ask").unwrap().end, End::To(place.clone()));
    assert!(
        ui.name("ask:map-ask")
            .contains(&format!(" to {}", db.vault[1].name))
    );
    let plan = Plan::new(&w, [1210.0, 836.0], false);
    let lane = |p: &Plan| {
        p.lanes
            .iter()
            .find(|l| l.road == "ask:map-ask")
            .unwrap()
            .clone()
    };
    assert_eq!(lane(&plan).beyond.len(), 1);
    // Two collections are two dashed ends of one question.
    let mut key = db.inbox[0].keys[0].clone();
    key.name = format!("{}/OTHER", db.vault[2].name.to_lowercase());
    db.inbox[0].keys.push(key);
    let w = World::of(&db, &[]);
    let r = w.road("ask:map-ask").unwrap();
    assert_eq!(r.places().count(), 2);
    assert_eq!(lane(&Plan::new(&w, [1210.0, 836.0], false)).beyond.len(), 2);
    assert_eq!(w.count().1, 1);
    // A collection that nobody here sees stays unknown.
    db.inbox[0].keys.truncate(1);
    db.inbox[0].keys[0].name = "elsewhere/TOKEN".into();
    assert_eq!(
        World::of(&db, &[]).road("ask:map-ask").unwrap().end,
        End::Open
    );
}

/// Two collections can have a key of the same name, and one grant can hold both.
#[test]
fn one_grant_for_two_collections_stands_at_both() {
    let mut db = company(12);
    let names = [db.vault[0].name.clone(), db.vault[1].name.clone()];
    let who = db.leases[0].who.clone();
    let refs = names.clone().map(|n| format!("{}/TOKEN", n.to_lowercase()));
    let mut lease = db.leases[0].clone();
    (lease.key, lease.refs) = ("TOKEN, TOKEN".into(), refs.to_vec());
    for turned in [false, true] {
        if turned {
            lease.refs.reverse();
            lease.from = names[1].clone();
        }
        db.leases = vec![lease.clone()].into();
        let w = World::of(&db, &[]);
        for name in &names {
            let road = w.road(&format!("keys:{who}:{name}")).unwrap();
            assert_eq!(road.title, "TOKEN", "{name}");
        }
    }
    // The same key a second time is still one.
    let mut again = lease.clone();
    (again.id, again.refs) = ("again".into(), vec![refs[0].clone()]);
    db.leases.push(again);
    let w = World::of(&db, &[]);
    assert_eq!(
        w.road(&format!("keys:{who}:{}", names[0])).unwrap().title,
        "TOKEN"
    );
}

/// What was put off waits for nobody, and every ring opens its own question.
#[test]
fn every_ring_opens_its_own_question() {
    let mut db = company(12);
    let mut ask = db.inbox[0].clone();
    ask.kind = AskKind::Single;
    let made = |id: &str, issue: &str| {
        let mut a = ask.clone();
        (a.id, a.issue) = (id.into(), issue.into());
        a
    };
    let on = ask.issue.clone();
    db.inbox = vec![made("same", &on), made("bare", ""), made("other", "")].into();
    db.snoozed = vec![made("later", &on), made("later-bare", "")].into();
    let ui = Ui::new(db.clone());
    assert!(!ui.has("ask:later") && !ui.has("ask:later-bare"));
    let rings: Vec<String> = ui
        .world()
        .roads
        .iter()
        .filter(|r| r.waits())
        .map(|r| r.id.clone())
        .collect();
    assert_eq!(rings.len(), 3);
    for ring in rings {
        let id = ring.strip_prefix("ask:").unwrap();
        for by_key in [false, true] {
            let mut ui = Ui::new(db.clone());
            let key = format!("gate-{ring}");
            if by_key {
                ui.0.update(|_, tx| tx.focus(key.clone(), true));
                ui.0.frame(DT);
                ui.key(Key::Enter);
            } else {
                ui.click(&key);
            }
            let s = &ui.0.state;
            assert_eq!(
                (s.screen, s.item.as_deref()),
                (Screen::Inbox, Some(id)),
                "{by_key}"
            );
        }
    }
}

/// An approval in the browser comes back as news.
#[test]
fn an_answer_from_elsewhere_leads_back_to_the_map() {
    let mut db = company(12);
    let mut other = db.inbox[0].clone();
    other.id = "other".into();
    db.inbox.push(other);
    let mut answered = db.clone();
    answered.inbox.retain(|a| a.id != "map-ask");
    let open = |db: &Db| {
        let mut ui = Ui::new(db.clone());
        ui.click("gate-ask:map-ask");
        assert_eq!(ui.0.state.item.as_deref(), Some("map-ask"));
        ui
    };
    let mut ui = open(&db);
    ui.hears(vec![News::Db(Box::new(db.clone()))]);
    assert_eq!(ui.0.state.screen, Screen::Inbox, "nothing was decided yet");
    ui.hears(vec![News::Db(Box::new(answered.clone()))]);
    assert!(ui.0.state.on_map());
    let mut ui = open(&db);
    ui.act(Act::Item("other".into()));
    ui.hears(vec![News::Db(Box::new(answered.clone()))]);
    assert_eq!(
        (ui.0.state.screen, ui.0.state.item.as_deref()),
        (Screen::Inbox, Some("other"))
    );
}

/// People wait for each other too.
#[test]
fn a_review_between_people_is_there_without_any_agent() {
    let mut db = company(0);
    let mut mara = db.who[0].clone();
    (mara.id, mara.name) = ("mara".into(), "Mara".into());
    db.who.push(mara);
    let mut ask = company(12).inbox[0].clone();
    (ask.id, ask.kind, ask.from) = ("review".into(), AskKind::Review, "mara".into());
    (ask.asked, ask.issue) = (db.me.clone(), String::new());
    db.inbox = vec![ask].into();
    let mut ui = Ui::new(db);
    assert!(ui.says("1 needs you") && !ui.has("map-connect"));
    ui.click("map-waiting");
    assert_eq!(ui.0.state.item.as_deref(), Some("review"));
}

/// The app counts the points once for the header, the picture, the lights and the clock.
#[test]
fn one_change_is_one_look_at_the_workspace() {
    let mut ui = Ui::new(company(60));
    let (world, plan) = (ui.0.state.world(), ui.0.state.map_plan());
    let id = Kind::Agents.of(&ui.0.state.db.agents[0].id);
    ui.0.update(|s, tx| {
        tx.instant();
        s.map.over = Some(id);
    });
    ui.0.frame(DT);
    assert!(std::rc::Rc::ptr_eq(&world, &ui.0.state.world()));
    assert!(
        std::rc::Rc::ptr_eq(&plan, &ui.0.state.map_plan()),
        "pointing moves nothing"
    );
    let who = ui.0.state.db.agents[1].id.clone();
    ui.news(|db| speak(db, &who));
    assert!(!std::rc::Rc::ptr_eq(&world, &ui.0.state.world()));
}

/// A window that nobody sees does no work for the map, and what happened meanwhile is no news.
#[test]
fn a_hidden_window_rests() {
    let mut ui = Ui::new(company(12));
    let who = ui.0.state.db.agents[1].id.clone();
    ui.0.poll = Some(|s, now, tx| {
        tx.window_hidden = true;
        s.poll(now, tx)
    });
    ui.0.update(|s, tx| {
        tx.window_hidden = true;
        let now = tx.clock();
        s.poll(now, tx);
    });
    let mut db = ui.0.state.db.clone();
    speak(&mut db, &who);
    ui.0.state.replace_db(db);
    ui.0.update(|s, tx| {
        tx.window_hidden = true;
        let now = tx.clock();
        s.poll(now, tx);
    });
    assert_eq!(ui.0.state.map.lights.len(), 0);
    ui.0.poll = Some(State::poll);
    ui.news(|_| {});
    assert_eq!(ui.0.state.map.lights.len(), 0, "it was before the visit");
    ui.news(|db| speak(db, &who));
    assert_eq!(ui.0.state.map.lights.len(), 1);
}

/// Everything a point belongs to has a name, also where its lines are quiet and its name is cut.
#[test]
fn a_pinned_point_says_where_its_lines_lead() {
    let mut ui = Ui::new(long(12));
    let w = ui.world();
    let quiet = w
        .spots
        .iter()
        .find(|p| !w.busy(&p.id) && w.beside(&p.id).count() > 1);
    let quiet = quiet.unwrap().clone();
    assert!(!ui.has("map-details"));
    ui.click(&quiet.id);
    assert!(ui.has("map-details") && ui.tells(&quiet.name));
    let label = ui.name(&quiet.id);
    for p in w.beside(&quiet.id) {
        assert!(ui.tells(&p.name) && label.contains(&p.name), "{}", p.name);
    }
    ui.key(Key::Escape);
    assert!(!ui.has("map-details"));
    // What is cut shows itself in full under the pointer.
    let all = ui.0.elements();
    let cut = all
        .iter()
        .find(|e| e.text.as_ref() == Some(&quiet.name))
        .unwrap();
    assert_eq!(cut.help.as_ref(), Some(&quiet.name));
}

#[test]
fn the_columns_have_plain_names() {
    let ui = Ui::new(company(3));
    for title in ["Who", "What", "Decision", "Where"] {
        assert!(ui.says(title), "{title}");
    }
    for old in ["Gate", "gate", "On the road", "Next:"] {
        assert!(!ui.tells(old), "{old}");
    }
}

fn thing(kind: What, n: u128, name: &str, ways: Vec<access::Way>) -> Thing {
    Thing {
        kind,
        id: Id::from_u128(n),
        name: name.into(),
        about: String::new(),
        at: None,
        sealed: vec![],
        state: Stands::On,
        page: None,
        removable: false,
        ways,
    }
}
fn way(n: u128, to: Receiver, until: Option<i64>) -> access::Way {
    let now = Utc::now();
    access::Way {
        id: Id::from_u128(n),
        to,
        level: Level::Look,
        part: None,
        since: now - TimeDelta::minutes(30),
        until: until.map(|m| now + TimeDelta::seconds(m * 60 + 30)),
        issue: None,
        issue_key: None,
        used: None,
        ends: true,
        ending: false,
    }
}
fn me() -> Receiver {
    Receiver::Person {
        id: Id::from_u128(1),
        name: "Leo".into(),
        agents: true,
        me: true,
    }
}
#[test]
fn whoever_may_use_a_thing_has_a_line_to_it() {
    let db = company(12);
    let service = |ways| [thing(What::Service, 7, "Railway", ways)];
    let place = Kind::Services.of(&Id::from_u128(7).to_string());
    let person = Kind::People.of(&db.me);

    // Without an end nothing moves, but whoever may go there has a line.
    let w = World::of(&db, &service(vec![way(1, me(), None)]));
    assert_eq!(w.spot(&place).unwrap().name, "Railway");
    assert!(w.beside(&place).any(|p| p.id == person));
    assert!(!w.busy(&place));
    // Everyone is every person here.
    let w = World::of(&db, &service(vec![way(1, Receiver::Everyone, None)]));
    let people = db.who.iter().filter(|p| p.human).count();
    assert_eq!(w.beside(&place).count(), people);
    // Who the admins are is not known here, so words say it and no line does.
    let w = World::of(&db, &service(vec![way(1, Receiver::Admins, None)]));
    assert_eq!(w.beside(&place).count(), 0);
    assert_eq!(w.spot(&place).unwrap().also, "admins");

    // One that ends has a ring with the time that is left.
    let w = World::of(&db, &service(vec![way(1, me(), Some(20))]));
    let road = w.roads.iter().find(|r| r.given()).unwrap();
    assert_eq!((&road.from, road.end.spot()), (&person, Some(&*place)));
    assert_eq!(road.gate, Gate::Open { left: 20, of: 50 });
    assert!(w.until.unwrap() <= Utc::now() + TimeDelta::seconds(31));
    // It is over, whatever the last list said.
    let w = World::of(&db, &service(vec![way(1, me(), Some(-5))]));
    assert!(!w.roads.iter().any(|r| r.given()) && w.beside(&place).count() == 0);
}
#[test]
fn a_computer_stands_on_the_map_once() {
    let db = company(12);
    let machine = db.agents[0].machine.clone();
    let mut computer = thing(What::Machine, 7, "studio", vec![way(7, me(), None)]);
    let w = World::of(&db, &[]);
    let before = w.spots.len();
    computer.at = Some(machine);
    assert_eq!(World::of(&db, &[computer.clone()]).spots.len(), before);
    // Without agents it has a place as well.
    computer.at = None;
    assert_eq!(World::of(&db, &[computer]).spots.len(), before + 1);
}
#[test]
fn a_visitor_is_on_the_map_while_they_show_their_screen() {
    let mut ui = Ui::new(company(12));
    let visit = thing(What::Visit, 9, "Winkler", vec![way(9, me(), Some(25))]);
    let show = |ui: &mut Ui, things: Vec<Thing>| {
        let news = vec![News::Access(Some(Access { things }))];
        ui.0.state.receive(news, 0.0);
        ui.0.update(|s, tx| {
            let now = tx.clock();
            s.poll(now, tx);
        });
        ui.0.frame(DT);
    };
    // A link that nobody opened moves nothing, and is not open for any time.
    let mut invited = visit.clone();
    invited.state = Stands::Waiting;
    show(&mut ui, vec![invited]);
    assert!(ui.says("Winkler"));
    let given = |ui: &Ui| {
        ui.0.state
            .world()
            .roads
            .iter()
            .filter(|r| r.given())
            .count()
    };
    assert_eq!(given(&ui), 0);
    // It does not say that anybody may go there either. The list still ends it.
    let place = Kind::Visitors.of(&visit.id.to_string());
    let beside = |ui: &Ui| ui.0.state.world().beside(&place).count();
    assert_eq!(beside(&ui), 0);
    ui.act(Act::AccessTab(AccessTab::List));
    assert!(ui.has(&format!("end-{}", visit.id)));
    ui.act(Act::AccessTab(AccessTab::Map));
    show(&mut ui, vec![visit]);
    assert_eq!(beside(&ui), 1);
    assert!(ui.says("Winkler") && ui.says("Visitors"));
    assert_eq!(given(&ui), 1);
    show(&mut ui, vec![]);
    assert!(!ui.says("Winkler") && !ui.says("Visitors"));
}
/// A group has no line, so its words go in the moment its time is over, without any news.
#[test]
fn a_group_is_named_until_its_time_is_over() {
    let mut db = company(12);
    let now = db.now();
    let until = |to, seconds| access::Way {
        until: Some(now + TimeDelta::seconds(seconds)),
        ..way(seconds as u128, to, None)
    };
    let ways = vec![until(Receiver::Admins, 40), until(Receiver::Owners, 70)];
    let service = thing(What::Service, 7, "Railway", ways);
    let place = Kind::Services.of(&service.id.to_string());
    (db.leases, db.agents, db.inbox) = (vec![].into(), vec![].into(), vec![].into());
    let mut ui = Ui::new(db);
    ui.hears(vec![News::Access(Some(Access {
        things: vec![service.clone()],
    }))]);
    // Pinned, it says who else may use it.
    ui.click(&place);
    ui.settle();
    assert!(ui.tells("admins") && ui.tells("owners"));
    ui.0.state.offline = true;
    ui.pass(45);
    ui.gone();
    assert!(!ui.tells("admins") && ui.tells("owners"));
    ui.pass(30);
    ui.gone();
    assert!(!ui.tells("owners"));
    // The same for whoever builds it anew from the old list.
    let w = World::of(&ui.0.state.db, &[service]);
    assert_eq!(w.spot(&place).unwrap().also, "");
}
/// To ask for something is no way to use it, neither as a line nor in words.
#[test]
fn whoever_may_only_ask_has_no_line() {
    let db = company(12);
    let place = Kind::Services.of(&Id::from_u128(7).to_string());
    let asks = |n, to| access::Way {
        level: Level::Ask,
        ..way(n, to, None)
    };
    let everyone = asks(1, Receiver::Everyone);
    let look = way(2, me(), None);
    let service = |ways| [thing(What::Service, 7, "Railway", ways)];
    let w = World::of(&db, &service(vec![everyone.clone(), look]));
    assert_eq!(w.beside(&place).count(), 1, "only the one who may look");
    let mut access = Access {
        things: service(vec![
            everyone,
            asks(3, Receiver::Admins),
            way(2, me(), None),
        ])
        .into(),
    };
    access.take(&Ends {
        kind: What::Service,
        thing: Id::from_u128(7),
        way: Some(Id::from_u128(2)),
    });
    let w = World::of(&db, &access.things);
    assert_eq!(w.beside(&place).count(), 0);
    assert_eq!(w.spot(&place).unwrap().also, "");
}
#[test]
fn two_computers_of_the_same_name_stay_two() {
    let mut db = company(12);
    let other = db.who.iter().find(|w| w.human && w.id != db.me).unwrap();
    let (other, me_too) = (other.id.clone(), db.me.clone());
    let ids: Vec<String> = db.agents.iter().take(2).map(|a| a.id.clone()).collect();
    for (id, boss) in ids.iter().zip([&me_too, &other]) {
        db.who.iter_mut().find(|w| w.id == *id).unwrap().boss = boss.clone();
        db.agent_mut(id).unwrap().machine = "Studio".into();
    }
    let studios = |w: &World| -> Vec<String> {
        let all = w.spots.iter().filter(|s| s.kind == Kind::Machines);
        let all = all.filter(|s| s.name.starts_with("Studio"));
        all.map(|s| s.id.clone()).collect()
    };
    // Mine is registered, and is one point with the agent on it.
    let mut mine = thing(What::Machine, 7, "studio", vec![way(7, me(), None)]);
    mine.at = Some("Studio".into());
    let w = World::of(&db, std::slice::from_ref(&mine));
    let both = studios(&w);
    assert_eq!(both.len(), 2, "{both:?}");
    let whose = |spot: &str, id: &str| {
        let who = Kind::Agents.of(id);
        w.beside(spot).any(|p| p.id == who)
    };
    for (n, id) in ids.iter().enumerate() {
        let on: Vec<bool> = both.iter().map(|spot| whose(spot, id)).collect();
        assert_eq!(on.iter().filter(|x| **x).count(), 1, "{n}: {on:?}");
    }
    assert!(
        both.iter()
            .all(|spot| ids.iter().filter(|id| whose(spot, id)).count() == 1)
    );
    // Two of mine with one label: nobody can say on which of them the agent is.
    let mut second = thing(What::Machine, 8, "studio-2", vec![way(8, me(), None)]);
    second.at = Some("Studio".into());
    let w = World::of(&db, &[mine, second]);
    let named = |name: &str| w.spots.iter().filter(|s| s.name == name).count();
    assert_eq!((named("studio"), named("studio-2")), (1, 1));
}
/// A list that did not come is a gap and no empty company, and what was there before is no news.
#[test]
fn a_list_that_failed_says_so_and_replays_nothing() {
    let mut db = company(12);
    (db.agents, db.inbox, db.leases) = (vec![].into(), vec![].into(), vec![].into());
    let mut ui = Ui::new(db);
    let service = thing(What::Service, 7, "Railway", vec![way(1, me(), Some(20))]);
    let all = || {
        Some(Access {
            things: vec![service.clone()],
        })
    };
    ui.hears(vec![News::Access(all())]);
    ui.settle();
    assert!(ui.says("Railway"));
    // The light of that first opening is over.
    ui.0.frame(5.0);
    ui.settle();
    assert_eq!(ui.lights(), 0);
    ui.hears(vec![News::Access(None)]);
    ui.settle();
    assert!(ui.has("map-access-old") && ui.says("Railway"));
    assert!(!ui.has("map-connect"));
    ui.hears(vec![News::Access(all())]);
    assert!(ui.0.state.map.lights.is_empty(), "it was open before");
    ui.settle();
    assert!(!ui.has("map-access-old"));
    // Never a list at all: still no invitation to connect the first agent.
    ui.0.state.allowed = None;
    ui.hears(vec![News::Access(None)]);
    assert!(ui.has("map-access-old") && !ui.has("map-connect"));
}
/// Without any news the list drops a key in the moment it ends, like the map.
#[test]
fn a_key_that_ran_out_leaves_the_list() {
    let mut db = company(12);
    let mut lease = db.leases[0].clone();
    lease.until = Some(db.now() + TimeDelta::seconds(90));
    let button = format!("end-{}", demo::key_id(&lease.id));
    db.leases = vec![lease].into();
    let mut ui = Ui::new(db);
    ui.act(Act::AccessTab(AccessTab::List));
    ui.settle();
    assert!(ui.has(&button));
    ui.pass(100);
    ui.gone();
    assert!(!ui.has(&button));
}
