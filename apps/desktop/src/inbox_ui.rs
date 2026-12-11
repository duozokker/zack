//! The Inbox's own state beyond the pile: the card opened in place, an armed answer, the
//! clarification steps, the free-text fields of a request card, the "Notiert" list and the
//! receipt that says where the last answer went. And the State actions behind them.

use crate::i18n::messages;
use crate::{
    State, Submitted,
    api::{Comment, Edit, InboxItem, InboxKind, Task},
    card::{CardOption, Dir, Run},
    requests::{self, Choice, Field, Reply, RequestEdit, Secret},
};
use rune::{TextEdit, Tx};
use std::collections::HashMap;

/// How long a swipe or arrow key keeps an answer that cannot be taken back armed.
const ARMED: f64 = 6.0;

/// What the card says after an answer went: where it went and what happens next.
#[derive(Clone, Debug)]
pub struct Receipt {
    /// The request it answered: when that comes back (undo), the receipt is no longer true.
    pub request: Option<String>,
    pub title: String,
    pub text: String,
    /// Still on its way to the server.
    pub sending: bool,
    /// The undo entry the answer left: when that undo goes through, the receipt goes too.
    pub undo: Option<u64>,
}

#[derive(Default)]
pub struct InboxUi {
    /// The card opened in place (Enter or a click): the whole text, who asked and why.
    pub open: Option<String>,
    /// The opened card's task in full, with its latest comments.
    pub detail: Option<(Task, Vec<Comment>)>,
    /// The digest correction "Ansehen" opened the card for: first in the opened card, read from
    /// its top down to its "Übernehmen".
    pub look_at: Option<String>,
    /// A card, the index of its choice that a key or swipe armed, and until when.
    pub armed: Option<(String, usize, f64)>,
    pub receipt: Option<Receipt>,
    /// The "Notiert" list is shown instead of the pile.
    pub notiert: bool,
    /// Clarifications chosen so far, by request id.
    pub picked: HashMap<String, Vec<String>>,
    /// The card and question Rune last reported on screen (a frame showing them was presented,
    /// not skipped). Nothing answers a card and step until it is this one: `State::answerable`.
    pub shown: Option<(String, usize)>,
    /// The card and question a presentation report is awaited for.
    pub watching: Option<(String, usize)>,
    /// Harvests opened under Notiert ("Durchsehen"), by source.
    pub harvests: Vec<String>,
    /// The drafts ticked on a burst card, by card id (row ids). None ticked means all.
    pub ticked: HashMap<String, Vec<String>>,
    /// The keys unticked on a key request, by request id. Every key starts ticked.
    pub unticked: HashMap<String, Vec<String>>,
    /// The expanded free-text field of the top card.
    pub field: Option<(String, Field)>,
    pub reply: TextEdit,
    pub change: TextEdit,
    /// Masked, never kept: emptied (and wiped) the moment it is sent or the card changes.
    pub credential: TextEdit,
    /// The note a declined key request goes back with.
    pub decline: TextEdit,
    /// The reason a hand-over the person took over goes back with.
    pub give_back: TextEdit,
    /// The Keys page's key request whose "Mit Nachricht ablehnen" is open, and its note.
    pub key_note: Option<String>,
    pub key_decline: TextEdit,
    /// Debug scenes only: three cards side by side.
    pub gallery: bool,
    pub linked_collapsed: bool,
    pub linked_change: Option<String>,
    pub linked_detail: Option<(Task, Vec<Comment>)>,
    pub linked_history: Option<(u32, crate::api::Result<Vec<crate::api::HistoryEvent>>)>,
    /// A request a link opened that no longer waits in the pile: its id, then how it stands.
    pub linked: Option<(String, Option<crate::api::Result<crate::requests::Request>>)>,
}

impl InboxUi {
    pub fn linked_handoff(&self) -> Option<&requests::Request> {
        self.linked.as_ref()?.1.as_ref()?.as_ref().ok().filter(|r| r.handoff.is_some())
    }

    pub fn armed(&self, card: &str, index: usize, now: f64) -> bool {
        self.armed.as_ref().is_some_and(|(id, at, until)| id == card && *at == index && now <= *until)
    }

    pub fn picked(&self, item: &InboxItem) -> &[String] {
        item.request
            .as_ref()
            .and_then(|r| self.picked.get(&r.id))
            .map_or(&[], Vec::as_slice)
    }

    /// Which of a card's questions it shows: 0, or the clarification step. Every control on a
    /// card is keyed and checked by it, so nothing drawn for one step acts on the next.
    pub fn step(&self, item: &InboxItem) -> usize {
        self.picked(item).len()
    }

    /// Forget everything typed or chosen on a card that is no longer on top.
    pub fn leave_card(&mut self) {
        self.close_field();
        self.armed = None;
        self.open = None;
        self.detail = None;
    }

    /// Close the card's free-text field and wipe what was typed: a cancelled credential is
    /// gone, not waiting to be sent when the field opens again. Whether one was open. The one
    /// wipe: every way out of a field ends here (see `State::inbox_check`).
    pub fn close_field(&mut self) -> bool {
        self.reply.replace_text("");
        self.change.replace_text("");
        self.credential.replace_text("");
        self.decline.replace_text("");
        self.give_back.replace_text("");
        self.field.take().is_some()
    }

    pub fn field_text(&mut self, field: Field) -> &mut TextEdit {
        match field {
            Field::Reply => &mut self.reply,
            Field::Change => &mut self.change,
            Field::Credential => &mut self.credential,
            Field::Decline => &mut self.decline,
            Field::Return => &mut self.give_back,
            Field::Cannot => &mut self.decline,
        }
    }
}

impl State {
    /// Whether `id` is still the card on top. Every press on a card's control checks it, so a
    /// press that began on one card never acts on the card that replaced it.
    pub fn on_card(&self, id: &str) -> bool {
        self.card().is_some_and(|card| card.id == id)
    }

    /// The card and question on top of the pile while the pile is on screen.
    pub fn face(&self) -> Option<(String, usize)> {
        let shown = self.model.screen == crate::state::Screen::Inbox && !self.inbox_ui.notiert && self.inbox_ui.linked_handoff().is_none();
        self.card().filter(|_| shown).map(|card| (card.id.clone(), self.inbox_ui.step(card)))
    }

    /// The one rule every answer goes through (keys, clicks, the round actions, swipes): the top
    /// card, only once a frame showing it at its current question has been presented. A key or a
    /// release that comes earlier, or after a skipped frame, answers nothing.
    pub fn answerable(&self) -> Option<&InboxItem> {
        let face = self.face()?;
        (self.inbox_ui.shown.as_ref() == Some(&face)).then(|| self.card()).flatten()
    }

    /// Ask Rune to report when the current card and question reach the screen (from `poll`,
    /// which runs before each frame commits, so the report is for the frame that shows them).
    pub fn watch_presented(&mut self, tx: &mut Tx) {
        let face = self.face();
        if face.is_none() || face == self.inbox_ui.shown || face == self.inbox_ui.watching {
            return;
        }
        self.inbox_ui.watching = face.clone();
        tx.after_presented(move |state: &mut State, outcome, _| state.presented(face, &outcome));
    }

    /// Rune's report for a frame drawn while `face` was on top. Only a frame that was presented,
    /// and only while that card and question are still the ones on top, opens the gate; a
    /// skipped frame leaves it closed and the next frame is watched instead.
    pub fn presented(&mut self, face: Option<(String, usize)>, outcome: &rune::PresentedOutcome) {
        if self.inbox_ui.watching == face {
            self.inbox_ui.watching = None;
        }
        if matches!(outcome, rune::PresentedOutcome::Presented(_)) && self.face() == face {
            self.inbox_ui.shown = face;
        }
    }

