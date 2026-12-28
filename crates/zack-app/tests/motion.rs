//! What may move, and what may not. An action lands whole in its own frame. Only what
//! `views/motion.rs` wraps comes in over a few frames, and only when the pointer asked for it.
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use std::collections::HashMap;
use zack_app::model::{St, Stage};
use zack_app::state::{Screen, State};
use zack_app::{keys, views};

const DT: f64 = 1.0 / 60.0;

struct Ui(Runtime<State>);
/// What of an element can move: place, opacity, scale, fill, ink, and whether it is on its way out.
type Look = ([i32; 4], i32, i32, String, bool);
impl Ui {
    fn new() -> Self {
        let mut s = State::mock();
        s.freeze();
        let mut rt = Runtime::new(s, views::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.hooks.on_key_capture = Some(keys::capture);
        rt.enable_key_warnings();
        // As in a window: what no input asked for shows at once, unless it says otherwise.
        rt.core_mut().enable_motion_needs_cause();
        rt.frame(0.0);
        let mut ui = Self(rt);
        ui.settle();
        ui
    }
    fn settle(&mut self) {
        for _ in 0..240 {
            if !self.0.frame(DT) {
                return;
            }
        }
        panic!("something never stops moving");
    }
    fn send(&mut self, key: Key) {
        let shift = matches!(&key, Key::Text(t) if t.chars().any(char::is_uppercase));
        let mods = Mods {
            shift,
            ..Mods::default()
        };
        self.0.key(KeyEvent { key, mods });
    }
    fn keys(&mut self, text: &str) {
        for c in text.chars() {
            self.send(Key::Text(c.to_string()));
            self.0.frame(DT);
        }
    }
    /// The project of the first contact, as a list or as a board.
    fn contacts(&mut self, board: bool) {
        self.0.update(move |s, tx| {
            tx.instant();
            let project = s.db.contacts[0].project.clone();
            (s.screen, s.proj) = (Screen::Projects, Some(project));
            (s.contacts.on, s.contacts.board) = (true, board);
        });
        self.0.frame(DT);
        self.settle();
    }
    /// The middle of the element with this key or label.
    fn at(&self, name: &str) -> (f32, f32) {
        let all = self.0.elements();
        let hit = all
            .iter()
            .find(|e| e.key.as_deref() == Some(name))
            .or_else(|| all.iter().find(|e| e.label.as_deref() == Some(name)));
        let [x, y, w, h] = hit
            .unwrap_or_else(|| panic!("{name} is not on screen"))
            .rect;
        (x + w / 2.0, y + h / 2.0)
    }
    fn hover(&mut self, name: &str) {
        let (x, y) = self.at(name);
        self.0.pointer_move(x, y);
    }
    /// The pointer rests on it first, so only the click itself is judged.
    fn click(&mut self, name: &str) {
        self.hover(name);
        self.settle();
        let (x, y) = self.at(name);
        self.0.pointer_down(x, y);
        self.0.frame(DT);
        self.0.pointer_up(x, y);
    }
    fn look(&self) -> HashMap<String, (String, Look)> {
        let px = |v: f32| (v * 4.0).round() as i32;
        let part = |v: f32| (v * 255.0).round() as i32;
        let all = self.0.elements();
        all.iter()
            .map(|e| {
                let name = e.key.clone().or(e.label.clone()).or(e.text.clone());
                let look = (
                    e.rect.map(px),
                    part(e.opacity * e.layer_opacity),
                    part(e.scale),
                    format!("{:?} {:?}", e.effective_fill, e.text_color),
                    e.exiting,
                );
                (e.path.clone(), (name.unwrap_or_default(), look))
            })
            .collect()
    }
    /// The names of everything that still changes after the frame of the action.
    fn late(&mut self, act: impl FnOnce(&mut Self)) -> Vec<String> {
        self.settle();
        act(self);
        self.0.frame(DT);
        let landed = self.look();
        let mut late = vec![];
        for n in 1..=30 {
            self.0.frame(DT);
            let now = self.look();
            for (path, (name, look)) in &now {
                let was = landed.get(path).map(|l| &l.1);
                if was != Some(look) {
                    let fades = was.is_none_or(|w| w.1 != look.1);
                    let how = if fades { "fades" } else { "moves" };
                    late.push(format!("{name} [{path}] {how} in frame {n}"));
                }
            }
            for (path, (name, _)) in &landed {
                if !now.contains_key(path) {
                    late.push(format!("{name} [{path}] left in frame {n}"));
                }
            }
        }
        late.sort();
        late.dedup_by_key(|l| l.split(" in frame").next().unwrap_or_default().to_string());
        late
    }
}

#[test]
fn an_action_lands_in_its_own_frame() {
    type Step = fn(&mut Ui);
    let steps: [(&str, Step, Step); 15] = [
        ("hover a row", |ui| ui.keys("ga"), |ui| ui.hover("row-Z-42")),
        (
            "leave a row for the next",
            |ui| {
                ui.keys("ga");
                ui.hover("row-Z-42");
            },
            |ui| ui.hover("row-Z-38"),
        ),
        ("another page", |_| {}, |ui| ui.click("nav-Projects")),
        ("list to board", |ui| ui.keys("ga"), |ui| ui.click("Board")),
        ("another tab", |ui| ui.keys("ga"), |ui| ui.click("Active")),
        (
            "fold a group",
            |ui| ui.keys("ga"),
            |ui| ui.click("group-Todo"),
        ),
        (
            "another theme by pointer",
            |ui| ui.keys("V"),
            |ui| ui.click("theme-light"),
        ),
        ("another theme by key", |ui| ui.keys("V"), |ui| ui.keys("2")),
        (
            "another accent",
            |ui| ui.keys("V"),
            |ui| ui.click("accent-ember"),
        ),
        (
            "close a popover by pointer",
            |ui| ui.keys("V"),
            |ui| {
                ui.0.pointer_down(900.0, 500.0);
                ui.0.pointer_up(900.0, 500.0);
            },
        ),
        ("open a menu by key", |ui| ui.keys("ga"), |ui| ui.keys("s")),
        (
            "open an issue by key",
            |ui| ui.keys("ga"),
            |ui| ui.send(Key::Enter),
        ),
        (
            "close an issue by pointer",
            |ui| {
                ui.keys("ga");
                ui.send(Key::Enter);
            },
            |ui| ui.click("Close, Esc"),
        ),
        (
            "focus a field",
            |ui| ui.keys("c"),
            |ui| ui.click("new-details"),
        ),
        (
            "answer by key",
            |_| {},
            |ui| {
                for _ in 0..30 {
                    ui.0.frame(DT);
                }
                ui.send(Key::Enter);
            },
        ),
    ];
    let mut bad = String::new();
    for (name, before, act) in steps {
        let mut ui = Ui::new();
        before(&mut ui);
        let late = ui.late(act);
        if !late.is_empty() {
            bad += &format!(
                "{name}: {} late\n  {}\n",
                late.len(),
                late[..late.len().min(6)].join("\n  ")
            );
        }
    }
    assert!(bad.is_empty(), "\n{bad}");
}

/// The pointer opens these over a few frames. A button it held swings back, and the line a layer took
/// it from lets its hover fill go, see DESIGN_SYSTEM §5. Everything else stands still meanwhile.
#[test]
fn only_what_the_pointer_opened_comes_in() {
    type Step = fn(&mut Ui);
    let steps: [(&str, Step, Step, &[&str]); 6] = [
        (
            "an issue",
            |ui| ui.keys("ga"),
            |ui| ui.click("row-Z-42"),
            &["inspector"],
        ),
        (
            "a contact",
            |ui| ui.contacts(false),
            |ui| {
                let id = ui.0.state.db.contacts[0].id.clone();
                ui.click(&format!("contact-{id}"));
            },
            &["contact"],
        ),
        (
            "a menu",
            |ui| ui.keys("ga"),
            |ui| ui.click("filter"),
            &["menu", "filter"],
        ),
        (
            "the theme popover",
            |_| {},
            |ui| ui.click("Theme"),
            &["theme-popover", "nav-Theme"],
        ),
        (
            "the question after an answer",
            |ui| {
                for _ in 0..30 {
                    ui.0.frame(DT);
                }
            },
            |ui| ui.click("option-1"),
            &["card-", "toast"],
        ),
        (
            "the chevron of a group",
            |_| {},
            |ui| ui.click("handled"),
            &["handled"],
        ),
    ];
    let mut bad = String::new();
    for (name, before, act, inside) in steps {
        let mut ui = Ui::new();
        before(&mut ui);
        let late = ui.late(act);
        let own = |l: &&String| inside.iter().any(|i| l.contains(i));
        if !late.iter().any(|l| own(&l)) {
            bad += &format!("{name} does not come in\n");
        }
        for l in late.iter().filter(|l| !own(l)).take(6) {
            bad += &format!("{name} moves {l}\n");
        }
        // The page never shows through a surface on its way in. A menu may still go with the button
        // it hangs on, which swings back.
        let shells = [
            "inspector [",
            "contact [",
            "menu [",
            "theme-popover [",
            "toast-",
        ];
        let through =
            |l: &&String| l.contains("] fades") && shells.iter().any(|s| l.starts_with(s));
        for l in late.iter().filter(through) {
            bad += &format!("{name}: the page shows through, {l}\n");
        }
    }
    assert!(bad.is_empty(), "\n{bad}");
}

/// An agent connects while you watch: its row fades in, and the rows it pushes down are simply there.
#[test]
fn only_the_row_of_a_new_agent_fades_in() {
    let mut ui = Ui::new();
    ui.keys("gk");
    ui.click("copy-prompt");
    ui.settle();
    let agents = |ui: &Ui| -> Vec<_> {
        let all = ui.0.elements();
        let rows = all.iter().filter_map(|e| Some((e.key.clone()?, e.rect)));
        rows.filter(|(k, _)| k.starts_with("agent-")).collect()
    };
    let before = agents(&ui);
    let late = ui.late(|ui| {
        for _ in 0..300 {
            ui.0.update(|s, tx| {
                s.poll(tx.clock(), tx);
            });
            if ui.0.state.newcomer.is_some() {
                return;
            }
            ui.0.frame(DT);
        }
        panic!("the agent never connects");
    });
    assert!(!late.is_empty(), "the row does not fade in");
    let own = "agent-claude-studio";
    assert!(late.iter().all(|l| l.contains(own)), "{late:#?}");
    assert_eq!(
        agents(&ui)[..before.len()],
        before,
        "the rows above it moved"
    );
}

/// A dragged card is solid in the hand, leaves a hollow behind and keeps the cursor.
#[test]
fn a_dragged_card_leaves_a_hollow_and_keeps_the_cursor() {
    for contacts in [false, true] {
        let mut ui = Ui::new();
        let (own, other) = if contacts {
            ui.contacts(true);
            let all = &ui.0.state.db.contacts;
            let own = &all[0];
            let mut rest = all.iter().filter(|c| c.project == own.project);
            let other = rest.find(|c| c.stage != own.stage && c.stage != Stage::Lost);
            (own.id.clone(), other.unwrap().id.clone())
        } else {
            ui.keys("gav");
            let all = ui.0.state.ordered();
            let first = |st| all.iter().find(|i| i.st == st && !i.draft).unwrap();
            (first(St::Working).id.clone(), first(St::Todo).id.clone())
        };
        let card = |id: &str| format!("{}-{id}", if contacts { "contact" } else { "row" });
        // A contact sits in a row that has the same key, so the faintest of them counts.
        let see = |ui: &Ui| {
            let all = ui.0.elements();
            let own = all.iter().filter(|e| e.key.as_ref() == Some(&card(&own)));
            own.map(|e| e.opacity).reduce(f32::min)
        };
        ui.hover(&card(&own));
        ui.settle();
        let (x, y) = ui.at(&card(&own));
        let (tx, ty) = ui.at(&card(&other));
        ui.0.pointer_down(x, y);
        ui.0.frame(DT);
        for (x, y) in [(x + 20.0, y + 20.0), (tx, ty)] {
            ui.0.pointer_move(x, y);
            ui.0.frame(DT);
        }
        let cur = if contacts {
            &ui.0.state.contacts.cur
        } else {
            &ui.0.state.cur
        };
        assert_eq!(cur, &own, "the cursor went to what the card passes");
        assert_eq!(see(&ui), Some(0.4), "{own} leaves no hollow");
        ui.send(Key::Escape);
        ui.0.pointer_up(tx, ty);
        ui.settle();
        assert_eq!(see(&ui), Some(1.0), "{own} is not back");
    }
}

/// One file names curves and durations, so there is one place to read what moves.
#[test]
fn only_one_file_knows_how_things_move() {
    fn walk(dir: &std::path::Path, bad: &mut Vec<String>) {
        for f in std::fs::read_dir(dir).unwrap() {
            let path = f.unwrap().path();
            if path.is_dir() {
                walk(&path, bad);
                continue;
            }
            if path.ends_with("views/motion.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            for word in [
                "Easing",
                "Curve::",
                "Spring::",
                "Anim::",
                "Transition::",
                ".transition(",
                ".press_scale(",
                ".press_motion(",
                ".hover_scale(",
                ".animated()",
            ] {
                if text.contains(word) {
                    bad.push(format!("{} names {word}", path.display()));
                }
            }
        }
    }
    let mut bad = vec![];
    let src = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
    walk(std::path::Path::new(src), &mut bad);
    assert!(bad.is_empty(), "{bad:#?}");
}

/// An answer by key has the next question whole in the same frame, and a question comes in only
/// after an answer, not when you leaf through the list.
#[test]
fn the_next_question_steps_in_after_a_pointer_answer_only() {
    let mut ui = Ui::new();
    let second = ui.0.state.db.inbox[1].id.clone();
    ui.click(&format!("item-{second}"));
    ui.0.frame(DT);
    assert_eq!(ui.0.state.stepping, None);
    for _ in 0..30 {
        ui.0.frame(DT);
    }
    ui.send(Key::Enter);
    ui.0.frame(DT);
    assert_eq!(ui.0.state.stepping, None);
    for _ in 0..30 {
        ui.0.frame(DT);
    }
    ui.click("option-1");
    ui.0.frame(DT);
    assert_eq!(ui.0.state.stepping, ui.0.state.item);
    assert!(ui.0.state.item.is_some());
    ui.click("nav-Projects");
    ui.keys("gi");
    assert_eq!(ui.0.state.stepping, None, "it steps in once");
}
