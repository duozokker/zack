//! A decision counts only for exactly what the person has had in front of them for a moment. A real
//! window, real keys, news from sync at the worst moment, and every write that leaves the app.
use super::*;
use crate::model::{AskKind, Remote};
use crate::state::Overlay;
use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode};

pub(super) struct Desk {
    pub(super) ui: Window,
    news: mpsc::Sender<(u64, News, Frame)>,
    pub(super) cmds: chan::UnboundedReceiver<Cmd>,
    /// What was asked about files.
    pub(super) asked: chan::UnboundedReceiver<crate::sync::files::Ask>,
    db: Db,
}
impl Desk {
    /// The questions of the demo from `first` on, answered by a server.
    pub(super) fn new(first: &str) -> Self {
        Self::with_tree(first, None)
    }

    fn with_tree(first: &str, tree_file: Option<std::path::PathBuf>) -> Self {
        let (tx, cmds) = chan::unbounded_channel();
        let (news, rx) = mpsc::channel();
        let (files, asked) = chan::unbounded_channel();
        let state = State::live(Handle {
            tree_file,
            origin: "https://zack.test".into(),
            agents: None,
            legacy: vec![],
            tx,
            files,
            originals: chan::unbounded_channel().0,
            query: watch::channel(String::new()).0,
            lives: watch::channel(None).0,
            asks: chan::unbounded_channel().0,
            rx,
            sent: 0,
            frame: Frame::default(),
            stops: chan::unbounded_channel().0,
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
        let mut d = Self {
            ui,
            news,
            cmds,
            asked,
            db,
        };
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
    pub(super) fn tell(&self, news: News) {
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
        let mods = sends(&self.ui, &key);
        self.press(key, mods);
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
        let mods = sends(&self.ui, &key);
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
    /// The addresses of pages that the server was asked for since the last look.
    pub(super) fn finds(&mut self) -> Vec<String> {
        std::iter::from_fn(|| self.cmds.try_recv().ok())
            .filter_map(|c| match c {
                Cmd::Page(PageCmd::Find(address)) => Some(address),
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

/// The button for keys only opens the browser, so who agreed already stands on the card.
#[test]
fn a_first_yes_is_named_on_the_card() {
    const ADA: &str = "00000000-0000-4000-8000-0000000000ad";
    for (kind, state, body) in [
        ("key", "pending", json!({"kind":"key","batch_id":I9})),
        (
            "handoff",
            "pending_release",
            json!({"kind":"handoff","target":A1,"domain":"deploy","need":"Ship it","reason":"Ready","success":"It is out","form":"text"}),
        ),
    ] {
        let mut all = rows();
        all.push(row(
            "actor",
            ADA,
            "1",
            json!({"id":ADA,"rev":"1","enabled":true,"capabilities":[],"targets":[],"sessions":[],"keys":[],"kind":"human","name":"Ada Berg","handle":"ada"}),
        ));
        let access = json!({"refs":[{"ref":"pay/TOKEN","version":"1"}],"minutes":60,"says":["It receives the key."],"two_yeses":true,"yeses":[ADA]});
        all.push(row(
            "request",
            I9,
            "2",
            json!({"id":I9,"rev":"2","kind":kind,"state":state,"from":A1,"to":U1,"body":body,
                "card":{"summary":"To deploy","recipient":U1,"target":null,"changes":[{"field":"access","after":access}]}}),
        ));
        let mut db = project(all, today(), Some(U1.parse().unwrap()));
        db.inbox.retain(|a| a.id == I9);
        let mut d = Desk::new("i1");
        d.sync(|d| *d = db);
        d.wait(0.0);
        d.wait(0.5);
        assert!(d.ui.state.in_browser(d.ui.state.ask(I9).unwrap()));
        let shown = d.ui.elements();
        let shown: Vec<_> = shown.iter().filter_map(|e| e.text.as_ref()).collect();
        let named = "Ada Berg said yes, one more is needed.";
        assert!(shown.iter().any(|t| t.contains(named)), "{kind}: {shown:?}");
    }
}

#[test]
fn news_that_change_nothing_on_the_card_cost_no_wait() {
    let mut d = Desk::new("i3");
    d.sync(|d| {
        d.inbox[0].at = "42m".into();
        d.inbox[0].remote.as_mut().unwrap().rev = "2".into();
        d.inbox.pop();
        Arc::make_mut(&mut d.issues[0]).title = "Something else".into();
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
    let typing = || {
        let mut d = Desk::new("i2");
        d.keys("ryes");
        d
    };
    let withdrawn = || {
        let mut d = Desk::broken_off();
        d.wait(1.0);
        d
    };
    // One after the other: two whole windows are more than the stack of a test holds.
    type Before = fn() -> Desk;
    let ways: [(&str, Before); 2] = [("typing", typing), ("withdrawn", withdrawn)];
    for (what, desk) in ways {
        let mut d = desk();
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
    // Less than what is in sight at once, so no line is left out.
    let read = |d: &mut Desk| {
        for step in 0..14 {
            d.scroll(100.0 * step as f32);
        }
    };
    // Whoever has read the question and scrolled on to the answers can answer.
    let mut d = desk();
    read(&mut d);
    d.scroll(5000.0);
    d.wait(0.5);
    d.keys("1");
    d.answered("i2");

    // Even with a look at something else in between.
    let mut d = desk();
    read(&mut d);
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
    read(&mut d);
    d.wait(0.5);
    d.keys("1");
    d.answered("i2");

    // What the wheel brings into sight needs its moment.
    let mut d = desk();
    read(&mut d);
    d.scroll(5000.0);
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
    /// Whether this suggestion is shown in full.
    fn full(&self, id: &str) -> bool {
        let ask = self.ui.state.ask(id).unwrap();
        ask.suggested.as_ref().unwrap().full
    }
    /// How far below the lower edge of its pane the text with these words ends.
    fn below(&self, words: &str) -> f32 {
        let all = self.ui.elements();
        let text = all.iter().filter(|e| e.path.contains("decision"));
        let mut text = text.filter(|e| e.text.as_ref().is_some_and(|t| t.contains(words)));
        let text = text.next_back().unwrap();
        let pane = if text.path.contains("question-") {
            "question-"
        } else {
            "card-"
        };
        let starts = |k: &String| k.starts_with(pane);
        let pane = all.iter().find(|e| e.key.as_ref().is_some_and(starts));
        let ([_, top, _, room], [_, y, _, h]) = (pane.unwrap().rect, text.rect);
        y + h - top - room
    }
    /// Presses Enter until it says that this was all, and then the key of the first answer. Returns
    /// how often it only read on. Up to the last one the end of the change was still to come.
    fn enters(&mut self, end: &str) -> usize {
        let mut seen = self.below(end) <= 1.0;
        for n in 0..20 {
            let reads = self.ui.state.unread();
            assert_eq!(self.ui.find("read-on").is_some(), reads);
            assert!(
                seen || reads,
                "the end is out of sight and Enter would answer"
            );
            self.enter();
            assert_eq!(self.sent(), [], "Enter went from reading into an answer");
            if !reads {
                assert!(
                    self.toast().contains("Press 1 for"),
                    "said “{}”",
                    self.toast()
                );
                self.enter();
                assert_eq!(self.sent(), []);
                self.keys("1");
                return n;
            }
            self.wait(0.0);
            seen |= self.below(end) <= 1.0;
            self.wait(0.5);
        }
        panic!("it never answers");
    }
}

#[test]
fn enter_reads_on_until_all_of_it_was_in_sight() {
    // Every line differs, so the difference is as long as both of them.
    let lines = |end: &str| {
        let line = |n| format!("Reference {n} of {end}\n");
        (0..36).map(line).collect::<String>() + &format!("Total {end}")
    };
    let mut d = Desk::new("i2");
    d.sync(|d| rewrites(d, 0, &lines("1000"), &lines("1999")));
    d.wait(1.0);
    assert!(d.below("Total 1999") > 0.0);
    // Neither a number nor an answer by any other way gets ahead of it.
    d.keys("1");
    d.ignored(REST);
    assert!(d.enters("Total 1999") > 0);
    assert_eq!(d.answered("i2")["decision"], "approve");

    // In full it is another version, of which only the part in sight has been seen.
    let old = "Keep the current process.\n".repeat(60);
    let new = format!("{old}Last line: replace the old contract.");
    let mut d = Desk::new("i2");
    d.sync(|d| rewrites(d, 0, "Initial text", &new));
    d.wait(1.0);
    d.keys("3");
    assert!(d.full("i2"));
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
    assert!(d.below("Total 1999") <= 0.0 && d.ui.state.unread());
    let end = d.places();
    d.keys("1");
    d.ignored(REST);
    d.wait(0.0);
    assert_ne!(d.places(), end, "it did not go back to what was left out");

    // Turning it down needs no reading.
    let mut d = Desk::new("i2");
    d.sync(|d| rewrites(d, 0, &lines("1000"), &lines("1999")));
    d.wait(1.0);
    assert!(d.ui.state.unread());
    d.keys("2");
    assert_eq!(d.answered("i2")["decision"], "reject");

    // Neither does putting a question away, or saying no to a handoff or to keys.
    let long = "The contacts came from three exports. ".repeat(200);
    for (first, yes, no, op) in [
        ("i1", "2", "3", "request.answer"),
        ("i2", "1", "e", "request.stop"),
        ("i3", "", "2", "key.grant"),
    ] {
        let mut d = Desk::new(first);
        d.sync(|d| {
            d.inbox[0].cx = long.clone();
            if first == "i1" {
                d.inbox[0].key = "STRIPE_KEY".into();
            }
        });
        d.wait(1.0);
        assert!(d.ui.state.unread(), "{first}");
        if !yes.is_empty() {
            d.keys(yes);
            d.ignored(REST);
        }
        if first != "i2" {
            // This only opens the page where the keys are released, and that has a rule of its own.
            d.keys("1");
            assert_eq!(d.toast(), "Release it in your browser", "{first}");
            assert_eq!(d.sent(), []);
        }
        d.keys(no);
        let sent = d.sent();
        assert_eq!(sent.len(), 1, "{first}, said “{}”", d.toast());
        assert_eq!((sent[0].0.as_str(), &sent[0].1["id"]), (op, &json!(first)));
    }
}

/// The old lines would fit the new window, and the new lines do not. No layout ever had both.
#[test]
fn a_window_that_gets_narrower_and_higher_at_once_shows_only_what_it_shows() {
    // In a low window the text scrolls above the answers, in a high one with them.
    for (from, to, before, lines) in [
        ((1440.0, 600.0), (1020.0, 900.0), 1, 17),
        ((1440.0, 500.0), (1020.0, 789.0), 1, 14),
        ((1440.0, 800.0), (1020.0, 1100.0), 15, 17),
    ] {
        let text = format!("{}\n", "W".repeat(30)).repeat(lines);
        let text = format!("{text}Total 1999");
        narrower_and_higher(from, to, &"Short\n".repeat(before), &text);
    }
}
fn narrower_and_higher(from: (f32, f32), to: (f32, f32), before: &str, text: &str) {
    let resized = || {
        let mut d = Desk::new("i2");
        d.ui.set_viewport(from, 1.0);
        d.sync(|d| rewrites(d, 0, before, text));
        d.wait(1.0);
        assert!(d.below("1999") > 0.0 && d.ui.state.unread());
        let old = d.below("1999");
        d.ui.set_viewport(to, 1.0);
        d.next(0.0);
        d.wait(1.0);
        assert!(
            old < to.1 - from.1,
            "{to:?} {old}: the old lines fit the new height"
        );
        assert!(d.below("1999") > 0.0 && d.ui.state.unread());
        d
    };
    let mut d = resized();
    d.keys("1");
    d.ignored(REST);
    assert_eq!(d.sent(), []);
    let mut d = resized();
    assert!(d.enters("1999") > 0);
    assert_eq!(d.answered("i2")["decision"], "approve");

    // What was read to its end before stays read.
    let mut d = Desk::new("i2");
    d.ui.set_viewport(from, 1.0);
    d.sync(|d| rewrites(d, 0, before, text));
    d.wait(1.0);
    while d.ui.state.unread() {
        d.enter();
        d.wait(0.5);
    }
    d.ui.set_viewport(to, 1.0);
    d.next(0.0);
    d.wait(1.0);
    assert!(!d.ui.state.unread());
    d.keys("1");
    assert_eq!(d.answered("i2")["decision"], "approve");
}

impl Desk {
    pub(super) fn rect(&self, key: &str) -> Option<[f32; 4]> {
        let all = self.ui.elements();
        let e = all.iter().find(|e| e.key.as_deref() == Some(key));
        e.map(|e| e.rect)
    }
    /// Where the question, its answers and the way on stand.
    fn places(&self) -> Vec<(String, [f32; 4])> {
        let all = self.ui.elements();
        let on = |k: &str| {
            let parts = ["card-", "question-", "text-", "option-"];
            parts.iter().any(|p| k.starts_with(p)) || ["decision", "reply", "read-on"].contains(&k)
        };
        let found = all.iter().filter(|e| !e.exiting);
        let found = found.filter_map(|e| Some((e.key.clone()?, e.rect)));
        found.filter(|(k, _)| on(k)).collect()
    }
    /// Presses all over the message, except on its own button, and turns the wheel there.
    fn poke(&mut self, what: &str) {
        let (at, said) = (self.rect("toast").unwrap(), self.toast().to_owned());
        let all = self.ui.elements();
        let own = all.iter().filter(|e| e.role == "button");
        let own: Vec<_> = own.filter(|e| e.path.contains("toast")).collect();
        let (item, before) = (self.ui.state.item.clone(), self.places());
        for n in 1..20 {
            for up in [0.2, 0.5, 0.8] {
                let (x, y) = (at[0] + at[2] * n as f32 / 20.0, at[1] + at[3] * up);
                let hit = |[l, t, w, h]: [f32; 4]| x >= l && x <= l + w && y >= t && y <= t + h;
                if own.iter().any(|e| hit(e.rect)) {
                    continue;
                }
                self.click_at(x, y);
                self.ui.wheel(x, y, 60.0);
                self.next(1.0 / 60.0);
                let s = &self.ui.state;
                assert!(s.ov.is_none() && s.item == item, "{what} at {x}, {y}");
                assert_eq!(self.sent(), [], "{what} at {x}, {y}");
                assert_eq!(self.toast(), said, "{what} at {x}, {y}");
            }
        }
        assert_eq!(self.places(), before, "{what}");
    }
}
/// What was said about one question never lies on the next one, wherever a press on it lands. Nothing
/// moves when it comes or goes, and nobody waits for it.
#[test]
fn a_message_has_a_place_of_its_own() {
    // Everything on the card is inside its pane.
    let apart = |d: &Desk, what: &str| {
        let [x, y, w, h] = d.rect("toast").unwrap();
        let around = |k: &str| k.starts_with("card-") || k == "read-on";
        for (key, [l, t, r, b]) in d.places().into_iter().filter(|(k, _)| around(k)) {
            let beside = x >= l + r || l >= x + w || y >= t + b || t >= y + h;
            assert!(beside, "{what}: {key} at {:?}", [l, t, r, b]);
        }
    };
    for (w, h) in [(1440.0, 900.0), (1280.0, 640.0), (960.0, 600.0)] {
        for long in [false, true] {
            let what = format!("{w}x{h}, long {long}");
            let desk = |first| {
                let mut d = Desk::new(first);
                d.ui.set_viewport((w, h), 1.0);
                if long {
                    let cx = "The contacts came from three exports. ".repeat(120);
                    d.sync(|d| {
                        let a = d.inbox.iter_mut().find(|a| a.id == "i2");
                        a.unwrap().cx = cx;
                    });
                }
                d.wait(0.5);
                d.wait(0.5);
                d
            };
            // How the second card stands without any message.
            let still = desk("i2").places();

            let mut d = desk("i1");
            d.keys("1");
            d.answered("i1");
            d.wait(0.5);
            assert!(!d.toast().is_empty(), "{what}");
            assert_eq!(d.ui.state.item.as_deref(), Some("i2"));
            assert_eq!(d.places(), still, "{what}: the message moved the card");
            apart(&d, &what);
            d.poke(&what);

            // The number counts for what is in sight. The rest is still to be read. That is said in the
            // same place, and the card goes there.
            assert_eq!(d.ui.state.unread(), long, "{what}");
            if long {
                d.keys("1");
                d.ignored(REST);
                d.next(0.0);
                d.next(0.5);
                let rest = d.places();
                assert_ne!(rest, still, "{what}: it did not go to the rest");
                apart(&d, &what);
                d.poke(&what);
                // The way on works beside it.
                d.click("read-on");
                d.wait(0.0);
                assert_ne!(d.places(), rest, "{what}: it did not read on");
                assert_eq!(d.sent(), []);
            } else {
                assert!(d.rect("toast").is_some(), "{what}");
                d.enter();
                d.answered("i2");
            }

            // It goes by itself, and that moves nothing either.
            let mut d = desk("i1");
            d.keys("1");
            d.answered("i1");
            d.wait(0.5);
            d.wait(8.0);
            d.sync(|_| {});
            d.wait(0.5);
            assert_eq!(d.rect("toast"), None, "{what}");
            assert_eq!(d.places(), still, "{what}: the card moved back");
        }
    }
}

/// A notice asks nothing. Enter only reads on, no key answers it, and putting it away needs no reading.
#[test]
fn a_notice_has_nothing_to_agree_to() {
    let mut d = Desk::new("i2");
    d.sync(|d| {
        let a = &mut d.inbox[0];
        (a.kind, a.cx) = (AskKind::Notice, "It waits in its own window. ".repeat(200));
        a.opts.clear();
    });
    d.wait(1.0);
    assert!(d.ui.state.unread() && d.rect("option-0").is_none() && d.rect("reply").is_none());
    d.keys("1r");
    let before = d.places();
    d.enter();
    d.wait(0.5);
    assert_ne!(d.places(), before, "it did not read on");
    assert_eq!(d.sent(), []);
    d.scroll(0.0);
    d.wait(0.5);
    d.keys("e");
    let sent = d.sent();
    assert_eq!(sent.len(), 1, "said “{}”", d.toast());
    assert_eq!(
        (sent[0].0.as_str(), &sent[0].1["reason"]),
        ("request.stop", &json!("Seen"))
    );
}

/// An agent that has gone on does not hear an answer. Whoever answers has read that.
#[test]
fn an_agent_that_went_on_is_another_question() {
    let mut d = Desk::new("i2");
    d.sync(|d| d.inbox[0].cx = "The agent already went on with “Merge” at 09:12.".into());
    d.enter();
    d.ignored(CHANGED);
    d.wait(0.5);
    d.enter();
    d.answered("i2");
}

#[test]
fn a_card_in_sight_takes_one_enter() {
    let mut d = Desk::new("i2");
    d.sync(|d| suggests(d, 0, "title", "One"));
    d.wait(0.5);
    assert!(!d.ui.state.unread());
    d.enter();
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
    assert_eq!(d.sent(), []);
    d.keys("1");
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
    let full = |d: &Desk| d.full("i2");
    d.enter();
    assert!(full(&d) && d.sent().is_empty());
    d.enter();
    assert_eq!(d.sent(), []);
    d.keys("1");
    d.ignored(CHANGED);
    d.wait(0.5);
    // News about something else leave it as it is, and cost no wait.
    d.sync(|d| Arc::make_mut(&mut d.issues[0]).title = "Something else".into());
    assert!(full(&d));
    // The same key that opened it goes on reading and never approves.
    d.enter();
    assert_eq!(d.sent(), []);
    d.keys("1");
    assert_eq!(d.answered("i2")["decision"], "approve");
}

/// A long page that changes shows what comes and what goes. The whole of it is one key away, and the
/// same key leads back.
#[test]
fn a_long_change_shows_only_what_differs() {
    let old: Vec<String> = (0..300).map(|n| format!("Paragraph {n} stays.")).collect();
    let mut new = old.clone();
    new[150] = "Paragraph 150 is new.".into();
    let mut d = Desk::new("i2");
    d.sync(|d| rewrites(d, 0, &old.join("\n"), &new.join("\n")));
    d.wait(1.0);
    let shows = |d: &Desk, text: &str| {
        let all = d.ui.elements();
        all.iter()
            .any(|e| e.text.as_ref().is_some_and(|t| t.contains(text)))
    };
    for text in [
        "Paragraph 150 stays.",
        "Paragraph 150 is new.",
        "149 lines stay as they are",
    ] {
        assert!(shows(&d, text), "{text}");
    }
    assert!(!shows(&d, "Paragraph 7 stays."));
    assert!(!d.ui.state.unread(), "a small change fits the window");
    d.keys("3");
    d.wait(1.0);
    assert_eq!(d.sent(), []);
    assert!(shows(&d, "Paragraph 7 stays.") && d.ui.state.unread());
    d.keys("3");
    d.wait(1.0);
    assert!(!shows(&d, "Paragraph 7 stays.") && !d.ui.state.unread());
    // Read at a glance, so Enter approves as on every short card.
    d.enter();
    assert_eq!(d.answered("i2")["decision"], "approve");
}

/// Whoever pages fast, or presses End, is never told that a press did not count.
#[test]
fn whoever_presses_end_is_led_to_the_rest_or_can_answer() {
    let text = |end: &str| {
        let line = |n| format!("Reference {n} of {end}\n");
        (0..60).map(line).collect::<String>()
    };
    let desk = || {
        let mut d = Desk::new("i2");
        d.sync(|d| rewrites(d, 0, &text("1000"), &text("1999")));
        d.wait(0.0);
        d.wait(0.5);
        d
    };
    let frames = |d: &mut Desk| {
        for _ in 0..4 {
            d.next(1.0 / 60.0);
        }
    };
    // Page by page as fast as it draws, then the answer at once.
    let mut d = desk();
    for _ in 0..20 {
        d.key(Key::PageDown);
        frames(&mut d);
    }
    assert!(!d.ui.state.unread());
    d.keys("1");
    assert_eq!(
        d.answered("i2")["decision"],
        "approve",
        "said “{}”",
        d.toast()
    );

    // End leaves the middle out. The answer leads there instead, and from there on Enter reads.
    let mut d = desk();
    d.key(Key::End);
    frames(&mut d);
    d.keys("1");
    assert_eq!(d.sent(), []);
    assert!(!d.toast().contains("Not counted"), "said “{}”", d.toast());
    d.wait(0.5);
    while d.ui.state.unread() {
        d.enter();
        assert_eq!(d.sent(), []);
        d.wait(0.5);
    }
    d.enter();
    assert_eq!(d.sent(), []);
    d.keys("1");
    assert_eq!(d.answered("i2")["decision"], "approve");

    // Turning it down needs none of it.
    let mut d = desk();
    d.key(Key::End);
    frames(&mut d);
    d.keys("2");
    assert_eq!(
        d.answered("i2")["decision"],
        "reject",
        "said “{}”",
        d.toast()
    );
}

/// A mention tells and asks for nothing. Enter goes where the comment stands, E puts it away.
#[test]
fn a_mention_is_read_and_put_away() {
    let mention = |d: &mut Db| {
        let a = &mut d.inbox[0];
        (a.kind, a.q) = (AskKind::Mention, "@Mara can you look at this?".into());
        (a.cx, a.issue) = (String::new(), "Z-42".into());
        a.opts.clear();
        d.derive();
    };
    let mut d = Desk::new("i2");
    d.sync(mention);
    d.wait(1.0);
    assert_ne!(
        d.ui.state.db.issue("Z-42").unwrap().st,
        crate::model::St::Needs
    );
    d.keys("1r");
    assert_eq!(d.sent(), []);
    d.enter();
    assert_eq!(d.ui.state.open.as_deref(), Some("Z-42"));
    assert_eq!(d.sent(), []);

    let mut d = Desk::new("i2");
    d.sync(mention);
    d.wait(1.0);
    d.keys("e");
    let sent = d.sent();
    assert_eq!(sent.len(), 1, "said “{}”", d.toast());
    assert_eq!(
        (sent[0].0.as_str(), &sent[0].1["reason"]),
        ("request.stop", &json!("Seen"))
    );
}

#[test]
fn what_cannot_be_read_cannot_be_answered() {
    const CUT: &str = "Not counted. This window is too small to show all of the question.";
    let small = (200.0, 600.0);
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
            let all = s.offered(s.ask("i2").unwrap()).into_iter();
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
        let (id, last) = ("i2", left.len() - 1);
        let page = d.ui.state.page_of(id, last);
        let path = if suggestion { "x" } else { "i2" };
        assert_eq!(page.unwrap(), format!("https://zack.test/approve/{path}"));
        d.keys(if suggestion { "2" } else { "1" });
        assert!(d.sent().is_empty());
        assert!(d.ui.state.ask(id).is_some());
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
        // A question that comes up in such a window can still be put away, and nothing else.
        d.ui.set_viewport(small, 1.0);
        d.wait(0.5);
        d.wait(0.5);
        let next = d.ui.state.item.clone().unwrap();
        d.enter();
        assert_eq!(d.sent(), []);
        d.keys("e");
        let said = d.toast().to_owned();
        assert!(d.ui.state.ask(&next).is_none(), "said “{said}”");
    }
}

#[test]
fn a_reply_broken_off_by_a_suggestion_is_told_on_its_card() {
    let mut d = Desk::new("i2");
    d.keys("ryes");
    d.sync(|d| {
        d.inbox.remove(0);
        // A question that somebody waits for would come up before it.
        d.inbox.truncate(1);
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
        d.ui.state.live.as_mut().unwrap().frame.put(&current);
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
        // The dialog only names the question. Whoever agrees reads all of it on the card again.
        let agrees =
            action.starts_with("Approve") || action.starts_with("Release") || action == LATE;
        let shows = |labels: &[String], what: &str| labels.iter().any(|label| label == what);
        assert_eq!(shows(&labels, "Read it again"), agrees, "{action}");
        assert_eq!(shows(&labels, "Retry"), !agrees, "{action}");
        // Put away in the meantime, so there is no card to read again before that.
        if agrees && kind == "request" {
            let until = Utc::now() + Duration::hours(1);
            let mut away = current.clone();
            away.data["snoozed_until"] = json!(until.to_rfc3339());
            let put = |d: &mut Desk, row: &Row| {
                d.ui.update(|s, _| s.live.as_mut().unwrap().frame.put(row));
                d.wait(0.5);
            };
            put(&mut d, &away);
            let labels = words(&mut d.ui);
            let says = |x: &str| labels.iter().any(|label| label.contains(x));
            assert!(says("Snoozed until "), "{action}: {labels:?}");
            assert!(!says("Read it again") && !says("Check it and decide again"));
            assert!(shows(&labels, "Close") && d.ui.find("retry-decision").is_none());
            assert_eq!(shows(&labels, "Copy draft"), action == LATE);
            put(&mut d, &current);
            assert!(shows(&words(&mut d.ui), "Read it again"), "{action}");
        }
        if kind == "proposal" {
            // Changing the target prevents approval of frozen changes, but
            // the reviewer can still reject the proposal.
            current.data["op"] = json!("issue.update");
            current.data["input"] = json!({"id":I1,"expected":"1","patch":{"title":"Make tea"}});
            d.ui.update(|s, _| {
                let frame = &mut s.live.as_mut().unwrap().frame;
                frame.confirmed = true;
                frame.put(&row("issue", I1, "2", json!({})));
                frame.put(&current);
            });
            d.wait(0.5);
            let labels = words(&mut d.ui);
            assert_eq!(
                labels.iter().any(|label| label == "Retry"),
                matches!(&d.ui.state.ov,Some(Overlay::Conflict(p)) if p.input["decision"]=="reject")
            );
            assert!(!shows(&labels, "Read it again"), "{action}");
        }
        current.data["rev"] = json!("3");
        current.data["state"] = json!("rejected");
        d.ui.update(|s, _| {
            s.live.as_mut().unwrap().frame.put(&current);
        });
        d.wait(0.5);
        let labels = words(&mut d.ui);
        assert!(labels.iter().any(|label| label == "Rejected"), "{labels:?}");
        assert!(!shows(&labels, "Retry") && !shows(&labels, "Read it again"));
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

/// Nothing says that a decision is made once the server has refused it.
#[test]
fn a_refused_decision_is_not_said_to_be_made() {
    // What is pressed, on which card, and what the message says until the refusal comes.
    let cases = [
        ("1", true, "Approved"),
        ("2", true, "Rejected"),
        ("1", false, ""),
        ("2", false, ""),
        ("h", false, "Snoozed"),
    ];
    for stale in [true, false] {
        for (press, proposal, says) in cases {
            let what = format!("{press} {proposal} {stale}");
            let mut d = Desk::new("i2");
            if proposal {
                d.sync(|d| suggests(d, 0, "title", "One"));
                d.wait(0.5);
            }
            if press == "h" {
                let hour = Act::Snooze("i2".into(), crate::state::Snooze::Hour);
                d.ui.update(|s, tx| s.run(hour, tx));
            } else {
                d.keys(press);
            }
            let write = std::iter::from_fn(|| d.cmds.try_recv().ok()).find_map(|c| match c {
                Cmd::Write(p, ..) => Some(p),
                _ => None,
            });
            let write = write.expect(&what);
            let said = d.toast().to_owned();
            assert!(!said.is_empty() && said.starts_with(says), "{what}: {said}");
            let handled = |d: &Desk| d.ui.state.db.quiet.iter().any(|q| q.id == "d-i2");
            assert_eq!(handled(&d), press != "h", "{what}");
            // It did not count, and by now somebody else has settled it or put it away.
            d.db.inbox.remove(0);
            d.tell(News::Rejected {
                write,
                before: None,
                text: "The server said no.".into(),
                stale,
                restored: false,
            });
            d.sync(|_| {});
            assert_ne!(d.toast(), said, "{what}");
            assert!(!handled(&d), "{what}");
        }
    }
    // A refusal takes back what was said about that decision, not about the next one.
    let mut d = Desk::new("i1");
    d.keys("1");
    let first = std::iter::from_fn(|| d.cmds.try_recv().ok()).find_map(|c| match c {
        Cmd::Write(p, ..) => Some(p),
        _ => None,
    });
    d.wait(0.5);
    d.sync(|d| suggests(d, 1, "title", "One"));
    d.wait(0.5);
    d.enter();
    d.tell(News::Rejected {
        write: first.unwrap(),
        before: None,
        text: CHANGED_DECISION.into(),
        stale: true,
        restored: false,
    });
    d.ui.update(|s, tx| {
        s.poll(tx.clock(), tx);
    });
    assert_eq!(d.toast(), "Approved");
}

/// The server takes no answer and no other decision back. So none of them offers it, Z does not ask for
/// it, and what was done before stays as well until Z is meant for it.
#[test]
fn what_is_final_offers_no_undo() {
    use crate::state::{Snooze, ToastAct};
    type Make = fn(&mut Db);
    let keep: Make = |_| {};
    let proposal: Make = |d| suggests(d, 0, "title", "One");
    let notice: Make = |d| d.inbox[0].kind = AskKind::Notice;
    let answer = |id: &str, n| Act::Choose(id.into(), n);
    let cases: [(&str, &str, Make, Act); 12] = [
        ("an answer", "i2", keep, answer("i2", 0)),
        ("the other answer", "i2", keep, answer("i2", 1)),
        ("a list", "i4", keep, answer("i4", 0)),
        ("a release", "i1", keep, answer("i1", 0)),
        ("no release", "i1", keep, answer("i1", 1)),
        ("no keys", "i3", keep, answer("i3", 1)),
        ("an approval", "i2", proposal, answer("i2", 0)),
        ("a rejection", "i2", proposal, answer("i2", 1)),
        ("later", "i2", keep, Act::Snooze("i2".into(), Snooze::Hour)),
        ("closed", "i2", keep, Act::Dismiss("i2".into())),
        ("a notice", "i2", notice, Act::Dismiss("i2".into())),
        ("a question", "i2", keep, Act::Ask("Z-42".into())),
    ];
    for (what, first, make, act) in cases {
        let mut d = Desk::new(first);
        d.sync(make);
        d.wait(0.5);
        // Something with an undo of its own came before.
        let wrote = |d: &mut Desk| {
            let all = std::iter::from_fn(|| d.cmds.try_recv().ok());
            let all = all.filter_map(|c| match c {
                Cmd::Write(p, ..) => Some(p.key),
                Cmd::Undo(keys) => Some(format!("undo {}", keys.join(" "))),
                _ => None,
            });
            all.collect::<Vec<_>>()
        };
        let issue = d.ui.state.db.issues[0].id.clone();
        Arc::make_mut(&mut d.ui.state.db.issues[0]).remote = Some(Remote {
            id: I1.into(),
            rev: "1".into(),
        });
        d.ui.update(|s, tx| {
            s.question = rune::TextEdit::new("Which one?");
            s.run(Act::Priority(vec![issue], 1), tx);
        });
        assert_eq!(d.ui.state.toast.as_ref().unwrap().act, ToastAct::Undo);
        let before = wrote(&mut d);
        assert_eq!(before.len(), 1, "{what}");
        d.ui.update(|s, tx| s.run(act, tx));
        assert_eq!(wrote(&mut d).len(), 1, "{what}: “{}”", d.toast());
        assert_eq!(
            d.ui.state.toast.as_ref().unwrap().act,
            ToastAct::None,
            "{what}"
        );
        d.wait(0.5);
        assert!(!words(&mut d.ui).iter().any(|w| w == "Undo"), "{what}");
        d.keys("z");
        assert_eq!(wrote(&mut d), [""; 0], "{what}: Z tried");
        assert!(d.toast().contains("final"), "{what}: “{}”", d.toast());
        // The next one is meant for what came before, and takes back only that.
        d.keys("z");
        assert_eq!(wrote(&mut d), [format!("undo {}", before[0])], "{what}");
    }
    // An undo that the server refuses for another reason is refused the second time as well.
    let mut d = Desk::new("i2");
    d.tell(News::Rejected {
        write: Pending {
            op: "event.undo".into(),
            key: "undo".into(),
            input: json!({"event_id": I9}),
            base_rev: "0".into(),
        },
        before: None,
        text: "Somebody was already told.".into(),
        stale: false,
        restored: false,
    });
    d.ui.update(|s, tx| {
        s.poll(tx.clock(), tx);
    });
    let said = d.ui.state.toast.as_ref().unwrap();
    assert_eq!(
        (&*said.text, &said.act),
        ("Somebody was already told.", &ToastAct::None)
    );
}

/// One table of characters, the same for the pages and the app: on every card that is answered here,
/// in every place, a sign that nobody sees is spelled out, and one that deceives is not agreed to.
#[test]
fn nobody_agrees_here_to_what_cannot_be_seen() {
    type Set = fn(&mut Db, String);
    let table: Value =
        serde_json::from_str(include_str!("../../../../zack-proto/tests/signs.json")).unwrap();
    let cases: [(&str, &str, Set); 12] = [
        ("a question", "i2", |d, x| d.inbox[0].q = x),
        ("its context", "i2", |d, x| d.inbox[0].cx = x),
        ("an answer", "i2", |d, x| d.inbox[0].opts[1].label = x),
        ("a note", "i2", |d, x| d.inbox[0].opts[0].note = x),
        ("a handoff", "i1", |d, x| d.inbox[0].q = x),
        ("its context", "i1", |d, x| d.inbox[0].cx = x),
        ("a key card", "i3", |d, x| d.inbox[0].q = x),
        ("a key", "i3", |d, x| d.inbox[0].keys[0].name = x),
        ("a right", "i3", |d, x| d.inbox[0].keys[0].right = x),
        ("a list", "i4", |d, x| d.inbox[0].q = x),
        ("a box", "i4", |d, x| d.inbox[0].opts[1].label = x),
        ("done", "i1", |d, x| {
            let id = d.inbox[0].issue.clone();
            let issue = d.issue_mut(&id).unwrap();
            issue.stand.get_or_insert_default().done = x;
        }),
    ];
    for (what, first, set) in cases {
        let mut d = Desk::new(first);
        for (sort, never) in [("plain", false), ("marked", false), ("deceiving", true)] {
            for text in table[sort].as_array().unwrap() {
                let text = text.as_str().unwrap();
                let what = format!("{what} {first}: {text:?}");
                d.sync(|d| set(d, text.into()));
                let s = &d.ui.state;
                let a = &s.db.inbox[0];
                assert_eq!(s.hides(a), never, "{what}");
                assert_eq!(
                    s.offered(a) == [crate::model::Opt::browser()],
                    never,
                    "{what}"
                );
            }
        }
        // As a person sees it, and as they press it.
        d.sync(|d| set(d, "Deploy\u{202e}no?".into()));
        d.wait(0.5);
        let all = words(&mut d.ui);
        let has = |x: &str| all.iter().any(|w| w.contains(x));
        assert!(
            has("Deploy\\u{202e}no?") || ["an answer", "a note", "a box"].contains(&what),
            "{what} {first}: {all:?}"
        );
        assert!(has(zack_proto::card::HIDDEN), "{what}: {all:?}");
        assert!(
            !all.iter().any(|w| w.contains('\u{202e}')),
            "{what}: {all:?}"
        );
        d.keys("1");
        d.keys("2");
        d.enter();
        d.keys("rGo");
        d.enter();
        d.ignored(zack_proto::card::HIDDEN);
    }
    // What was only marked was seen, so it is answered like every other question.
    let mut d = Desk::new("i2");
    d.sync(|d| d.inbox[0].opts[0].label = "Go ➡\u{fe0e}".into());
    d.wait(0.5);
    let all = words(&mut d.ui);
    assert!(all.iter().any(|w| w == "Go ➡\\u{fe0e}"), "{all:?}");
    d.keys("1");
    assert_eq!(d.answered("i2")["reply"]["text"], "Go ➡\u{fe0e}");
}

#[test]
fn an_agreement_that_did_not_count_starts_again_at_the_card() {
    type Case = (&'static str, Value, &'static str);
    let cases: [Case; 3] = [
        ("proposal.resolve", json!({"decision":"approve"}), ""),
        ("request.answer", json!({"reply":{"type":"approve"}}), ""),
        (
            "request.answer",
            json!({"reply":{"type":"answer","text":"Behind the box"}}),
            "Behind the box",
        ),
    ];
    let wrote = |d: &mut Desk| {
        std::iter::from_fn(|| d.cmds.try_recv().ok())
            .any(|c| matches!(c, Cmd::Retry(..) | Cmd::Write(..)))
    };
    for (op, mut input, words) in cases {
        // Somebody is elsewhere by the time the refusal comes.
        let mut d = Desk::new("i2");
        if op == "proposal.resolve" {
            d.sync(|d| suggests(d, 0, "title", "One"));
        }
        d.ui.update(|s, tx| s.run(Act::Go(crate::state::Screen::Issues), tx));
        d.wait(0.5);
        input["id"] = json!("i2");
        let write = Pending {
            op: op.into(),
            key: "decision".into(),
            input,
            base_rev: "1".into(),
        };
        let refused = News::Rejected {
            write,
            before: None,
            text: CHANGED_DECISION.into(),
            stale: true,
            restored: false,
        };
        // The question says something else now.
        d.db.inbox[0].remote.as_mut().unwrap().rev = "2".into();
        d.sync(|_| {});
        d.tell(refused);
        d.ui.update(|s, tx| {
            s.poll(tx.clock(), tx);
        });
        d.wait(0.5);
        assert!(!wrote(&mut d));
        d.click("retry-decision");
        assert!(d.ui.state.ov.is_none(), "{op}");
        assert_eq!(d.ui.state.screen, crate::state::Screen::Inbox);
        assert_eq!(d.ui.state.item.as_deref(), Some("i2"));
        assert_eq!(d.ui.state.reply.get("i2").map_or("", |e| &e.text), words);
        // Not even a second press answers what has only just come into sight.
        d.enter();
        assert!(!wrote(&mut d), "{op}: {}", d.toast());
        d.wait(0.5);
        if words.is_empty() {
            d.enter();
            assert_eq!(d.answered("i2")["expected"], "2", "{op}");
        } else {
            // The own words are still there, and so is the dialog.
            d.ui.update(|s, tx| s.run(Act::Undo { sure: true }, tx));
            assert!(matches!(d.ui.state.ov, Some(Overlay::Conflict(_))));
        }
    }
}

#[test]
fn signing_in_again_restores_the_tree_and_keeps_saving_changes() {
    let file = std::env::temp_dir().join(format!("zack-tree-{}", uuid::Uuid::new_v4()));
    let mut d = Desk::with_tree("i2", Some(file.clone()));
    d.ui.state.tree.switch();
    d.ui.state.tree.set("import", true);
    d.tell(News::Locked("Signed out".into()));
    d.poll(Ok(()));
    assert!(d.ui.state.locked.is_some());
    d.sync(|_| {});
    assert!(d.ui.state.locked.is_none());
    assert!(d.ui.state.tree.fold_others);
    let page = d.db.page("import").unwrap();
    assert!(d.ui.state.tree.expanded(page));
    d.ui.state.tree.set("import", false);
    let restarted = Desk::with_tree("i2", Some(file.clone()));
    assert!(restarted.ui.state.tree.fold_others);
    assert!(!restarted.ui.state.tree.expanded(page));
    std::fs::remove_file(file).unwrap();
}