    /// A drag on the pile begins: it holds the card and question it began on, and only when
    /// they were on screen. A drag that begins before that is refused (and does not move).
    pub fn drag_begin(&mut self) {
        self.drag_face = self.answerable().map(|card| (card.id.clone(), self.inbox_ui.step(card)));
    }

    /// The drag ends: whether its release may act, which needs the same answerable card and
    /// question it began on.
    pub fn drag_release(&mut self) -> bool {
        self.drag_face.take().is_some_and(|(id, step)| self.on_step(&id, step))
    }

    /// Debug scenes and tests, which have no presented frames: the top card counts as seen.
    pub fn assume_presented(&mut self) {
        self.inbox_ui.shown = self.face();
    }

    /// Whether card `id` is answerable and still shows question `step`. A press or release
    /// drawn for an earlier step of a clarification, or for another card, never answers.
    pub fn on_step(&self, id: &str, step: usize) -> bool {
        self.answerable().is_some_and(|card| card.id == id && self.inbox_ui.step(card) == step)
    }

    /// A click on option `index` of question `step` on card `id`, which showed `label`: done
    /// only when all of that still holds, and at once (a click is deliberate, nothing to arm).
    pub fn option_press(&mut self, id: &str, step: usize, index: usize, label: &str, tx: &mut Tx) -> bool {
        if !self.on_step(id, step) {
            return false;
        }
        let Some(item) = self.card().cloned() else { return false };
        match self.card_options(&item).get(index).filter(|option| option.label == label).cloned() {
            Some(option) => self.run_option(item, option, tx),
            None => false,
        }
    }

    /// Keys 1 to 4: the top card's option of that number. A key only arms what cannot be taken
    /// back when that option is meant for a swipe; its number otherwise does it, as on the web.
    pub fn inbox_option(&mut self, index: usize, tx: &mut Tx) -> bool {
        let Some(item) = self.answerable().cloned() else { return false };
        let Some(option) = self.card_options(&item).get(index).cloned() else { return false };
        self.run_option(item, option, tx)
    }

    /// → and ← (and the swipes): the top card's option in that direction. What cannot be taken
    /// back is only armed the first time ("Nochmal"); a second arrow within six seconds does it.
    /// ← on a card without a "no" puts the card at the back.
    pub fn inbox_direct(&mut self, dir: Dir, tx: &mut Tx) -> bool {
        let Some(item) = self.answerable().cloned() else { return false };
        let options = self.card_options(&item);
        let Some(index) = options.iter().position(|option| option.swipe == Some(dir)) else {
            return dir == Dir::Left && self.inbox_skip(&item.id);
        };
        let option = options[index].clone();
        if option.arm && !self.inbox_ui.armed(&item.id, index, tx.clock()) {
            self.inbox_ui.armed = Some((item.id.clone(), index, tx.clock() + ARMED));
            tx.wake_at(tx.clock() + ARMED + 0.05);
            return false;
        }
        self.run_option(item, option, tx)
    }

    /// The card goes to the back of the pile (nothing changes on the server).
    fn inbox_skip(&mut self, id: &str) -> bool {
        if self.model.inbox().len() < 2 {
            return false;
        }
        self.model.skip(id);
        self.inbox_ui.leave_card();
        true
    }

    /// ↓ / J: the next card (this one to the back). ↑ / K: the card before (the last one to the
    /// front); on a clarification, first the question before.
    pub fn inbox_move(&mut self, delta: isize) -> bool {
        let Some(item) = self.answerable().cloned() else { return true };
        if delta > 0 {
            return self.inbox_skip(&item.id);
        }
        if let Some(request) = item.request.as_ref().filter(|_| self.inbox_ui.step(&item) > 0) {
            if let Some(picked) = self.inbox_ui.picked.get_mut(&request.id) {
                picked.pop();
                self.inbox_ui.armed = None;
                return true;
            }
        }
        let pile = self.model.inbox();
        let Some(last) = pile.last().filter(|_| pile.len() > 1).map(|card| card.id.clone()) else { return true };
        self.model.unskip(&last);
        self.model.pile_order.retain(|id| *id != last);
        self.model.pile_order.insert(0, last);
        self.inbox_ui.leave_card();
        true
    }

    /// Does what an option says for `item`. Whether the card left the pile.
    pub fn run_option(&mut self, item: InboxItem, option: CardOption, tx: &mut Tx) -> bool {
        if self.pending.is_some() {
            return false;
        }
        match option.run {
            Run::Request(index) => {
                let (choices, _) = self.request_choices(&item);
                match choices.get(index).filter(|choice| choice.label == option.label).cloned() {
                    // A Notiert row is only taken note of: no step, no receipt over the pile.
                    Some(choice) if item.is_record() => {
                        let edit = RequestEdit { item, reply: choice.reply };
                        self.submit(Edit::Request(Box::new(edit)), Submitted::None, tx);
                        true
                    }
                    Some(choice) => self.run_choice(item, choice, tx),
                    None => false,
                }
            }
            Run::Task(action) => self.act_task(item, action, tx),
            Run::Clear(action) => {
                self.submit(Edit::Clear(item, action), Submitted::Inbox, tx);
                true
            }
            Run::Revert(event) => {
                self.submit(Edit::RevertChange(item, event), Submitted::Inbox, tx);
                true
            }
            Run::Untick => {
                self.inbox_ui.ticked.remove(&item.id);
                false
            }
            Run::Meeting(run) => {
                use crate::api::meetings::MeetingEdit;
                let Some(card) = item.meeting.as_deref() else { return false };
                let id = card.id.clone();
                let edit = match run {
                    crate::card::MeetingRun::Read => MeetingEdit::Read { id },
                    crate::card::MeetingRun::Skip => MeetingEdit::Skip { id },
                    crate::card::MeetingRun::DiscardAll => {
                        let proposals: Vec<String> =
                            card.data.as_ref().map(|m| m.mine().iter().map(|p| p.id.clone()).collect()).unwrap_or_default();
                        if proposals.is_empty() {
                            return false;
                        }
                        MeetingEdit::Discard { id, proposals }
                    }
                };
                self.inbox_ui.armed = None;
                self.meeting_submit(edit, crate::views::meetings::Action::Card, tx);
                true
            }
            Run::Drafts(approve, rows) => {
                let all = rows.len() >= item.rows.len();
                self.inbox_ui.ticked.remove(&item.id);
                self.inbox_ui.armed = None;
                self.submit(Edit::Drafts { card: item, approve, rows }, Submitted::Inbox, tx);
                all
            }
        }
    }

    /// Enter on the pile: a question's recommended answer (→); on any other card, its details.
    /// Always taken: an Enter that moved a clarification on, or that came before the next
    /// question was on screen, ends here and reaches nothing else.
    pub fn inbox_enter(&mut self, tx: &mut Tx) -> bool {
        let Some(item) = self.answerable().cloned() else { return true };
        if item.kind == InboxKind::Request {
            let (choices, _) = self.request_choices(&item);
            if let Some(choice) = choices.into_iter().find(|choice| choice.recommended) {
                self.run_choice(item, choice, tx);
                return true;
            }
        }
        self.toggle_card(tx)
    }

    /// Tick or untick one draft of a burst.
    pub fn tick_draft(&mut self, card: &str, row: &str) {
        let ticked = self.inbox_ui.ticked.entry(card.to_string()).or_default();
        match ticked.iter().position(|id| id == row) {
            Some(at) => {
                ticked.remove(at);
            }
            None => ticked.push(row.to_string()),
        }
        self.inbox_ui.armed = None;
    }

