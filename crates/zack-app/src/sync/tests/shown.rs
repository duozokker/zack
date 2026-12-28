//! A decision counts only for exactly what the person has had in front of them for a moment. A real
//! window, real keys, news from sync at the worst moment, and every write that leaves the app.
use super::*;
use crate::model::{AskKind, Remote};
use crate::state::Overlay;
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode};

pub(super) struct Desk {
    pub(super) ui: Window,
    news: mpsc::Sender<(u64, News, Frame)>,
    cmds: chan::UnboundedReceiver<Cmd>,
    db: Db,
}
impl Desk {
    /// The questions of the demo from `first` on, answered by a server.
    pub(super) fn new(first: &str) -> Self {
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
    pub(super) fn sync(&mut self, f: impl FnOnce(&mut Db)) {
        f(&mut self.db);
        let news = News::Db(Box::new(self.db.clone()));
        self.news.send((u64::MAX, news, Frame::default())).unwrap();
        self.ui.update(|s, tx| {
            s.poll(tx.clock(), tx);
        });
    }
    fn tell(&self, news: News) {
        self.tell_at(news, Frame::default());
    }
    pub(super) fn tell_at(&self, news: News, frame: Frame) {
        self.news.send((u64::MAX, news, frame)).unwrap();
    }
    /// The app looks for news, and the disk answers whoever waits for it.
    fn poll(&mut self, disk: Result<(), String>) {
        let Self { ui, cmds, .. } = self;
        std::thread::scope(|t| {
            t.spawn(|| {
                loop {
                    match cmds.blocking_recv() {
                        Some(Cmd::Settle(done)) => break done.send(disk).unwrap(),
                        Some(Cmd::Drafts(_)) => {}
                        _ => panic!("something else than typed text was sent"),
                    }
                }
            });
            ui.update(|s, tx| {
                s.poll(tx.clock(), tx);
            });
        });
    }
    /// Time passes. After news a new card fades in, so it comes into sight with the second frame, and
    /// the third one reports it. A window draws these at once, before it rests.
    pub(super) fn wait(&mut self, secs: f64) {
        self.ui.frame(0.0);
        self.ui.frame(1.0 / 60.0);
        self.ui.frame(0.0);
        self.ui.frame(secs);
        self.ui.frame(0.0);
    }
    /// The very next frame.
    pub(super) fn next(&mut self, secs: f64) {
        self.ui.frame(secs);
    }
    /// A key goes down. The next frame takes it.
    pub(super) fn down(&mut self, key: Key) {
        self.press(key, Mods::default());
    }
    pub(super) fn press(&mut self, key: Key, mods: Mods) {
        self.ui.key(KeyEvent { key, mods });
    }
    pub(super) fn key(&mut self, key: Key) {
        self.down(key);
        self.next(1.0 / 60.0);
    }
    /// Where the marked result of the palette stands.
    pub(super) fn marked(&self) -> Option<usize> {
        let Some(Overlay::Palette { pick }) = &self.ui.state.ov else {
            return None;
        };
        self.ui.state.result_ids().iter().position(|id| id == pick)
    }
    pub(super) fn enter(&mut self) {
        self.key(Key::Enter);
    }
    /// Keys are released in the browser, but the app may say no.
    fn deny(&mut self) {
        self.keys("2");
    }
    pub(super) fn keys(&mut self, text: &str) {
        for c in text.chars() {
            self.key(Key::Text(c.to_string()));
        }
    }
    /// A key held for two seconds.
    pub(super) fn hold(&mut self, code: PhysicalKeyCode, key: Key) {
        self.held(code, key.clone(), false);
        for _ in 1..60 {
            self.held(code, key.clone(), true);
        }
    }
    /// One press of a key, or one more from a key that is still down.
    pub(super) fn held(&mut self, code: PhysicalKeyCode, key: Key, repeat: bool) {
        let mods = Mods::default();
        self.ui.physical_key_input(
            PhysicalInput::Key {
                key: code,
                mods,
                pressed: true,
                repeat,
                text: None,
                consumed_mods: mods,
            },
            KeyEvent { key, mods },
            None,
        );
        self.next(1.0 / 30.0);
    }
    /// Scrolls the card. There is more on it than fits. In a low window only the part above the answers
    /// scrolls, and the answers stay.
    pub(super) fn scroll(&mut self, to: f32) {
        let id = self.ui.state.item.clone().unwrap();
        let part = format!("question-{id}");
        let low = self.ui.find(&part).is_some();
        let pane = if low { part } else { format!("card-{id}") };
        self.ui.update(|_, tx| {
            tx.instant();
            tx.scroll_to_y(pane, to);
        });
        self.wait(0.0);
    }
    /// The window goes out of sight or comes back, and the app hears of it.
    pub(super) fn window(&mut self, visible: bool) {
        self.ui.set_live_visible(visible);
        self.sync(|_| {});
    }
    pub(super) fn click(&mut self, key: &str) {
        let (x, y) = self.ui.find(key).unwrap_or_else(|| panic!("no {key}"));
        self.click_at(x, y);
    }
    pub(super) fn click_at(&mut self, x: f32, y: f32) {
        self.ui.pointer_down(x, y);
        self.ui.pointer_up(x, y);
        self.next(1.0 / 60.0);
    }
    /// What went to the server since the last look.
    pub(super) fn sent(&mut self) -> Vec<(String, Value)> {
        std::iter::from_fn(|| self.cmds.try_recv().ok())
            .filter_map(|c| match c {
                Cmd::Write(p, ..) => Some((p.op, p.input)),
                _ => None,
            })
            .collect()
    }
    pub(super) fn toast(&self) -> &str {
        self.ui.state.toast.as_ref().map_or("", |t| &t.text)
    }
    #[track_caller]
    pub(super) fn ignored(&mut self, why: &str) {
        assert_eq!(self.sent(), []);
        assert!(self.toast().contains(why), "said “{}”", self.toast());
    }
    /// Exactly one write, for this question.
    #[track_caller]
    pub(super) fn answered(&mut self, id: &str) -> Value {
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
    d.ignored(GONE);
    d.enter();
    d.ignored(APPEARED);
    assert_eq!(d.ui.state.db.inbox.len(), 3);

    // The key for the menu may come long after the next question is there and could be answered.
    type Change = fn(&mut Db);
    let gone: Change = |d| drop(d.inbox.remove(0));
    for (change, id) in [(gone, "i2"), (|d| d.inbox[0].cx = "Now".into(), "i1")] {
        for key in [Key::Text("2".into()), Key::Enter, Key::Down] {
            let mut d = Desk::new("i1");
            d.keys("h");
            d.sync(change);
            d.wait(0.0);
            d.wait(2.0);
            d.key(key);
            assert_eq!(d.sent(), []);
            assert_eq!(d.ui.state.item.as_deref(), Some(id));
            d.keys("2");
            d.answered(id);
        }
    }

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
    assert_eq!(d.marked(), Some(0));
    // Moving and typing go on. The list starts over at its end.
    let rows = d.ui.state.result_ids().len();
    d.hold(PhysicalKeyCode::ArrowDown, Key::Down);
    assert!(rows > 1 && rows < 60);
    assert_eq!(d.marked(), Some(60 % rows));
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

/// The disk refuses what is being written, so the workspace closes only once it takes it.
#[test]
fn a_workspace_that_closes_late_breaks_a_reply_off() {
    let mut d = Desk::new("i2");
    d.keys("ryes");
    d.tell(News::Locked("Signed out".into()));
    d.poll(Err("The disk is full.".into()));
    assert!(d.ui.state.locked.is_none());
    d.wait(0.5);
    d.keys("!");
    assert_eq!(d.ui.state.reply["i2"].text, "yes!");
    d.wait(2.0);
    d.poll(Ok(()));
    assert!(d.ui.state.locked.is_some());
    d.sync(|_| {});
    d.wait(1.0);
    d.keys("1ja");
    d.enter();
    d.ignored(BROKEN);
    assert_eq!(d.ui.state.item.as_deref(), Some("i2"));
}

/// The app hangs while the workspace closes and opens again, so both arrive in one poll.
#[test]
fn a_workspace_that_closes_and_opens_at_once_breaks_a_reply_off() {
    let mut typing = Desk::new("i2");
    typing.keys("ryes");
    let mut withdrawn = Desk::broken_off();
    withdrawn.wait(1.0);
    for (what, mut d) in [("typing", typing), ("withdrawn", withdrawn)] {
        d.tell(News::Locked("Signed out".into()));
        d.tell(News::Db(Box::new(d.db.clone())));
        d.poll(Ok(()));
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
    d.tell(News::Locked("Signed out".into()));
    d.poll(Ok(()));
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
    // The part above the answers scrolls, or the whole card.
    for (height, low) in [(500.0, true), (800.0, false)] {
        words_in_sight(height, low);
    }
}
fn words_in_sight(height: f32, low: bool) {
    let long = "The contacts came from three exports. ".repeat(120);
    let desk = || {
        let mut d = Desk::new("i2");
        d.ui.set_viewport((1440.0, height), 1.0);
        d.sync(|d| d.inbox[0].cx = long.clone());
        d.wait(0.0);
        d.wait(0.5);
        assert_eq!(d.ui.find("question-i2").is_some(), low);
        d
    };
    // Whoever has read the question and scrolled on to the answers can answer.
    let mut d = desk();
    d.scroll(5000.0);
    d.wait(0.5);
    d.keys("1");
    d.answered("i2");

    // Even with a look at something else in between.
    let mut d = desk();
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
    d.keys("1");
    d.answered("i2");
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

#[test]
fn escape_only_closes_the_drawn_conflict() {
    let mut d = Desk::new("i3");
    let conflict = |key: &str| {
        Overlay::Conflict(Box::new(
            Pending {
                key: key.into(),
                op: "contact.save".into(),
                base_rev: "1".into(),
                input: json!({"id":C1,"expected":"1","company":key}),
            }
            .into(),
        ))
    };
    d.ui.update(|s, _| s.ov = Some(conflict("first")));
    d.wait(0.5);
    d.down(Key::Escape);
    d.ui.state.ov = Some(conflict("second"));
    d.next(0.016);
    assert!(matches!(&d.ui.state.ov,Some(Overlay::Conflict(p)) if p.key=="second"));
    d.wait(0.5);
    d.key(Key::Escape);
    assert!(!matches!(d.ui.state.ov, Some(Overlay::Conflict(_))));
}
#[test]
fn decision_review_names_the_action_and_stops_at_a_recorded_result() {
    const LATE: &str = "On the second shelf, behind the blue box.\n\nThe key hangs next to the door, and \
        whoever takes it writes the day into the list.\n\nAsk again if the box is gone.";
    for (op, input, data, subject, action) in [
        (
            "proposal.resolve",
            json!({"decision":"reject"}),
            json!({"input":{"fields":{"title":"Make tea"}}}),
            "Make tea",
            "Reject proposal",
        ),
        (
            "proposal.resolve",
            json!({"decision":"approve"}),
            json!({"input":{"fields":{"title":"Make tea"}}}),
            "Make tea",
            "Approve proposal",
        ),
        (
            "request.stop",
            json!({}),
            json!({"body":{"question":"Where?"}}),
            "Where?",
            "Stop request",
        ),
        (
            "request.answer",
            json!({"reply":{"type":"answer","text":LATE}}),
            json!({"body":{"question":"Where?"}}),
            "Where?",
            LATE,
        ),
        (
            "request.answer",
            json!({"reply":{"type":"approve"}}),
            json!({"body":{"need":"Publish"}}),
            "Publish",
            "Approve handoff",
        ),
        (
            "request.answer",
            json!({"reply":{"type":"reject"}}),
            json!({"body":{"need":"Publish"}}),
            "Publish",
            "Reject handoff",
        ),
        (
            "request.answer",
            json!({"reply":{"type":"release_without_key"}}),
            json!({"body":{"need":"Publish"}}),
            "Publish",
            "Release handoff without a key",
        ),
    ] {
        let mut d = Desk::new("i3");
        let mut write = Pending {
            op: op.into(),
            key: "decision".into(),
            input,
            base_rev: "1".into(),
        };
        write.input["id"] = json!(Q1);
        let kind = write.decision_kind().unwrap();
        let mut current = row(kind, Q1, "2", data);
        current.data["state"] = json!("pending");
        current.data["rev"] = json!("2");
        d.ui.state
            .live
            .as_mut()
            .unwrap()
            .frame
            .rows
            .insert(Q1.into(), Arc::new(current.clone()));
        d.tell(News::Rejected {
            write,
            before: None,
            text: CHANGED_DECISION.into(),
            stale: true,
            restored: false,
        });
        d.ui.update(|s, tx| {
            s.poll(tx.clock(), tx);
        });
        d.wait(0.5);
        let labels = words(&mut d.ui);
        assert!(
            labels.iter().any(|label| label.starts_with(subject)),
            "{labels:?}"
        );
        assert!(labels.iter().any(|label| label == action), "{labels:?}");
        assert!(labels.iter().any(|label| label == "Retry"));
        if kind == "proposal" {
            // Changing the target prevents approval of frozen changes, but
            // the reviewer can still reject the proposal.
            current.data["input"] = json!({"id":I1,"expected":"1","patch":{"title":"Make tea"}});
            d.ui.update(|s, _| {
                let frame = &mut s.live.as_mut().unwrap().frame;
                frame.confirmed = true;
                frame
                    .rows
                    .insert(I1.into(), Arc::new(row("issue", I1, "2", json!({}))));
                frame.rows.insert(Q1.into(), Arc::new(current.clone()));
            });
            d.wait(0.5);
            let labels = words(&mut d.ui);
            assert_eq!(
                labels.iter().any(|label| label == "Retry"),
                matches!(&d.ui.state.ov,Some(Overlay::Conflict(p)) if p.input["decision"]=="reject")
            );
        }
        current.data["rev"] = json!("3");
        current.data["state"] = json!("rejected");
        d.ui.update(|s, _| {
            s.live
                .as_mut()
                .unwrap()
                .frame
                .rows
                .insert(Q1.into(), Arc::new(current));
        });
        d.wait(0.5);
        let labels = words(&mut d.ui);
        assert!(labels.iter().any(|label| label == "Rejected"), "{labels:?}");
        assert!(!labels.iter().any(|label| label == "Retry"));
        // Somebody else was faster. The own answer can still be taken along, and nothing else is left
        // to do than to close.
        assert!(labels.iter().any(|label| label == "Close"));
        assert!(d.ui.find("retry-decision").is_none());
        let own = action == LATE;
        assert_eq!(labels.iter().any(|label| label == "Copy draft"), own);
        if own {
            let clip = rune::clipboard::memory();
            d.ui.use_clipboard(&clip);
            d.click("copy-decision");
            d.wait(0.0);
            assert_eq!(clip.text().unwrap().as_str(), LATE);
        }
        d.ui.state.apply(Act::Retry("decision".into()));
        assert!(matches!(d.ui.state.ov, Some(Overlay::Conflict(_))));
        assert!(
            !std::iter::from_fn(|| d.cmds.try_recv().ok()).any(|c| matches!(c, Cmd::Retry(..)))
        );
    }
}
