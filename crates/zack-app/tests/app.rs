//! The app driven like a person drives it: real key events through a headless Rune runtime.
use rune::{Env, Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, Runtime};
use zack_app::model::*;
use zack_app::signin::Step;
use zack_app::state::{Act, Overlay, Prop, Screen, State, ToastAct};
use zack_app::store::Pending;
use zack_app::theme::{Accent, Theme};
use zack_app::{keys, scenes, views};

struct Ui(Runtime<State>);
impl Ui {
    fn new() -> Self {
        Self::sized(1440.0, 900.0)
    }
    fn sized(w: f32, h: f32) -> Self {
        Self::of(State::mock(), w, h)
    }
    fn of(s: State, w: f32, h: f32) -> Self {
        let mut rt = Runtime::new(s, views::view, (w, h), Env::new(true, 1.0));
        rt.hooks.on_key_capture = Some(keys::capture);
        rt.enable_key_warnings();
        rt.frame(0.0);
        let mut ui = Self(rt);
        ui.rest();
        ui
    }
    /// The question has been in sight for a moment. The first frame reports that it came into sight.
    fn rest(&mut self) {
        self.0.frame(0.0);
        self.0.frame(0.5);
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
            self.press(
                Key::Text(c.to_string()),
                Mods {
                    shift: c.is_uppercase(),
                    ..Mods::default()
                },
            );
        }
    }
    fn click(&mut self, key: &str) {
        let (x, y) = self
            .0
            .find(key)
            .unwrap_or_else(|| panic!("{key} is not on screen"));
        self.0.pointer_down(x, y);
        self.0.pointer_up(x, y);
        self.0.frame(1.0 / 60.0);
    }
    fn has(&self, key: &str) -> bool {
        self.0.find(key).is_some()
    }
    fn label(&self, key: &str) -> String {
        let all = self.0.elements();
        all.iter()
            .find(|e| e.key.as_deref() == Some(key))
            .and_then(|e| e.label.clone())
            .unwrap_or_default()
    }
    fn first_result(&self) -> String {
        self.label(&format!("pal-{}", self.s().result_ids()[0]))
    }
    fn st(&self, id: &str) -> St {
        self.0.state.db.issue(id).unwrap().st
    }
    fn s(&self) -> &State {
        &self.0.state
    }
}

#[test]
fn enter_releases_z42_in_the_next_frame() {
    let mut ui = Ui::new();
    assert_eq!((ui.st("Z-42"), ui.s().db.inbox.len()), (St::Needs, 4));
    let before = ui.s().db.leases.len();
    ui.key(Key::Enter);

    let s = ui.s();
    assert_eq!(ui.st("Z-42"), St::Working);
    assert_eq!(
        s.db.agent("codex-hetzner").unwrap().state,
        AgentState::Working
    );
    assert_eq!(s.db.leases.len(), before + 1);
    let lease =
        s.db.leases
            .iter()
            .find(|l| l.key == "STRIPE_RESTRICTED_KEY")
            .unwrap();
    assert_eq!((lease.who.as_str(), lease.min), ("codex-hetzner", 480));
    assert_eq!(
        s.item.as_deref(),
        Some(s.db.inbox[0].id.as_str()),
        "the next card is up"
    );
    assert_eq!(ui.label("inbox-count"), "3 waiting for you");
    assert_eq!(
        ui.label("toast"),
        "Z-42 · codex-hetzner started · key for 8 h"
    );
    assert_ne!(
        s.toast.as_ref().unwrap().act,
        ToastAct::Undo,
        "key releases have no undo"
    );

    // Z explains itself instead of taking the key back.
    ui.keys("z");
    assert_eq!(ui.st("Z-42"), St::Working);
    assert_eq!(ui.s().db.leases.len(), before + 1);
}

/// Which questions are still open.
fn open(ui: &Ui) -> Vec<&str> {
    ui.s().db.inbox.iter().map(|a| a.id.as_str()).collect()
}

#[test]
fn a_question_takes_no_answer_meant_for_the_one_before() {
    // Typed ahead: the second Enter arrives while the next question has barely appeared.
    let mut ui = Ui::new();
    ui.key(Key::Enter);
    ui.key(Key::Enter);
    ui.keys("1e");
    assert_eq!(open(&ui), ["i2", "i3", "i4"]);
    ui.rest();
    ui.key(Key::Enter);
    assert_eq!(open(&ui), ["i3", "i4"]);

    // The next one hands out three keys. A double click must not reach it.
    ui.click("option-1");
    assert_eq!(open(&ui), ["i3", "i4"]);
    assert!(!ui.s().db.leases.iter().any(|l| l.who == "hermes-fra"));
    ui.rest();
    ui.click("option-1");
    assert_eq!(open(&ui), ["i4"]);

    // Out of a dialog: Enter runs the command, the second Enter stays without effect.
    let mut ui = Ui::new();
    ui.rest();
    ui.press(
        Key::Command('k'),
        Mods {
            cmd: true,
            ..Mods::default()
        },
    );
    ui.keys("inbox");
    ui.key(Key::Enter);
    ui.key(Key::Enter);
    assert!(ui.s().ov.is_none());
    assert_eq!(open(&ui).len(), 4);

    // Whoever walks there has chosen the question and need not wait.
    let mut ui = Ui::new();
    ui.keys("j2");
    assert_eq!(open(&ui), ["i1", "i3", "i4"]);
}

#[test]
fn a_held_key_moves_but_never_acts() {
    let hold = |ui: &mut Ui, code: PhysicalKeyCode, key: Key| {
        for n in 0..90 {
            let mods = Mods::default();
            ui.0.physical_key_input(
                PhysicalInput::Key {
                    key: code,
                    mods,
                    pressed: true,
                    repeat: n > 0,
                    text: None,
                    consumed_mods: mods,
                },
                KeyEvent {
                    key: key.clone(),
                    mods,
                },
                None,
            );
            ui.0.frame(1.0 / 30.0);
        }
    };
    // Three seconds on Enter, then on E: one question each.
    let mut ui = Ui::new();
    hold(&mut ui, PhysicalKeyCode::Enter, Key::Enter);
    assert_eq!(open(&ui), ["i2", "i3", "i4"]);
    hold(&mut ui, PhysicalKeyCode::KeyE, Key::Text("e".into()));
    assert_eq!(open(&ui), ["i3", "i4"]);
    hold(&mut ui, PhysicalKeyCode::KeyJ, Key::Text("j".into()));
    assert_ne!(ui.s().item.as_deref(), Some("i3"), "J keeps walking");
}

#[test]
fn an_answer_is_final_in_the_sample_as_well() {
    let mut ui = Ui::new();
    ui.keys("j");
    ui.keys("2");
    assert_eq!((ui.st("Z-38"), ui.s().db.inbox.len()), (St::Working, 3));
    assert_eq!(ui.s().toast.as_ref().unwrap().act, ToastAct::None);
    ui.keys("z");
    assert_eq!((ui.st("Z-38"), ui.s().db.inbox.len()), (St::Working, 3));
    assert_eq!(ui.label("toast"), "This is final and has no undo.");
}

#[test]
fn the_palette_searches_while_you_type() {
    let mut ui = Ui::new();
    ui.press(
        Key::Command('k'),
        Mods {
            cmd: true,
            ..Mods::default()
        },
    );
    assert!(matches!(ui.s().ov, Some(Overlay::Palette { .. })));
    ui.0.frame(1.0 / 60.0);
    // C, Z and V are shortcuts elsewhere. Here they are letters.
    ui.keys("stripe");
    assert_eq!(ui.s().query.text, "stripe");
    assert!(ui.first_result().starts_with("Z-42"));
    ui.key(Key::Enter);
    assert_eq!(ui.s().open.as_deref(), Some("Z-42"));
    assert!(ui.has("inspector"));
}

#[test]
fn shift_v_changes_theme_and_accent_live() {
    let mut ui = Ui::new();
    ui.keys("V");
    assert!(ui.has("theme-popover"));
    for (n, t) in Theme::ALL.into_iter().enumerate() {
        ui.keys(&(n + 1).to_string());
        assert_eq!(ui.s().t.theme, t);
    }
    ui.key(Key::Right);
    assert_eq!(ui.s().t.accent_name, Accent::Ember);
    ui.key(Key::Left);
    ui.key(Key::Left);
    assert_eq!(ui.s().t.accent_name, Accent::Indigo);
    ui.key(Key::Escape);
    assert!(!ui.has("theme-popover"));
}