    /// "Alle auswählen" (every draft) or "Keine".
    pub fn tick_all(&mut self, card: &str, all: bool) {
        let rows: Vec<String> = self
            .model
            .data
            .as_ref()
            .and_then(|data| data.inbox.iter().find(|item| item.id == card))
            .map(|item| item.rows.iter().map(|row| row.id.clone()).collect())
            .unwrap_or_default();
        if all {
            self.inbox_ui.ticked.insert(card.to_string(), rows);
        } else {
            self.inbox_ui.ticked.remove(card);
        }
        self.inbox_ui.armed = None;
    }

    /// Tick or untick one key of a key request.
    pub fn tick_key(&mut self, request: &str, key: &str) {
        let off = self.inbox_ui.unticked.entry(request.to_string()).or_default();
        match off.iter().position(|k| k == key) {
            Some(at) => {
                off.remove(at);
            }
            None => off.push(key.to_string()),
        }
        self.inbox_ui.armed = None;
    }

    /// A notification's card on top of the pile, if it still waits there.
    pub fn bring_card(&mut self, id: &str) -> bool {
        self.inbox_ui.notiert = false;
        if self.model.inbox().iter().any(|card| card.id == id) {
            self.model.pile_order.retain(|other| other != id);
            self.model.pile_order.insert(0, id.to_string());
            self.model.unskip(id);
            self.inbox_check();
            return true;
        }
        false
    }

    /// A notification's card: on top if it still waits, else its request by id, the one path
    /// a link takes ([`open_request`](Self::open_request)): how it ended, who answered and where.
    pub fn open_card(&mut self, id: &str, request: Option<String>, tx: &mut Tx) {
        if !self.bring_card(id) && let Some(request) = request {
            self.open_request(&request, tx);
        }
    }

    /// A link to one request (`zack://inbox/<id>`): its card on top of the pile and open, as the
    /// web opens `/inbox?r=<id>`. One that no longer waits (answered, expired, withdrawn) is read
    /// by its id and shown above the pile as it ended.
    pub fn open_request(&mut self, id: &str, tx: &mut Tx) {
        self.inbox_ui.notiert = false;
        self.inbox_ui.linked_collapsed = false;
        self.inbox_ui.linked_change = None;
        self.inbox_ui.linked_detail = None;
        self.inbox_ui.linked_history = None;
        self.inbox_ui.linked = None;
        if let Some(card) = self.request_card(id) {
            self.bring_card(&card);
            if self.inbox_ui.open.as_deref() != Some(card.as_str()) {
                self.toggle_card(tx);
            }
            return;
        }
        self.inbox_ui.linked = Some((id.to_string(), None));
        self.load(crate::api::Page::Request(id.to_string()));
    }

    /// The card of request `id` the Inbox holds now, listed or opened by a link.
    fn request_card(&self, id: &str) -> Option<String> {
        self.model
            .inbox()
            .iter()
            .find(|item| item.request.as_ref().is_some_and(|r| r.id == id && (r.handoff.is_none() || r.asks_you)))
            .map(|item| item.id.clone())
    }

    pub fn linked_loaded(&mut self, id: String, result: crate::api::Result<crate::api::Loaded>) {
        let card = format!("link:{id}");
        let shown = self.model.data.as_ref().and_then(|d| d.linked.as_ref()).is_some_and(|l| l.id == card);
        if self.inbox_ui.linked.as_ref().is_none_or(|(wanted, _)| *wanted != id) {
            // A refresh re-read the card a link opened: it stays while it still asks the person,
            // and leaves once it was answered elsewhere, rerouted or is gone. A failed read keeps it.
            if let (true, Ok(crate::api::Loaded::Requests(rows, _))) = (shown, result) {
                match rows.into_iter().find(|r| r.id == id && r.asks_you) {
                    Some(request) => drop(self.model.link_card(request)),
                    None => self.model.remove_card(&card),
                }
            }
            return;
        }
        let result = result.and_then(|loaded| match loaded {
            crate::api::Loaded::Requests(rows, _) => rows
                .into_iter()
                .find(|r| r.id == id)
                .ok_or_else(|| crate::api::ApiError::local(crate::i18n::messages::inbox_link_missing())),
            _ => Err(crate::api::ApiError::local(crate::i18n::messages::inbox_link_missing())),
        });
        // One that asks the person (the server's `asksYou`) is its ordinary card, on top and
        // open, with its answers; one they only read, or one that ended, is read-only.
        if let Some(request) = result.as_ref().ok().filter(|r| r.asks_you) {
            // A refresh may have listed it while the read was on its way: that card is opened,
            // no second copy made.
            let card = match self.request_card(&id) {
                Some(listed) if listed != card => listed,
                _ => self.model.link_card(request.clone()),
            };
            self.inbox_ui.linked = None;
            self.bring_card(&card);
            self.inbox_ui.open = Some(card);
            self.inbox_ui.detail = None;
            if let Some(num) = request.task { self.load_inbox_detail(Task { num, ..Default::default() }); }
            return;
        }
        if let Some((_, slot)) = self.inbox_ui.linked.as_mut() {
            *slot = Some(result);
        }
        if let Some(num) = self.inbox_ui.linked_handoff().filter(|r| r.has_link_details()).and_then(|r| r.task)
            && self.inbox_ui.linked_detail.as_ref().is_none_or(|(task, _)| task.num != num)
        {
            self.load_inbox_detail(Task { num, ..Default::default() });
        }
    }

    /// "Durchsehen" (and "Zuklappen"): a harvest's drafts shown in place under Notiert, as on
    /// the web. They stay out of the pile and out of the count.
    pub fn review_harvest(&mut self, source: &str) {
        let open = &mut self.inbox_ui.harvests;
        if let Some(at) = open.iter().position(|s| s == source) {
            open.remove(at);
        } else {
            open.push(source.to_string());
        }
    }

    /// "Alle übernehmen", offered only once a harvest's drafts are on screen: all of them on
    /// the person's plan, as one undoable step.
    pub fn accept_harvest(&mut self, source: &str, tx: &mut Tx) {
        if self.pending.is_some() || !self.inbox_ui.harvests.iter().any(|s| s == source) {
            return;
        }
        let items: Vec<InboxItem> = self
            .model
            .harvests()
            .into_iter()
            .find(|(s, _)| s == source)
            .map(|(_, items)| items.into_iter().cloned().collect())
            .unwrap_or_default();
        if !items.is_empty() {
            self.submit(Edit::Records(items), Submitted::None, tx);
        }
    }

    fn me_id(&self) -> String {
        self.model.data.as_ref().map(|d| d.me.id.clone()).unwrap_or_default()
    }

    /// The top card's answers, when it is a request.
    pub fn request_choices(&self, item: &InboxItem) -> (Vec<Choice>, Vec<Field>) {
        let off = item.request.as_ref().and_then(|r| self.inbox_ui.unticked.get(&r.id)).map_or(&[][..], Vec::as_slice);
        let may_grant = self.model.data.as_ref().is_some_and(|data| {
            data.me.autonomy_preset.as_deref() != Some("approval")
        });
        requests::item_choices(item, &self.me_id(), self.inbox_ui.picked(item), off, may_grant)
    }

