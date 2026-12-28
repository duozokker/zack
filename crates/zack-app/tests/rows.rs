//! Long lists and boards. A frame may cost what is on screen, never what is in the workspace. Counted
//! in elements, allocations and frames, because time says more about the machine than about the app.
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use serde_json::{Value, json};
use zack_app::model::*;
use zack_app::state::{Act, Overlay, Screen, State};
use zack_app::{keys, views};

#[global_allocator]
static ALLOC: procwatch::alloc::Counting = procwatch::alloc::Counting::system();

const DT: f64 = 1.0 / 60.0;
const SIZE: (f32, f32) = (1440.0, 900.0);

/// The demo workspace with `n` issues, spread over the plain states.
fn workspace(n: usize) -> State {
    let mut s = State::mock();
    let stored = [
        Stored::Todo,
        Stored::InProgress,
        Stored::Backlog,
        Stored::Todo,
        Stored::Done,
    ];
    let whole = s.db.issues.len();
    let (who, project) = (s.db.who[0].id.clone(), s.db.projects[0].id.clone());
    for k in whole..n {
        let mut i = Issue::new(
            &format!("Z-{}", 1000 + k),
            &format!("Issue {k} keeps the original file name of every import"),
            stored[k % stored.len()],
        );
        i.who = who.clone();
        i.project = project.clone();
        i.prio = (k % 5) as u8;
        i.up = "2d".into();
        i.labels = vec!["import".into()];
        s.db.issues.push(i.into());
    }
    s.db.derive();
    s
}

struct Ui(Runtime<State>);
/// What one action cost.
#[derive(Debug, Clone, Copy)]
struct Cost {
    elements: usize,
    allocations: u64,
    /// Frames until nothing moves any more, the frame of the action included.
    frames: usize,
}
impl Ui {
    fn new(n: usize) -> Self {
        let mut rt = Runtime::new(workspace(n), views::view, SIZE, Env::new(true, 1.0));
        rt.hooks.on_key_capture = Some(keys::capture);
        rt.enable_key_warnings();
        rt.frame(0.0);
        let mut ui = Self(rt);
        ui.keys("ga");
        ui.settle();
        ui
    }
    fn settle(&mut self) -> usize {
        (1..240).find(|_| !self.0.frame(DT)).unwrap_or(240)
    }
    fn cost(&mut self, act: impl FnOnce(&mut Self)) -> Cost {
        self.settle();
        let from = procwatch::alloc::thread_allocations();
        act(self);
        let moving = self.0.frame(DT);
        let allocations = procwatch::alloc::thread_allocations() - from;
        let elements = self.0.elements().len();
        let frames = 1 + if moving { self.settle() } else { 0 };
        Cost {
            elements,
            allocations,
            frames,
        }
    }
    fn send(&mut self, key: Key, shift: bool) {
        let mods = Mods {
            shift,
            ..Mods::default()
        };
        self.0.key(KeyEvent { key, mods });
    }
    fn press(&mut self, key: Key) {
        self.send(key, false);
        self.0.frame(DT);
    }
    fn keys(&mut self, text: &str) {
        for c in text.chars() {
            self.send(Key::Text(c.to_string()), c.is_uppercase());
            self.0.frame(DT);
        }
    }
    fn rect(&self, key: &str) -> Option<[f32; 4]> {
        let all = self.0.elements();
        all.iter()
            .find(|e| e.key.as_deref() == Some(key))
            .map(|e| e.rect)
    }
    fn rows(&self) -> usize {
        let all = self.0.elements();
        all.iter()
            .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("row-")))
            .count()
    }
    /// Whether this element stands inside the window, header left out.
    fn in_sight(&self, key: &str) -> bool {
        self.rect(key)
            .is_some_and(|r| r[1] >= 52.0 && r[1] + r[3] <= SIZE.1 - 8.0)
    }
    fn lands_whole(&self, column: &str, id: &str) {
        let [_, top, _, h] = self.rect(column).expect("the column is drawn");
        let card = self.rect(&format!("row-{id}")).expect("the card is built");
        assert!(
            card[1] >= top - 0.5 && card[1] + card[3] <= top + h + 0.5,
            "{id} at {card:?} is cut by {column} from {top}, {h} high"
        );
    }
    fn s(&self) -> &State {
        &self.0.state
    }
}