#[test]
fn the_team_of_a_new_workspace_says_how_to_connect_an_agent() {
    let mut ui = Ui::new();
    ui.0.update(|s, tx| {
        s.db.agents.clear();
        s.run(Act::Team, tx);
    });
    ui.rest();
    assert_eq!(ui.label("team-connect"), "Connect an agent");
    ui.click("team-connect");
    ui.rest();
    assert!(!ui.s().team);
    assert_eq!(ui.s().screen, Screen::Agents);
}

#[test]
fn a_long_question_leaves_room_for_the_others_in_the_list() {
    let mut ui = Ui::new();
    let part = "**What I found**\n1. Friday costs orders.\n2. Monday is safe.\n\n";
    ui.0.update(|s, _| s.db.inbox[0].q = part.repeat(12));
    ui.rest();
    let all = ui.0.elements();
    let rows: Vec<[f32; 4]> = all
        .iter()
        .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("item-")))
        .map(|e| e.rect)
        .collect();
    assert_eq!(rows.len(), ui.s().db.inbox.len());
    assert!(rows.iter().all(|r| r[3] < 120.0), "{rows:?}");
}

/// A row leaves out the signs of Markdown where they are nothing else. The card shows every letter
/// that somebody agrees to: "# " before a line can be what keeps a command from running.
#[test]
fn a_row_leaves_signs_out_and_a_card_never_does() {
    use zack_app::views::widgets::glance;
    let short = glance("## Costs\n**Friday:** none, (**really**)");
    assert_eq!(short, "Costs Friday: none, (really)");
    for same in [
        "2**10**2",
        "a ** b ** c",
        "#318 is red",
        "**open",
        "Delete src/**/*.rs and dist/**/*.js?",
        "Run `rm -rf ./**` and `rm -rf /tmp/**`?",
        "(a)**(b) + (c)**(d)",
        "Card ****-****",
        "Deploy this? # DRY_RUN=true",
    ] {
        assert_eq!(glance(same), same);
    }
    let mut ui = Ui::new();
    let raw = "Deploy with **this** file?\n# DRY_RUN=true\nrm -rf ./**";
    let a = &mut ui.0.state.db.inbox[0];
    (a.q, a.cx) = (raw.into(), raw.replace("Deploy", "Context"));
    let id = a.id.clone();
    ui.0.update(|s, tx| s.run(Act::Item(id), tx));
    ui.0.frame(0.5);
    let all = ui.0.elements();
    let drawn = |t: &str| all.iter().any(|e| e.text.as_deref() == Some(t));
    assert!(drawn(raw), "the question");
    assert!(drawn(&raw.replace("Deploy", "Context")), "the context");
}

/// An agent may ask about no issue. Then none is blocked when the question is closed.
#[test]
fn closing_a_question_names_only_an_issue_that_is_there() {
    for (about, said) in [
        ("Z-42", "Closed without an answer. Z-42 is blocked."),
        ("", "Closed without an answer."),
    ] {
        let mut state = State::mock();
        state.db.inbox[0].issue = about.into();
        let mut ui = Ui::of(state, 1440.0, 900.0);
        ui.keys("e");
        assert_eq!(ui.s().toast.as_ref().unwrap().text, said);
    }
}

#[test]
fn space_peeks_and_v_toggles_the_board() {
    let mut ui = Ui::new();
    ui.keys("ga");
    assert_eq!(ui.s().screen, Screen::Issues);
    ui.keys(" ");
    assert!(matches!(&ui.s().ov, Some(Overlay::Peek { id }) if id == "Z-42"));
    ui.keys("j");
    assert!(matches!(&ui.s().ov, Some(Overlay::Peek { id }) if id == "Z-38"));
    ui.keys(" ");
    assert!(ui.s().ov.is_none());

    ui.keys("v");
    ui.0.frame(0.0);
    let all = ui.0.elements();
    let cols: Vec<[f32; 4]> = all
        .iter()
        .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("col-")))
        .map(|e| e.rect)
        .collect();
    assert_eq!(cols.len(), 6, "five columns and the Done rail");
    assert!(
        cols.iter().all(|r| r[0] >= 220.0 && r[0] + r[2] <= 1432.0),
        "nothing is cut off: {cols:?}"
    );
    assert_eq!(cols[5][2], 44.0);
    ui.click("col-Done");
    assert!(!ui.s().fold.contains(&St::Done));
    ui.keys("v");
    assert!(!ui.has("board"));
}

#[test]
fn typing_never_triggers_shortcuts() {
    let mut ui = Ui::new();
    ui.keys("r");
    ui.keys("czV1[?");
    assert_eq!(ui.s().reply["i1"].text, "czV1[?");
    assert!(ui.s().ov.is_none() && !ui.s().mini);
    assert_eq!(ui.s().db.inbox.len(), 4);
    ui.key(Key::Enter);
    assert_eq!(ui.s().db.inbox.len(), 3);
}