    /// A key request decided on the Keys page: the same choices (and ticked keys) and the same
    /// write (`request.answer`) as its Inbox card. The approval is armed there too: the first
    /// press asks "Nochmal", a second within six seconds does it.
    pub fn key_page_choice(&mut self, id: &str, index: usize, label: &str, tx: &mut Tx) {
        if self.pending.is_some() {
            return;
        }
        let Some(item) = self.model.data.as_ref().and_then(|d| d.items().find(|i| i.id == id)).cloned() else { return };
        let (choices, _) = self.request_choices(&item);
        let Some(choice) = choices.get(index).filter(|choice| choice.label == label).cloned() else { return };
        if choice.arm && !self.inbox_ui.armed(id, index, tx.clock()) {
            self.inbox_ui.armed = Some((id.to_string(), index, tx.clock() + ARMED));
            tx.wake_at(tx.clock() + ARMED + 0.05);
            return;
        }
        self.inbox_ui.armed = None;
        let edit = RequestEdit { item, reply: choice.reply };
        // As a key write: the overview reloads, so the release shows under its grants.
        self.submit(Edit::Request(Box::new(edit)), Submitted::Keys(crate::views::keys::Action::Write), tx);
    }

    /// "Mit Nachricht ablehnen" on the Keys page: the Inbox card's refusal with a note, the same
    /// write; the overview reloads as after any answer there.
    pub fn key_page_decline(&mut self, id: &str, tx: &mut Tx) {
        if self.pending.is_some() || self.inbox_ui.key_note.as_deref() != Some(id) {
            return;
        }
        let Some(item) = self.model.data.as_ref().and_then(|d| d.items().find(|i| i.id == id)).cloned() else { return };
        let text = self.inbox_ui.key_decline.text.trim().to_string();
        if text.is_empty() || !self.request_choices(&item).1.contains(&Field::Decline) {
            return;
        }
        self.inbox_ui.key_decline.replace_text("");
        self.inbox_ui.key_note = None;
        tx.blur();
        let edit = RequestEdit { item, reply: Reply::KeysDeclined(Some(text)) };
        self.submit(Edit::Request(Box::new(edit)), Submitted::Keys(crate::views::keys::Action::Write), tx);
    }

    /// Whether the card left the pile (a step of a clarification keeps it).
    fn run_choice(&mut self, item: InboxItem, choice: Choice, tx: &mut Tx) -> bool {
        if self.pending.is_some() || self.answerable().is_none_or(|card| card.id != item.id) {
            return false;
        }
        if choice.step {
            if let (Some(request), Reply::Selections(picked)) = (&item.request, &choice.reply) {
                self.inbox_ui.picked.insert(request.id.clone(), picked.clone());
            }
            // The next question is a new face: nothing answers it until it was presented.
            self.inbox_ui.armed = None;
            return false;
        }
        self.send_reply(item, choice.reply, tx);
        true
    }

    /// Send what is typed into one of the card's fields (Enter in the field).
    pub fn request_send(&mut self, field: Field, tx: &mut Tx) {
        let Some(item) = self.card().cloned().filter(|item| item.kind == InboxKind::Request) else {
            return;
        };
        // Only the field that is open on this card sends, and only to this card.
        if self.pending.is_some()
            || self.inbox_ui.field.as_ref().is_none_or(|(id, open)| *id != item.id || *open != field)
        {
            return;
        }
        let edit = self.inbox_ui.field_text(field);
        let reply = match field {
            Field::Credential => {
                if edit.text.is_empty() {
                    return;
                }
                // Moved out of the field, never copied; the field is wiped right away.
                let value = std::mem::take(&mut edit.text);
                edit.replace_text("");
                Reply::Credential(Secret::new(value))
            }
            Field::Reply | Field::Change | Field::Decline | Field::Return | Field::Cannot => {
                let text = edit.text.trim().to_string();
                if text.is_empty() {
                    return;
                }
                edit.replace_text("");
                match field {
                    Field::Change => Reply::Verdict("change", Some(text)),
                    Field::Decline => Reply::KeysDeclined(Some(text)),
                    Field::Return => Reply::Return(text),
                    Field::Cannot => Reply::Verdict("no", Some(text)),
                    _ => Reply::Text(text),
                }
            }
        };
        tx.blur();
        self.send_reply(item, reply, tx);
    }

    fn send_reply(&mut self, item: InboxItem, reply: Reply, tx: &mut Tx) {
        let title = item
            .request
            .as_ref()
            .map(|r| r.question_text(crate::i18n::lang()).into_owned())
            .filter(|q| !q.is_empty())
            .or_else(|| item.task.as_ref().map(|t| t.title.clone()))
            .unwrap_or_else(|| messages::desktop_requests_request().into());
        let edit = RequestEdit { item, reply };
        let text = edit.caption();
        let request = edit.request_id().map(str::to_string);
        self.inbox_ui.receipt = Some(Receipt { request, title, text: text.clone(), sending: true, undo: None });
        self.inbox_ui.leave_card();
        if let Some(request) = edit.request_id() {
            self.inbox_ui.picked.remove(request);
        }
        self.submit(Edit::Request(Box::new(edit)), Submitted::Request(text), tx);
    }

    /// Show the free-text field of the top card (R) and put the caret in it.
    pub fn request_field(&mut self, field: Option<Field>, tx: &mut Tx) -> bool {
        let Some(item) = self.card().cloned().filter(|item| item.kind == InboxKind::Request) else {
            return false;
        };
        let (_, fields) = self.request_choices(&item);
        let Some(field) = field.or_else(|| fields.first().copied()).filter(|f| fields.contains(f)) else {
            return false;
        };
        if self.inbox_ui.field.as_ref().is_some_and(|(id, open)| *id != item.id || *open != field) {
            self.inbox_ui.close_field();
        }
        self.inbox_ui.field = Some((item.id.clone(), field));
        tx.focus_when_shown(field.key(), true);
        true
    }

    /// "Ansehen" on a digest correction too long for the stack: the card opens with that line
    /// first, scrolled to its top.
    pub fn open_card_at(&mut self, line: &str, tx: &mut Tx) {
        let Some(id) = self.card().map(|item| item.id.clone()) else { return };
        if self.inbox_ui.open.as_deref() != Some(id.as_str()) {
            self.toggle_card(tx);
        }
        self.inbox_ui.look_at = Some(line.to_string());
        tx.scroll_into_view(format!("card-title-{id}"));
    }

    /// Enter or a click: open the top card in place, or close it again.
    pub fn toggle_card(&mut self, tx: &mut Tx) -> bool {
        let Some(item) = self.card().cloned() else { return false };
        self.inbox_ui.look_at = None;
        if self.inbox_ui.open.as_deref() == Some(item.id.as_str()) {
            self.inbox_ui.open = None;
            return true;
        }
        self.inbox_ui.open = Some(item.id.clone());
        self.inbox_ui.detail = None;
        // A meeting's proposals open with the fields to word them in.
        if let Some(meeting) = item.meeting.as_ref().and_then(|card| card.data.clone()) {
            self.keep_drafts(&meeting);
        }
        let task = item.task.clone().or_else(|| {
            let num = item.request.as_ref()?.task?;
            Some(Task { num, ..Default::default() })
        });
        if let Some(task) = task { self.load_inbox_detail(task); }
        let _ = tx;
        true
    }

    pub(crate) fn load_inbox_detail(&mut self, task: Task) {
        if let Some(mock) = &mut self.mock {
            let result = crate::live::detail(mock, &task);
            self.inbox_detail(&task.id, &result);
        } else if let Some(worker) = &self.worker {
            worker.send(crate::live::Request::Detail(task));
        }
    }

