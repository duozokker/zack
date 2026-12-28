//! What the person has in front of them. A decision counts only for exactly that, and only once it has
//! been visible for a moment. [`State::run`] asks here before every act, whichever way it came.
use super::*;
use rune::text::{RichLayoutOptions, measure_with};
use rune::{Color, El, TextStyle};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use zack_proto::card::{deceiving, spelled};

/// The moment. The second half of a double click and a key typed ahead were meant for whatever was
/// there before.
const SETTLE: f64 = 0.4;
/// Where a pane has more, this much of its edge fades out. Text in there does not count as seen.
pub const FADE: f32 = 16.0;

const NEW: &str = "Not counted. This question has only just appeared.";
pub(super) const CHANGED: &str = "Not counted. This question has just changed.";
pub(super) const GONE: &str = "Not counted. This question is no longer open.";
const COVERED: &str = "Not counted. Something covers the question.";
const UNREAD: &str = "Not counted. The question is out of sight. Scroll up to read it.";
const BROKEN: &str = "Not counted. Your reply was interrupted. Press Esc to go on.";
const CUT: &str = "Not counted. This window is too small to show all of the question.";
pub const HIDDEN: &str = zack_proto::card::HIDDEN;
pub const REST: &str = "Not counted. You have not seen all of the question. Read on first.";
const END: &str = "Not counted. The end of the question has only just come into sight.";
const DRAFT: &str = "This question may have changed. Read it, then press Enter to send.";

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
    pub(super) fn print(&self) -> u64 {
        self.print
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
/// A text on the card as layout drew it.
struct Line {
    text: String,
    style: TextStyle,
    /// x, y, width and height in the window. None until it was measured since the card appeared.
    rect: Option<[f32; 4]>,
    /// Some character is wider than the line.
    wide: bool,
    /// It was cut off, so other answers took its place. It counts for this question until there is
    /// another width. Otherwise the answers would swap back and forth.
    gone: bool,
    /// The parts of its height that were in sight, from top to bottom.
    seen: Vec<[f32; 2]>,
    /// All of it was in sight, and from this time on that counts.
    from: Option<f64>,
    /// Where the layout that is being read has it.
    next: Option<[f32; 4]>,
    /// This is its first measurement since the card appeared.
    new: bool,
    /// It is in the part above the answers that scrolls by itself in a low window.
    part: bool,
}
/// The version of the card and the place on it.
type Slot = (u64, String);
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
    /// Every text on the card, and the part of the window it can be seen in. [`State::measure`] takes
    /// them all from one layout. A line of one layout in the pane of another was never on screen.
    lines: HashMap<Slot, Line>,
    pane: Option<[f32; 4]>,
    /// The part above the answers, where it scrolls by itself.
    part: Option<[f32; 4]>,
    /// The whole card, also what of it is beyond the edges of the pane.
    whole: Option<[f32; 4]>,
    /// A message. It has a place of its own, but if it ever lies on the card, nobody reads what is
    /// below it.
    over: Option<[f32; 4]>,
    /// Some text is cut off.
    cut: bool,
    /// Some text has not been in sight yet.
    unread: bool,
    /// The version of each question of which every text was in sight, and from when on that counts.
    done: HashMap<String, (Card, f64)>,
    /// The window itself is hidden, minimised or covered.
    hidden: bool,
    /// News took the reply away from under the cursor. The keyboard stays with it until the person
    /// says otherwise, however long that takes.
    broken: Option<Broken>,
    /// Whoever walks to a question has chosen it and need not wait.
    walked: Option<Card>,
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
            lines: HashMap::new(),
            pane: None,
            part: None,
            whole: None,
            over: None,
            cut: false,
            unread: false,
            done: HashMap::new(),
            hidden: false,
            broken: None,
            walked: None,
            drafts: HashMap::new(),
        }
    }
}