#[test]
fn five_thousand_issues_cost_what_fifty_do() {
    type Step = fn(&mut Ui);
    let steps: [(&str, Step, Step); 13] = [
        ("arrow key", |_| {}, |ui| ui.send(Key::Down, false)),
        (
            "arrow key, issue open",
            |ui| ui.press(Key::Enter),
            |ui| ui.send(Key::Down, false),
        ),
        (
            "select with Shift J",
            |_| {},
            |ui| ui.send(Key::Text("J".into()), true),
        ),
        (
            "pointer to another row",
            |ui| ui.0.pointer_move(800.0, 300.0),
            |ui| ui.0.pointer_move(800.0, 372.0),
        ),
        (
            "type in a new issue",
            |ui| ui.keys("ca"),
            |ui| ui.send(Key::Text("b".into()), false),
        ),
        (
            "open the status menu",
            |_| {},
            |ui| ui.send(Key::Text("s".into()), false),
        ),
        (
            "open the board",
            |_| {},
            |ui| ui.send(Key::Text("v".into()), false),
        ),
        (
            "arrow key on the board",
            |ui| ui.keys("v"),
            |ui| ui.send(Key::Down, false),
        ),
        (
            "list from the inbox",
            |ui| ui.keys("gig"),
            |ui| ui.send(Key::Text("a".into()), false),
        ),
        (
            "change a status",
            |ui| ui.keys("s"),
            |ui| ui.send(Key::Text("2".into()), false),
        ),
        (
            "undo it",
            |ui| ui.keys("s2"),
            |ui| ui.send(Key::Text("z".into()), false),
        ),
        (
            "answer a question",
            |ui| ui.keys("gi"),
            |ui| ui.send(Key::Text("1".into()), false),
        ),
        (
            "a change from another client",
            |_| {},
            |ui| {
                let mut db = ui.s().db.clone();
                db.issue_mut("Z-1049").unwrap().title = "Another title".into();
                ui.0.update(|s, _| s.replace_db(db));
            },
        ),
    ];
    let mut table = String::new();
    let mut slow = vec![];
    for (name, before, act) in steps {
        let [few, many] = [50, 5000].map(|n| {
            let mut ui = Ui::new(n);
            before(&mut ui);
            ui.cost(act)
        });
        table += &format!("{name}\n  50: {few:?}\n  5000: {many:?}\n");
        if many.elements > few.elements * 2
            || many.allocations > few.allocations * 2
            // The first frame shows everything. A new list may take two more for what is out of sight.
            // Some move, as a toast does, and then they do so among fifty too.
            || many.frames > few.frames.max(3)
        {
            slow.push(name);
        }
    }
    println!("{table}");
    assert!(slow.is_empty(), "{slow:?}\n{table}");
}

/// The limits every change has to keep.
#[test]
fn an_arrow_key_among_five_thousand_issues_stays_cheap() {
    let mut ui = Ui::new(5000);
    let cost = ui.cost(|ui| ui.send(Key::Down, false));
    println!("{} rows, {cost:?}", ui.rows());
    assert!(ui.rows() <= 80, "{} rows built", ui.rows());
    assert!(cost.allocations <= 12_000, "{cost:?}");
}

/// An undo step holds what it changed, not a copy of the workspace, which has about 5 MiB here.
#[test]
fn a_hundred_undo_steps_among_five_thousand_issues_stay_light() {
    let mut ui = Ui::new(5000);
    let heap = || procwatch::alloc::thread_traffic().unwrap().net_bytes();
    let from = heap();
    for _ in 0..50 {
        ui.keys("s2s3");
    }
    let grown = (heap() - from) >> 10;
    println!("{grown} KiB more");
    assert!(grown < 12 << 10, "{grown} KiB");
    let stored = |ui: &Ui| ui.s().db.issue(&ui.s().cur).unwrap().stored;
    assert_eq!(stored(&ui), Stored::Backlog);
    ui.keys("z");
    assert_eq!(stored(&ui), Stored::Todo, "they are steps");
}

#[test]
fn every_row_is_reached_by_key_and_only_the_near_ones_exist() {
    let mut ui = Ui::new(1000);
    let order = ui.s().order();
    assert!(order.len() > 700);
    assert!(ui.rows() < 80, "{} rows built", ui.rows());
    for id in &order[1..120] {
        ui.press(Key::Down);
        assert_eq!(&ui.s().cur, id);
        assert!(ui.in_sight(&format!("row-{id}")), "{id} is out of sight");
    }
    assert!(ui.rows() < 80, "{} rows built", ui.rows());
    for id in order[60..119].iter().rev() {
        ui.press(Key::Up);
        assert!(ui.in_sight(&format!("row-{id}")), "{id} is out of sight");
    }
    assert!(ui.0.duplicate_keys().is_empty());
    assert_eq!(ui.0.key_warnings().unwrap_or_default(), &[] as &[String]);
}

