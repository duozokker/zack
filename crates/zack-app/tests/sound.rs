//! When Zack may be heard: five moments, never for looking around, and never with the switch off.
use rune::{AudioClip, Env, Key, KeyEvent, Mods, Runtime};
use std::cell::RefCell;
use zack_app::model::*;
use zack_app::sound::Sound;
use zack_app::state::State;
use zack_app::store::Pending;
use zack_app::sync::{self, News};
use zack_app::{demo, keys, views};

const DT: f64 = 1.0 / 60.0;

thread_local!(static HEARD: RefCell<Vec<Sound>> = const { RefCell::new(vec![]) });
fn hear(s: Sound) {
    HEARD.with_borrow_mut(|h| h.push(s));
}
/// What sounded since the last question.
fn heard() -> Vec<Sound> {
    HEARD.take()
}

struct Ui(Runtime<State>);
impl Ui {
    fn new() -> Self {
        let mut s = State::mock();
        s.play = hear;
        let mut rt = Runtime::new(s, views::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.hooks.on_key_capture = Some(keys::capture);
        let mut ui = Self(rt);
        ui.wait(0.6);
        heard();
        ui
    }
    fn wait(&mut self, seconds: f64) {
        for _ in 0..(seconds / DT) as usize {
            self.0.frame(DT);
        }
    }
    fn key(&mut self, key: Key) {
        let shift = matches!(&key, Key::Text(t) if t.chars().any(char::is_uppercase));
        let mods = Mods {
            shift,
            ..Mods::default()
        };
        self.0.key(KeyEvent { key, mods });
        self.0.frame(DT);
    }
    fn keys(&mut self, text: &str) {
        for c in text.chars() {
            self.key(Key::Text(c.to_string()));
        }
    }
    fn click(&mut self, key: &str) {
        let (x, y) = self.0.find(key).unwrap_or_else(|| panic!("no {key}"));
        self.0.pointer_move(x, y);
        self.0.pointer_down(x, y);
        self.0.pointer_up(x, y);
        self.0.frame(DT);
    }
}

#[test]
fn an_answer_is_heard_and_looking_around_is_not() {
    let mut ui = Ui::new();
    ui.keys("jkgagpgwgkgi");
    ui.click("nav-Projects");
    ui.keys("gav");
    ui.keys("v");
    ui.0.pointer_move(700.0, 300.0);
    ui.wait(0.2);
    ui.keys("cA new title");
    ui.key(Key::Escape);
    ui.keys("gi");
    assert_eq!(heard(), []);
    ui.wait(0.6);
    ui.key(Key::Enter);
    assert_eq!(heard(), [Sound::Answer]);
}

#[test]
fn a_card_is_heard_only_when_it_changes_its_column() {
    let mut ui = Ui::new();
    ui.keys("gav");
    let id = {
        let s = &ui.0.state;
        let mut all = s.ordered().into_iter();
        let card = all.find(|i| i.st == St::Todo && !i.draft);
        card.unwrap().id.clone()
    };
    for (to, sound) in [("col-Todo", vec![]), ("col-Working", vec![Sound::Drop])] {
        let (x, y) = ui.0.find(&format!("row-{id}")).unwrap();
        let (tx, _) = ui.0.find(to).unwrap();
        ui.0.pointer_move(x, y);
        ui.0.pointer_down(x, y);
        ui.0.frame(DT);
        for step in 1..=5 {
            ui.0.pointer_move(x + (tx - x) * step as f32 / 5.0, y + 12.0);
            ui.0.frame(DT);
        }
        ui.0.pointer_up(tx, y + 12.0);
        ui.wait(0.5);
        assert_eq!(heard(), sound, "{to}");
    }
}

/// The switch is a setting of this device, like the theme.
#[test]
fn the_switch_silences_everything_and_is_remembered() {
    let dir = std::env::temp_dir().join(format!("zack-sounds-{}", std::process::id()));
    let file = dir.join("theme");
    let mut ui = Ui::new();
    assert!(ui.0.state.sounds, "sounds are on until you turn them off");
    let s = std::mem::replace(&mut ui.0.state, State::mock());
    ui.0.state = s.with_prefs(file.clone());
    ui.0.state.play = hear;
    ui.keys("V");
    ui.click("sounds");
    assert!(!ui.0.state.sounds);
    ui.key(Key::Escape);
    ui.wait(0.6);
    ui.key(Key::Enter);
    assert_eq!(heard(), []);
    assert!(!State::mock().with_prefs(file.clone()).sounds);
    ui.keys("Vs");
    assert_eq!(heard(), [Sound::Answer], "turning it on is heard");
    assert!(State::mock().with_prefs(file).sounds);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A workspace on a server that never answers. What arrives is handed over by hand.
fn live() -> State {
    let login = sync::Login {
        origin: "http://127.0.0.1:9".into(),
        token: "t".into(),
        key: None,
        profile: None,
    };
    let mut s = State::live(sync::start(login, None, || {}).unwrap());
    s.play = hear;
    s
}
fn with_asks(n: usize) -> Vec<News> {
    let mut db = demo::db();
    let ask = db.inbox[0].clone();
    db.inbox.extend((0..n).map(|k| Ask {
        id: format!("new-{k}"),
        ..ask.clone()
    }));
    vec![News::Db(Box::new(db))]
}

#[test]
fn a_waiting_agent_is_heard_once_in_ten_seconds_and_never_at_the_start() {
    let mut s = live();
    s.receive(with_asks(0), 1.0);
    s.receive(with_asks(1), 3.0);
    assert_eq!(heard(), [], "still catching up");
    s.receive(with_asks(2), 20.0);
    assert_eq!(heard(), [Sound::Waiting]);
    s.receive(with_asks(2), 21.0);
    s.receive(with_asks(3), 25.0);
    assert_eq!(heard(), []);
    s.receive(with_asks(5), 31.0);
    assert_eq!(heard(), [Sound::Waiting]);
    s.receive(with_asks(0), 60.0);
    assert_eq!(heard(), [], "a question that goes away is silent");
}

#[test]
fn a_new_agent_and_a_refusal_are_heard() {
    let mut s = live();
    s.receive(with_asks(0), 1.0);
    let mut db = demo::db();
    let mut agent = db.agents[0].clone();
    agent.id = "newcomer".into();
    db.agents.push(agent);
    s.receive(vec![News::Db(Box::new(db.clone()))], 20.0);
    assert_eq!(heard(), [Sound::Connected]);
    assert_eq!(s.newcomer.as_deref(), Some("newcomer"));
    s.receive(vec![News::Db(Box::new(db))], 40.0);
    assert_eq!(heard(), []);
    let write = Pending {
        key: "k".into(),
        op: "issue.update".into(),
        input: serde_json::json!({}),
        base_rev: "0".into(),
    };
    let text = "Not allowed".to_string();
    s.receive(
        vec![News::Rejected {
            write,
            text,
            stale: false,
        }],
        41.0,
    );
    assert_eq!(heard(), [Sound::Refused]);
}

/// Short, quiet, and in a format the player always reads.
#[test]
fn the_files_are_short_and_quiet() {
    for s in Sound::ALL {
        let clip = AudioClip::from_wav_bytes(s.wav()).unwrap();
        let peak = clip.samples().iter().fold(0.0f32, |p, v| p.max(v.abs()));
        assert!(clip.duration().as_secs_f32() < 1.0, "{s:?} is long");
        assert!((0.03..0.2).contains(&peak), "{s:?} peaks at {peak}");
        let last = clip.samples().last().unwrap().abs();
        assert!(last < 0.005, "{s:?} ends in a click");
    }
}
