//! A decision counts only for exactly what the person has had in front of them for a moment. A real
//! window, real keys, news from sync at the worst moment, and every write that leaves the app.
use super::*;
use crate::model::{AskKind, Remote};
use crate::state::Overlay;
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode};

struct Desk {
    ui: Window,
    news: mpsc::Sender<(u64, News, Frame)>,
    cmds: chan::UnboundedReceiver<Cmd>,
    db: Db,
}
impl Desk {
    /// The questions of the demo from `first` on, answered by a server.
    fn new(first: &str) -> Self {
        let (tx, cmds) = chan::unbounded_channel();
        let (news, rx) = mpsc::channel();
        let state = State::live(Handle {
            origin: "https://zack.test".into(),
            agents: None,
            legacy: vec![],
            tx,
            rx,
            sent: 0,
            frame: Frame::default(),
            hurry: Arc::new(Notify::new()),
            reported_stop: false,
        });
        let env = rune::Env::new(true, 1.0);
        let mut ui = rune::Runtime::new(state, crate::views::view, (1440.0, 900.0), env);
        ui.hooks.on_key_capture = Some(crate::keys::capture);
        let mut db = crate::demo::db();
        while db.inbox[0].id != first {
            db.inbox.remove(0);
        }
        for a in &mut db.inbox {
            // The app gives out no keys, so this one is about the work alone.
            a.key.clear();
            a.remote = Some(Remote {
                id: a.id.clone(),
                rev: "1".into(),
            });
        }
        let mut d = Self { ui, news, cmds, db };
        d.sync(|_| {});
        d.wait(0.0);
        d.wait(0.5);
        d
    }
    /// News arrive. Nothing is drawn yet.
    fn sync(&mut self, f: impl FnOnce(&mut Db)) {
        f(&mut self.db);
        let news = News::Db(Box::new(self.db.clone()));
        self.news.send((u64::MAX, news, Frame::default())).unwrap();
        self.ui.update(|s, tx| {
            s.poll(tx.clock(), tx);
        });
    }
    /// Time passes. After news a new card fades in, so it comes into sight with the second frame, and
    /// the third one reports it. A window draws these at once, before it rests.
    fn wait(&mut self, secs: f64) {
        self.ui.frame(0.0);
        self.ui.frame(1.0 / 60.0);
        self.ui.frame(0.0);
        self.ui.frame(secs);
        self.ui.frame(0.0);
    }
    /// The very next frame.
    fn next(&mut self, secs: f64) {
        self.ui.frame(secs);
    }
    /// A key goes down. The next frame takes it.
    fn down(&mut self, key: Key) {
        self.press(key, Mods::default());
    }
    fn press(&mut self, key: Key, mods: Mods) {
        self.ui.key(KeyEvent { key, mods });
    }
    fn key(&mut self, key: Key) {
        self.down(key);
        self.next(1.0 / 60.0);
    }
    fn enter(&mut self) {
        self.key(Key::Enter);
    }
    /// Keys are released in the browser, but the app may say no.
    fn deny(&mut self) {
        self.keys("2");
    }
    fn keys(&mut self, text: &str) {
        for c in text.chars() {
            self.key(Key::Text(c.to_string()));
        }
    }
    /// A key held for two seconds.
    fn hold(&mut self, code: PhysicalKeyCode, key: Key) {
        for n in 0..60 {
            let mods = Mods::default();
            self.ui.physical_key_input(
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
            self.next(1.0 / 30.0);
        }
    }
    /// Scrolls the card. There is more on it than fits.
    fn scroll(&mut self, to: f32) {
        self.ui.update(|s, tx| {
            tx.instant();
            tx.scroll_to_y(format!("card-{}", s.item.as_ref().unwrap()), to);
        });
        self.wait(0.0);
    }
    /// The window goes out of sight or comes back, and the app hears of it.
    fn window(&mut self, visible: bool) {
        self.ui.set_live_visible(visible);
        self.sync(|_| {});
    }
    fn click(&mut self, key: &str) {
        let (x, y) = self.ui.find(key).unwrap_or_else(|| panic!("no {key}"));
        self.click_at(x, y);
    }
    fn click_at(&mut self, x: f32, y: f32) {
        self.ui.pointer_down(x, y);
        self.ui.pointer_up(x, y);
        self.next(1.0 / 60.0);
    }
    /// What went to the server since the last look.
    fn sent(&mut self) -> Vec<(String, Value)> {
        std::iter::from_fn(|| self.cmds.try_recv().ok())
            .filter_map(|c| match c {
                Cmd::Write(p, ..) => Some((p.op, p.input)),
                _ => None,
            })
            .collect()
    }
    fn toast(&self) -> &str {
        self.ui.state.toast.as_ref().map_or("", |t| &t.text)
    }
    #[track_caller]
    fn ignored(&mut self, why: &str) {
        assert_eq!(self.sent(), []);
        assert!(self.toast().contains(why), "said “{}”", self.toast());
    }
    /// Exactly one write, for this question.
    #[track_caller]
    fn answered(&mut self, id: &str) -> Value {
        let sent = self.sent();
        assert_eq!(sent.len(), 1, "{sent:?}, said “{}”", self.toast());
        assert_eq!(sent[0].1["id"], id);
        sent[0].1.clone()
    }
}
const APPEARED: &str = "only just appeared";
const CHANGED: &str = "has just changed";
const GONE: &str = "no longer open";
const COVERS: &str = "covers the question";
const REREAD: &str = "Read it, then press Enter";
const UNREAD: &str = "Scroll up to read it";
const BROKEN: &str = "Press Esc to go on";
const REST: &str = "You have not seen all of the question";
const END: &str = "has only just come into sight";

#[test]
fn whatever_the_card_says_belongs_to_the_question() {
    type Change = fn(&mut Db);
    let changes: [(&str, Change); 11] = [
        ("question", |d| d.inbox[0].q = "Give out all keys?".into()),
        ("context", |d| d.inbox[0].cx = "For production.".into()),
        ("duration", |d| d.inbox[0].minutes = Some(480)),
        ("sender", |d| d.inbox[0].from = "codex-mini".into()),
        ("recipient", |d| d.inbox[0].to = "codex-mini".into()),
        ("target", |d| d.inbox[0].target = Some(json!({"id": "b"}))),
        ("label", |d| d.inbox[0].opts[0].label = "Approve all".into()),
        ("note", |d| d.inbox[0].opts[1].note = "It stops".into()),
        ("right", |d| d.inbox[0].keys[0].right = "Everything".into()),
        ("name", |d| {
            let who = d.who.iter_mut().find(|w| w.id == "hermes-fra");
            who.unwrap().name = "Somebody else".into();
        }),
        ("machine", |d| {
            d.agent_mut("hermes-fra").unwrap().machine = "Elsewhere".into()
        }),
    ];
    for (what, change) in changes {
        let mut d = Desk::new("i3");
        d.sync(|d| {
            d.inbox[0].minutes = Some(60);
            d.inbox[0].target = Some(json!({"id": "a"}));
        });
        d.wait(0.0);
        d.wait(0.5);
        d.sync(change);
        d.enter();
        assert_eq!(d.sent(), [], "{what}");
        assert!(d.toast().contains(CHANGED), "{what}: “{}”", d.toast());
        d.wait(0.5);
        d.deny();
        d.answered("i3");
    }
}

#[test]
fn news_that_change_nothing_on_the_card_cost_no_wait() {
    let mut d = Desk::new("i3");
    d.sync(|d| {
        d.inbox[0].at = "42m".into();
        d.inbox[0].remote.as_mut().unwrap().rev = "2".into();
        d.inbox.pop();
        d.issues[0].title = "Something else".into();
    });
    d.deny();
    let write = d.answered("i3");
    assert_eq!(write["expected"], "2");
}

#[test]
fn own_ticks_are_no_new_version_and_survive_other_news() {
    let mut d = Desk::new("i4");
    d.keys("3");
    d.sync(|d| d.inbox[0].at = "3h".into());
    d.enter();
    let write = d.answered("i4");
    assert_eq!(write["reply"]["text"], "Germany, Austria, Switzerland");

    // Another choice is another question, and its ticks are the server's.
    let mut d = Desk::new("i4");
    d.keys("3");
    d.sync(|d| d.inbox[0].opts[3].label = "France".into());
    d.enter();
    d.ignored(CHANGED);
    d.wait(0.5);
    d.enter();
    assert_eq!(d.answered("i4")["reply"]["text"], "Germany, Austria");
}

#[test]
fn a_reply_belongs_to_the_version_it_was_written_for() {
    let mut d = Desk::new("i2");
    d.keys("ryes");
    d.wait(1.0);
    d.sync(|d| d.inbox[0].opts[0].label = "Delete them".into());
    d.enter();
    d.ignored(REREAD);
    assert_eq!(d.ui.state.reply["i2"].text, "yes");
    let said = d.toast().to_owned();
    assert!(words(&mut d.ui).contains(&said), "the reason is cut");
    d.enter();
    d.ignored(REREAD);
    // The key still down from before sends nothing either, however long it is held.
    d.hold(PhysicalKeyCode::Enter, Key::Enter);
    d.ignored(REREAD);
    // The cursor is still in the field.
    d.keys("!");
    d.wait(0.5);
    d.enter();
    assert_eq!(d.answered("i2")["reply"]["text"], "yes!");

    // It changed long ago, but nobody has said so to the one who wrote the text.
    let mut d = Desk::new("i2");
    d.keys("ryes");
    d.sync(|d| d.inbox[0].q = "Delete the contacts?".into());
    d.wait(0.0);
    d.wait(5.0);
    d.enter();
    d.ignored(REREAD);
    d.wait(0.5);
    d.enter();
    assert_eq!(d.answered("i2")["reply"]["text"], "yes");

    // Whoever starts to write at once and keeps writing need not pause before Enter.
    let mut d = Desk::new("i1");
    d.enter();
    d.answered("i1");
    d.keys("rmerge them and keep the newest one");
    d.enter();
    d.answered("i2");

    // Each version is told once and then has one fixed moment. Enter every 300 ms: the first is told
    // why, the second comes too early, the third sends.
    let mut d = Desk::new("i2");
    d.keys("ryes");
    for q in ["Delete the contacts?", "Delete all contacts?"] {
        d.sync(|d| d.inbox[0].q = q.into());
        d.wait(1.0);
        d.enter();
        d.ignored(REREAD);
    }
    d.next(0.3);
    d.enter();
    d.ignored(REREAD);
    d.next(0.3);
    d.enter();
    assert_eq!(d.answered("i2")["reply"]["text"], "yes");

    // A text begun after the change was written for the new version.
    let mut d = Desk::new("i2");
    d.sync(|d| d.inbox[0].q = "Delete the contacts?".into());
    d.wait(0.0);
    d.keys("ryes");
    d.wait(0.5);
    d.enter();
    d.answered("i2");
}

#[test]
fn a_covered_question_has_not_been_seen() {
    let withdraw = |d: &mut Db| {
        d.inbox.remove(0);
    };
    // Peek, closed by Esc.
    let mut d = Desk::new("i2");
    d.keys(" ");
    assert!(matches!(d.ui.state.ov, Some(Overlay::Peek { .. })));
    d.sync(withdraw);
    d.wait(0.5);
    d.key(Key::Escape);
    d.enter();
    d.ignored(APPEARED);
    d.wait(0.5);
    d.deny();
    d.answered("i3");

    // Shortcuts, closed by a click beside them.
    let mut d = Desk::new("i2");
    d.keys("?");
    d.sync(withdraw);
    d.wait(0.5);
    d.click_at(700.0, 20.0);
    assert!(d.ui.state.ov.is_none());
    d.enter();
    d.ignored(APPEARED);

    // The team sheet, closed by a click beside it.
    let mut d = Desk::new("i2");
    d.click("presence");
    assert!(d.ui.state.team);
    d.sync(withdraw);
    d.wait(0.5);
    d.click_at(1400.0, 20.0);
    assert!(!d.ui.state.team);
    d.enter();
    d.ignored(APPEARED);

    // An issue beside it.
    let mut d = Desk::new("i2");
    d.ui.update(|s, tx| s.run(Act::Open("Z-38".into()), tx));
    d.wait(0.5);
    d.ui.update(|s, tx| s.run(Act::Choose("i2".into(), 0), tx));
    d.ignored(COVERS);
    d.key(Key::Escape);
    d.enter();
    d.ignored(APPEARED);
}

#[test]
fn an_open_layer_keeps_the_keys_from_the_question_behind_it() {
    for open in ["team", "keys", "peek"] {
        let mut d = Desk::new("i2");
        match open {
            "team" => d.click("presence"),
            "keys" => d.keys("?"),
            _ => d.keys(" "),
        }
        d.wait(0.5);
        for key in ["1", "2", "e", "h"] {
            d.ui.state.toast = None;
            d.keys(key);
            d.ignored(COVERS);
        }
        d.keys("j");
        assert_eq!(d.ui.state.item.as_deref(), Some("i2"), "{open}");
        d.key(Key::Escape);
        d.wait(0.5);
        d.keys("1");
        d.answered("i2");
    }
}

#[test]
fn the_moment_starts_with_the_first_frame() {
    // Two seconds pass before the new question is drawn. The key was down before that.
    let mut d = Desk::new("i1");
    d.sync(|d| {
        d.inbox.remove(0);
    });
    d.down(Key::Enter);
    d.next(2.0);
    d.ignored(APPEARED);
    d.wait(0.5);
    d.enter();
    d.answered("i2");

    // Two answers and a step between them, all before anything is drawn.
    let mut d = Desk::new("i1");
    d.down(Key::Enter);
    d.down(Key::Text("j".into()));
    d.down(Key::Enter);
    d.next(1.0 / 60.0);
    d.answered("i1");
    assert!(d.toast().contains(APPEARED));

    // One frame is enough for whoever walks there.
    for _ in 0..2 {
        d.keys("k");
        d.keys("j");
    }
    let here = d.ui.state.item.clone().unwrap();
    d.deny();
    d.answered(&here);
}

#[test]
fn a_walk_is_no_ticket_for_a_later_version() {
    let mut d = Desk::new("i2");
    d.keys("j");
    d.sync(|d| d.inbox[1].cx = "For production.".into());
    d.wait(0.0);
    d.enter();
    d.ignored(CHANGED);

    // The step at the end of the list leads nowhere and chooses nothing.
    let mut d = Desk::new("i4");
    d.keys("j");
    d.sync(|d| d.inbox[0].cx = "For production.".into());
    d.wait(0.0);
    d.enter();
    d.ignored(CHANGED);
}

#[test]
fn ignored_input_is_said_at_once() {
    let mut d = Desk::new("i1");
    d.enter();
    d.answered("i1");
    let before = d.toast().to_owned();
    d.wait(0.3);
    d.keys("2");
    assert_ne!(d.toast(), before);
    d.ignored(APPEARED);

    // On a question with several answers a lost tick would send the wrong ones.
    let mut d = Desk::new("i3");
    d.deny();
    d.answered("i3");
    d.wait(0.3);
    d.keys("3");
    d.ignored(APPEARED);

    // Nothing ticked is nothing to send, and that is said too.
    let mut d = Desk::new("i4");
    d.keys("12");
    d.enter();
    d.ignored("Pick at least one");

    // A click that was aimed at a question somebody else has answered.
    let mut d = Desk::new("i1");
    let (x, y) = d.ui.find("option-1").unwrap();
    d.ui.pointer_down(x, y);
    d.ui.pointer_up(x, y);
    d.sync(|d| {
        d.inbox.remove(0);
    });
    d.next(1.0 / 60.0);
    let sent = d.sent();
    assert!(sent.iter().all(|w| w.1["id"] == "i1"), "{sent:?}");
}

#[test]
fn a_menu_goes_with_its_question() {
    let mut d = Desk::new("i1");
    d.keys("h");
    assert!(matches!(d.ui.state.ov, Some(Overlay::Menu(_))));
    d.sync(|d| {
        d.inbox.remove(0);
    });
    assert!(d.ui.state.ov.is_none());
    d.ignored(GONE);
    d.enter();
    d.ignored(APPEARED);
    assert_eq!(d.ui.state.db.inbox.len(), 3);

    // Another version is another question.
    let mut d = Desk::new("i1");
    d.keys("h");
    d.sync(|d| d.inbox[0].cx = "For production.".into());
    assert!(d.ui.state.ov.is_none());
    d.ignored(CHANGED);

    // Other news leave it open, and it works.
    let mut d = Desk::new("i1");
    d.keys("h");
    d.sync(|d| {
        d.inbox.pop();
    });
    d.keys("1");
    assert_eq!(d.answered("i1")["reply"]["type"], "snooze");

    // It opens for nothing unseen.
    let mut d = Desk::new("i1");
    d.enter();
    d.answered("i1");
    d.keys("h1");
    assert!(d.ui.state.ov.is_none());
    d.ignored(APPEARED);
}

#[test]
fn a_held_key_types_and_moves_but_runs_nothing_twice() {
    // Out of the palette into a dialog that Enter would send off.
    let mut d = Desk::new("i1");
    d.ui.update(|s, tx| s.run(Act::Palette, tx));
    d.wait(0.0);
    d.keys("Buy milk");
    d.wait(0.0);
    let issues = d.ui.state.db.issues.len();
    d.hold(PhysicalKeyCode::Enter, Key::Enter);
    assert!(matches!(d.ui.state.ov, Some(Overlay::NewIssue)));
    assert_eq!(d.ui.state.db.issues.len(), issues);

    // A key held since before the palette opened does not run its selection.
    let mut d = Desk::new("i1");
    d.ui.update(|s, tx| s.run(Act::Palette, tx));
    d.wait(0.0);
    let mods = Mods::default();
    for _ in 0..5 {
        d.ui.physical_key_input(
            PhysicalInput::Key {
                key: PhysicalKeyCode::Enter,
                mods,
                pressed: true,
                repeat: true,
                text: None,
                consumed_mods: mods,
            },
            KeyEvent {
                key: Key::Enter,
                mods,
            },
            None,
        );
        d.next(1.0 / 30.0);
    }
    assert!(matches!(d.ui.state.ov, Some(Overlay::Palette { sel: 0 })));
    // Moving and typing go on. The list starts over at its end.
    let rows = d.ui.state.result_count();
    d.hold(PhysicalKeyCode::ArrowDown, Key::Down);
    assert!(rows > 1 && rows < 60);
    assert!(matches!(d.ui.state.ov, Some(Overlay::Palette { sel }) if sel == 60 % rows));
    d.hold(PhysicalKeyCode::KeyA, Key::Text("a".into()));
    assert!(d.ui.state.query.text.len() > 20);
}

/// Ten questions, ten separate presses of Enter. Which of them count?
fn presses(frames: usize) -> Vec<usize> {
    let mut d = Desk::new("i2");
    d.sync(|d| {
        let one = d.inbox[0].clone();
        d.inbox = (0..10).map(|_| one.clone()).collect();
        for (n, a) in d.inbox.iter_mut().enumerate() {
            a.id = format!("n{n}");
            a.remote.as_mut().unwrap().id = a.id.clone();
        }
    });
    d.wait(0.0);
    d.wait(0.5);
    let mut counted = vec![];
    for press in 0..10 {
        d.enter();
        for w in d.sent() {
            assert_eq!(w.1["id"], format!("n{}", counted.len()));
            counted.push(press);
        }
        for _ in 1..frames {
            d.next(1.0 / 60.0);
        }
    }
    counted
}
#[test]
fn a_press_that_does_not_count_costs_no_extra_wait() {
    // 450 ms apart is slower than the moment: every press counts.
    assert_eq!(presses(27), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    // 300 ms apart is faster: the one after an answer does not count, the one after that does.
    assert_eq!(presses(18), [0, 2, 4, 6, 8]);
}

impl Desk {
    /// Somebody else answers the first question. Nothing is drawn yet.
    fn withdraw(&mut self) {
        self.sync(|d| {
            d.inbox.remove(0);
        });
    }
    /// A reply is being written, and its question goes away.
    fn broken_off() -> Self {
        let mut d = Self::new("i1");
        d.keys("ryes");
        d.withdraw();
        d
    }
    /// The keyboard has done nothing to the question that is there now.
    #[track_caller]
    fn untouched(&mut self, what: &str) {
        assert_eq!(self.sent(), [], "{what}");
        let s = &self.ui.state;
        assert_eq!(s.item.as_deref(), Some("i2"), "{what}");
        assert!(s.screen == crate::state::Screen::Inbox, "{what}");
        assert!(s.ov.is_none() && !s.team && !s.mini, "{what}");
        assert_eq!(s.db.inbox.len(), 3, "{what}");
        assert_eq!(s.reply["i1"].text, "yes", "{what}");
    }
}

#[test]
fn a_broken_off_reply_keeps_the_keyboard() {
    let (none, ctrl, alt, shift) = (
        Mods::default(),
        Mods {
            ctrl: true,
            ..Default::default()
        },
        Mods {
            alt: true,
            ..Default::default()
        },
        Mods {
            shift: true,
            ..Default::default()
        },
    );
    let cmd = Mods {
        cmd: true,
        ..Default::default()
    };
    // Whatever a keyboard types, and characters no shortcut of the app knows.
    let mut keys: Vec<(Key, Mods)> = (' '..='~')
        .chain("ßé☃".chars())
        .map(|c| (Key::Text(c.into()), none))
        .collect();
    let named = [
        Key::Enter,
        Key::Backspace,
        Key::Delete,
        Key::Left,
        Key::Right,
        Key::Up,
        Key::Down,
        Key::Home,
        Key::End,
        Key::PageUp,
        Key::PageDown,
        Key::Insert,
        Key::PrintScreen,
        Key::ModeChange,
        Key::GroupNext,
        Key::Pause,
        Key::Escape,
        Key::Tab,
        Key::ContextMenu,
        Key::BrowserBack,
        Key::BrowserForward,
        Key::Function(1),
        Key::Function(24),
    ];
    for key in named {
        keys.extend([none, ctrl, alt, shift].map(|m| (key.clone(), m)));
    }
    // Esc alone goes on.
    keys.retain(|k| *k != (Key::Escape, none));
    let through = ['q', 'w', 'h', 'm'];
    let letters = ('a'..='z').filter(|c| !through.contains(c));
    keys.extend(letters.map(|c| (Key::Command(c), cmd)));

    let probe = ["j", "a"].map(|c| (Key::Text(c.into()), none));
    let probe = probe.into_iter().chain([(Key::Enter, none)]);

    // Each key in a frame of its own, with a pause of ten seconds in the middle.
    let mut d = Desk::broken_off();
    d.wait(0.0);
    for (n, (key, mods)) in keys.iter().enumerate() {
        if n == keys.len() / 2 {
            d.next(10.0);
        }
        d.press(key.clone(), *mods);
        d.next(1.0 / 60.0);
        d.untouched(&format!("{key:?} {mods:?}"));
    }
    d.wait(10.0);
    for (key, mods) in probe.clone() {
        d.press(key, mods);
        d.next(1.0 / 60.0);
    }
    d.untouched("J A Enter after a pause");
    d.ignored(BROKEN);

    // The app hangs from the news on. All keys arrive with the first frame after that.
    for stall in [0.0, 0.54, 10.0] {
        let mut d = Desk::broken_off();
        for (key, mods) in keys.iter().cloned().chain(probe.clone()) {
            d.press(key, mods);
        }
        d.next(stall);
        d.untouched("keys in one late frame");
        d.wait(1.0);
        d.keys("ja");
        d.enter();
        d.untouched("keys after a late frame");
    }

    // It hangs again and again between keys that came without a pause.
    for (code, key) in [
        (PhysicalKeyCode::Backspace, Key::Backspace),
        (PhysicalKeyCode::Delete, Key::Delete),
    ] {
        let mut d = Desk::broken_off();
        d.next(0.0);
        for _ in 0..8 {
            d.down(key.clone());
            d.next(0.54);
        }
        d.hold(code, key.clone());
        d.keys("ja");
        d.next(0.54);
        d.enter();
        d.untouched("J A Enter after deleting");
    }

    // Only these go through, and they change nothing.
    let mut pass = vec![Key::CapsLock, Key::NumLock, Key::ScrollLock];
    pass.extend(through.map(Key::Command));
    for key in pass {
        let mods = if matches!(key, Key::Command(_)) {
            cmd
        } else {
            none
        };
        let e = KeyEvent { key, mods };
        let mut used = true;
        d.ui.update(|s, tx| used = crate::keys::capture(s, &e, tx));
        assert!(!used, "{:?}", e.key);
        d.keys("j");
        d.untouched(&format!("J after {:?}", e.key));
    }
}

/// The app hangs while the workspace closes and opens again, so both arrive in one poll.
#[test]
fn a_workspace_that_closes_and_opens_at_once_breaks_a_reply_off() {
    let mut typing = Desk::new("i2");
    typing.keys("ryes");
    let mut withdrawn = Desk::broken_off();
    withdrawn.wait(1.0);
    for (what, mut d) in [("typing", typing), ("withdrawn", withdrawn)] {
        let closed = News::Locked("Signed out".into());
        d.news.send((u64::MAX, closed, Frame::default())).unwrap();
        d.sync(|_| {});
        assert!(d.ui.state.locked.is_none(), "{what}");
        assert_eq!(d.ui.state.item.as_deref(), Some("i2"), "{what}");
        d.wait(1.0);

        // What was written belonged to the workspace that closed.
        let clip = rune::clipboard::memory();
        d.ui.use_clipboard(&clip);
        let cmd = Mods {
            cmd: true,
            ..Default::default()
        };
        d.press(Key::Command('c'), cmd);
        d.wait(0.0);
        assert!(clip.text().is_none(), "{what}");
        assert!(d.ui.find("copy-reply").is_none(), "{what}");

        d.keys("1ja");
        d.enter();
        d.ignored(BROKEN);
        assert_eq!(d.ui.state.item.as_deref(), Some("i2"), "{what}");
        d.key(Key::Escape);
        d.enter();
        d.answered("i2");
    }
}

#[test]
fn a_broken_off_reply_ends_with_esc_or_a_click() {
    let line = "The question you were on is closed. Copy your text before you go on.";
    // Esc goes on and does nothing else. The question then takes its answer.
    let mut d = Desk::broken_off();
    d.wait(5.0);
    d.keys("ja");
    d.untouched("J A");
    assert!(words(&mut d.ui).iter().any(|w| w == line));
    d.key(Key::Escape);
    d.untouched("Esc");
    assert_eq!(d.toast(), "");
    assert!(!words(&mut d.ui).iter().any(|w| w == line));
    d.enter();
    d.answered("i2");

    // As always it takes none before it has been in sight for a moment.
    let mut d = Desk::broken_off();
    d.down(Key::Escape);
    d.next(1.0 / 60.0);
    d.enter();
    d.ignored(APPEARED);

    // Two questions go away one after the other. One Esc is enough.
    let mut d = Desk::broken_off();
    d.wait(1.0);
    d.withdraw();
    d.wait(1.0);
    d.keys("ja");
    d.enter();
    assert_eq!(d.sent(), []);
    assert_eq!(d.ui.state.item.as_deref(), Some("i3"));
    d.key(Key::Escape);
    d.deny();
    d.answered("i3");

    // A click on another question.
    let mut d = Desk::broken_off();
    d.wait(1.0);
    d.keys("j");
    d.ignored(BROKEN);
    d.click("item-i3");
    assert_eq!(d.toast(), "");
    d.deny();
    d.answered("i3");

    // A click where the person was typing: the letters are a reply again.
    let mut d = Desk::broken_off();
    d.wait(1.0);
    d.keys("j");
    d.click("interrupted");
    d.wait(0.0);
    d.keys("just do it");
    d.enter();
    assert_eq!(d.answered("i2")["reply"]["text"], "just do it");

    // The text can be copied, and the keyboard is still held back.
    let mut d = Desk::broken_off();
    d.wait(1.0);
    let clip = rune::clipboard::memory();
    d.ui.use_clipboard(&clip);
    let cmd = Mods {
        cmd: true,
        ..Default::default()
    };
    d.press(Key::Command('c'), cmd);
    d.wait(0.0);
    assert_eq!(clip.text().unwrap().as_str(), "yes");
    d.ignored("Text copied");
    d.keys("ja");
    d.untouched("J A after copying");

    // So does a click on Copy. It does not go on.
    let mut d = Desk::broken_off();
    d.wait(1.0);
    let clip = rune::clipboard::memory();
    d.ui.use_clipboard(&clip);
    d.click("copy-reply");
    d.wait(0.0);
    assert_eq!(clip.text().unwrap().as_str(), "yes");
    d.ignored("Text copied");
    d.keys("ja");
    d.enter();
    d.untouched("J A Enter after a click on Copy");
    d.ignored(BROKEN);

    // It was the last question. The line stands where the next one would be.
    let mut d = Desk::new("i4");
    d.keys("ryes");
    d.withdraw();
    d.wait(1.0);
    assert!(words(&mut d.ui).iter().any(|w| w == line));
    d.keys("je");
    d.enter();
    d.ignored(BROKEN);
    d.click("interrupted");
    assert!(d.ui.state.broken().is_none());
    // It fades out.
    d.wait(0.5);
    assert!(!words(&mut d.ui).iter().any(|w| w == line));
    assert_eq!(d.sent(), []);

    // The workspace closes and opens again while somebody types.
    let mut d = Desk::new("i2");
    d.keys("ryes");
    let closed = News::Locked("Signed out".into());
    d.news.send((u64::MAX, closed, Frame::default())).unwrap();
    d.ui.update(|s, tx| {
        s.poll(tx.clock(), tx);
    });
    d.wait(1.0);
    d.keys("ja");
    d.enter();
    d.ignored(BROKEN);
    d.sync(|_| {});
    d.wait(1.0);
    d.keys("1ja");
    d.enter();
    d.ignored(BROKEN);
    assert_eq!(d.ui.state.item.as_deref(), Some("i2"));
    d.key(Key::Escape);
    d.enter();
    d.answered("i2");
}

#[test]
fn an_empty_inbox_has_nowhere_to_walk() {
    let mut d = Desk::new("i4");
    d.ui.state.fold_quiet = true;
    d.sync(|d| {
        d.inbox.clear();
    });
    d.wait(0.5);
    d.keys("jk");
    d.hold(PhysicalKeyCode::ArrowDown, Key::Down);
    assert_eq!(d.ui.state.item, None);
    assert_eq!(d.sent(), []);
}

#[test]
fn only_words_in_sight_are_read() {
    let long = "The contacts came from three exports. ".repeat(60);
    let desk = || {
        let mut d = Desk::new("i2");
        d.ui.set_viewport((1440.0, 500.0), 1.0);
        d.sync(|d| d.inbox[0].cx = long.clone());
        d.wait(0.0);
        d.wait(0.5);
        d
    };
    // Whoever has read the question and scrolled on to the answers can answer.
    let mut d = desk();
    d.scroll(300.0);
    d.scroll(5000.0);
    d.wait(0.5);
    d.keys("1");
    d.answered("i2");

    // Even with a look at something else in between.
    let mut d = desk();
    d.scroll(300.0);
    d.scroll(5000.0);
    d.keys(" ");
    d.wait(0.5);
    d.key(Key::Escape);
    d.wait(0.5);
    d.keys("1");
    d.answered("i2");

    // A new question under the same id, above the edge of the pane, has not been read by waiting.
    let mut d = desk();
    d.scroll(5000.0);
    d.sync(|d| d.inbox[0].q = "Delete the contacts?".into());
    d.wait(0.0);
    d.wait(5.0);
    for key in ["1", "e", "h"] {
        d.ui.state.toast = None;
        d.keys(key);
        d.ignored(UNREAD);
    }
    // A glimpse in passing is not enough.
    d.scroll(0.0);
    d.wait(0.2);
    d.scroll(5000.0);
    d.wait(0.5);
    d.keys("1");
    d.ignored(UNREAD);
    // Now it is read.
    d.scroll(0.0);
    d.keys("1");
    d.ignored(APPEARED);
    d.wait(0.5);
    // What the jump to the answers left out is still missing.
    d.keys("1");
    d.ignored(REST);
    d.scroll(300.0);
    d.keys("1");
    d.ignored(END);
    d.wait(0.5);
    d.keys("1");
    d.answered("i2");
}

/// A description as a suggestion replaces it.
fn rewrites(d: &mut Db, n: usize, before: &str, after: &str) {
    use zack_proto::card::{Base, suggestion};
    let now = json!({"id": I1, "number": 42, "title": "Old", "body": before});
    let input = json!({"id": I1, "expected": "1", "patch": {"body": after}});
    let card = suggestion("issue.update", &input, Some(&now), Base::Same, &[]);
    let x = crate::model::Suggested::new(card, "/approve/x".into());
    suggests(d, n, "title", "");
    let a = &mut d.inbox[n];
    a.opts = x.options();
    a.suggested = Some(x);
}
impl Desk {
    /// How far below the lower edge of the pane the text with these words ends.
    fn below(&self, words: &str) -> f32 {
        let all = self.ui.elements();
        let pane = |k: &String| k.starts_with("card-");
        let pane = all.iter().find(|e| e.key.as_ref().is_some_and(pane));
        let [_, top, _, room] = pane.unwrap().rect;
        let text = all.iter().filter(|e| e.path.contains("decision"));
        let text = text.filter(|e| e.text.as_ref().is_some_and(|t| t.contains(words)));
        let [_, y, _, h] = text.last().unwrap().rect;
        y + h - top - room
    }
    /// Presses Enter until something goes to the server, with a moment after each. Returns how often
    /// it only read on. Up to the last one the end of the change was still to come.
    fn enters(&mut self, end: &str) -> usize {
        let mut seen = self.below(end) <= 1.0;
        for n in 0..20 {
            let reads = self.ui.state.unread();
            assert_eq!(self.ui.find("read-on").is_some(), reads);
            assert!(
                seen || reads,
                "the end is out of sight and Enter would answer"
            );
            self.down(Key::Enter);
            self.next(1.0 / 60.0);
            if !reads {
                return n;
            }
            assert_eq!(self.sent(), []);
            self.wait(0.0);
            seen |= self.below(end) <= 1.0;
            self.wait(0.5);
        }
        panic!("it never answers");
    }
}

#[test]
fn enter_reads_on_until_all_of_it_was_in_sight() {
    let lines = |end: &str| format!("{}Total {end}", "Reference\n".repeat(36));
    let mut d = Desk::new("i2");
    d.sync(|d| rewrites(d, 0, &lines("1000"), &lines("1999")));
    d.wait(1.0);
    assert!(d.below("1999") > 0.0);
    // Neither a number nor an answer by any other way gets ahead of it.
    d.keys("1");
    d.ignored(REST);
    assert!(d.enters("1999") > 0);
    assert_eq!(d.answered("i2")["decision"], "approve");

    // In full it is another version, of which only the part in sight has been seen.
    let old = "Keep the current process.\n".repeat(60);
    let new = format!("{old}Last line: replace the old contract.");
    let mut d = Desk::new("i2");
    d.sync(|d| rewrites(d, 0, "Initial text", &new));
    d.wait(1.0);
    while !d.ui.state.db.inbox[0].suggested.as_ref().unwrap().full {
        d.enter();
        d.wait(0.5);
    }
    d.wait(1.0);
    assert!(d.below("replace the old contract") > 0.0);
    assert!(d.enters("replace the old contract") > 1);
    assert_eq!(d.answered("i2")["decision"], "approve");

    // The end alone is not all of it. Enter goes back to what was left out.
    let mut d = Desk::new("i2");
    d.sync(|d| rewrites(d, 0, &lines("1000"), &lines("1999")));
    d.wait(1.0);
    d.scroll(5000.0);
    d.wait(1.0);
    assert!(d.below("1999") <= 0.0 && d.ui.state.unread());
    d.keys("1");
    d.ignored(REST);

    // Turning it down needs no reading, and neither does putting it away.
    for (key, op) in [("2", "proposal.resolve"), ("e", "request.dismiss")] {
        let mut d = Desk::new("i2");
        d.sync(|d| rewrites(d, 0, &lines("1000"), &lines("1999")));
        d.wait(1.0);
        d.keys(key);
        let sent = d.sent();
        assert!(d.ui.state.ask("i2").is_none(), "{key}");
        assert!(sent.iter().all(|s| s.0 == op), "{sent:?}");
        assert!(sent.iter().all(|s| s.1["decision"] != "approve"));
    }
}

#[test]
fn a_card_in_sight_takes_one_enter() {
    let mut d = Desk::new("i2");
    d.sync(|d| suggests(d, 0, "title", "One"));
    d.wait(0.5);
    assert!(!d.ui.state.unread());
    assert_eq!(d.enters("One"), 0);
    assert_eq!(d.answered("i2")["decision"], "approve");
    // Whoever walks to one need not wait either.
    let mut d = Desk::new("i1");
    d.keys("j");
    d.next(0.0);
    d.enter();
    d.answered("i2");
}

#[test]
fn a_card_that_changes_while_somebody_reads_starts_anew() {
    let text = |first: &str| format!("{first}\n{}Total 1999", "Reference\n".repeat(36));
    let mut d = Desk::new("i2");
    d.sync(|d| rewrites(d, 0, "", &text("Keep the contract")));
    d.wait(1.0);
    while d.ui.state.unread() {
        d.enter();
        d.wait(0.5);
    }
    // One word far above the edge is another one now. Revision, heading and answers are the same.
    d.sync(|d| rewrites(d, 0, "", &text("End the contract")));
    d.enter();
    assert_eq!(d.sent(), []);
    d.wait(1.0);
    assert!(d.ui.state.unread());
    d.keys("1");
    assert_eq!(d.sent(), []);
    while d.ui.state.unread() {
        d.enter();
        assert_eq!(d.sent(), []);
        d.wait(0.5);
    }
    d.enter();
    assert_eq!(d.answered("i2")["decision"], "approve");
}

#[test]
fn whoever_scrolls_by_hand_can_press_the_button() {
    let text = format!("{}Total 1999", "Reference\n".repeat(36));
    let mut d = Desk::new("i2");
    d.sync(|d| rewrites(d, 0, "", &text));
    d.wait(1.0);
    for y in 1..60 {
        d.scroll(y as f32 * 40.0);
    }
    d.wait(0.5);
    d.click("option-1");
    assert_eq!(d.answered("i2")["decision"], "approve");
}

#[test]
fn a_window_out_of_sight_shows_nothing() {
    // For a screen reader Rune builds the next question behind another window, without drawing it.
    let mut d = Desk::new("i1");
    d.window(false);
    d.sync(|d| {
        d.inbox.remove(0);
    });
    d.ui.hidden_timer_frame();
    d.wait(0.5);
    d.wait(5.0);
    d.window(true);
    d.enter();
    d.ignored(APPEARED);
    d.wait(0.5);
    d.enter();
    d.answered("i2");

    // Enter comes before the app has heard that the window is back.
    let mut d = Desk::new("i1");
    d.window(false);
    d.sync(|d| {
        d.inbox.remove(0);
    });
    d.ui.hidden_timer_frame();
    d.wait(0.5);
    d.ui.set_live_visible(true);
    d.enter();
    d.ignored(APPEARED);
}

#[test]
fn every_way_to_a_decision_waits_for_the_question_it_hits() {
    type Way = (&'static str, fn(&mut Desk));
    let decide: [Way; 6] = [
        ("dismiss", |d| d.keys("e")),
        ("snooze", |d| d.keys("h")),
        ("answer", |d| d.keys("1")),
        ("button", |d| d.click("option-1")),
        ("snooze button", |d| d.click("snooze")),
        ("key tick", |d| {
            d.ui.update(|s, tx| s.run(Act::TickKey("i3".into(), 0), tx))
        }),
    ];
    // What brings the question into sight: an answer, a snooze, another screen.
    let arrive: [Way; 4] = [
        ("answer", |d| d.enter()),
        ("snooze", |d| d.keys("h1")),
        ("screen", |d| {
            d.sync(|d| {
                d.inbox.remove(0);
            });
            d.keys("ga");
            d.wait(1.0);
            d.keys("gi");
        }),
        ("dismiss", |d| d.keys("e")),
    ];
    for (from, arrive) in arrive {
        for (way, decide) in decide {
            let mut d = Desk::new("i2");
            arrive(&mut d);
            d.sent();
            assert_eq!(d.ui.state.item.as_deref(), Some("i3"), "{from}");
            decide(&mut d);
            assert_eq!(d.sent(), [], "{way} after {from}");
            assert!(d.toast().contains(APPEARED), "{way} after {from}");
            assert!(d.ui.state.ov.is_none(), "{way} after {from}");
            d.wait(0.5);
            d.deny();
            d.answered("i3");
        }
    }
}

#[test]
fn a_replaced_workspace_starts_unseen_and_works_again() {
    let mut d = Desk::new("i1");
    d.ui.update(|s, _| {
        let live = s.live.take();
        *s = State::mock();
        s.db.inbox[0].key.clear();
        s.live = live;
    });
    d.enter();
    d.ignored(APPEARED);
    d.wait(0.5);
    d.enter();
    assert_eq!(d.sent().len(), 1);
    assert_eq!(d.ui.state.db.inbox[0].kind, AskKind::Single);
}

/// Turns a question of the demo into a suggestion to change an issue.
fn suggests(d: &mut Db, n: usize, field: &str, value: &str) {
    use zack_proto::card::{Base, suggestion};
    let now = json!({"id": I1, "number": 42, "title": "Old", "body": ""});
    let input = json!({"id": I1, "expected": "1", "patch": { field: value }});
    let card = suggestion("issue.update", &input, Some(&now), Base::Same, &[]);
    let x = crate::model::Suggested::new(card, "/approve/x".into());
    let a = &mut d.inbox[n];
    a.kind = AskKind::Proposal;
    a.keys.clear();
    a.opts = x.options();
    a.suggested = Some(x);
}

#[test]
fn a_second_enter_does_not_approve_the_proposal_that_moved_up() {
    let mut d = Desk::new("i2");
    d.sync(|d| {
        suggests(d, 0, "title", "One");
        suggests(d, 1, "title", "Two");
    });
    d.enter();
    d.ignored(CHANGED);
    d.wait(0.5);
    d.enter();
    assert_eq!(d.answered("i2")["decision"], "approve");
    d.enter();
    d.ignored(APPEARED);
    d.wait(0.5);
    // Another version of it may look the same. Approving applies exactly one.
    d.db.inbox.remove(0);
    d.sync(|d| d.inbox[0].remote.as_mut().unwrap().rev = "2".into());
    d.enter();
    d.ignored(CHANGED);
    d.wait(0.5);
    d.enter();
    let write = d.answered("i3");
    assert_eq!(
        (&write["decision"], &write["expected"]),
        (&json!("approve"), &json!("2"))
    );
}

#[test]
fn a_suggestion_in_full_is_a_new_version_and_stays_open() {
    let mut d = Desk::new("i2");
    let text = format!("{}Never ask.", "Ask Mara. ".repeat(100));
    d.sync(|d| suggests(d, 0, "body", &text));
    d.wait(0.0);
    d.wait(0.5);
    let full = |d: &Desk| d.ui.state.db.inbox[0].suggested.as_ref().unwrap().full;
    d.enter();
    assert!(full(&d) && d.sent().is_empty());
    d.enter();
    d.ignored(CHANGED);
    d.wait(0.5);
    // News about something else leave it as it is, and cost no wait.
    d.sync(|d| d.issues[0].title = "Something else".into());
    assert!(full(&d));
    d.enter();
    assert_eq!(d.answered("i2")["decision"], "approve");
}

#[test]
fn what_cannot_be_read_cannot_be_answered() {
    const CUT: &str = "Not counted. This window is too small to show all of the question.";
    let small = (640.0, 600.0);
    for suggestion in [false, true] {
        let mut d = Desk::new("i2");
        if suggestion {
            d.sync(|d| suggests(d, 0, "title", "One"));
            d.wait(0.5);
        }
        let left: &[&str] = if suggestion {
            &["Reject", "Open in the browser"]
        } else {
            &["Open in the browser"]
        };
        let offers = |d: &Desk| {
            let s = &d.ui.state;
            let all = s.offered(&s.db.inbox[0]).into_iter();
            all.map(|o| o.label).collect::<Vec<_>>()
        };
        let whole = offers(&d);
        assert_ne!(whole, left);
        d.ui.set_viewport(small, 1.0);
        d.next(0.0);
        // The first key hits nothing: the answers have only just changed places.
        d.next(0.0);
        assert_eq!(offers(&d), left);
        d.enter();
        d.ignored(CHANGED);
        d.wait(0.5);
        assert_eq!(offers(&d), left, "and they stay");
        let (id, last) = (d.ui.state.db.inbox[0].id.clone(), left.len() - 1);
        let page = d.ui.state.page_of(&id, last);
        let path = if suggestion { "x" } else { "i2" };
        assert_eq!(page.unwrap(), format!("https://zack.test/approve/{path}"));
        d.keys(if suggestion { "2" } else { "1" });
        assert!(d.sent().is_empty());
        assert!(d.ui.state.ask(&id).is_some());
        if !suggestion {
            // The field has no room to type in, but a reply may still be in it.
            d.ui.update(|s, tx| {
                let card = s.card(&s.db.inbox[0]);
                s.write(&card).text = "yes".into();
                s.run(Act::Reply("i2".into()), tx);
            });
            d.ignored(CUT);
        }
        // With room again the answers are back, and they wait like new ones.
        d.ui.set_viewport((960.0, 600.0), 1.0);
        d.next(0.0);
        d.next(0.0);
        assert_eq!(offers(&d), whole);
        d.enter();
        d.ignored(CHANGED);
        d.wait(0.5);
        d.enter();
        d.answered("i2");
        // Putting a question away needs no reading.
        d.ui.set_viewport(small, 1.0);
        d.wait(0.5);
        let next = d.ui.state.item.clone().unwrap();
        d.keys("e");
        assert!(d.ui.state.ask(&next).is_none());
    }
}

#[test]
fn a_reply_broken_off_by_a_suggestion_is_told_on_its_card() {
    let mut d = Desk::new("i2");
    d.keys("ryes");
    d.sync(|d| {
        d.inbox.remove(0);
        suggests(d, 0, "title", "One");
    });
    d.wait(0.5);
    let told = |d: &mut Desk| {
        let all = words(&mut d.ui).join(" ");
        assert!(all.contains("suggests"), "{all}");
        all.contains("The question you were on is closed.")
    };
    assert!(told(&mut d));
    d.enter();
    d.ignored(BROKEN);
    d.key(Key::Escape);
    d.wait(0.5);
    assert!(!told(&mut d));
    d.enter();
    assert_eq!(d.answered("i3")["decision"], "approve");
}