#[test]
fn drafts_get_the_next_number_and_selection_works_by_keyboard() {
    let mut ui = Ui::new();
    ui.keys("ga");
    let draft = ui
        .s()
        .db
        .issues
        .iter()
        .find(|i| i.draft)
        .unwrap()
        .id
        .clone();
    ui.click(&format!("approve-{draft}"));
    assert!(ui.s().db.issue("Z-63").is_some_and(|i| !i.draft));

    let first = ui.s().order()[0].clone();
    ui.0.state.cur = first;
    ui.keys("x");
    ui.press(
        Key::Down,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert_eq!(ui.s().sel.len(), 2);
    assert!(ui.has("capsule"));
    ui.key(Key::Escape);
    assert!(ui.s().sel.is_empty() && !ui.has("capsule"));
}

#[test]
fn a_new_issue_is_typed_and_created() {
    let mut ui = Ui::new();
    ui.keys("c");
    ui.0.frame(0.0);
    ui.keys("Ship it");
    ui.key(Key::Enter);
    let s = ui.s();
    assert!(s.ov.is_none());
    assert_eq!(s.db.issue("Z-63").unwrap().title, "Ship it");
    ui.keys("z");
    assert!(ui.s().db.issue("Z-63").is_none());
}

#[test]
fn revoking_asks_once_and_a_key_is_added_elsewhere() {
    let mut ui = Ui::new();
    ui.keys("gk");
    ui.0.update(|s, tx| s.run(Act::VaultTab(true), tx));
    ui.0.frame(0.0);
    let (id, n) = (ui.s().db.leases[0].id.clone(), ui.s().db.leases.len());
    ui.click(&format!("revoke-l:{id}"));
    assert_eq!(ui.s().db.leases.len(), n, "the first click only asks");
    ui.click("revoke-now");
    assert_eq!(ui.s().db.leases.len(), n - 1);

    // The app takes no key value. It says where the page is.
    ui.click("add-key");
    assert!(ui.s().ov.is_none());
    assert_eq!(
        ui.s().toast.as_ref().unwrap().text,
        "Add it in your browser"
    );
}

#[test]
fn every_scene_renders_named_and_without_warnings() {
    let names: std::collections::BTreeSet<_> = scenes::SCENES.iter().map(|s| s.0).collect();
    assert!(!names.is_empty());
    assert_eq!(names.len(), scenes::SCENES.len(), "two scenes share a name");
    for (name, scene) in scenes::SCENES {
        let mut ui = Ui::new();
        ui.0.update(|s, _| scene(s));
        ui.0.frame(0.0);
        ui.0.frame(0.0);
        assert_eq!(
            ui.0.key_warnings().unwrap_or_default(),
            &[] as &[String],
            "{name}"
        );
        assert!(ui.0.duplicate_keys().is_empty(), "{name}");
        for e in ui.0.elements().iter().filter(|e| e.focusable) {
            assert!(
                e.accessible_name.as_ref().is_some_and(|n| !n.is_empty()),
                "{name}: {} has no name",
                e.path
            );
        }
    }
}

fn scene(name: &str) -> Ui {
    show(name, Ui::new())
}
fn show(name: &str, mut ui: Ui) -> Ui {
    let f = scenes::SCENES.iter().find(|s| s.0 == name).unwrap().1;
    ui.0.update(|s, tx| {
        f(s);
        s.poll(0.0, tx);
    });
    ui.0.frame(0.0);
    ui.0.frame(0.0);
    ui
}
impl Ui {
    /// Where these exact words stand: x, y, width, height.
    fn words(&self, text: &str) -> [f32; 4] {
        let all = self.0.elements();
        all.iter()
            .find(|e| e.text.as_deref() == Some(text))
            .unwrap_or_else(|| panic!("no “{text}”"))
            .rect
    }
}

#[test]
fn the_handoff_says_what_enter_will_do() {
    let mut ui = scene("inbox-dark");
    ui.words("Live · webhooks and charges · read only");
    ui.words("Release with key for 8 h");
    ui.0.update(|s, tx| s.run(Act::Access("i1".into(), 60), tx));
    ui.0.frame(0.0);
    ui.words("Release with key for 1 h");
}

#[test]
fn a_narrow_window_keeps_the_answer_whole() {
    let wide = scene("inbox-dark").words("Release with key for 8 h");
    let ui = show("inbox-dark", Ui::sized(1024.0, 700.0));
    // Side by side it is exactly as wide as its words, so anything less would be a cut label.
    assert!(ui.words("Release with key for 8 h")[2] >= wide[2]);
    let all = ui.0.elements();
    let card = all.iter().find(|e| e.key.as_deref() == Some("decision"));
    let [x, _, w, _] = card.unwrap().rect;
    for words in [
        "Live · webhooks and charges · read only",
        "then it ends by itself",
        "codex-hetzner starts now",
    ] {
        let r = ui.words(words);
        assert!(r[0] >= x && r[0] + r[2] <= x + w - 24.0, "{words}: {r:?}");
    }
}

impl Ui {
    /// The card and what is seen of it: every text has its last character in sight, once scrolled
    /// to, and nothing sticks out. Returns the texts.
    fn read_card(&mut self, what: &str) -> Vec<String> {
        for w in self.0.overflow_warnings() {
            let w = format!("{w:?}");
            assert!(!w.contains("decision"), "{what}: {w}");
        }
        let on_card = |ui: &Ui| {
            let all = ui.0.elements();
            let on = |e: &rune::ElementInfo| {
                e.path.contains("decision")
                    && e.key.as_ref().is_some_and(|k| k.starts_with("text-"))
            };
            all.into_iter().filter(on).collect::<Vec<_>>()
        };
        let texts = on_card(self);
        assert!(texts.len() > 3, "{what}: {} texts", texts.len());
        for (n, text) in texts.iter().enumerate() {
            let key = text.key.clone().unwrap();
            self.0.update(move |_, tx| tx.scroll_into_view(key));
            self.0.frame(0.0);
            self.0.frame(1.0);
            self.0.frame(1.0);
            let all = self.0.elements();
            let pane = all
                .iter()
                .find(|e| e.key.as_ref().is_some_and(|k| k.starts_with("card-")));
            let [left, _, w, _] = pane.unwrap().rect;
            let e = &on_card(self)[n];
            let text = e.text.as_deref().unwrap();
            let start = text.char_indices().last().unwrap().0;
            let [_, y, _, h] = e.rect;
            // Down the last line, from edge to edge: both halves of the last character are there.
            let (from, to) = (e.rect[0].max(left), (e.rect[0] + e.rect[2]).min(left + w));
            let hit = |x: usize| {
                let x = from + x as f32;
                let hit = self.0.text_at_in("decision", x, y + h - 6.0, false)?;
                (hit.path == e.path).then_some(hit.offset)
            };
            let seen: Vec<usize> = (0..=(to - from) as usize).filter_map(hit).collect();
            assert!(
                seen.contains(&start) && seen.contains(&text.len()),
                "{what}: the end of “{text}” is not in sight, {:?} of {left} to {}",
                e.rect,
                left + w
            );
        }
        texts.into_iter().filter_map(|e| e.text).collect()
    }
}

/// Every card in a window of this size, on a screen of this scale.
fn every_text_is_whole(w: f32, h: f32, scale: f32) {
    use serde_json::{Value, json};
    use zack_proto::card::{Base, suggestion};
    let word = "deliveriesinternationalcommunications".repeat(3);
    let suggest = |op: &str, now: Value, input: Value| {
        let card = suggestion(op, &input, Some(&now), Base::Same, &[]);
        let x = Suggested::new(card, "/approve/x".into());
        let mut s = State::mock();
        s.db.inbox.truncate(1);
        let a = &mut s.db.inbox[0];
        a.kind = AskKind::Proposal;
        a.opts = x.options();
        a.suggested = Some(x);
        s
    };
    let of = |name: &str| {
        let mut s = State::mock();
        scenes::SCENES.iter().find(|s| s.0 == name).unwrap().1(&mut s);
        s
    };
    let only = |n: usize, f: &dyn Fn(&mut Ask)| {
        let mut s = State::mock();
        s.db.inbox = vec![s.db.inbox.swap_remove(n)];
        f(&mut s.db.inbox[0]);
        s.item = Some(s.db.inbox[0].id.clone());
        s
    };
    let project = |end: u8| {
        let slug = format!("{word}{end}");
        let now = json!({"id": "x", "slug": slug, "name": "Widgets", "health": "unknown"});
        let input = json!({"id": "x", "expected": "1", "slug": slug, "name": "Widgets",
            "health": "at_risk"});
        (suggest("project.save", now, input), slug)
    };
    let a63 = "A".repeat(63);
    let (one, two) = (format!("{a63}1"), format!("{a63}2"));
    let show = |what: &str, s: State, expected: &[&str]| {
        let what = format!("{what} at {w}x{h}, {scale}");
        let mut rt = Runtime::new(s, views::view, (w, h), Env::new(true, scale));
        rt.frame(0.0);
        let mut ui = Ui(rt);
        ui.rest();
        let texts = ui.read_card(&what);
        for x in expected {
            assert!(
                texts.iter().any(|t| t.contains(x)),
                "{what}: no “{x}”: {texts:?}"
            );
        }
        // What wraps always fits. The way out through the browser is for windows without room.
        let a = &ui.s().db.inbox[0];
        assert!(!ui.s().cut(a), "{what}");
    };
    let (from, to) = ("Approve payment EUR 1000", "Approve payment EUR 1999");
    show("price", of("card-price"), &[from, to]);
    let now = json!({"id": "x", "number": 42, "title": "Old", "body": one});
    let input = json!({"id": "x", "expected": "1", "patch": {"body": two}});
    show(
        "long word",
        suggest("issue.update", now, input),
        &[&one, &two],
    );
    for end in [1, 2] {
        let (s, slug) = project(end);
        show("project", s, &[&slug]);
    }
    let names = ["DELIVERIES_1", "international deliveries"];
    show("handoff", of("card-handoff"), &names);
    show(
        "answers",
        of("card-answers"),
        &["example.com/0", "example.com/2"],
    );
    let keys = only(2, &|a| {
        for k in &mut a.keys {
            k.right = format!("vault/{word}/{}", k.name);
        }
    });
    show("keys", keys, &["/NEON_BRANCH_KEY", "/SENTRY_AUTH_TOKEN"]);
    let single = only(1, &|a| {
        a.q = format!("Is it {word}1?");
        a.opts[0].label = format!("{word}1");
        a.opts[1].label = format!("{word}2");
    });
    let ends = [format!("{word}1"), format!("{word}2")];
    show("answer", single, &[&ends[0], &ends[1]]);
    for n in 0..4 {
        show("demo", only(n, &|_| {}), &[]);
    }
}
#[test]
fn a_small_window_shows_the_last_character_of_every_text() {
    every_text_is_whole(960.0, 600.0, 1.0);
}
#[test]
fn a_large_window_shows_the_last_character_of_every_text() {
    every_text_is_whole(1440.0, 900.0, 1.0);
}
#[test]
fn a_small_window_at_160_percent_shows_the_last_character_of_every_text() {
    every_text_is_whole(960.0, 600.0, 1.6);
}
#[test]
fn a_screen_of_1440_by_900_at_160_percent_shows_the_last_character_of_every_text() {
    every_text_is_whole(900.0, 562.5, 1.6);
}

#[test]
fn every_milestone_stands_on_its_date() {
    let ui = scene("projects-roadmap");
    let (all, d, span) = (ui.0.elements(), &ui.s().db, ui.s().span);
    let chart = all.iter().find(|e| e.key.as_deref() == Some("chart"));
    let [x, _, w, _] = chart.unwrap().rect;
    for m in d.projects.iter().flat_map(|p| &p.ms) {
        let name = format!("{}, {}", m.name, m.date);
        let mark = all.iter().find(|e| e.label.as_deref() == Some(&*name));
        let r = mark.unwrap().rect;
        let (at, date) = (
            r[0] + r[2] / 2.0,
            x + w * (m.day as f32 - span.from) / span.days,
        );
        assert!((at - date).abs() <= 0.5, "{name}: {at} instead of {date}");
    }
}

#[test]
fn the_facts_scene_shows_superseded_facts() {
    let ui = scene("wiki-facts");
    let page = ui.s().db.page("payments").unwrap();
    assert_eq!(
        page.facts.iter().filter(|f| f.superseded.is_some()).count(),
        2
    );
    for f in &page.facts {
        let [_, y, _, h] = ui.words(&f.text);
        assert!(y > 52.0 && y + h < 892.0, "{} is at {y}", f.text);
    }
}

#[test]
fn what_a_key_may_do_starts_under_where() {
    let ui = scene("vault-dark");
    let x = ui.words("Where")[0];
    for words in ["Mac Studio", "Test mode", "Never used"] {
        assert!((ui.words(words)[0] - x).abs() <= 0.5, "{words}");
    }
}

#[test]
fn board_titles_in_the_demo_read_in_full() {
    let ui = scene("board-dark");
    ui.words(&ui.s().db.issue("Z-62").unwrap().title);
}

#[test]
fn the_sidebar_names_slipping_projects_only() {
    let ui = scene("inbox-dark");
    let right = |x: [f32; 4]| x[0] + x[2];
    let (risk, off) = (ui.words("At risk"), ui.words("Off track"));
    assert!((right(risk) - right(off)).abs() <= 0.5, "one right edge");
    let all = ui.0.elements();
    assert!(!all.iter().any(|e| e.text.as_deref() == Some("On track")));
}

#[test]
fn a_long_board_title_ends_on_a_whole_word() {
    let mut ui = scene("board-dark");
    let title = "Keep the original file name, upload time and uploader on every import so support can trace a wrong row back to its source";
    ui.0.update(|s, _| s.db.issue_mut("Z-62").unwrap().title = title.into());
    ui.0.frame(0.0);
    let all = ui.0.elements();
    let shown = all
        .iter()
        .filter_map(|e| e.text.as_deref())
        .find(|x| x.starts_with("Keep the original") && x.ends_with('…'))
        .unwrap()
        .trim_end_matches('…');
    assert!(
        title[shown.len()..].starts_with([' ', ',']),
        "cut at “{shown}”"
    );
}

/// Views speak in tokens. A raw color there would not follow the theme.
#[test]
fn views_hold_no_raw_colors() {
    for f in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src/views")).unwrap() {
        let path = f.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        for bad in ["0x", "Color::srgb", "Color::WHITE", "Color::BLACK", "rgba("] {
            assert!(!text.contains(bad), "{} contains {bad}", path.display());
        }
    }
}

