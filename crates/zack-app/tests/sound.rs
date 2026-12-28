//! When Zack may be heard: five moments, never for looking around, and never with the switch off.
use rune::{AudioClip, Env, Key, KeyEvent, Mods, Runtime};
use std::cell::RefCell;
use zack_app::model::*;
use zack_app::sound::Sound;
use zack_app::state::{Screen, State};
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
    fn drag(&mut self, card: &str, column: &str) {
        let (x, y) = self.0.find(card).unwrap_or_else(|| panic!("no {card}"));
        let (to, _) = self.0.find(column).unwrap_or_else(|| panic!("no {column}"));
        self.0.pointer_move(x, y);
        self.0.pointer_down(x, y);
        self.0.frame(DT);
        for step in 1..=5 {
            self.0
                .pointer_move(x + (to - x) * step as f32 / 5.0, y + 12.0);
            self.0.frame(DT);
        }
        self.0.pointer_up(to, y + 12.0);
        self.wait(0.5);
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
    let card = format!("row-{id}");
    for (to, sound) in [("col-Todo", vec![]), ("col-Working", vec![Sound::Drop])] {
        ui.drag(&card, to);
        assert_eq!(heard(), sound, "{to}");
    }
    // Two columns ask something first. Without an answer nothing happened.
    for to in ["col-Blocked", "col-Needs"] {
        ui.drag(&card, to);
        assert!(ui.0.state.ov.is_some(), "{to} asks");
        ui.key(Key::Escape);
        assert_eq!(heard(), [], "{to} without an answer");
        assert_eq!(ui.0.state.db.issue(&id).unwrap().st, St::Working);
    }
    ui.drag(&card, "col-Blocked");
    assert_eq!(heard(), []);
    ui.keys("1");
    assert_eq!(ui.0.state.db.issue(&id).unwrap().st, St::Blocked);
    assert_eq!(heard(), [Sound::Drop]);
}

#[test]
fn a_contact_is_heard_only_when_it_changes_its_column() {
    let mut ui = Ui::new();
    let c = ui.0.state.db.contacts[0].clone();
    let away = Stage::ALL
        .into_iter()
        .find(|s| *s != c.stage && *s != Stage::Lost);
    let project = c.project.clone();
    ui.0.update(move |s, tx| {
        tx.instant();
        (s.screen, s.proj) = (Screen::Projects, Some(project));
        (s.contacts.on, s.contacts.board) = (true, true);
    });
    ui.wait(0.2);
    for (to, sound) in [(c.stage, vec![]), (away.unwrap(), vec![Sound::Drop])] {
        ui.drag(&format!("contact-{}", c.id), &format!("stage-col-{to:?}"));
        assert_eq!(heard(), sound, "{to:?}");
        assert_eq!(ui.0.state.db.contact(&c.id).unwrap().stage, to);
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
fn only_a_question_from_somebody_else_to_you_is_heard() {
    let me = demo::db().me;
    for (from, asked, sound) in [
        ("codex-mini", &*me, vec![Sound::Waiting]),
        (&*me, &*me, vec![]),
        (&*me, "mara", vec![]),
        ("codex-mini", "mara", vec![]),
    ] {
        let mut s = live();
        s.receive(with_asks(0), 1.0);
        let mut db = demo::db();
        db.inbox.push(Ask {
            id: "new".into(),
            from: from.into(),
            asked: asked.into(),
            ..db.inbox[0].clone()
        });
        s.receive(vec![News::Db(Box::new(db))], 20.0);
        assert_eq!(heard(), sound, "{from} asks {asked}");
    }
}

#[test]
fn a_new_agent_and_a_refusal_are_heard() {
    let mut s = live();
    s.receive(with_asks(0), 1.0);
    let mut db = demo::db();
    let mut agent = db.agents[0].clone();
    agent.id = "newcomer".into();
    // The server puts the latest sign first. On screen a new agent goes below the ones that are there.
    db.agents.insert(0, agent);
    db.agents.reverse();
    let mut rows: Vec<_> = s.db.agents.iter().map(|a| a.id.clone()).collect();
    rows.push("newcomer".into());
    s.receive(vec![News::Db(Box::new(db.clone()))], 20.0);
    assert_eq!(heard(), [Sound::Connected]);
    assert_eq!(s.newcomer.as_deref(), Some("newcomer"));
    let shown = |s: &State| -> Vec<_> { s.agents().iter().map(|a| a.id.clone()).collect() };
    assert_eq!(shown(&s), rows);
    assert_eq!(
        s.db.agents, db.agents,
        "what the server said stays as it is"
    );
    db.agents.reverse();
    s.receive(vec![News::Db(Box::new(db))], 40.0);
    assert_eq!(shown(&s), rows, "a row moved");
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
            before: None,
            text,
            stale: false,
            restored: false,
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
