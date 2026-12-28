//! Picking issues with the mouse, as a hand does it: beside the box, and without a moment of rest.
use rune::{Env, Runtime};
use zack_app::state::{Screen, State};
use zack_app::views;

struct Ui(Runtime<State>, f64);
impl Ui {
    fn new() -> Self {
        let mut s = State::mock();
        s.screen = Screen::Issues;
        s.cur = String::new();
        let mut rt = Runtime::new(s, views::view, (1200.0, 900.0), Env::new(true, 1.0));
        rt.enable_key_warnings();
        let mut ui = Self(rt, 0.0);
        ui.frame();
        ui.frame();
        ui
    }
    fn frame(&mut self) {
        self.0.frame(self.1);
        self.1 += 1.0 / 60.0;
    }
    fn rect(&self, key: &str) -> [f32; 4] {
        let all = self.0.elements();
        let it = all.iter().find(|e| e.key.as_deref() == Some(key));
        it.unwrap_or_else(|| panic!("no {key}")).rect
    }
    /// The pointer arrives and presses at once. The frame between press and release shows the hover.
    fn tap(&mut self, x: f32, y: f32) {
        self.0.pointer_move(x, y);
        self.0.pointer_down(x, y);
        self.frame();
        self.0.pointer_up(x, y);
        self.frame();
    }
    fn picked(&self) -> Vec<&str> {
        let mut all: Vec<&str> = self.0.state.sel.iter().map(String::as_str).collect();
        all.sort_unstable();
        all
    }
    /// Every text and where it stands.
    fn texts(&self) -> Vec<(String, [f32; 4])> {
        let all = self.0.elements();
        all.iter()
            .filter_map(|e| Some((e.text.clone()?, e.rect)))
            .collect()
    }
}
const FIVE: [&str; 5] = ["Z-38", "Z-42", "Z-45", "Z-49", "Z-61"];

#[test]
fn the_whole_left_edge_of_a_row_picks_and_never_opens() {
    // Left of the box, right of it, above, below and on it.
    for (dx, dy) in [
        (1.0, 18.0),
        (27.5, 18.0),
        (15.0, 1.0),
        (15.0, 35.0),
        (15.0, 18.0),
    ] {
        for rest in [true, false] {
            let mut ui = Ui::new();
            for id in FIVE {
                let [x, y, _, h] = ui.rect(&format!("row-{id}"));
                assert_eq!(h, 36.0);
                if rest {
                    ui.0.pointer_move(x + dx, y + dy);
                    ui.frame();
                    ui.frame();
                }
                ui.tap(x + dx, y + dy);
                assert_eq!(ui.0.state.open, None, "{dx} {dy} opened {id}");
            }
            assert_eq!(ui.picked(), FIVE, "at {dx} {dy}, with rest: {rest}");
        }
    }
}

/// The first press on a row, before the pointer was ever on it: nothing that comes with the cursor
/// may take the press away.
#[test]
fn a_press_without_a_moment_of_rest_counts_on_everything_in_a_row() {
    let mut ui = Ui::new();
    let [x, y, _, _] = ui.rect("row-Z-53");
    ui.0.pointer_move(x + 15.0, y + 18.0);
    ui.frame();
    ui.tap(x + 15.0, y + 18.0);
    assert_eq!(ui.picked(), ["Z-53"]);
    // Every row shows its box now. The cursor comes to this one between press and release.
    let [x, y, _, _] = ui.rect("row-Z-45");
    ui.tap(x + 15.0, y + 18.0);
    assert_eq!(ui.picked(), ["Z-45", "Z-53"], "a lost press");
    ui.tap(x + 15.0, y + 18.0);
    assert_eq!(ui.picked(), ["Z-53"], "the second press takes it back");

    let draft = ui.0.state.db.issues.iter().find(|i| i.draft);
    let draft = draft.expect("a draft").id.clone();
    let [x, y, w, h] = ui.rect(&format!("approve-{draft}"));
    ui.tap(x + w / 2.0, y + h / 2.0);
    let waits = ui.0.state.db.issue(&draft).is_some_and(|i| i.draft);
    assert!(!waits, "Approve counts");
    assert_eq!(ui.0.state.open, None);

    let [x, y, _, h] = ui.rect("row-Z-45");
    ui.tap(x + 200.0, y + h / 2.0);
    assert_eq!(ui.0.state.open.as_deref(), Some("Z-45"), "the title opens");
}

#[test]
fn the_box_shows_with_the_pointer_and_moves_nothing() {
    let mut ui = Ui::new();
    let boxes = |ui: &Ui| {
        let keys = ui.0.elements().into_iter().filter_map(|e| e.key);
        keys.filter(|k| k.starts_with("box-")).collect::<Vec<_>>()
    };
    let before = ui.texts();
    assert!(boxes(&ui).is_empty());
    let [x, y, _, _] = ui.rect("row-Z-45");
    ui.0.pointer_move(x + 300.0, y + 18.0);
    ui.frame();
    ui.frame();
    assert_eq!(boxes(&ui), ["box-Z-45"], "only the row under the pointer");
    assert_eq!(ui.texts(), before);
}