#[test]
fn the_first_screen_has_one_button_and_no_invented_data() {
    let server = || Some("https://zack.example".to_string());
    let mut ui = Ui::of(State::welcome(server(), None), 1440.0, 900.0);
    ui.words("Welcome to Zack");
    assert!(!ui.has("server"));
    assert!(ui.has("sign-in") && !ui.has("sidebar") && !ui.has("demo"));
    // Shortcuts of the workspace do nothing yet.
    ui.keys("c");
    assert!(ui.s().ov.is_none());
    ui.0.update(|s, tx| s.run(Act::Connect, tx));
    ui.0.frame(0.0);
    ui.words("Use another server");
    ui.key(Key::Escape);
    assert!(ui.s().ov.is_none() && ui.s().welcome.is_some());

    // Looking around is a choice, and every sample screen says what it is.
    ui.0.update(|s, tx| s.run(Act::Sample, tx));
    ui.0.frame(0.0);
    ui.words("Sample data · Sign in");
    ui.0.update(|s, tx| s.run(Act::ResetDemo, tx));
    ui.0.frame(0.0);
    assert!(ui.has("demo"), "fresh sample data is still sample data");
    assert!(!Ui::new().has("demo"), "--mock looks as before");
}

/// A dialog that holds something typed keeps everything else away, and never its own way on.
#[test]
fn every_dialog_takes_its_own_buttons_and_keys() {
    let page = Pending {
        key: "one".into(),
        op: "page.save".into(),
        input: serde_json::json!({"id": "x", "title": "Mine", "markdown": "My words"}),
        base_rev: "1".into(),
    };
    let issue = "Z-42".to_string();
    let mut search = State::mock();
    search.pick_first();
    let all = [
        search.ov.take().unwrap(),
        Overlay::Peek { id: issue.clone() },
        Overlay::Theme,
        Overlay::Conflict(Box::new(page.into())),
        Overlay::Evidence,
        Overlay::NewIssue,
        Overlay::NewProject,
        Overlay::Keys,
        Overlay::Connect,
        Overlay::Question { issue },
    ];
    let enter = || (Key::Enter, Mods::default());
    let send = || {
        let cmd = true;
        let mods = Mods {
            cmd,
            ..Mods::default()
        };
        (Key::Enter, mods)
    };
    // A new dialog needs its keys here, and a place in the list above.
    let keys = |ov: &Overlay| match ov {
        Overlay::NewIssue | Overlay::NewProject => vec![enter(), send()],
        Overlay::Palette { .. }
        | Overlay::Peek { .. }
        | Overlay::Menu(_)
        | Overlay::Evidence
        | Overlay::Connect
        | Overlay::Question { .. } => vec![enter()],
        Overlay::Theme | Overlay::Conflict(_) | Overlay::Keys => vec![],
    };
    let open = |ov: &Overlay| {
        let mut ui = Ui::new();
        ui.0.update(|s, _| {
            for field in [
                &mut s.draft.title,
                &mut s.draft.desc,
                &mut s.question,
                &mut s.evidence,
            ] {
                field.text = "Something typed".into();
            }
            s.source_ref.text = "Z-1".into();
            // Refused before anybody is asked.
            s.server.text = "http://zack.example".into();
            s.ov = Some(ov.clone());
        });
        ui.rest();
        ui
    };
    let buttons = |ui: &Ui| -> Vec<(String, [f32; 4])> {
        let all = ui.0.elements();
        let Some(dialog) = all.iter().find(|e| e.role == "dialog") else {
            return vec![];
        };
        let inside =
            |e: &&rune::ElementInfo| e.role == "button" && e.path.starts_with(&dialog.path);
        let found = all.iter().filter(inside);
        found
            .map(|e| (e.accessible_name.clone().unwrap_or_default(), e.rect))
            .collect()
    };
    let took = |ui: &Ui, what: &str| {
        let said = ui.label("toast");
        assert!(!said.starts_with("Finish or close"), "{what}: {said}");
    };
    let (mut pressed, mut sent) = (vec![], 0);
    for ov in &all {
        let name = format!("{ov:?}");
        let name = name.split([' ', '(']).next().unwrap();
        for (label, [x, y, w, h]) in buttons(&open(ov)) {
            let what = format!("{name}, {label}");
            let mut ui = open(ov);
            ui.0.pointer_down(x + w / 2.0, y + h / 2.0);
            ui.0.pointer_up(x + w / 2.0, y + h / 2.0);
            ui.rest();
            took(&ui, &what);
            if matches!(ui.s().ov, Some(Overlay::Menu(_))) {
                ui.key(Key::Enter);
                took(&ui, &format!("{what}, its menu"));
            }
            pressed.push(what);
        }
        for (key, mods) in keys(ov) {
            let mut ui = open(ov);
            if matches!(ov, Overlay::Evidence) {
                // The source comes first, and Enter sends from the note.
                ui.click("proof-note");
            }
            ui.press(key, mods);
            took(&ui, &format!("{name}, a key"));
            let same = ui.s().ov.as_ref().map(std::mem::discriminant);
            let all = ui.0.elements();
            let focus = all.iter().find(|e| e.focused).and_then(|e| e.key.clone());
            assert_ne!(
                same,
                Some(std::mem::discriminant(ov)),
                "{name} did nothing, in {focus:?}: {}",
                ui.label("toast")
            );
            sent += 1;
        }
    }
    assert_eq!(sent, 9);
    // The main button of each dialog that holds something, so that none is overlooked.
    for main in [
        "Conflict, Copy draft",
        "Conflict, Close",
        "Evidence, Send",
        "NewIssue, Create",
        "NewProject, Create",
        "Connect, Sign in",
        "Question, Ask",
    ] {
        let found = pressed.iter().any(|p| p.starts_with(main));
        assert!(found, "{main} in {pressed:?}");
    }
}

