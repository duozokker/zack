//! What the person has in front of them. A decision counts only for exactly that, and only once it has
//! been visible for a moment. [`State::run`] asks here before every act, whichever way it came.
use super::*;
use rune::El;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

/// The moment. The second half of a double click and a key typed ahead were meant for whatever was
/// there before.
const SETTLE: f64 = 0.4;

const NEW: &str = "Not counted. This question has only just appeared.";
const CHANGED: &str = "Not counted. This question has just changed.";
const GONE: &str = "Not counted. This question is no longer open.";
const COVERED: &str = "Not counted. Something covers the question.";
const UNREAD: &str = "Not counted. The question is out of sight. Scroll up to read it.";
const BROKEN: &str = "Not counted. Your reply was interrupted. Press Esc to go on.";
const DRAFT: &str = "This question has changed. Read it, then press Enter to send.";

/// One version of one question.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    id: String,
    print: u64,
}
impl Card {
    /// `revision` is everything on the card that a decision rests on. If any of it changes, it is
    /// another card.
    pub fn new(id: &str, revision: impl Hash) -> Self {
        let mut h = DefaultHasher::new();
        revision.hash(&mut h);
        Self {
            id: id.into(),
            print: h.finish(),
        }
    }
}
/// The card that nothing covers now.
struct Seen {
    card: Card,
    /// It took the place of an older version of itself.
    changed: bool,
    /// The person walked here.
    chosen: bool,
    /// It takes answers from this time on. No key moves it.
    from: f64,
}
/// A reply that news broke off.
pub struct Broken {
    id: String,
    /// Empty if nothing was written, or if the workspace that it belonged to was closed.
    pub text: String,
}
pub(super) struct Sight {
    /// Names the marker of this state, so a state that replaces another one starts unseen.
    nr: u64,
    seen: Option<Seen>,
    last: Option<Card>,
    /// The version of each question whose words were in sight, and from when on that counts. Whoever
    /// has read them may scroll on to the answers.
    read: HashMap<String, (Card, f64)>,
    /// The window itself is hidden, minimised or covered.
    hidden: bool,
    /// News took the reply away from under the cursor. The keyboard stays with it until the person
    /// says otherwise, however long that takes.
    broken: Option<Broken>,
    /// Whoever walks to a question has chosen it and need not wait.
    walked: Option<Card>,
    /// What the snooze menu was opened for.
    menu: Option<Card>,
    /// The version each reply was written for, and from when on it may be sent.
    drafts: HashMap<String, (Card, f64)>,
}
fn fresh() -> u64 {
    static NR: AtomicU64 = AtomicU64::new(0);
    NR.fetch_add(1, Ordering::Relaxed)
}
impl Default for Sight {
    fn default() -> Self {
        Self {
            nr: fresh(),
            seen: None,
            last: None,
            read: HashMap::new(),
            hidden: false,
            broken: None,
            walked: None,
            menu: None,
            drafts: HashMap::new(),
        }
    }
}