/// Everything on the card that a decision rests on. Left out are the age, which ticks, the revision
/// and who is asked, which nobody sees, and the person's own ticks. For a suggestion the revision
/// counts: approving one applies exactly that version.
fn card(db: &Db, a: &Ask) -> Card {
    let Ask {
        id,
        issue,
        kind,
        from,
        to,
        asked: _,
        at: _,
        q,
        cx,
        key,
        collection,
        opts,
        keys,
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
    if *kind == AskKind::Handoff {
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
    pub(super) fn card_of(&self, id: &str) -> Option<Card> {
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
    /// Every workspace has at least you in it. Until then the server has not answered yet.
    pub fn connecting(&self) -> bool {
        self.live.is_some() && self.db.who.is_empty()
    }
    /// The Inbox is in front, so messages stand in its own place for them.
    pub fn has_foot(&self) -> bool {
        !self.covered() && !self.connecting()
    }
    /// Something that may come to lie on the card.
    pub fn lies_over(&self, e: El) -> El {
        e.on_layout_tx(|s: &mut State, rect, tx: &mut Tx| {
            if s.sight.over.is_none_or(|r| moved(r, rect)) {
                s.measure(tx);
            }
            tx.live_only();
        })
        .on_unmount(|s: &mut State, tx: &mut Tx| {
            s.measure(tx);
            tx.live_only();
        })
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
                let was = (s.sight.cut, s.sight.unread);
                if tx.window_visible() {
                    s.sight.appear(card.clone(), tx.clock());
                    s.measure(tx);
                }
                if was == (s.sight.cut, s.sight.unread) {
                    tx.live_only();
                }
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
    /// What draws the texts of this version of a question. `part`: those above the answers in a low
    /// window.
    pub fn sheet(&self, a: &Ask, part: bool) -> Sheet<'_> {
        Sheet {
            s: self,
            part,
            print: self.card(a).print,
        }
    }
    /// The pane that the card scrolls in, or the part of the card that scrolls by itself. Beyond its
    /// edges nobody sees anything.
    pub fn frame(&self, pane: El, part: bool) -> El {
        pane.on_layout_tx(move |s: &mut State, rect, tx: &mut Tx| {
            let known = if part { s.sight.part } else { s.sight.pane };
            if known.is_none_or(|r| moved(r, rect)) {
                s.measure(tx);
            }
            tx.live_only();
        })
    }
    /// Their keys.
    pub fn pane(&self) -> String {
        format!("card-{}", self.item.as_deref().unwrap_or_default())
    }
    pub fn part(&self) -> String {
        format!("question-{}", self.item.as_deref().unwrap_or_default())
    }
    /// Layout moved something. Its reports come one by one, so none of them is judged by itself: what
    /// counts is read from the finished layout, the panes and every text at once.
    fn measure(&self, tx: &mut Tx) {
        for slot in self.sight.lines.keys() {
            let at = slot.clone();
            tx.read_layout(key(slot), move |s: &mut State, rect, tx| {
                if let Some(l) = s.sight.lines.get_mut(&at) {
                    l.next = rect;
                }
                tx.live_only();
            });
        }
        tx.read_layout(self.part(), |s: &mut State, rect, tx| {
            s.sight.part = rect;
            tx.live_only();
        });
        tx.read_layout("decision", |s: &mut State, rect, tx| {
            s.sight.whole = rect;
            tx.live_only();
        });
        tx.read_layout("toast", |s: &mut State, rect, tx| {
            s.sight.over = rect;
            tx.live_only();
        });
        // Where a layout is read there is no clock, and it does not say whether the window is hidden.
        let (now, visible) = (tx.clock(), tx.window_visible());
        tx.read_layout(self.pane(), move |s: &mut State, pane, tx| {
            s.measured(pane, now, visible, tx);
        });
    }
    /// What is in sight now, and whether a text is cut off. If that has changed, other answers stand
    /// there, and no key that was on its way to the ones before may hit them.
    fn measured(&mut self, pane: Option<[f32; 4]>, now: f64, visible: bool, tx: &mut Tx) {
        let Some(pane) = pane else {
            return tx.live_only();
        };
        let was = (self.sight.cut, self.sight.unread);
        self.sight.lay(pane, now);
        if !self.covered() && visible {
            self.sight.look(now + SETTLE);
        }
        self.sight.judge();
        if (self.sight.cut, self.sight.unread) == was {
            return tx.live_only();
        }
        // What stands on the card may change with it. If the card glided there, its text would lie
        // under an edge that layout no longer has.
        tx.instant();
        if self.sight.cut != was.0 {
            self.sight.swapped(now);
        }
    }
    /// Some of the question on screen has not been in sight yet. Until then Enter reads on.
    pub fn unread(&self) -> bool {
        self.sight.unread
    }
    /// Brings the first text that has not been in sight near the upper edge. What was at the lower
    /// edge stays in sight, so the eye finds its place.
    pub fn read_on(&mut self, tx: &mut Tx) {
        let next = self.sight.lines().filter_map(|(at, l)| {
            let ([_, y, _, _], from) = (l.rect?, l.unseen()?);
            Some((!l.part, y + from, from, at))
        });
        // What is above the answers comes first, however far down it is in its own pane.
        let next = next.min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let Some((answers, _, from, at)) = next else {
            return;
        };
        let pane = if answers {
            self.sight.pane
        } else {
            self.sight.part
        };
        if let Some([_, _, _, h]) = pane {
            if !answers {
                tx.scroll_key_to(self.part(), FADE);
            }
            tx.scroll_key_to(key(at), (h * 0.1).max(FADE) - from);
        }
    }
    /// Not all of this question can be read here.
    pub fn cut(&self, a: &Ask) -> bool {
        self.sight.cut && self.item.as_ref() == Some(&a.id) || self.hides(a)
    }
    /// Something that this question asks to agree to cannot be seen. The change in a suggestion has its
    /// own card, which says so itself, and only a handoff shows what the agent did.
    pub fn hides(&self, a: &Ask) -> bool {
        let issue = self.db.issue(&a.issue);
        let issue = issue.filter(|_| a.kind == AskKind::Handoff);
        let stand = issue.and_then(|i| i.stand.as_ref());
        let texts = [&a.q, &a.cx, &a.key, &a.collection].into_iter();
        let mut texts = texts
            .chain(a.opts.iter().flat_map(|o| [&o.label, &o.note]))
            .chain(a.keys.iter().flat_map(|k| [&k.name, &k.right]))
            .chain(stand.into_iter().flat_map(|s| [&s.done, &s.next]));
        !matches!(a.kind, AskKind::Proposal | AskKind::Notice) && texts.any(|t| deceiving(t))
    }
    /// The answers that stand on the card. What cannot be read cannot be approved.
    pub fn offered(&self, a: &Ask) -> Vec<Opt> {
        match &a.suggested {
            // Nothing is decided there, so nothing has to give way.
            _ if a.kind == AskKind::Notice || !self.cut(a) => a.opts.clone(),
            Some(s) => s.unread(),
            None => vec![Opt::browser()],
        }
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
                // No scrolling brings the words into sight here. What is left answers nothing.
                None if self.sight.cut => Ok(()),
                None => Err(UNREAD),
            },
            Some(s) if s.card == *card && !s.changed => Err(NEW),
            Some(s) if s.card.id == card.id => Err(CHANGED),
            // One pane, and the list is in it.
            None if self.listing => Err(COVERED),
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

    /// Whether this lets something happen. Turning a question down, putting it away and looking
    /// closer do not.
    fn settles(&self, act: &Act) -> bool {
        let Act::Choose(id, n) = act else {
            return matches!(act, Act::Reply(_));
        };
        let Some(a) = self.ask(id) else {
            return false;
        };
        if *n == 0 && self.in_browser(a) {
            // That only opens the page where the keys are released.
            return false;
        }
        match (self.offered(a).get(*n).map(|o| o.does), a.kind) {
            (Some(Does::Answer), AskKind::Keys) => *n == 0,
            (Some(Does::Answer), AskKind::Handoff) => *n == 0 || (*n == 1 && !a.key.is_empty()),
            (does, _) => matches!(does, Some(Does::Answer | Does::Approve)),
        }
    }
    /// Why this act does not count.
    fn refusal(&self, act: &Act, now: f64) -> Option<&'static str> {
        if let Act::MenuRun(_) = act {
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
            if let Some(a) = self.ask(id).filter(|a| self.cut(a)) {
                return Some(if self.hides(a) { HIDDEN } else { CUT });
            }
            let bound = self.sight.drafts.get(id);
            if !bound.is_some_and(|(c, from)| *c == card && now >= *from) {
                return Some(DRAFT);
            }
        }
        if let Err(why) = self.shown(&card, now) {
            return Some(why);
        }
        if !self.settles(act) {
            return None;
        }
        match self.sight.done.get(id).filter(|d| d.0 == card) {
            Some(d) if now >= d.1 => None,
            Some(_) => Some(END),
            None => Some(REST),
        }
    }
    /// The one place every act passes. True: it does not count, and the person has been told.
    pub(super) fn stops(&mut self, act: &Act, tx: &mut Tx) -> bool {
        let now = tx.clock();
        let Some(why) = self.refusal(act, now) else {
            if let Act::Item(id) = act {
                let seen = self.sight.seen.as_ref().map(|s| &s.card);
                self.sight.walked = self.card_of(id).filter(|c| Some(c) != seen);
            }
            // The keyboard is held back before it gets here, so this was a click.
            self.go_on();
            return false;
        };
        match act {
            Act::MenuRun(_) => {
                self.drop_menu();
                self.menu_lost = false;
            }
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
    /// A key was meant for the question behind an open layer.
    pub fn tell_covered(&mut self, tx: &mut Tx) {
        tx.instant();
        self.pointer = false;
        self.tell(COVERED, tx);
    }
    /// Ignored input changes nothing, so what Z would bring back stays.
    pub(super) fn tell(&mut self, why: &str, tx: &mut Tx) {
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
/// By more than what Rune itself does not report.
fn moved(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).any(|(a, b)| (a - b).abs() > 0.5)
}
fn key((print, slot): &Slot) -> String {
    format!("text-{print:x}-{slot}")
}
/// Draws the texts of one version of a question.
pub struct Sheet<'a> {
    pub s: &'a State,
    part: bool,
    print: u64,
}
impl Sheet<'_> {
    /// A text that a decision rests on. It is drawn to its last character: it wraps, and a word that
    /// is too long breaks inside. Layout reports where it went and when it moved, which tells what of
    /// it was in sight. `slot` names its place on the card. A new version starts unseen.
    pub fn text(&self, slot: &str, words: &str, style: TextStyle, ink: Color) -> El {
        // Whatever nobody would see is spelled out.
        let words = &*spelled(words);
        let mut h = DefaultHasher::new();
        words.hash(&mut h);
        let part = self.part;
        // In another pane it is another text, or it would keep what was in sight there.
        let pane = if part { "part-" } else { "" };
        let at: Slot = (self.print, format!("{pane}{slot}-{:x}", h.finish()));
        let (new, left, text) = (at.clone(), at.clone(), words.to_owned());
        let on = self.s.item.clone();
        rune::text(words.to_owned())
            .font(style)
            .color(ink)
            .wrap_anywhere()
            .shrink()
            .key(key(&at))
            .on_mount(move |s: &mut State, tx: &mut Tx| {
                let line = Line::new(text.clone(), style, part);
                s.sight.lines.insert(new.clone(), line);
                tx.live_only();
            })
            .on_layout_tx(move |s: &mut State, rect: [f32; 4], tx: &mut Tx| {
                let known = s.sight.lines.get(&at).and_then(|l| l.rect);
                if known.is_none_or(|r| moved(r, rect)) {
                    s.measure(tx);
                }
                tx.live_only();
            })
            .on_unmount(move |s: &mut State, tx: &mut Tx| {
                let (stays, pane) = (s.item == on, s.sight.pane);
                if let Some(l) = s.sight.lines.get_mut(&left) {
                    l.gone = true;
                    if !stays || !l.cut(pane) {
                        s.sight.lines.remove(&left);
                    }
                }
                tx.live_only();
            })
    }
}
impl Line {
    fn new(text: String, style: TextStyle, part: bool) -> Self {
        Self {
            text,
            style,
            rect: None,
            next: None,
            wide: false,
            gone: false,
            seen: vec![],
            from: None,
            new: true,
            part,
        }
    }
    /// Takes over where the finished layout put it.
    fn lay(&mut self, now: f64) {
        // What has left the card keeps its last place.
        let Some(rect) = self.next.take() else {
            return;
        };
        self.new = self.rect.is_none();
        let size = |r: [f32; 4]| [r[2], r[3]];
        if self.rect.map(size) != Some(size(rect)) {
            let how = RichLayoutOptions::new().wrap_anywhere();
            let need = measure_with(&self.text, &[], self.style, Some(rect[2]), how).0;
            self.wide = need > rect[2] + 1.0;
            // The lines break at other places now. A glimpse of all of it was not enough.
            self.seen.clear();
            self.from = self.from.filter(|from| now >= *from);
        }
        self.rect = Some(rect);
    }
    fn cut(&self, pane: Option<[f32; 4]>) -> bool {
        let (Some([x, _, w, _]), Some([left, _, room, _])) = (self.rect, pane) else {
            return self.wide;
        };
        self.wide || x < left - 1.0 || x + w > left + room + 1.0
    }
    /// Where the first part begins that has not been in sight.
    fn unseen(&self) -> Option<f32> {
        if self.from.is_some() {
            return None;
        }
        let mut at = 0.0_f32;
        for [a, b] in &self.seen {
            if *a > at + 1.0 {
                break;
            }
            at = at.max(*b);
        }
        self.rect
            .is_none_or(|[_, _, _, h]| at < h - 1.0)
            .then_some(at)
    }
    /// Takes in what is in sight now. If that was the rest of it, it counts `from` then on.
    fn look(&mut self, [_, top, _, room]: [f32; 4], from: f64) {
        let Some([_, y, _, h]) = self.rect.filter(|_| self.from.is_none()) else {
            return;
        };
        let part = [(top - y).max(0.0), (top + room - y).min(h)];
        if part[0] < part[1] {
            self.seen.push(part);
            self.seen.sort_by(|a, b| a[0].total_cmp(&b[0]));
            self.seen.dedup_by(|next, l| {
                let joins = next[0] <= l[1] + 1.0;
                if joins {
                    l[1] = l[1].max(next[1]);
                }
                joins
            });
        }
        if self.unseen().is_none() {
            self.from = Some(from);
        }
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
        self.lines.retain(|_, l| !l.gone);
        // Where they were behind whatever covered the card counts for nothing.
        for l in self.lines.values_mut() {
            l.rect = None;
        }
    }
    /// The card on screen, also while something covers it.
    fn on_screen(&self) -> Option<&Card> {
        self.seen.as_ref().map(|s| &s.card).or(self.last.as_ref())
    }
    /// The texts of that card.
    fn lines(&self) -> impl Iterator<Item = (&Slot, &Line)> {
        let print = self.on_screen().map(|c| c.print);
        self.lines.iter().filter(move |(at, _)| Some(at.0) == print)
    }
    /// Takes over one finished layout.
    fn lay(&mut self, pane: [f32; 4], now: f64) {
        let wide = |r: [f32; 4]| [r[0], r[2]];
        if self.pane.map(wide) != Some(wide(pane)) {
            self.lines.retain(|_, l| !l.gone);
        }
        self.pane = Some(pane);
        self.lines.values_mut().for_each(|l| l.lay(now));
    }
    /// Where text can be read: inside its pane, and not where the edge fades because there is more.
    fn view(&self, part: bool) -> Option<[f32; 4]> {
        let clear = |[x, y, w, h]: [f32; 4], top: f32, end: f32| {
            let up = (y - top).clamp(0.0, FADE);
            [x, y + up, w, h - up - (end - y - h).clamp(0.0, FADE)]
        };
        let [_, y, _, h] = self.whole?;
        let mut pane = clear(self.pane?, y, y + h);
        if let Some([left, top, w, h]) = self.over
            && left < pane[0] + pane[2]
            && left + w > pane[0]
            && top < pane[1] + pane[3]
            && top + h > pane[1]
        {
            pane[3] = (top - pane[1]).max(0.0);
        }
        if !part {
            return Some(pane);
        }
        let texts = self
            .lines()
            .filter(|(_, l)| l.part)
            .filter_map(|(_, l)| l.rect);
        let ends = |(top, end): (f32, f32), [_, y, _, h]: [f32; 4]| (top.min(y), end.max(y + h));
        let (top, end) = texts.fold((f32::MAX, f32::MIN), ends);
        let [x, y, w, h] = clear(self.part?, top, end);
        let (from, to) = (y.max(pane[1]), (y + h).min(pane[1] + pane[3]));
        Some([x, from, w, to - from])
    }
    /// Every text that is in sight now. One that was so from the start costs no wait of its own.
    fn look(&mut self, from: f64) {
        let Some(print) = self.on_screen().map(|c| c.print) else {
            return;
        };
        let (pane, part) = (self.view(false), self.view(true));
        for (_, l) in self.lines.iter_mut().filter(|(at, _)| at.0 == print) {
            if let Some(view) = if l.part { part } else { pane } {
                l.look(view, if l.new { 0.0 } else { from });
            }
        }
    }
    fn judge(&mut self) {
        let Some(card) = self.on_screen().cloned() else {
            return;
        };
        let cut = self.lines().any(|(_, l)| l.cut(self.pane));
        // None if one is missing. No text at all means that none has been reported yet.
        let all: Option<Vec<f64>> = self.lines().map(|(_, l)| l.from).collect();
        let all = all.and_then(|a| a.into_iter().reduce(f64::max));
        let known = |s: &Self| s.done.get(&card.id).is_some_and(|d| d.0 == card);
        if let Some(from) = all
            && !cut
            && !known(self)
        {
            self.done.insert(card.id.clone(), (card.clone(), from));
        }
        self.unread = !cut
            && !known(self)
            && self
                .lines()
                .any(|(_, l)| l.rect.is_some() && l.from.is_none());
        self.cut = cut;
    }
    /// Other answers took the place of those that stood there.
    fn swapped(&mut self, now: f64) {
        if let Some(s) = &mut self.seen {
            s.changed = true;
            s.from = now + SETTLE;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Messages have a place of their own. This holds should one ever lie on the card after all.
    #[test]
    fn what_a_message_covers_is_not_in_sight() {
        let card = [100.0, 0.0, 500.0, 400.0];
        let mut s = Sight {
            pane: Some(card),
            whole: Some(card),
            part: Some([120.0, 20.0, 460.0, 360.0]),
            ..Sight::default()
        };
        let mut ends = |over| {
            s.over = over;
            [false, true].map(|part| {
                let [_, y, _, h] = s.view(part).unwrap();
                y + h
            })
        };
        // Beside it, below it, and gone again.
        for free in [
            None,
            Some([600.0, 350.0, 200.0, 44.0]),
            Some([100.0, 400.0, 500.0, 44.0]),
        ] {
            assert_eq!(ends(free)[0], 400.0, "{free:?}");
        }
        assert_eq!(ends(Some([500.0, 350.0, 200.0, 44.0])), [350.0, 350.0]);
        assert_eq!(ends(Some([0.0, -10.0, 900.0, 900.0]))[0], 0.0);
    }
}