/// What Zack says is said once. All of it is on screen, also in the smallest window.
#[test]
fn a_message_is_never_cut() {
    let (w, h) = (960.0, 600.0);
    for (text, one_line) in [
        ("Link copied", true),
        (
            "Not saved. Check disk space and try again. The window stays open until it is saved.",
            false,
        ),
        (
            "Your new issue, new project and comment are not sent. Restart again to discard it.",
            false,
        ),
    ] {
        // It floats, except in the Inbox, where it has a place of its own.
        for (act, screen) in [
            (ToastAct::None, Screen::Issues),
            (ToastAct::Undo, Screen::Issues),
            (ToastAct::None, Screen::Inbox),
            (ToastAct::Undo, Screen::Inbox),
        ] {
            let mut ui = Ui::sized(w, h);
            ui.0.update(|s, tx| s.run(Act::Go(screen), tx));
            ui.0.update(|s, _| s.say(text, act.clone()));
            ui.rest();
            let all = ui.0.elements();
            let toast = all.iter().find(|e| e.key.as_deref() == Some("toast"));
            let words = all.iter().find(|e| e.text.as_deref() == Some(text));
            let (toast, words) = (toast.unwrap().rect, words.unwrap());
            assert!(!words.text_cut, "{text}");
            let [_, high] = words.text_size.unwrap();
            assert!(
                high <= words.rect[3] + 0.5,
                "{text}: {high}, {:?}",
                words.rect
            );
            assert!(
                words.rect[1] >= toast[1] && words.rect[1] + words.rect[3] <= toast[1] + toast[3]
            );
            assert!(
                toast[0] >= 0.0 && toast[1] + toast[3] <= h && toast[2] <= 520.5,
                "{toast:?}"
            );
            if screen == Screen::Inbox {
                let foot = all.iter().find(|e| e.key.as_deref() == Some("foot"));
                let foot = foot.unwrap().rect;
                assert!(toast[1] >= foot[1] && toast[1] + toast[3] <= foot[1] + foot[3]);
            } else {
                assert_eq!(toast[3] < 45.0, one_line, "{text}: {toast:?}");
            }
        }
    }
}

/// Every surface that floats takes what happens on it. No press, wheel turn or pointer reaches the
/// rows below.
#[test]
fn nothing_goes_through_what_floats() {
    const CONTROLS: [&str; 10] = [
        "button",
        "tab",
        "option",
        "menuitem",
        "menuitemradio",
        "textbox",
        "combobox",
        "radio",
        "checkbox",
        "link",
    ];
    type Open = fn(&mut State, &mut rune::Tx);
    let all: [(&str, Screen, &str, Open); 13] = [
        ("message", Screen::Issues, "toast", |s, _| {
            s.say("Link copied", ToastAct::Undo)
        }),
        ("message in the Inbox", Screen::Inbox, "toast", |s, _| {
            s.say("Link copied", ToastAct::Undo)
        }),
        ("message over a dialog", Screen::Inbox, "toast", |s, _| {
            s.ov = Some(Overlay::Keys);
            s.say("Link copied", ToastAct::Undo);
        }),
        ("selection", Screen::Issues, "capsule", |s, _| {
            s.sel = s.order().into_iter().take(2).collect();
        }),
        ("issue", Screen::Issues, "inspector", |s, _| {
            s.open = Some("Z-42".into());
        }),
        ("team", Screen::Issues, "team", |s, _| s.team = true),
        ("theme", Screen::Issues, "dialog", |s, _| {
            s.ov = Some(Overlay::Theme)
        }),
        ("palette", Screen::Issues, "dialog", |s, _| {
            s.ov = Some(Overlay::Palette {
                pick: String::new(),
            });
        }),
        ("peek", Screen::Issues, "dialog", |s, _| {
            s.ov = Some(Overlay::Peek { id: "Z-42".into() });
        }),
        ("keys", Screen::Issues, "dialog", |s, _| {
            s.ov = Some(Overlay::Keys)
        }),
        ("new issue", Screen::Issues, "dialog", |s, _| {
            s.ov = Some(Overlay::NewIssue)
        }),
        ("menu", Screen::Issues, "menu", |s, tx| {
            s.sel = s.order().into_iter().take(2).collect();
            s.run(Act::BulkMenu(Prop::Priority), tx);
        }),
        ("proof", Screen::Issues, "dialog", |s, _| {
            s.ov = Some(Overlay::Evidence)
        }),
    ];
    let mut through = vec![];
    for (name, screen, surface, open) in all {
        let mut ui = Ui::sized(960.0, 600.0);
        ui.0.update(|s, tx| s.run(Act::Go(screen), tx));
        ui.rest();
        ui.0.update(open);
        ui.rest();
        ui.rest();
        let state = |ui: &Ui| {
            let s = ui.s();
            (
                (s.open.clone(), s.cur.clone(), s.sel.clone(), s.team),
                (s.item.clone(), s.screen, s.db.inbox.len()),
                s.ov.as_ref().map(std::mem::discriminant),
                s.toast.as_ref().map(|t| t.text.clone()),
                ui.0.scroll_offset_f64("issues"),
            )
        };
        let before = state(&ui);
        let mut tried = 0;
        for (nx, ny) in (0..12).flat_map(|x| (0..8).map(move |y| (x, y))) {
            // What is on it can scroll, so its own controls are looked up each time.
            let all = ui.0.elements();
            let on =
                |e: &&rune::ElementInfo| e.key.as_deref() == Some(surface) || e.role == surface;
            let on = all.iter().find(on).unwrap_or_else(|| panic!("no {name}"));
            // Not on the round corners.
            let [left, top, w, h] = on.rect;
            let x = left + 5.0 + (w - 10.0) * nx as f32 / 11.0;
            let y = top + 5.0 + (h - 10.0) * ny as f32 / 7.0;
            let own = |e: &rune::ElementInfo| {
                let [l, t, w, h] = e.rect;
                e.path != on.path
                    && e.path.starts_with(&on.path)
                    && (e.focusable || CONTROLS.contains(&e.role))
                    && (l - 1.0..=l + w + 1.0).contains(&x)
                    && (t - 1.0..=t + h + 1.0).contains(&y)
            };
            if all.iter().any(own) || !(0.0..600.0).contains(&y) {
                continue;
            }
            tried += 1;
            ui.0.pointer_move(x, y);
            ui.0.frame(0.0);
            ui.0.pointer_down(x, y);
            ui.0.pointer_up(x, y);
            ui.0.frame(1.0);
            for way in [80.0, -80.0] {
                ui.0.wheel(x, y, way);
                // It glides.
                ui.0.frame(1.0 / 60.0);
                ui.0.frame(1.0);
            }
            if state(&ui) != before {
                through.push(format!("{name} at {x}, {y}"));
                break;
            }
        }
        assert!(tried > 0 || !through.is_empty(), "{name}: {tried}");
    }
    assert!(through.is_empty(), "{through:#?}");
}
/// A build that knows no server asks for the address at once, and asks nobody before.
#[test]
fn without_a_known_server_the_first_screen_has_the_address_field() {
    let mut ui = Ui::of(State::welcome(None, None), 960.0, 600.0);
    ui.words("Welcome to Zack");
    assert!(ui.has("server") && ui.has("sign-in"));
    // It has the focus, so nobody has to find it first.
    ui.keys("zack.example");
    assert_eq!(ui.s().server.text, "zack.example");
    ui.0.update(|s, _| s.server.text.clear());
    // The whole field takes a click, also the part beside the text.
    let all = ui.0.elements();
    let input = all.iter().find(|e| e.key.as_deref() == Some("server"));
    let [x, y, w, h] = input.unwrap().rect;
    for (x, y) in [(x - 5.0, y + h / 2.0), (x + w + 4.0, y + h / 2.0)] {
        ui.0.update(|_, tx| tx.blur());
        ui.0.frame(1.0 / 60.0);
        assert!(!ui.s().server.focused);
        ui.0.pointer_down(x, y);
        ui.0.pointer_up(x, y);
        ui.0.frame(1.0 / 60.0);
        assert!(ui.s().server.focused);
    }
    ui.0.update(|s, tx| s.run(Act::SignIn, tx));
    ui.0.frame(0.0);
    let w = ui.s().welcome.as_ref().unwrap();
    assert!(w.origin.is_none() && w.ask);
    // The press did something: it says what is missing.
    ui.words("Type the address of your team's server first.");
    // An address that cannot be one is explained next to the field, before any request.
    ui.0.update(|s, tx| {
        s.server.text = "http://zack.example".into();
        s.run(Act::SignIn, tx);
    });
    ui.0.frame(0.0);
    ui.words("Not signed in yet");
    ui.words("Cannot use http://zack.example as the Zack URL. Use https outside this machine.");
    assert!(ui.has("server"));
    assert_eq!(ui.s().server.text, "http://zack.example");
}