/// Everything on the card that a decision rests on. Left out are the age, which ticks, the revision,
/// which nobody sees, and the person's own ticks. For a suggestion the revision counts: approving one
/// applies exactly that version.
fn card(db: &Db, a: &Ask) -> Card {
    let Ask {
        id,
        issue,
        kind,
        from,
        to,
        at: _,
        q,
        cx,
        key,
        collection,
        opts,
        keys,
        facts,
        minutes,
        remote,
        suggested,
        target,
    } = a;
    let mut h = DefaultHasher::new();
    (
        issue,
        *kind as u8,
        from,
        to,
        q,
        cx,
        key,
        collection,
        facts,
        minutes,
    )
        .hash(&mut h);
    target.as_ref().map(Value::to_string).hash(&mut h);
    for o in opts {
        (&o.label, &o.note).hash(&mut h);
    }
    for k in keys {
        (&k.name, &k.right).hash(&mut h);
    }
    if let Some(s) = suggested {
        // Its debug text names every line and what the card left unsaid.
        let rev = remote.as_ref().map(|r| &r.rev);
        (rev, s.full, format!("{:?}", s.card)).hash(&mut h);
    }
    db.name(from).hash(&mut h);
    // Where the key goes and what it may do there.
    for who in [from, to] {
        db.agent(who).map(|a| &a.machine).hash(&mut h);
    }
    let vault = db.vault.iter().filter(|c| c.name == *collection);
    let scope = vault.flat_map(|c| &c.keys).find(|k| k.0 == *key);
    scope.hash(&mut h);
    if matches!(kind, AskKind::Handoff | AskKind::Review) {
        let stand = db.issue(issue).and_then(|i| i.stand.as_ref());
        stand.map(|s| (&s.done, &s.next)).hash(&mut h);
    }
    Card::new(id, h.finish())
}
/// News about something else keeps what the person has ticked. A new version starts afresh.
pub(super) fn keep_ticks(old: &Db, new: &mut Db) {
    for n in 0..new.inbox.len() {
        let now = &new.inbox[n];
        let before = old.inbox.iter().find(|a| a.id == now.id);
        let Some(before) = before.filter(|a| a.kind == AskKind::Multi) else {
            continue;
        };
        if card(old, before) == card(new, now) {
            for (o, was) in new.inbox[n].opts.iter_mut().zip(&before.opts) {
                o.on = was.on;
            }
        }
    }
}