#[test]
fn a_menu_opened_by_key_brings_its_row_back_into_sight() {
    for board in [false, true] {
        let mut ui = Ui::new(1000);
        if board {
            ui.keys("v");
        }
        let far = {
            let s = ui.s();
            let todo: Vec<_> = s
                .ordered()
                .into_iter()
                .filter(|i| i.st == St::Todo)
                .collect();
            todo[todo.len() / 2].id.clone()
        };
        ui.0.state.cur = far.clone();
        ui.0.frame(DT);
        let row = format!("row-{far}");
        assert!(ui.rect(&row).is_none(), "{row} is built out of sight");
        ui.keys("s");
        ui.settle();
        assert!(matches!(&ui.s().ov, Some(Overlay::Menu(m)) if m.anchor == row));
        assert!(ui.in_sight(&row), "board {board}: {:?}", ui.rect(&row));
        let [x, y, _, h] = ui.rect(&row).unwrap();
        let [mx, my, _, mh] = ui.rect("menu").expect("the menu is drawn");
        assert!(
            (mx - x).abs() <= 16.0 && ((my - y - h).abs() <= 8.0 || (my + mh - y).abs() <= 8.0),
            "board {board}: the menu at {mx}, {my} is not beside {:?}",
            ui.rect(&row)
        );
    }
}

#[test]
fn a_selection_grows_past_the_edge_of_the_window() {
    let mut ui = Ui::new(1000);
    let order = ui.s().order();
    for _ in 0..60 {
        ui.keys("J");
    }
    assert_eq!(ui.s().sel.len(), 61);
    assert!(ui.rect("capsule").is_some());
    assert!(ui.in_sight(&format!("row-{}", order[60])));
    // The bar changes all of them, also the ones that are not built any more.
    let ids: Vec<String> = ui.s().sel.iter().cloned().collect();
    ui.0.update(move |s, tx| s.run(Act::Priority(ids, 4), tx));
    ui.0.frame(DT);
    let s = ui.s();
    assert!(
        order[..61]
            .iter()
            .all(|id| s.db.issue(id).unwrap().prio == 4)
    );
}

#[test]
fn a_card_keeps_moving_when_its_column_scrolls_away() {
    let mut ui = Ui::new(1000);
    ui.keys("v");
    ui.settle();
    let id = {
        let s = ui.s();
        let todo = s
            .ordered()
            .into_iter()
            .find(|i| i.st == St::Todo && !i.draft);
        todo.unwrap().id.clone()
    };
    let (x, y) = ui.0.find(&format!("row-{id}")).unwrap();
    let (tx, _) = ui.0.find("col-Working").unwrap();
    ui.0.pointer_move(x, y);
    ui.0.pointer_down(x, y);
    ui.0.frame(DT);
    ui.0.pointer_move(x + 20.0, y + 20.0);
    ui.0.frame(DT);
    // The wheel turns under the lifted card, first at home, then over the target.
    for _ in 0..20 {
        ui.0.wheel(x + 20.0, y + 20.0, -400.0);
        ui.0.frame(DT);
    }
    ui.0.pointer_move(tx, 500.0);
    ui.0.frame(DT);
    for _ in 0..10 {
        ui.0.wheel(tx, 500.0, -400.0);
        ui.0.frame(DT);
    }
    ui.0.pointer_up(tx, 500.0);
    ui.settle();
    assert_eq!(ui.s().db.issue(&id).unwrap().st, St::Working);
    ui.lands_whole("cards-Working", &id);
}

/// A column holds on to the first card in sight, so a card dropped above it landed half under the head.
#[test]
fn a_card_dropped_into_a_column_is_in_sight() {
    for n in [50, 1000] {
        let mut ui = Ui::new(n);
        ui.keys("v");
        ui.settle();
        let working = ui.s().ordered().into_iter().find(|i| i.st == St::Working);
        let id = working.unwrap().id.clone();
        let (x, y) = ui.0.find(&format!("row-{id}")).unwrap();
        let (tx, _) = ui.0.find("col-Todo").unwrap();
        ui.0.pointer_move(x, y);
        ui.0.pointer_down(x, y);
        ui.0.frame(DT);
        ui.0.pointer_move(x + 20.0, y + 20.0);
        ui.0.frame(DT);
        ui.0.pointer_move(tx, 500.0);
        ui.0.frame(DT);
        ui.0.pointer_up(tx, 500.0);
        ui.0.frame(DT);
        assert_eq!(ui.s().db.issue(&id).unwrap().st, St::Todo);
        ui.settle();
        ui.lands_whole("cards-Todo", &id);
    }
}