#[test]
fn every_step_of_the_sign_in_names_the_way_on() {
    let show = |step: Step, problem: Option<&str>| {
        let server = Some("https://zack.example".to_string());
        let mut s = State::welcome(server, problem.map(String::from));
        s.welcome.as_mut().unwrap().step = step;
        Ui::of(s, 960.0, 600.0)
    };
    let link = "https://zack.example/connect/BCDF-1234".to_string();
    let code = "BCDF-1234".to_string();
    let mut ui = show(Step::Approve { link, code }, None);
    ui.words("Approve in your browser");
    ui.words("BCDF-1234");
    ui.words("Open the page again");
    ui.key(Key::Escape);
    assert_eq!(ui.s().welcome.as_ref().unwrap().step, Step::Ready);
    ui.words("Sign in");

    let ui = show(
        Step::Failed("The code expired before it was approved.".into()),
        None,
    );
    ui.words("The code expired before it was approved.");
    ui.words("Try again");
    ui.words("Use another server");

    // Agents that acted for somebody else change hands in sight.
    let note = "Your agents act for you now, no longer for Mara.";
    let ui = show(Step::Agents(vec![], Some(note.into())), None);
    ui.words("Connecting your agents");
    ui.words(note);

    // Somebody who had a workspace here gets no sample.
    let ui = show(Step::Ready, Some("profile.json: broken"));
    ui.words("Sign in again");
    ui.words("profile.json: broken");
    let all = ui.0.elements();
    let sample = |t: &str| t.contains("sample");
    assert!(!all.iter().any(|e| e.text.as_deref().is_some_and(sample)));
}

/// Nobody can say for whom the agents act, so the app says that, and does not stop saying it.
#[test]
fn what_is_open_about_the_agents_stays_in_sight() {
    let text = "The agents on this computer may still belong to somebody else.";
    let mut s = State::mock();
    s.agents_open = Some(text.into());
    let mut ui = Ui::of(s, 960.0, 600.0);
    ui.words(text);
    ui.words("Try again");
    // Another message comes and goes. This one stays, on every screen.
    ui.0.update(|s, _| s.say("Saved", zack_app::state::ToastAct::None));
    for _ in 0..20 {
        ui.0.frame(1.0);
    }
    for screen in [Screen::Issues, Screen::Agents, Screen::Inbox] {
        ui.0.update(|s, tx| s.run(Act::Go(screen), tx));
        ui.0.frame(0.0);
        assert_eq!(ui.label("agents-open"), text);
    }
    assert!(!Ui::new().has("agents-open"));
}
#[test]
fn an_older_cache_with_unsent_edits_stays_in_sight_until_hidden() {
    let mut s = State::mock();
    let name = "https---zack-example-work.sqlite3";
    s.legacy = [2, 1]
        .map(|n| zack_app::store::Legacy {
            path: std::path::Path::new("/data/zack-app").join(name),
            unsent: Some(n),
        })
        .into();
    let mut ui = Ui::of(s, 960.0, 600.0);
    let text =
        |n: &str| format!("{n} found in legacy cache {name} — export or inspect before discarding");
    assert_eq!(ui.label("legacy-0"), text("2 unsent offline edits"));
    assert_eq!(ui.label("legacy-1"), text("1 unsent offline edit"));
    ui.words(&text("2 unsent offline edits"));
    ui.0.update(|s, tx| s.run(Act::HideLegacy(0), tx));
    ui.0.frame(0.0);
    assert_eq!(ui.label("legacy-0"), text("1 unsent offline edit"));
    assert!(!ui.has("legacy-1"));
}

// ── Contacts ───────────────────────────────────────────────────────────────

impl Ui {
    fn contact(&self, name: &str) -> &Contact {
        let all = &self.s().db.contacts;
        all.iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("no contact {name}"))
    }
    fn type_into(&mut self, key: &str, text: &str) {
        self.click(key);
        self.keys(text);
        self.key(Key::Enter);
        self.0.frame(1.0 / 60.0);
    }
}

#[test]
fn a_project_shows_contacts_once_it_has_one() {
    let mut ui = Ui::new();
    ui.0.update(|s, tx| s.run(Act::OpenProject("importer".into()), tx));
    ui.0.frame(0.0);
    let tabs = |ui: &Ui| {
        let all = ui.0.elements();
        all.iter()
            .filter(|e| e.text.as_deref() == Some("Contacts"))
            .count()
    };
    assert_eq!(
        tabs(&ui),
        0,
        "a project without contacts says nothing of them"
    );
    ui.click("project-menu");
    ui.key(Key::Enter);
    ui.0.frame(1.0 / 60.0);
    // The caret is in the line already.
    ui.keys("Anna Berg, anna@example.com, Example GmbH");
    ui.key(Key::Enter);
    let anna = ui.contact("Anna Berg");
    assert_eq!(
        (&*anna.email, &*anna.company, &*anna.project, anna.stage),
        ("anna@example.com", "Example GmbH", "importer", Stage::Lead)
    );
    assert_eq!(anna.owner, ui.s().db.me);

    // The next one goes the same way. The same address is no second contact.
    ui.keys("Ben");
    ui.key(Key::Enter);
    ui.keys("Maximiliane von Hohenstein-Wittelsbach zu Oberammergau");
    ui.key(Key::Enter);
    assert!(ui.label("toast").ends_with("… added"));
    let count = ui.s().db.contacts.len();
    ui.keys("anna@example.com");
    ui.key(Key::Enter);
    assert_eq!(ui.s().db.contacts.len(), count);
    assert_eq!(ui.label("toast"), "Anna Berg is already here");
    assert!(ui.has("contact"), "it opens instead");

    ui.0.update(|s, tx| {
        use zack_app::state::contacts::ContactAct;
        s.run(Act::Contact(ContactAct::Tab(false)), tx)
    });
    ui.0.frame(0.0);
    assert_eq!(tabs(&ui), 1, "from now on the tab is there");
    assert!(!ui.has("project-menu"));
}

#[test]
fn a_next_step_is_an_ordinary_issue() {
    let mut ui = scene("contacts-list");
    ui.click("contact-sofia");
    let issues = ui.s().db.issues.len();
    ui.type_into("contact-step", "Send the offer on Friday");
    let s = ui.s();
    assert_eq!(s.db.issues.len(), issues + 1);
    let step = s.db.issue(&ui.contact("Sofia Marin").next).unwrap();
    assert_eq!(step.title, "Sofia Marin: Send the offer");
    assert_eq!(step.due.as_ref().unwrap().label, "Jan 1");
    assert_eq!((step.side, &*step.project), (Side::Sales, "checkout"));
    assert!(ui.has("contact-next") && !ui.has("contact-step"));

    // Done, and the line is free for what follows.
    let id = step.id.clone();
    ui.0.update(|s, _| s.db.issue_mut(&id).unwrap().st = St::Done);
    ui.0.frame(0.0);
    assert!(ui.has("contact-step"));
}

#[test]
fn only_a_product_tells_sales_from_product_work() {
    let mut ui = scene("contacts-open");
    ui.0.update(|s, _| {
        let all = s.db.projects.iter_mut();
        all.for_each(|p| p.product = false);
        s.db.contact_mut("lena").unwrap().next.clear();
    });
    ui.0.frame(0.0);
    ui.type_into("contact-step", "Call back");
    let step = ui.s().db.issue(&ui.contact("Lena Vogt").next).unwrap();
    assert_eq!(step.side, Side::Product);
}

#[test]
fn a_name_in_the_palette_finds_the_person_first() {
    let mut ui = scene("contacts-open");
    let cmd = Mods {
        cmd: true,
        ..Mods::default()
    };
    ui.key(Key::Escape);
    ui.0.update(|s, _| {
        Arc::make_mut(&mut s.db.issues[0]).title = "Sofia Marin: Send the offer".into()
    });
    for (typed, first) in [("sofia", "Sofia Marin, Marin Books"), ("offer", "Z-")] {
        ui.press(Key::Command('k'), cmd);
        ui.0.frame(1.0 / 60.0);
        ui.keys(typed);
        assert!(ui.first_result().starts_with(first), "{typed}");
        ui.key(Key::Escape);
    }
}