impl State {
    pub fn card(&self, a: &Ask) -> Card {
        card(&self.db, a)
    }
    /// The card that stands in the Inbox under this id, as it is now. A new kind of card is named here.
    fn card_of(&self, id: &str) -> Option<Card> {
        self.ask(id).map(|a| self.card(a))
    }
    /// Something lies on the card, or it is not there at all.
    fn covered(&self) -> bool {
        self.screen != Screen::Inbox
            || self.locked.is_some()
            || self.welcome.is_some()
            || self.ov.is_some()
            || self.team
            || self.open.is_some()
    }
    /// Watches the words of a question. They mount and unmount in the very frame that draws the card
    /// or covers it, and they report when they come into sight inside their scroll pane. Every version
    /// has its own key, so each has to be seen anew.
    pub fn watch(&self, a: &Ask, words: El) -> El {
        if self.covered() {
            return words;
        }
        let (card, nr) = (self.card(a), self.sight.nr);
        let key = format!("seen-{nr}-{}-{:x}", card.id, card.print);
        let (id, seen) = (card.id.clone(), card.clone());
        words
            .key(key)
            .on_mount(move |s: &mut State, tx: &mut Tx| {
                // A screen reader has a hidden window built too, but nobody sees that.
                if tx.window_visible() {
                    s.sight.appear(card.clone(), tx.clock());
                }
                tx.live_only();
            })
            .on_visible(move |s: &mut State, on: bool, tx: &mut Tx| {
                if !on {
                    s.sight.leave(&seen.id, tx.clock());
                } else if tx.window_visible() && s.sight.nr == nr {
                    s.sight.read(&seen, tx.clock());
                }
                tx.live_only();
            })
            .on_unmount(move |s: &mut State, tx: &mut Tx| {
                s.sight.leave(&id, tx.clock());
                s.sight.gone();
                tx.live_only();
            })
    }
    /// The guard for any card in the Inbox: whether the words of exactly this one, passed through
    /// [`State::watch`], have been in sight for a moment, and if not, what to say. `State::run` asks it
    /// for every act that [`State::refusal`] names.
    pub fn shown(&self, card: &Card, now: f64) -> Result<(), &'static str> {
        if self.covered() {
            return Err(COVERED);
        }
        let read = self.sight.read.get(&card.id).filter(|r| r.0 == *card);
        match &self.sight.seen {
            Some(s) if s.card == *card && now >= s.from => match read {
                Some(r) if now >= r.1 => Ok(()),
                Some(_) => Err(NEW),
                None => Err(UNREAD),
            },
            Some(s) if s.card == *card && !s.changed => Err(NEW),
            Some(s) if s.card.id == card.id => Err(CHANGED),
            _ => Err(NEW),
        }
    }
    /// The reply to edit. Its first letter binds it to the version on screen.
    pub fn write(&mut self, card: &Card) -> &mut TextEdit {
        let edit = self.reply.entry(card.id.clone()).or_default();
        if edit.text.is_empty() {
            let bound = (card.clone(), 0.0);
            self.sight.drafts.insert(card.id.clone(), bound);
        }
        edit
    }

    /// Why this act does not count.
    fn refusal(&self, act: &Act, now: f64) -> Option<&'static str> {
        if let (Act::MenuRun(n), Some(Overlay::Menu(m))) = (act, &self.ov)
            && let Some(Act::Snooze(..)) = m.items.get(*n).map(|i| &i.act)
        {
            return self.stale_menu();
        }
        let (Act::Choose(id, _)
        | Act::Tick(id, _)
        | Act::TickKey(id, _)
        | Act::Access(id, _)
        | Act::Reply(id)
        | Act::SnoozeMenu(id)
        | Act::Snooze(id, _)
        | Act::Dismiss(id)) = act
        else {
            return None;
        };
        if matches!(act, Act::Dismiss(_)) && self.db.quiet.iter().any(|q| q.id == *id) {
            return None;
        }
        let Some(card) = self.card_of(id) else {
            return Some(GONE);
        };
        if matches!(act, Act::Reply(_)) {
            if self.reply.get(id).is_none_or(|t| t.text.trim().is_empty()) {
                return None;
            }
            let bound = self.sight.drafts.get(id);
            if !bound.is_some_and(|(c, from)| *c == card && now >= *from) {
                return Some(DRAFT);
            }
        }
        self.shown(&card, now).err()
    }
    /// Why the open snooze menu no longer holds.
    fn stale_menu(&self) -> Option<&'static str> {
        let Some(Overlay::Menu(m)) = &self.ov else {
            return None;
        };
        let id = m.items.iter().find_map(|i| match &i.act {
            Act::Snooze(id, _) => Some(id),
            _ => None,
        })?;
        match self.card_of(id) {
            None => Some(GONE),
            now if now == self.sight.menu => None,
            _ => Some(CHANGED),
        }
    }
    /// The one place every act passes. True: it does not count, and the person has been told.
    pub(super) fn stops(&mut self, act: &Act, tx: &mut Tx) -> bool {
        let now = tx.clock();
        let Some(why) = self.refusal(act, now) else {
            match act {
                Act::Item(id) => {
                    let seen = self.sight.seen.as_ref().map(|s| &s.card);
                    self.sight.walked = self.card_of(id).filter(|c| Some(c) != seen);
                }
                Act::SnoozeMenu(id) => self.sight.menu = self.card_of(id),
                _ => {}
            }
            // The keyboard is held back before it gets here, so this was a click.
            self.go_on();
            return false;
        };
        match act {
            Act::MenuRun(_) => self.ov = None,
            // Told once for each version, then a moment to read it. No further Enter moves that.
            Act::Reply(id) if why == DRAFT => {
                let told = self.sight.drafts.get(id).map(|d| &d.0);
                if let Some(c) = self.card_of(id).filter(|c| Some(c) != told) {
                    self.sight.drafts.insert(id.clone(), (c, now + SETTLE));
                }
            }
            _ => {}
        }
        self.tell(why, tx);
        true
    }
    /// A menu goes with its question.
    pub(super) fn close_stale_menu(&mut self, tx: &mut Tx) {
        if let Some(why) = self.stale_menu() {
            self.ov = None;
            self.tell(why, tx);
        }
    }
    /// A key was meant for the question behind an open layer.
    pub fn tell_covered(&mut self, tx: &mut Tx) {
        tx.instant();
        self.pointer = false;
        self.tell(COVERED, tx);
    }
    /// Ignored input changes nothing, so what Z would bring back stays.
    fn tell(&mut self, why: &str, tx: &mut Tx) {
        let kept = self.kept.take();
        self.say(why, ToastAct::None);
        self.kept = kept;
        self.arm(tx);
    }
    /// Before news: the question whose reply has the cursor, and a reply that was broken off earlier.
    pub(crate) fn before_news(&mut self) -> (Option<String>, Option<Broken>) {
        let id = self.item.as_ref().filter(|_| !self.covered());
        let id = id.filter(|id| self.reply.get(*id).is_some_and(|t| t.focused));
        (id.cloned(), self.sight.broken.take())
    }
    /// After news: whether they broke a reply off. `closed`: the workspace closed, even if it is open
    /// again and shows the same question.
    pub(crate) fn after_news(
        &mut self,
        (was, before): (Option<String>, Option<Broken>),
        closed: bool,
    ) {
        self.sight.broken = before;
        if let Some(id) = was
            && (closed || self.item.as_ref() != Some(&id))
        {
            let edit = self.reply.get_mut(&id);
            let text = edit.map(|t| {
                t.focused = false;
                t.text.clone()
            });
            let text = text.unwrap_or_default();
            self.sight.broken = Some(Broken { id, text });
        }
        if closed && let Some(b) = &mut self.sight.broken {
            b.text.clear();
        }
    }
    /// The reply that holds the keyboard, and whether its question is gone.
    pub fn broken(&self) -> Option<(&Broken, bool)> {
        let b = self.sight.broken.as_ref()?;
        Some((b, self.locked.is_none() && self.ask(&b.id).is_none()))
    }
    /// The person has let go of it. That decides nothing.
    pub fn go_on(&mut self) {
        self.sight.broken = None;
        if self.toast.as_ref().is_some_and(|t| t.text == BROKEN) {
            self.toast = None;
        }
    }
    /// A key while a reply is broken off. It does nothing to what is on screen now.
    pub fn held_back(&mut self, copy: bool, tx: &mut Tx) {
        let text = self.sight.broken.as_ref().map(|b| b.text.clone());
        let text = text.filter(|t| copy && !t.is_empty());
        if let Some(text) = &text {
            tx.copy(text.clone());
        }
        self.tell(
            if text.is_some() {
                "Text copied"
            } else {
                BROKEN
            },
            tx,
        );
    }
    /// The window went out of sight or came back. True: draw the question anew, from here on it counts.
    pub(super) fn window(&mut self, visible: bool) -> bool {
        if self.sight.hidden != visible {
            return false;
        }
        self.sight.hidden = !visible;
        self.sight.gone();
        self.sight.nr = fresh();
        true
    }
}
impl Sight {
    fn appear(&mut self, card: Card, now: f64) {
        let last = self.last.take();
        let changed = last.is_some_and(|l| l.id == card.id && l != card);
        let chosen = self.walked.take().is_some_and(|w| w == card);
        self.seen = Some(Seen {
            from: if chosen { now } else { now + SETTLE },
            changed,
            chosen,
            card,
        });
    }
    /// Its words came into sight.
    fn read(&mut self, card: &Card, now: f64) {
        let chosen = self
            .seen
            .as_ref()
            .is_some_and(|s| s.chosen && s.card == *card);
        let from = if chosen { now } else { now + SETTLE };
        let read = self.read.entry(card.id.clone());
        let read = read.or_insert_with(|| (card.clone(), from));
        if read.0 != *card {
            *read = (card.clone(), from);
        }
    }
    /// Its words went out of sight. A glimpse is not enough.
    fn leave(&mut self, id: &str, now: f64) {
        self.read.retain(|k, r| k != id || now >= r.1);
    }
    /// Nothing is in sight now.
    fn gone(&mut self) {
        if let Some(s) = self.seen.take() {
            self.last = Some(s.card);
        }
    }
}