#[test]
fn a_screen_reader_hears_the_place_in_the_whole_list() {
    /// The option, and how long the list says it is.
    fn find(v: &Value, key: &str) -> Option<(Value, Value)> {
        if v["key"] == key {
            return Some((v.clone(), Value::Null));
        }
        let (row, size) = v["children"]
            .as_array()?
            .iter()
            .find_map(|c| find(c, key))?;
        Some((
            row,
            if size.is_null() {
                v["setSize"].clone()
            } else {
                size
            },
        ))
    }
    let mut ui = Ui::new(1000);
    let order = ui.s().order();
    let hears = |ui: &Ui, at: usize, state: &str| {
        let tree = ui.0.accessibility_json().to_string();
        let tree = serde_json::from_str(&tree).unwrap();
        let id = &order[at];
        let (row, size) =
            find(&tree, &format!("row-{id}")).unwrap_or_else(|| panic!("no {id} in {tree}"));
        let place = (&row["role"], &row["position"], &size);
        assert_eq!(
            place,
            (
                &json!("list-box-option"),
                &json!(at + 1),
                &json!(order.len())
            )
        );
        let title = &ui.s().db.issue(id).unwrap().title;
        assert!(row["name"].as_str().unwrap().contains(title), "{row}");
        let states = row["states"].as_array().unwrap();
        assert!(states.contains(&json!(state)), "{row}");
    };
    hears(&ui, 0, "unselected");
    // Far down, where none of the first rows is built any more.
    for _ in 0..119 {
        ui.press(Key::Down);
    }
    ui.settle();
    hears(&ui, 119, "unselected");
    ui.keys("x");
    ui.settle();
    hears(&ui, 119, "selected");
    hears(&ui, 118, "unselected");
}

/// Keys, wheel, resizes and drags in any order, on issues and on contacts. Without
/// `widgets::several_lists` some of these runs end in Rune's own check of what it left unpainted.
#[test]
fn nothing_done_to_a_board_ends_the_app() {
    for seed in 1..=8u64 {
        let mut r = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut next = |n: u64| {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            r % n
        };
        let mut ui = Ui::new(1000);
        if next(2) == 0 {
            ui.0.wheel(700.0, 400.0, -900.0);
            ui.settle();
        }
        if seed % 4 == 0 {
            ui.0.update(|s, tx| {
                tx.instant();
                let one = s.db.contacts[0].as_ref().clone();
                for k in 0..200usize {
                    let mut c = one.clone();
                    (c.id, c.stage) = (format!("more-{k}"), Stage::ALL[k % Stage::ALL.len()]);
                    s.db.contacts.push(c.into());
                }
                (s.screen, s.proj, s.contacts.on) = (Screen::Projects, Some(one.project), true);
            });
            ui.0.frame(DT);
        }
        ui.keys("v");
        let (mut x, mut y) = (700.0, 400.0);
        for _ in 0..70 {
            let column = 330.0 + 190.0 * next(6) as f32;
            match next(16) {
                0 => ui.keys("s"),
                1 => ui.press(Key::Escape),
                2 => ui.press(Key::Down),
                3 => ui.press(Key::Right),
                4 => ui.keys("J"),
                5 => {
                    let size = if next(2) == 0 { (960.0, 640.0) } else { SIZE };
                    ui.0.set_viewport(size, 1.0);
                }
                6..=8 => {
                    let by = if next(3) == 0 { 300.0 } else { -500.0 };
                    ui.0.wheel(column, 400.0, by);
                }
                9 | 10 => {
                    (x, y) = (column, 120.0 + next(600) as f32);
                    ui.0.pointer_move(x, y);
                }
                11 => {
                    ui.0.pointer_down(x, y);
                }
                12 => {
                    ui.0.pointer_up(x, y);
                }
                13 => ui.keys("v"),
                _ => (0..next(5)).for_each(|_| {
                    ui.0.frame(DT);
                }),
            }
            ui.0.frame(DT);
        }
    }
}

/// The way there: an arrow key with an issue open went through "save what was typed". That compared
/// the cut text with the uncut one, so passing an issue whose text ends in a blank rewrote it.
#[test]
fn looking_at_an_issue_never_edits_it() {
    let texts = [
        ("Title", "Ends in a line break\n"),
        ("Title", "Ends in a blank "),
        ("Title ", "Plain"),
        (" Title", "Plain"),
    ];
    for (title, desc) in texts {
        let mut ui = Ui::new(50);
        let order = ui.s().order();
        for id in &order[..3] {
            let i = ui.0.state.db.issue_mut(id).unwrap();
            (i.title, i.desc) = (title.into(), desc.into());
        }
        let before = ui.s().db.clone();
        ui.0.state.cur = order[0].clone();
        ui.press(Key::Enter);
        ui.press(Key::Down);
        ui.press(Key::Down);
        ui.press(Key::Escape);
        assert!(ui.s().db == before, "{title:?} {desc:?} was rewritten");
        assert!(!ui.s().can_undo() && ui.s().toast.is_none());
    }
    // A real edit is still one.
    let mut ui = Ui::new(50);
    let id = ui.s().order()[0].clone();
    ui.0.state.db.issue_mut(&id).unwrap().desc = "Old\n".into();
    ui.0.state.cur = id.clone();
    ui.press(Key::Enter);
    ui.0.state.desc_edit = rune::TextEdit::new("New");
    ui.press(Key::Escape);
    assert_eq!(ui.s().db.issue(&id).unwrap().desc, "New");
}