    /// The detail the worker loaded, when it belongs to the opened card.
    pub fn inbox_detail(&mut self, id: &str, result: &crate::api::Result<(Task, Vec<Comment>)>) {
        if let Ok(detail) = result
            && self.inbox_ui.linked_handoff().filter(|r| r.has_link_details()).and_then(|r| r.task) == Some(detail.0.num)
        {
            self.inbox_ui.linked_detail = Some(detail.clone());
        }
        let Some(open) = self.inbox_ui.open.clone() else { return };
        let belongs = self.model.inbox().into_iter().find(|item| item.id == open).is_some_and(|item| {
            item.task.as_ref().is_some_and(|t| t.id == id)
                || item.request.as_ref().and_then(|r| r.task).is_some_and(|num| result.as_ref().is_ok_and(|(task, _)| task.num == num))
        });
        if belongs && let Ok(detail) = result {
            self.inbox_ui.detail = Some(detail.clone());
        }
    }

    /// O: the task behind the top card in the detail panel.
    pub fn open_card_task(&mut self, tx: &mut Tx) -> bool {
        // A burst stands for many tasks: each opens from its row in the opened card.
        let Some(item) = self.card().cloned().filter(|item| !item.is_burst()) else { return false };
        // A meeting card opens its meeting's page.
        if let Some(card) = &item.meeting {
            let id = card.id.clone();
            self.open_meeting(&id, tx);
            return true;
        }
        // An idea card opens its idea, as the web's card links to `/ideen/I-n`.
        if let Some(idea) = &item.idea {
            self.open_idea(idea.num, tx);
            return true;
        }
        let num = item.task.as_ref().map(|t| t.num).or_else(|| item.request.as_ref()?.task);
        match num {
            Some(num) => {
                self.open_task(num, tx);
                true
            }
            None => false,
        }
    }

    /// N: the pile or the "Notiert" list.
    pub fn toggle_records(&mut self, tx: &mut Tx) {
        self.inbox_ui.notiert = !self.inbox_ui.notiert;
        self.inbox_ui.leave_card();
        tx.blur();
    }

    /// "Alle festschreiben" / "Alle abhaken": every Notiert row's main option at once, as one
    /// undoable step. A harvest is gone through first; "alle" never reaches it blind.
    pub fn keep_all_records(&mut self, tx: &mut Tx) {
        let items: Vec<InboxItem> = self.model.records().into_iter().cloned().collect();
        if items.is_empty() || self.pending.is_some() {
            return;
        }
        self.submit(Edit::Records(items), Submitted::None, tx);
    }

    /// One Notiert row's own button: its main option (`keep`) or its "no", as the web's rows.
    /// The same for a draft of a harvest opened with "Durchsehen".
    pub fn record_action(&mut self, id: &str, keep: bool, tx: &mut Tx) {
        let opened = self
            .model
            .harvests()
            .into_iter()
            .filter(|(source, _)| self.inbox_ui.harvests.contains(source))
            .flat_map(|(_, items)| items);
        let Some(item) = self.model.records().into_iter().chain(opened).find(|item| item.id == id).cloned() else {
            return;
        };
        let option = if keep { self.keep_of(&item) } else { self.drop_of(&item) };
        if let Some(option) = option.filter(|option| !option.step) {
            self.run_option(item, option, tx);
        }
    }

    /// Something that takes the person's attention off the pile: a blocking modal (settings,
    /// palette, picker, help, capture, composer, a form or editor) or the task panel.
    pub fn covers_inbox(&self) -> bool {
        self.settings.is_some()
            || self.panel.is_some()
            || self.palette.is_some()
            || self.picker.is_some()
            || self.shell.help
            || self.capture.visible
            || self.composer
            || self.lists.restore.is_some()
            || self.history_revert_open()
            || self.graph_picker_open()
            || self.project_modal_open()
    }

