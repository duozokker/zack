//! What the person has in front of them. A decision counts only for exactly that, and only once it has
//! been visible for a moment. [`State::run`] asks here before every act, whichever way it came.
use super::*;
use rune::text::{RichLayoutOptions, measure_with};
use rune::{Color, El, TextStyle};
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
const CUT: &str = "Not counted. This window is too small to show all of the question.";
const REST: &str = "Not counted. You have not seen all of the question. Read on first.";
const END: &str = "Not counted. The end of the question has only just come into sight.";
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
/// A text on the card as layout drew it.
#[derive(Default)]
struct Line {
    /// x, y, width and height in the window. None until layout has reported.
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
    /// Every text on the card, and the part of the window it can be seen in.
    lines: HashMap<Slot, Line>,
    pane: Option<[f32; 4]>,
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
            lines: HashMap::new(),
            pane: None,
            cut: false,
            unread: false,
            done: HashMap::new(),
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
                let was = (s.sight.cut, s.sight.unread);
                if tx.window_visible() {
                    s.sight.appear(card.clone(), tx.clock());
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
    /// What draws the texts of this version of a question.
    pub fn sheet(&self, a: &Ask) -> Sheet<'_> {
        Sheet {
            s: self,
            print: self.card(a).print,
        }
    }
    /// The pane that the card scrolls in. Beyond its edges nobody sees anything.
    pub fn frame(&self, pane: El) -> El {
        pane.on_layout_tx(|s: &mut State, rect, tx: &mut Tx| {
            let wide = |r: [f32; 4]| [r[0], r[2]];
            if s.sight.pane.map(wide) != Some(wide(rect)) {
                s.sight.lines.retain(|_, l| !l.gone);
            }
            s.sight.pane = Some(rect);
            s.reported(None, tx);
        })
    }
    /// After a report: what is in sight now, and whether a text is cut off. If that has changed, other
    /// answers stand there, and no key that was on its way to the ones before may hit them.
    fn reported(&mut self, new: Option<&Slot>, tx: &mut Tx) {
        let was = (self.sight.cut, self.sight.unread);
        if !self.covered() && tx.window_visible() {
            self.sight.look(new, tx.clock() + SETTLE);
        }
        self.sight.judge();
        if self.sight.cut != was.0 {
            self.sight.swapped(tx.clock());
        } else if self.sight.unread == was.1 {
            tx.live_only();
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
            Some((y + from, from, at))
        });
        let next = next.min_by(|a, b| a.0.total_cmp(&b.0));
        if let (Some((_, from, at)), Some(pane)) = (next, self.sight.pane) {
            tx.scroll_key_to(key(at), pane[3] * 0.1 - from);
        }
    }
    /// Not all of this question can be read here.
    pub fn cut(&self, a: &Ask) -> bool {
        self.sight.cut && self.item.as_ref() == Some(&a.id)
    }
    /// The answers that stand on the card. What cannot be read cannot be approved.
    pub fn offered(&self, a: &Ask) -> Vec<Opt> {
        match &a.suggested {
            _ if !self.cut(a) => a.opts.clone(),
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

    /// Whether this lets something happen. Turning a question down, putting it away and looking
    /// closer do not.
    fn settles(&self, act: &Act) -> bool {
        let Act::Choose(id, n) = act else {
            return matches!(act, Act::Reply(_));
        };
        let Some(a) = self.ask(id) else {
            return false;
        };
        match (self.offered(a).get(*n).map(|o| o.does), a.kind) {
            (Some(Does::Answer), AskKind::Keys) => *n == 0,
            (Some(Does::Answer), AskKind::Handoff) => *n == 0 || (*n == 1 && !a.key.is_empty()),
            (does, _) => matches!(does, Some(Does::Answer | Does::Approve)),
        }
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
            if self.ask(id).is_some_and(|a| self.cut(a)) {
                return Some(CUT);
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
fn key((print, slot): &Slot) -> String {
    format!("text-{print:x}-{slot}")
}
/// Draws the texts of one version of a question.
pub struct Sheet<'a> {
    pub s: &'a State,
    print: u64,
}
impl Sheet<'_> {
    /// A text that a decision rests on. It is drawn to its last character: it wraps, and a word that
    /// is too long breaks inside. Layout reports where it went and when it moved, which tells what of
    /// it was in sight. `slot` names its place on the card. A new version starts unseen.
    pub fn text(&self, slot: &str, words: &str, style: TextStyle, ink: Color) -> El {
        let mut h = DefaultHasher::new();
        words.hash(&mut h);
        let at: Slot = (self.print, format!("{slot}-{:x}", h.finish()));
        let (new, left, text) = (at.clone(), at.clone(), words.to_owned());
        let on = self.s.item.clone();
        rune::text(words.to_owned())
            .font(style)
            .color(ink)
            .wrap_anywhere()
            .shrink()
            .key(key(&at))
            .on_mount(move |s: &mut State, tx: &mut Tx| {
                s.sight.lines.insert(new.clone(), Line::default());
                tx.live_only();
            })
            .on_layout_tx(move |s: &mut State, rect: [f32; 4], tx: &mut Tx| {
                let l = s.sight.lines.entry(at.clone()).or_default();
                let size = |r: [f32; 4]| [r[2], r[3]];
                let first = l.rect.is_none();
                if l.rect.map(size) != Some(size(rect)) {
                    let how = RichLayoutOptions::new().wrap_anywhere();
                    let need = measure_with(&text, &[], style, Some(rect[2]), how).0;
                    l.wide = need > rect[2] + 1.0;
                    // The lines break at other places now.
                    l.seen.clear();
                }
                l.rect = Some(rect);
                s.reported(first.then_some(&at), tx);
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
        // What it says beside that moment is in sight right away.
        self.lines.retain(|_, l| !l.gone);
        self.look(None, 0.0);
        self.judge();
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
    /// Every text that is in sight now. One that was so from the start costs no wait of its own.
    fn look(&mut self, new: Option<&Slot>, from: f64) {
        let (Some(pane), Some(print)) = (self.pane, self.on_screen().map(|c| c.print)) else {
            return;
        };
        for (at, l) in self.lines.iter_mut().filter(|(at, _)| at.0 == print) {
            l.look(pane, if new == Some(at) { 0.0 } else { from });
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