/// The field for a note grows with its words. A message stands above it, also at twice the text size,
/// where the window has half the room.
#[test]
fn a_message_never_lies_on_a_long_note() {
    for size in [(1440.0, 900.0), (720.0, 450.0), (960.0, 600.0)] {
        for lines in [1, 6, 20] {
            let mut ui = scene("contacts-open");
            ui.0.set_viewport(size, 1.0);
            let note = vec!["Wants a call."; lines].join("\n");
            ui.0.update(|s, _| s.contacts.note = rune::TextEdit::new(note));
            ui.0.update(|s, _| s.say("Moved to Offer", ToastAct::Undo));
            ui.rest();
            let all = ui.0.elements();
            let at = |key: &str| {
                all.iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap()
                    .rect
            };
            let (toast, field) = (at("toast"), at("contact-note"));
            assert!(
                toast[1] >= 0.0 && toast[1] + toast[3] <= field[1],
                "{size:?} {lines}: {toast:?} {field:?}"
            );
        }
    }
}

#[test]
fn a_contact_moves_and_keeps_notes_by_keyboard_and_undo_takes_each_back() {
    let mut ui = scene("contacts-list");
    // The first one of the list is Sofia, a lead.
    ui.keys("s");
    ui.keys("3");
    assert_eq!(ui.contact("Sofia Marin").stage, Stage::Offer);
    ui.keys("z");
    assert_eq!(ui.contact("Sofia Marin").stage, Stage::Lead);

    ui.key(Key::Enter);
    assert!(ui.has("contact"));
    ui.type_into("contact-note", "Wants a call in January.");
    let note = &ui.contact("Sofia Marin").notes[0];
    assert_eq!(
        (&*note.text, note.meeting),
        ("Wants a call in January.", false)
    );

    // A meeting asks who was there and knows the likely answer.
    ui.0.update(|s, tx| {
        use zack_app::state::contacts::ContactAct;
        s.run(Act::Contact(ContactAct::Meeting(true)), tx)
    });
    ui.0.frame(0.0);
    ui.0.frame(0.0);
    ui.click("contact-day");
    ui.keys("2");
    ui.type_into("contact-note", "Two shops, starts in March.");
    let note = &ui.contact("Sofia Marin").notes[0];
    assert!(note.meeting);
    assert_eq!(
        (&*note.at, note.with[0].as_str()),
        ("Dec 26", "Sofia Marin")
    );
    assert_eq!(note.with.len(), 2);

    // Esc leaves the field first, then the contact, and Z takes back one note at a time.
    ui.key(Key::Escape);
    assert!(ui.has("contact"));
    ui.key(Key::Escape);
    assert!(!ui.has("contact"));
    let had = ui.contact("Sofia Marin").notes.len();
    ui.keys("z");
    assert_eq!(ui.contact("Sofia Marin").notes.len(), had - 1);
    ui.keys("z");
    assert_eq!(ui.contact("Sofia Marin").notes.len(), had - 2);
}

#[test]
fn fields_of_a_contact_are_saved_when_left() {
    let mut ui = scene("contacts-open");
    ui.type_into("contact-phone", "1");
    assert!(ui.contact("Lena Vogt").phone.contains('1'));
    // An empty company is allowed, an empty name is not.
    ui.0.update(|s, _| {
        s.contacts.company.clear();
        s.contacts.name.clear();
        s.commit_inspector();
    });
    let lena = ui.contact("Lena Vogt");
    assert!(lena.company.is_empty());
    // The fields show what was kept, so the next save brings nothing else back.
    ui.0.update(|s, _| {
        assert_eq!(s.contacts.name.text, "Lena Vogt");
        s.contacts.phone.text = "1".repeat(70);
        s.commit_inspector();
        assert_eq!(s.contacts.phone.text, "1".repeat(60));
    });
    assert_eq!(ui.contact("Lena Vogt").phone, "1".repeat(60));
    // Mara looks after Lena. Whoever added a contact makes it private once it is theirs.
    ui.0.update(|s, _| s.db.contact_mut("lena").unwrap().owner = "leo".into());
    ui.click("contact-more");
    ui.keys("1");
    assert!(ui.contact("Lena Vogt").private);
    ui.click("contact-more");
    ui.keys("2");
    assert!(ui.s().db.contact("lena").is_none());
    assert!(!ui.has("contact"));
    ui.keys("z");
    assert!(ui.s().db.contact("lena").is_some());
}

#[test]
fn typing_in_one_field_leaves_the_others_to_a_colleague() {
    let mut ui = scene("contacts-open");
    ui.0.update(|s, _| {
        s.contacts.phone.text = "+49 30 999888".into();
        let mut db = s.db.clone();
        let theirs = db.contact_mut("lena").unwrap();
        (theirs.company, theirs.phone) = ("Vogt & Sons".into(), "0".into());
        s.replace_db(db);
        assert_eq!(s.contacts.company.text, "Vogt & Sons", "the news shows");
        assert_eq!(s.contacts.phone.text, "+49 30 999888", "the typing stays");
        s.commit_inspector();
    });
    let lena = ui.contact("Lena Vogt");
    assert_eq!(
        (&*lena.company, &*lena.phone),
        ("Vogt & Sons", "+49 30 999888")
    );
    // What was saved is no longer typing: undo shows in the field as well.
    ui.key(Key::Escape);
    ui.keys("z");
    ui.0.update(|s, tx| {
        use zack_app::state::contacts::ContactAct;
        s.run(Act::Contact(ContactAct::Open("lena".into())), tx)
    });
    assert_eq!(ui.s().contacts.phone.text, "0");
}

#[test]
fn several_pasted_lines_are_several_contacts_and_one_undo() {
    let mut ui = scene("contacts-list");
    let had = ui.s().db.contacts.len();
    ui.click("contact-add");
    ui.0.paste("Anna, anna@example.com, met at a fair\nBen\nLena, Lena@Example.com\n");
    ui.0.frame(1.0 / 60.0);
    ui.key(Key::Enter);
    assert_eq!(ui.s().db.contacts.len(), had + 2);
    assert_eq!(
        ui.label("toast"),
        "2 contacts added, Lena Vogt is already here"
    );
    assert_eq!(ui.contact("Anna").notes[0].text, "met at a fair");
    ui.key(Key::Escape);
    ui.keys("z");
    assert_eq!(ui.s().db.contacts.len(), had);
    // A whole document in the clipboard is a mistake.
    ui.0.update(|s, _| {
        s.contacts.add.text = "x\n".repeat(101);
        s.apply(Act::Contact(zack_app::state::contacts::ContactAct::Add));
    });
    assert_eq!(ui.s().db.contacts.len(), had);
    assert!(!ui.s().contacts.add.text.is_empty(), "nothing gets lost");
}

#[test]
fn c_creates_an_issue_and_n_a_contact() {
    let mut ui = scene("contacts-list");
    ui.keys("c");
    assert!(matches!(ui.s().ov, Some(Overlay::NewIssue)));
    ui.key(Key::Escape);
    ui.keys("n");
    ui.0.frame(1.0 / 60.0);
    ui.keys("Anna");
    ui.key(Key::Enter);
    assert_eq!(ui.contact("Anna").stage, Stage::Lead);
    // The shortcut sheet says so.
    ui.key(Key::Escape);
    ui.keys("?");
    ui.0.frame(1.0 / 60.0);
    let all = ui.0.elements();
    let said = |x: &str| all.iter().any(|e| e.text.as_deref() == Some(x));
    assert!(said("Add a contact, on Contacts") && said("New issue"));
}