    /// The one guard over what the Inbox keeps for its top card. Rune runs it after every
    /// handler, before the view commits (`State::poll`), so every way off a card ends here: a
    /// refresh, the rail, another screen or project, Notiert. What no longer belongs to the
    /// card on screen is dropped, a typed credential first of all.
    pub fn inbox_check(&mut self) {
        // An answer taken back: its request waits again, so the receipt no longer holds.
        let back = self.inbox_ui.receipt.as_ref().filter(|r| !r.sending).and_then(|r| r.request.as_deref()).is_some_and(|request| {
            self.model.inbox().iter().any(|card| card.request.as_ref().is_some_and(|r| r.id == request))
        });
        if back {
            self.inbox_ui.receipt = None;
        }
        let shown = self.model.screen == crate::state::Screen::Inbox && !self.inbox_ui.notiert;
        let top = self.card().filter(|_| shown).cloned();
        // The field stays only on the card on screen, only while that card still offers it (a
        // refresh that lost the request's payload takes the field away, and its text), and only
        // while nothing covers it: a modal or the task panel is leaving the card, too.
        let field_kept = !self.covers_inbox()
            && self.inbox_ui.field.as_ref().is_none_or(|(id, field)| {
                top.as_ref().is_some_and(|item| item.id == *id && self.request_choices(item).1.contains(field))
            });
        if !field_kept {
            self.inbox_ui.close_field();
        }
        let top = top.map(|item| item.id);
        let stale = |id: &Option<String>| id.is_some() && *id != top;
        if stale(&self.inbox_ui.open) || self.inbox_ui.armed.as_ref().is_some_and(|(id, ..)| Some(id) != top.as_ref()) {
            self.inbox_ui.leave_card();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{api::Api, mock::Mock};

    fn state() -> (State, Tx) {
        let mut state = State::new();
        let mut mock = Mock::new();
        crate::mock::inbox::fragen(&mut mock);
        state.model.replace(mock.snapshot().unwrap());
        state.mock = Some(mock);
        state.model.show(crate::state::Screen::Inbox);
        state.assume_presented();
        (state, Tx::default())
    }

    #[test]
    fn a_question_is_next_after_people_and_one_key_answers_it() {
        let (mut state, mut tx) = state();
        // What an agent waits on comes first (by deadline), then people before agents: the
        // open requests, then Mara's and Jonas's cards.
        let pile = state.model.inbox();
        let idle = pile.iter().position(|c| !requests::waiting(c)).unwrap();
        assert!(idle > 0 && pile[..idle].iter().all(|c| c.kind == InboxKind::Request));
        let people: Vec<_> = pile[idle..].iter().take(2).map(|c| c.from.clone().unwrap_or_default()).collect();
        assert_eq!(people, ["mara", "jonas"]);
        // Put the question back and show another card; then come round to it again, unshown.
        state.model.skip("in-r1");
        state.assume_presented();
        state.model.skip(&state.card().unwrap().id.clone());
        while state.card().is_some_and(|c| c.id != "in-r1") {
            let id = state.card().unwrap().id.clone();
            state.model.skip(&id);
        }
        let top = state.card().cloned().unwrap();
        assert_eq!(top.kind, InboxKind::Request);
        assert_eq!(top.request.as_ref().unwrap().id, "r1");
        let waiting = state.model.waiting();
        // Not before a frame showed it.
        assert!(!state.inbox_option(1, &mut tx));
        state.assume_presented();
        assert!(state.inbox_option(1, &mut tx));
        assert_eq!(state.model.waiting(), waiting - 1);
        let receipt = state.inbox_ui.receipt.as_ref().unwrap();
        assert!(receipt.text.contains("arbeitet weiter"), "{}", receipt.text);
    }

    #[test]
    fn a_waiting_card_that_arrives_behind_the_pile_is_named_and_f_brings_it_forward() {
        let (mut state, _) = state();
        // Sorted from the start: every waiting card is already in front, nothing to name.
        assert!(state.model.waiting_behind().is_none());
        // The person works in the pile; a question that arrives now joins the end.
        let data = state.model.data.clone().unwrap();
        let mut arrived = data.inbox.iter().find(|c| c.id == "in-r1").cloned().unwrap();
        arrived.id = "in-late".into();
        arrived.card = "request:late".into();
        let mut request = arrived.request.clone().unwrap();
        request.id = "late".into();
        arrived.request = Some(request);
        let mut next = data.clone();
        next.inbox.push(arrived);
        state.model.replace(next);
        assert_eq!(state.model.inbox().last().unwrap().id, "in-late");
        assert_eq!(state.model.waiting_behind().map(|c| c.id.as_str()), Some("in-late"));
        // Put back by the person: not named again.
        state.model.skip("in-late");
        assert!(state.model.waiting_behind().is_none());
        state.model.unskip("in-late");
        state.bring_card("in-late");
        assert_eq!(state.card().unwrap().id, "in-late");
    }

    #[test]
    fn answering_on_the_keys_page_reloads_its_overview() {
        let mut state = State::new();
        let mut mock = Mock::new();
        crate::mock::inbox::stapel(&mut mock);
        state.model.replace(mock.snapshot().unwrap());
        state.mock = Some(mock);
        let mut tx = Tx::default();
        state.keys.overview = None;
        let item = state.model.data.as_ref().unwrap().inbox.iter().find(|i| i.id == "in-k1").cloned().unwrap();
        let (choices, _) = state.request_choices(&item);
        let label = choices[0].label.clone();
        // Armed by the first press, sent by the second.
        state.key_page_choice("in-k1", 0, &label, &mut tx);
        state.key_page_choice("in-k1", 0, &label, &mut tx);
        // The release shows under its collection's grants, not only gone from waiting.
        assert!(state.keys.overview.is_some());
    }

    #[test]
    fn a_notification_for_a_card_that_left_the_pile_says_who_answered_it() {
        let (mut state, mut tx) = state();
        // Answered and cleared: no longer in the snapshot, only on the server.
        state.mock.as_mut().unwrap().handoffs.rows.push((false, serde_json::json!({
            "id": "r-gone", "state": "answered", "answeredBy": "mara", "answeredVia": "slack",
            "answeredAt": "2026-12-09 13:03:00+00",
        })));
        // The link's path: the request read by its id, above the pile as it ended.
        state.open_card("in-gone", Some("r-gone".into()), &mut tx);
        let Some((_, Some(Ok(request)))) = &state.inbox_ui.linked else { panic!("not read") };
        let line = requests::settled_status(request).unwrap();
        assert!(line.contains("@mara") && line.contains("Slack"), "{line}");
    }

    #[test]
    fn a_linked_card_past_the_limit_counts_once_and_leaves_once_answered_elsewhere() {
        let (mut state, mut tx) = state();
        let row = |asks: bool| serde_json::json!({
            "id": "r-far", "state": if asks { "pending" } else { "answered" }, "asksYou": asks,
            "from": "claude-toni", "createdAt": "2026-12-09T08:00:00Z", "deadline": "2099-01-01T00:00:00Z",
            "question": { "question": "Weit hinten?", "options": ["Ja", "Nein"] },
        });
        state.mock.as_mut().unwrap().handoffs.rows.push((false, row(true)));
        // The server counted it past its limit (`waitingLeft`); the link adds no second one.
        let refresh = |state: &mut State| {
            let mut next = state.mock.as_mut().unwrap().snapshot().unwrap();
            next.waiting_left = 1;
            state.snapshot(Ok(next));
        };
        refresh(&mut state);
        let counted = state.model.waiting();
        state.open_card("in-far", Some("r-far".into()), &mut tx);
        assert!(state.model.inbox().iter().any(|c| c.id == "link:r-far"));
        assert_eq!(state.model.waiting(), counted);
        // A refresh reads it again by its id: still asking, it stays, counted once.
        refresh(&mut state);
        assert!(state.model.inbox().iter().any(|c| c.id == "link:r-far"));
        assert_eq!(state.model.waiting(), counted);
        // Answered in Slack meanwhile: the next refresh drops it.
        state.mock.as_mut().unwrap().handoffs.rows.retain(|(_, r)| r["id"] != "r-far");
        state.mock.as_mut().unwrap().handoffs.rows.push((false, row(false)));
        refresh(&mut state);
        assert!(state.model.inbox().iter().all(|c| c.id != "link:r-far"));
    }

    #[test]
    fn a_link_whose_request_a_refresh_listed_meanwhile_opens_the_listed_card() {
        let (mut state, _) = state();
        let mut data = state.model.data.clone().unwrap();
        let mut listed = data.inbox.iter().find(|c| c.id == "in-r1").cloned().unwrap();
        listed.id = "in-near".into();
        listed.card = "request:r-near".into();
        let mut request = listed.request.clone().unwrap();
        request.id = "r-near".into();
        request.asks_you = true;
        listed.request = Some(request.clone());
        // The link asked for r-near by its id; before the answer came, a refresh listed it.
        state.inbox_ui.linked = Some(("r-near".into(), None));
        data.inbox.push(listed);
        state.model.replace(data);
        let cards = state.model.inbox().len();
        let loaded = crate::api::Loaded::Requests(vec![*request], None);
        state.linked_loaded("r-near".into(), Ok(loaded));
        assert_eq!(state.model.inbox().len(), cards);
        assert!(state.model.inbox().iter().all(|c| c.id != "link:r-near"));
        assert_eq!(state.inbox_ui.open.as_deref(), Some("in-near"));
        assert!(state.inbox_ui.linked.is_none());
    }

    #[test]
    fn a_key_request_on_the_keys_page_can_be_declined_with_a_note() {
        let mut state = State::new();
        let mut mock = Mock::new();
        crate::mock::inbox::stapel(&mut mock);
        state.model.replace(mock.snapshot().unwrap());
        state.mock = Some(mock);
        let mut tx = Tx::default();
        state.keys.overview = None;
        state.inbox_ui.key_note = Some("in-k1".into());
        state.inbox_ui.key_decline.replace_text("Bitte erst nächste Woche");
        state.key_page_decline("in-k1", &mut tx);
        assert!(state.model.inbox().iter().all(|c| c.id != "in-k1"));
        assert!(state.inbox_ui.key_decline.text.is_empty() && state.inbox_ui.key_note.is_none());
        assert!(state.keys.overview.is_some());
    }

    #[test]
    fn a_late_request_with_an_earlier_deadline_is_named_when_everything_already_waits() {
        let (mut state, _) = state();
        let mut data = state.model.data.clone().unwrap();
        data.inbox.retain(|card| card.is_record() || requests::waiting(card));
        state.model.replace(data.clone());
        assert!(state.model.waiting_behind().is_none());
        // The person brings a later card forward: no card arrived late, so the line stays quiet.
        let order: Vec<String> = state.model.inbox().iter().rev().map(|c| c.id.clone()).collect();
        state.model.pile_order = order.clone();
        assert!(state.model.waiting_behind().is_none(), "{order:?}");
        // Every card waits; a request due sooner than all of them arrives and joins the end.
        let mut urgent = data.inbox.iter().find(|c| c.id == "in-r1").cloned().unwrap();
        urgent.id = "in-urgent".into();
        urgent.card = "request:urgent".into();
        let mut request = urgent.request.clone().unwrap();
        request.id = "urgent".into();
        request.deadline = "2000-01-01T00:00:00Z".into();
        urgent.request = Some(request);
        data.inbox.push(urgent);
        state.model.replace(data);
        assert_eq!(state.model.inbox().last().unwrap().id, "in-urgent");
        assert_eq!(state.model.waiting_behind().map(|c| c.id.as_str()), Some("in-urgent"));
    }

    fn to_question(state: &mut State) {
        while state.card().is_some_and(|c| c.id != "in-r1") {
            let id = state.card().unwrap().id.clone();
            state.model.skip(&id);
        }
        assert_eq!(state.card().unwrap().id, "in-r1");
        state.assume_presented();
    }

    #[test]
    fn a_press_drawn_for_one_card_never_acts_on_the_next() {
        let (mut state, mut tx) = state();
        // Another card is on top; a press that began on the question (now behind it) or that
        // shows another label does nothing.
        state.model.skip("in-r1");
        assert_ne!(state.card().unwrap().id, "in-r1");
        assert!(!state.option_press("in-r1", 0, 1, "Breit mit Seitenleiste", &mut tx));
        to_question(&mut state);
        assert!(!state.option_press("in-r1", 0, 1, "Schmal, eine Spalte", &mut tx));
        assert_eq!(state.card().unwrap().id, "in-r1");
        // A field opened on another card sends nothing to this one.
        state.inbox_ui.field = Some(("in-74".into(), Field::Reply));
        state.inbox_ui.reply.replace_text("Falsche Karte");
        state.request_send(Field::Reply, &mut tx);
        assert_eq!(state.card().unwrap().id, "in-r1");
        assert!(state.option_press("in-r1", 0, 1, "Breit mit Seitenleiste", &mut tx));
        assert_ne!(state.card().unwrap().id, "in-r1");
    }

    #[test]
    fn enter_sends_the_recommended_answer_and_opens_other_cards() {
        let (mut state, mut tx) = state();
        // Mara's assignment has no recommended answer: Enter opens it.
        state.bring_card("in-74");
        state.assume_presented();
        assert!(state.inbox_enter(&mut tx));
        assert_eq!(state.inbox_ui.open.as_deref(), Some("in-74"));
        state.inbox_ui.leave_card();
        to_question(&mut state);
        assert!(state.inbox_enter(&mut tx));
        let receipt = state.inbox_ui.receipt.as_ref().unwrap();
        assert!(receipt.text.starts_with("„Breit mit Seitenleiste“"), "{}", receipt.text);
    }

    #[test]
    fn a_cancelled_or_left_credential_is_wiped() {
        let (mut state, mut tx) = state();
        while state.card().is_some_and(|c| c.id != "in-r4") {
            let id = state.card().unwrap().id.clone();
            state.model.skip(&id);
        }
        assert!(state.request_field(Some(Field::Credential), &mut tx));
        state.inbox_ui.credential.replace_text("s3cret-value");
        state.page_escape(&mut tx);
        assert!(state.inbox_ui.field.is_none());
        assert!(state.inbox_ui.credential.text.is_empty());
        assert!(state.request_field(Some(Field::Credential), &mut tx));
        state.inbox_ui.credential.replace_text("s3cret-value");
        state.show(crate::state::Screen::Today, &mut tx);
        assert!(state.inbox_ui.credential.text.is_empty());
    }

    #[test]
    fn a_slot_delivery_takes_only_the_private_field_and_names_it() {
        let (state, _) = state();
        let mut card = state.model.inbox().into_iter().find(|c| c.id == "in-r5").cloned().unwrap();
        let (choices, fields) = state.request_choices(&card);
        assert!(choices.is_empty());
        assert_eq!(fields, vec![Field::Credential]);
        let me = state.me_id();
        let request = card.request.as_mut().unwrap();
        request.to = Some("toni".into());
        request.target_id = Some(me.clone());
        request.reviewer_id = Some(me);
        request.decision = Some("once".into());
        request.handoff.as_mut().unwrap().recovered_run_id = Some("rehearsal".into());
        assert_eq!(state.request_choices(&card).1, [Field::Credential, Field::Return]);
        let edit = RequestEdit { item: card, reply: Reply::Credential(Secret::new("x".into())) };
        assert!(edit.caption().contains("„lantern-test“"), "{}", edit.caption());
    }

    #[test]
    fn taking_an_answer_back_drops_its_receipt() {
        let (mut state, mut tx) = state();
        to_question(&mut state);
        assert!(state.inbox_option(1, &mut tx));
        assert!(state.inbox_ui.receipt.as_ref().is_some_and(|r| !r.sending));
        state.undo_last(&mut tx);
        assert!(state.model.inbox().iter().any(|c| c.id == "in-r1"));
        assert!(state.inbox_ui.receipt.is_none());
    }

    #[test]
    fn drafts_the_own_agent_took_from_one_source_are_one_line_under_notiert() {
        // Toni's own agent proposes them, so they wait for nobody (`ownAgentDraft`): one
        // harvest line under Notiert, no card and no count.
        let (state, _) = state();
        assert!(state.model.inbox().iter().all(|c| !c.row_ids().iter().any(|id| id == "in-81" || id == "in-82")));
        let harvests = state.model.harvests();
        let (_, rows) = harvests.iter().find(|(source, _)| source == "transkript-workshop").unwrap();
        assert_eq!(rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ["in-81", "in-82"]);
        // Its single draft for Toni without a source is a line of its own (`drafts:<agent>`).
        assert!(harvests.iter().any(|(source, rows)| source == "drafts:claude-toni" && rows.len() == 1));
    }

    /// A two-step clarification on top of the pile, as `request.clarify` makes it.
    fn clarification(state: &mut State) -> String {
        to_question(state);
        let data = state.model.data.as_mut().unwrap();
        let card = data.inbox.iter_mut().find(|c| c.id == "in-r1").unwrap();
        let request = card.request.as_mut().unwrap();
        request.clarify = Some(vec![
            requests::Clarify { question: "Welche Breite?".into(), options: vec!["Schmal".into(), "Breit".into()], recommended: "Breit".into() },
            requests::Clarify { question: "Mit Seitenleiste?".into(), options: vec!["Ja".into(), "Nein".into()], recommended: "Nein".into() },
        ]);
        "in-r1".into()
    }

    #[test]
    fn enter_on_a_clarification_moves_on_and_the_next_question_shows_before_anything_answers_it() {
        let (mut state, mut tx) = state();
        let id = clarification(&mut state);
        // Enter takes the first step's recommended answer and is consumed.
        assert!(state.inbox_enter(&mut tx));
        assert_eq!(state.inbox_ui.picked.get("r1").map(Vec::as_slice), Some(&["Breit".to_string()][..]));
        let second = Some((id.clone(), 1));
        assert_eq!(state.face(), second);
        // Until a frame showing the second question is presented, nothing answers it: not
        // Enter, not a number key, not → or a click, not a swipe.
        let nothing_answers = |state: &mut State, tx: &mut Tx| {
            assert!(state.inbox_enter(tx));
            assert!(!state.inbox_option(0, tx));
            assert!(!state.inbox_direct(crate::card::Dir::Right, tx));
            assert!(!state.option_press(&id, 1, 1, "Nein", tx));
            state.drag_begin();
            assert!(!state.drag_release());
            assert!(state.inbox_ui.receipt.is_none() && state.on_card(&id));
        };
        nothing_answers(&mut state, &mut tx);
        // A frame that was skipped (Metal dropped it, the window hid) opens nothing.
        state.presented(second.clone(), &rune::PresentedOutcome::Discarded);
        nothing_answers(&mut state, &mut tx);
        // A report for the first question, arriving late, opens nothing either.
        state.presented(Some((id.clone(), 0)), &rune::PresentedOutcome::Presented(None));
        nothing_answers(&mut state, &mut tx);
        // A drag begun while the gate was closed stays refused after the frame is presented.
        state.drag_begin();
        state.presented(second.clone(), &rune::PresentedOutcome::Presented(None));
        assert!(!state.drag_release());
        // A press drawn for the first step (its key path, its label) does nothing on the second.
        assert!(!state.option_press(&id, 0, 1, "Breit", &mut tx));
        assert!(!state.option_press(&id, 0, 1, "Nein", &mut tx));
        assert!(state.on_card(&id) && state.inbox_ui.receipt.is_none());
        // A drag begun on the second question, now on screen, may act on release.
        state.drag_begin();
        assert!(state.drag_release());
        assert!(state.option_press(&id, 1, 1, "Nein", &mut tx));
        assert!(!state.on_card(&id));
        let receipt = state.inbox_ui.receipt.as_ref().unwrap();
        assert!(receipt.text.contains("Nein"), "{}", receipt.text);
        // The card that came up next is not answerable before its own frame.
        assert!(state.answerable().is_none());
    }

    #[test]
    fn a_credential_is_wiped_when_a_modal_or_the_task_panel_covers_it() {
        let (mut state, mut tx) = state();
        let open = |state: &mut State, tx: &mut Tx| {
            state.bring_card("in-r4");
            state.assume_presented();
            assert!(state.request_field(Some(Field::Credential), tx));
            state.inbox_ui.credential.replace_text("s3cret-value");
        };
        let wiped = |state: &State| state.inbox_ui.credential.text.is_empty() && state.inbox_ui.field.is_none();
        // Einstellungen from the rail, closed again.
        open(&mut state, &mut tx);
        state.open_settings(&mut tx);
        state.inbox_check();
        state.close_settings(&mut tx);
        assert!(wiped(&state));
        // The command palette.
        open(&mut state, &mut tx);
        state.open_palette(&mut tx);
        assert!(state.palette.is_some());
        state.inbox_check();
        state.palette = None;
        assert!(wiped(&state));
        // The task panel.
        open(&mut state, &mut tx);
        let num = state.model.data.as_ref().unwrap().tasks[0].num;
        state.open_task(num, &mut tx);
        assert!(state.panel.is_some());
        state.inbox_check();
        assert!(wiped(&state));
    }

    #[test]
    fn a_typed_credential_is_wiped_on_every_way_off_its_card() {
        let (mut state, mut tx) = state();
        let open = |state: &mut State, tx: &mut Tx| {
            state.show(crate::state::Screen::Inbox, tx);
            while state.card().is_some_and(|c| c.id != "in-r4") {
                let id = state.card().unwrap().id.clone();
                state.model.skip(&id);
            }
            assert!(state.request_field(Some(Field::Credential), tx));
            state.inbox_ui.credential.replace_text("s3cret-value");
        };
        let wiped = |state: &State| state.inbox_ui.credential.text.is_empty() && state.inbox_ui.field.is_none();
        // A project in the rail.
        open(&mut state, &mut tx);
        let slug = state.model.data.as_ref().unwrap().projects[0].slug.clone();
        state.show_project(&slug, &mut tx);
        assert!(wiped(&state));
        // A screen changed without `show` (the wiki opens itself this way): the guard that runs
        // after every handler catches it.
        open(&mut state, &mut tx);
        state.model.show(crate::state::Screen::Wiki);
        state.inbox_check();
        assert!(wiped(&state));
        // Escape cancels the credential field without closing the card.
        open(&mut state, &mut tx);
        state.toggle_card(&mut tx);
        state.page_escape(&mut tx);
        assert!(wiped(&state));
        assert_eq!(state.inbox_ui.open.as_deref(), Some("in-r4"));
        // A refresh that comes back without the request's payload.
        open(&mut state, &mut tx);
        let data = state.model.data.as_mut().unwrap();
        data.inbox.iter_mut().find(|c| c.id == "in-r4").unwrap().request = None;
        state.inbox_check();
        assert!(wiped(&state));
        // The window closing.
        let (mut state, mut tx) = self::state();
        open(&mut state, &mut tx);
        let _ = State::close_requested(&mut state, &mut tx);
        assert!(wiped(&state));
    }

    #[test]
    fn a_successful_undo_drops_its_receipt_whatever_the_refresh_brings() {
        let (mut state, mut tx) = state();
        to_question(&mut state);
        assert!(state.inbox_option(1, &mut tx));
        let receipt = state.inbox_ui.receipt.clone().unwrap();
        assert!(!receipt.sending && receipt.undo.is_some());
        // The undo went through; no refresh followed (or it failed).
        state.finish_undo(None);
        assert!(state.inbox_ui.receipt.is_none());
    }

    #[test]
    fn a_notification_brings_its_card_to_the_top() {
        let (mut state, mut tx) = state();
        state.inbox_ui.notiert = true;
        state.go_to(crate::desktop::notification_target(None, None).or_card(Some("in-r3"), None), &mut tx);
        assert!(!state.inbox_ui.notiert);
        assert_eq!(state.card().unwrap().id, "in-r3");
    }

    #[test]
    fn records_are_not_in_the_pile_and_not_counted() {
        let (state, _) = state();
        let records = state.model.records();
        assert!(!records.is_empty());
        let pile = state.model.inbox();
        assert!(records.iter().all(|r| pile.iter().all(|p| p.id != r.id)));
        assert_eq!(state.model.waiting(), pile.len());
    }

    #[test]
    fn a_credential_leaves_the_field_when_it_is_sent() {
        let (mut state, mut tx) = state();
        // Bring the card that asks for a credential to the top.
        while state.card().is_some_and(|c| !state.request_choices(c).1.contains(&Field::Credential)) {
            let id = state.card().unwrap().id.clone();
            state.model.skip(&id);
        }
        assert!(state.request_field(Some(Field::Credential), &mut tx));
        state.inbox_ui.credential.replace_text("s3cret-value");
        state.request_send(Field::Credential, &mut tx);
        assert!(state.inbox_ui.credential.text.is_empty());
        assert!(!format!("{:?}", state.inbox_ui.receipt).contains("s3cret-value"));
    }

    #[test]
    fn an_approval_needs_a_second_key() {
        let (mut state, mut tx) = state();
        while state.card().is_some_and(|c| c.request.as_ref().is_none_or(|r| r.approval.is_none())) {
            let id = state.card().unwrap().id.clone();
            state.model.skip(&id);
        }
        state.assume_presented();
        let id = state.card().unwrap().id.clone();
        assert!(!state.inbox_direct(crate::card::Dir::Right, &mut tx), "the first → only arms");
        assert_eq!(state.card().unwrap().id, id);
        assert!(state.inbox_direct(crate::card::Dir::Right, &mut tx));
        assert_ne!(state.card().map(|c| c.id.clone()), Some(id));
    }
}

#[cfg(test)]
mod pile_tests {
    use crate::{State, api::Api, mock::Mock};
    use rune::Tx;

    #[test]
    fn an_undone_card_is_on_top_again() {
        // As the app starts: the first snapshot is the pile's order.
        let mut state = State::new();
        let mut mock = Mock::new();
        state.model = crate::state::Model::default();
        state.model.replace(mock.snapshot().unwrap());
        state.mock = Some(mock);
        state.model.show(crate::state::Screen::Inbox);
        let mut tx = Tx::default();
        state.assume_presented();
        let top = state.card().unwrap().id.clone();
        assert!(state.inbox_direct(crate::card::Dir::Right, &mut tx));
        assert_ne!(state.card().map(|c| c.id.clone()), Some(top.clone()));
        state.undo_last(&mut tx);
        let order: Vec<_> = state.model.inbox().iter().map(|c| c.id.clone()).collect();
        assert_eq!(state.card().map(|c| c.id.clone()), Some(top), "{order:?} / {:?}", state.model.pile_order);
    }
}