#[test]
fn a_note_is_changed_by_its_author_and_removed_by_the_keeper_too() {
    use zack_app::state::contacts::ContactAct;
    let items = |ui: &mut Ui, id: &str| {
        ui.click(&format!("note-more-{id}"));
        let Some(Overlay::Menu(m)) = &ui.s().ov else {
            panic!("no menu")
        };
        let l: Vec<String> = m.items.iter().map(|i| i.text.clone()).collect();
        l
    };
    // Lena is looked after by Mara. Leo wrote none of her notes.
    let mut ui = scene("contacts-open");
    assert!(!ui.has("note-more-mara Dec 9"));
    ui.0.update(|s, _| s.db.me = "mara".into());
    ui.0.frame(0.0);
    // Her agent speaks for her.
    assert_eq!(items(&mut ui, "claude-mara Dec 22"), ["Edit", "Remove"]);
    ui.key(Key::Escape);
    assert_eq!(items(&mut ui, "mara Dec 9"), ["Edit", "Remove"]);
    ui.keys("1");
    ui.0.frame(1.0 / 60.0);
    ui.keys(" In May.");
    ui.key(Key::Enter);
    let text = "Found us through the trade fair. Two shops, one online store. In May.";
    assert_eq!(ui.contact("Lena Vogt").notes[1].text, text);
    ui.0.frame(1.0 / 60.0);
    assert!(!ui.has("contact-fix"));
    ui.keys("z");
    assert_ne!(ui.contact("Lena Vogt").notes[1].text, text);

    // An emptied note keeps its words: removing is its own act.
    ui.0.update(|s, _| {
        s.apply(Act::Contact(ContactAct::FixNote("mara Dec 9".into())));
        s.contacts.words.clear();
        s.commit_inspector();
    });
    assert!(!ui.contact("Lena Vogt").notes[1].text.is_empty());

    // Whoever looks after the contact removes the note of a colleague, but does not rewrite it.
    ui.0.update(|s, _| {
        s.db.me = "leo".into();
        s.db.contact_mut("lena").unwrap().owner.clear();
    });
    ui.0.frame(0.0);
    assert_eq!(items(&mut ui, "mara Dec 9"), ["Remove"]);
    ui.keys("1");
    assert_eq!(ui.contact("Lena Vogt").notes.len(), 1);
    ui.keys("z");
    assert_eq!(ui.contact("Lena Vogt").notes.len(), 2);
}

#[test]
fn a_private_contact_is_offered_to_nobody_else() {
    use zack_app::state::contacts::ContactAct::*;
    let mut s = State::mock();
    s.apply(Act::OpenProject("checkout".into()));
    let texts = |s: &mut State, a| {
        s.apply(Act::Contact(a));
        let Some(Overlay::Menu(m)) = s.ov.take() else {
            panic!("no menu")
        };
        m.items.into_iter().map(|i| i.text).collect::<Vec<_>>()
    };
    // Mara looks after Lena, so nobody makes Lena private.
    assert_eq!(
        texts(&mut s, MoreMenu("lena".into())),
        ["Remove from project"]
    );
    assert!(texts(&mut s, OwnerMenu("sofia".into())).len() > 1);
    let more = texts(&mut s, MoreMenu("sofia".into()));
    assert_eq!(more, ["Make private", "Remove from project"]);
    s.apply(Act::Contact(Private("sofia".into(), true)));
    assert_eq!(texts(&mut s, OwnerMenu("sofia".into())), ["Leo"]);
    let more = texts(&mut s, MoreMenu("sofia".into()));
    assert_eq!(more[0], "Share with everyone");
}

#[test]
fn the_contact_board_works_by_keyboard() {
    let mut ui = scene("contacts-board");
    ui.key(Key::Right);
    ui.key(Key::Right);
    assert_eq!(ui.s().contacts.cur, "tom");
    ui.key(Key::Left);
    assert_eq!(ui.s().contacts.cur, "lena");
    ui.keys("v");
    assert!(!ui.s().contacts.board);
}

#[test]
fn long_and_missing_contact_fields_stay_inside_the_window() {
    let long = "Maximiliane-Alexandra von Hohenstein-Wittelsbach ".repeat(3);
    for (w, h) in [(960.0, 600.0), (1440.0, 900.0)] {
        for (board, open) in [(false, false), (true, false), (false, true)] {
            let mut s = State::mock();
            for c in s.db.contacts.iter_mut().map(Arc::make_mut) {
                if c.id == "lena" {
                    (c.name, c.company) = (long.trim().into(), long.trim().into());
                } else {
                    (c.company, c.email, c.owner, c.next) = Default::default();
                }
            }
            s.apply(Act::OpenProject("checkout".into()));
            use zack_app::state::contacts::ContactAct::*;
            s.apply(Act::Contact(Tab(true)));
            s.apply(Act::Contact(Board(board)));
            if open {
                s.apply(Act::Contact(Open("lena".into())));
            }
            let mut ui = Ui::of(s, w, h);
            ui.0.frame(0.0);
            if open {
                let all = ui.0.elements();
                let of = |key: &str| all.iter().find(|e| e.key.as_deref() == Some(key));
                let [company, email] =
                    ["contact-company", "contact-email"].map(|k| of(k).unwrap().rect);
                assert!(
                    company[1] + company[3] <= email[1],
                    "the company runs into the address"
                );
            }
            for e in ui.0.elements() {
                let key = e.key.as_deref().unwrap_or_default();
                if key == "contact-lena" || key == "contact-name" || key == "contact-next" {
                    assert!(e.rect[0] + e.rect[2] <= w, "{key} leaves a {w} window");
                }
            }
        }
    }
}

/// Not a test of right or wrong: prints what one whole frame costs, in CPU time, because a busy
/// machine would only measure itself. Linux only. Run it with `--release`.
#[test]
#[ignore = "a measurement"]
fn how_long_a_frame_takes_with_two_thousand_contacts() {
    let mut s = State::mock();
    let one = s.db.contact("lena").unwrap().clone();
    s.db.contacts = (0..2000)
        .map(|n| Contact {
            id: format!("c{n}"),
            name: format!("Contact number {n}"),
            stage: Stage::ALL[n % 5],
            ..one.clone()
        })
        .map(Arc::new)
        .collect();
    let issue = s.db.issues[0].clone();
    s.db.issues.extend((0..5000).map(|n| {
        let id = format!("Z-{}", 1000 + n);
        Arc::new(Issue {
            id,
            ..(*issue).clone()
        })
    }));
    s.apply(Act::OpenProject("checkout".into()));
    use zack_app::state::contacts::ContactAct::*;
    s.apply(Act::Contact(Tab(true)));
    let mut ui = Ui::of(s, 1440.0, 900.0);
    let cpu = || {
        let all = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
        let ns = all.split(' ').next().unwrap().parse::<f64>().unwrap();
        ns / 1e6
    };
    let time = |what: &str, ui: &mut Ui, f: &dyn Fn(&mut Ui, usize)| {
        let mut all: Vec<f64> = (0..60)
            .map(|n| {
                let t = cpu();
                f(ui, n);
                cpu() - t
            })
            .collect();
        all.sort_by(f64::total_cmp);
        println!("{what}: median {:.1} ms, p95 {:.1} ms", all[30], all[57]);
    };
    time("list, next row", &mut ui, &|ui, _| ui.key(Key::Down));
    time("list, open and close", &mut ui, &|ui, n| {
        ui.key(if n % 2 == 0 { Key::Enter } else { Key::Escape })
    });
    time("list, typing a contact", &mut ui, &|ui, n| {
        if n == 0 {
            ui.click("contact-add");
        }
        ui.keys("a");
    });
    ui.key(Key::Escape);
    ui.keys("v");
    time("board, next card", &mut ui, &|ui, _| ui.key(Key::Down));
    ui.0.update(|s, tx| s.run(Act::Go(Screen::Issues), tx));
    ui.0.frame(0.0);
    time(
        "for comparison, 5,000 issues, next row",
        &mut ui,
        &|ui, _| ui.key(Key::Down),
    );
}

#[test]
fn an_answer_cannot_land_on_the_next_question() {
    let mut ui = Ui::new();
    let question = |key: &str, rev: &str| {
        Overlay::Conflict(Box::new(Pending {
        key:key.into(), op:"project.save".into(), base_rev:rev.into(),
        input:serde_json::json!({"id":"missing","expected":rev,"name":"Shop","goal":"Keep these words"}),
    }.into()))
    };
    ui.0.update(|s, _| s.ov = Some(question("first", "1")));
    ui.rest();
    ui.words("It is not there any more.");
    ui.words("Copy draft");
    assert!(!ui.has("retry-first"));
    let (x, y) = ui.0.find("keep-first").unwrap();
    ui.0.pointer_down(x, y);
    ui.0.update(|s, _| s.ov = Some(question("second", "1")));
    ui.rest();
    ui.0.pointer_up(x, y);
    ui.rest();
    assert!(ui.has("keep-second"));
    ui.0.update(|s, _| s.ov = Some(question("third", "0")));
    ui.rest();
    ui.words("Could not create it. Copy your draft to try again.");
    assert!(!ui.has("retry-third"));
}
