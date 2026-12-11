use super::*;
use super::inbox_cards as cards;
use crate::{
    CARD_WAKE, Flight,
    api::{InboxItem, InboxKind},
    card::{CardOption, Dir, Tone},
    i18n::messages as m,
    requests::{self, Sender},
    state::eyebrow,
};
use rune::{Drag, Live, Phase, ScrollSpec, Spring, SpringPair};

const DURATION: f64 = 0.42;
/// A card is as tall as everything on it (title, text, options, footer), from a short
/// assignment up to four answer options, and never taller than the window leaves room for.
/// Only what still does not fit scrolls inside it.
const CARD_MIN: f32 = 200.0;
const CARD_MAX: f32 = 468.0;
/// An opened card makes room for its whole text, still inside the window.
const CARD_OPEN: f32 = 640.0;
const WIDTH: f32 = 560.0;
const THRESHOLD: f32 = 96.0;

pub fn view(state: &State, look: Look, window: (f32, f32)) -> El {
    let cards = state.model.inbox();
    // The server's count (`waitingCards`): every blocker card, the time weeks included.
    let waiting = state.model.waiting();
    let mut squares = row().gap(4.0).pb(6.0);
    for index in 0..waiting.min(12) {
        squares = squares.child(
            el().size(11.0, 11.0)
                .radius(3.0)
                .fill(if index == 0 { contrast().alpha(0.5) } else { contrast().alpha(0.08) })
                .border(1.0, contrast().alpha(0.12)),
        );
    }
    let lede = match waiting {
        0 => crate::i18n::messages::inbox_nothing().to_string(),
        n => crate::i18n::messages::inbox_waiting(n as i64),
    };
    let head = header(m::inbox_title(), Some(lede), Some(squares));
    if state.inbox_ui.gallery {
        return gallery(state, look, head);
    }
    // An agent waits on a card behind the pile: one quiet line beside the tabs (it takes no
    // height from the card), F or a click brings it forward.
    let mut switch = cards::switch(state);
    if let Some(waiting) = state.model.waiting_behind().filter(|_| !state.inbox_ui.notiert) {
        let id = waiting.id.clone();
        let who = waiting.request.as_ref().map_or(crate::i18n::messages::inbox_waiting_an_agent().to_string(), |r| format!("@{}", r.who()));
        switch = switch.child(
            row().key("inbox-waiting").role("button").label(crate::i18n::messages::inbox_waiting_forward()).focusable(true).press_on_return()
                .grow(1.0).min_w(0.0).h(32.0).px(10.0).gap(10.0).center_y().radius(999.0)
                .hover_fill(fill_2())
                .child(el().size(6.0, 6.0).radius(3.0).fill(glut()))
                .child(label(crate::i18n::messages::inbox_waiting_line(&cards::title(waiting), &who), META_STRONG, text_2()).grow(1.0).min_w(0.0).truncate())
                .child(keycap("F"))
                .child(label(crate::i18n::messages::inbox_waiting_forward(), META_STRONG, text_2()))
                .on_press_tx(move |state: &mut State, _| { state.bring_card(&id); }),
        );
    }
    let column = col()
        .key("inbox")
        .w_full()
        .max_w(WIDTH + 32.0)
        .grow(1.0)
        .min_h(0.0)
        .child(head)
        .child(switch);
    if state.inbox_ui.notiert {
        return wrap(column.child(cards::records(state, look)));
    }
    // A read-only handover can expand above the pile. Scroll the two together so
    // its fields never squeeze the next card into its own controls.
    let reading_handoff = matches!(&state.inbox_ui.linked, Some((_, Some(Ok(r)))) if r.handoff.is_some());
    let finish = |body: Vec<El>| {
        if reading_handoff {
            wrap(column.child(col().key("inbox-linked-scroll").w_full().grow(1.0).min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false }).child(col().w_full().children(body))))
        } else {
            wrap(column.children(body))
        }
    };
    let mut body: Vec<_> = cards::linked(state).into_iter().collect();
    body.extend(cards::receipt(state));
    body.extend(super::time::inbox_time(state));
    let Some(item) = cards.first().copied() else {
        let mut empty = super::empty(m::web_inbox_all_done(), "inbox-empty");
        if let Some(flight) = &state.flight {
            empty = col()
                .w_full()
                .child(col().w_full().h(CARD_MIN).px(16.0).child(outgoing(state, flight)))
                .child(empty);
        }
        if state.undo.is_some() {
            empty = empty.child(row().w_full().justify_center().child(undo()));
        }
        body.push(empty);
        return finish(body);
    };
    // The card sits in the flow and sizes the stack; the cards behind it peek out underneath.
    let mut stack = col().key("inbox-stack").w_full().min_h(0.0).shrink().px(16.0).pb(26.0);
    for (depth, inset) in [(2usize, 32.0), (1, 16.0)] {
        if cards.len() > depth {
            stack = stack.child(tile(
                el().pin(Some(16.0 + inset), Some(0.0), Some(16.0 + inset), Some(26.0 - inset * 0.8))
                    .radius(26.0),
            )
            .opacity(1.0 - depth as f32 * 0.25));
        }
    }
    let mut card = card_face(state, item, true, look, Some(window))
        .w_full()
        .shrink()
        .key(format!("card-{}", item.id))
        .live_offset(state.drag.smooth(Spring::new(0.24, 0.0)))
        .on_drag(move |state: &mut State, drag, tx| drag_card(state, drag, tx, look.reduced));
    if !look.reduced {
        card = card.transition(
            Transition::offset(0.0, 16.0)
                .combined(Transition::scale(0.97))
                .springs(SpringPair::new(Spring::new(0.34, 0.18), Spring::NONE)),
        );
    }
    let id = item.id.clone();
    stack = stack.child(super::context::with_menu(
        card.focusable(true).role("group").label(m::desktop_inbox_card_label()),
        move |state| context_items(state, &id),
    ));
    if let Some(flight) = &state.flight {
        stack = stack.child(outgoing(state, flight));
    }
    // Keyed by the card and its question: a press that began on one card's option, or on one
    // step of a clarification, never lands on the next.
    let options = state.card_options(item);
    body.push(stack);
    if !options_inside(state, item) {
        body.push(option_bar(state, item, &options));
    }
    body.push(hints(state, item, &options, cards.len()));
    finish(body)
}

/// Whether the card shows its options as rows inside it (a question's answers): then the bar
/// under the card stays empty.
fn options_inside(state: &State, item: &InboxItem) -> bool {
    if item.kind == InboxKind::Request {
        let (choices, _) = state.request_choices(item);
        return choices.len() > 1
            && item.request.as_ref().is_some_and(|r| {
                matches!(r.form(), requests::Form::Ask | requests::Form::Clarify | requests::Form::Prompt)
                    && r.key_review().is_none()
            });
    }
    question(item)
}

/// A task card that asks one of its options.
fn question(item: &InboxItem) -> bool {
    matches!(item.kind, InboxKind::Answer | InboxKind::Assigned)
        && item.task.as_ref().is_some_and(|t| t.answer.is_none() && t.options.as_ref().is_some_and(|o| !o.is_empty()))
}

/// The card's options under it, numbered as 1 to 4 choose them, with the arrow of the one a
/// swipe in that direction takes.
fn option_bar(state: &State, item: &InboxItem, options: &[CardOption]) -> El {
    let mut bar = row()
        .key(format!("inbox-options-{}-{}", item.id, state.inbox_ui.step(item)))
        .w_full()
        .pt(18.0)
        .px(16.0)
        .gap(10.0)
        .justify_center()
        .flex_wrap();
    for (index, option) in options.iter().enumerate() {
        bar = bar.child(option_button(state, item, index, option));
    }
    bar
}

fn arrow(dir: Dir) -> &'static str {
    match dir {
        Dir::Right => "→",
        Dir::Left => "←",
    }
}

/// One option as a button: its number, its label (or "Nochmal →" while armed), its hint and
/// its arrow. A click does it at once, as on the web.
pub(super) fn option_button(state: &State, item: &InboxItem, index: usize, option: &CardOption) -> El {
    let armed = state.inbox_ui.armed(&item.id, index, state.shell.clock);
    let (fill, border, color) = match option.tone {
        Tone::Primary => (strom().alpha(0.22), strom().alpha(0.7), text_1()),
        Tone::Danger => (glut().alpha(0.14), glut().alpha(0.6), glut_ink()),
        Tone::Plain => (fill_1(), line_strong(), text_1()),
    };
    let caption = match option.swipe.filter(|_| armed) {
        Some(dir) => m::desktop_inbox_again_arrow(arrow(dir)),
        None => option.label.clone(),
    };
    let mut button = row()
        .key(format!("inbox-option-{}", index + 1))
        .h(44.0)
        .px(14.0)
        .gap(9.0)
        .center_y()
        .radius(999.0)
        .fill(fill)
        .border(if armed { 1.6 } else { 1.0 }, if armed { strom() } else { border })
        .child(keycap(&(index + 1).to_string()))
        .child(label(caption, STRONG, color).max_w(220.0).truncate());
    if let Some(hint) = option.hint.as_deref().filter(|_| !armed) {
        button = button.child(label(hint, META, text_3()).max_w(140.0).truncate());
    }
    if let Some(dir) = option.swipe {
        button = button.child(keycap(arrow(dir)));
    }
    let (id, step, shown) = (item.id.clone(), state.inbox_ui.step(item), option.label.clone());
    button
        .role("button")
        .label(option.label.clone())
        .focusable(true)
        .press_on_return()
        .press_scale(0.97)
        .hover_fill(fill_2())
        .focus_ring(2.0, 3.0, strom().alpha(0.7))
        .disabled(state.pending.is_some())
        .on_press_tx(move |state: &mut State, tx| {
            state.option_press(&id, step, index, &shown, tx);
        })
}

/// The keys of the pile, as the web lists them under its card.
fn hints(state: &State, item: &InboxItem, options: &[CardOption], cards: usize) -> El {
    let mut hints = row().w_full().pt(16.0).gap(14.0).justify_center().flex_wrap();
    if options.len() > 1 {
        hints = hints.child(shortcut(&format!("1 – {}", options.len()), m::desktop_inbox_option_hint()));
    }
    if let Some(right) = options.iter().find(|o| o.swipe == Some(Dir::Right)) {
        hints = hints.child(shortcut(&crate::keys::hint_at("inbox.decide", 0), &right.label));
    }
    match options.iter().find(|o| o.swipe == Some(Dir::Left)) {
        Some(left) => hints = hints.child(shortcut(&crate::keys::hint_at("inbox.decide", 1), &left.label)),
        None if cards > 1 => hints = hints.child(shortcut(&crate::keys::hint_at("inbox.decide", 1), m::desktop_inbox_to_back())),
        None => {}
    }
    if cards > 1 {
        hints = hints.child(shortcut(&format!("{} {}", crate::keys::hint_at("inbox.move", 0), crate::keys::hint_at("inbox.move", 2)), m::desktop_inbox_next_card()));
    }
    let open = state.inbox_ui.open.as_deref() == Some(item.id.as_str());
    let recommended = item.kind == InboxKind::Request && state.request_choices(item).0.iter().any(|c| c.recommended);
    hints = hints.child(shortcut(&crate::keys::hint_at("inbox.card", 0), if recommended { m::web_inbox_recommended() } else if open { m::common_close() } else { m::web_inbox_details() }));
    if recommended {
        hints = hints.child(shortcut(&crate::keys::hint_at("inbox.card", 1), if open { m::common_close() } else { m::web_inbox_details() }));
    }
    if let Some(field) = state.request_choices(item).1.first().filter(|_| item.kind == InboxKind::Request) {
        hints = hints.child(shortcut(&crate::keys::hint_at("inbox.card", 2), if *field == requests::Field::Reply { m::desktop_requests_reply() } else { field.caption() }));
    }
    if !item.is_burst() && (item.task.is_some() || item.request.as_ref().and_then(|r| r.task).is_some()) {
        hints = hints.child(shortcut(&crate::keys::hint_at("inbox.card", 3), m::web_inbox_open()));
    }
    if state.undo.is_some() {
        hints = hints.child(undo());
    }
    hints
}

pub(super) fn context_items(state: &State, id: &str) -> Vec<super::context::Item> {
    use super::context::{Item, references};
    let Some(item) = state.card().filter(|item| item.id == id) else {
        return vec![];
    };
    let mut items = Vec::new();
    if let Some(task) = &item.task {
        let num = task.num;
        items.push(Item::new(m::desktop_task_detail_open_task(), move |s, tx| s.open_task(num, tx)));
    }
    // The card's own options, each checked against the card and label it was drawn for.
    let mut danger = Vec::new();
    if state.pending.is_none() {
        let step = state.inbox_ui.step(item);
        for (index, option) in state.card_options(item).into_iter().enumerate() {
            let (id, shown) = (id.to_owned(), option.label.clone());
            let entry = Item::new(option.label.clone(), move |s, tx| {
                s.option_press(&id, step, index, &shown, tx);
            });
            if option.tone == Tone::Danger {
                danger.push(entry.danger());
            } else {
                items.push(entry);
            }
        }
    }
    let path = item
        .task
        .as_ref()
        .map_or_else(|| "/inbox".into(), |task| format!("/inbox?t={}", task.num));
    items.extend(references(id.to_owned(), path));
    items.extend(danger);
    items
}

fn wrap(column: El) -> El {
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(28.0)
        .items_center()
        .child(column)
}

/// What a window keeps from the card's scrolling content at the card's tallest: the header and
/// tabs above the stack, the option bar and key hints below it, the card's padding, sender line
/// and footer. Measured at 427 points; a little more keeps the estimate on the safe side.
const CHROME: f32 = 440.0;

/// How much of a card's content the person sees at once, when the card is as tall as the window
/// allows, and how wide a digest line's text is next to its badge and its button.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    pub height: f32,
    pub line_width: f32,
    /// The width of the card's own text, inside its padding.
    pub text_width: f32,
}

impl Room {
    pub fn of(window: (f32, f32)) -> Self {
        // The rail takes up to 240 points; the page keeps 28 on each side, the stack 16.
        let card = WIDTH.min(window.0 - 240.0 - 88.0).max(320.0);
        Self { height: (window.1 - CHROME).max(0.0), line_width: card - 44.0 - 90.0 - 20.0 - 120.0, text_width: card - 44.0 }
    }
}

fn card_face(state: &State, item: &InboxItem, interactive: bool, look: Look, window: Option<(f32, f32)>) -> El {
    let data = state.model.data.as_ref();
    let open = interactive && state.inbox_ui.open.as_deref() == Some(item.id.as_str());
    let sender = data.map_or(Sender::System, |d| requests::sender(item, d));
    // A nightly correction is read whole before it is taken over: its card grows to the window
    // (beyond that its content scrolls, with no fade over the text).
    // An opened meeting card is read the same way: its proposals are accepted only where they are
    // in view.
    let correcting = item.digest.as_ref().is_some_and(|d| d.lines.iter().any(|l| l.correction.is_some() && !l.resolved))
        || (open && item.meeting.as_ref().is_some_and(|m| m.open() > 0));
    let tallest = match (window, correcting) {
        (Some((_, height)), true) => height,
        _ if open => CARD_OPEN,
        _ => CARD_MAX,
    };
    let mut card = sheet(
        col()
            .min_h(CARD_MIN)
            .max_h(tallest)
            .radius(26.0)
            .padding(22.0)
            .gap(14.0),
        false,
    );
    // The card's own light: from the top, in the project's colour when it has one.
    let project = item
        .task
        .as_ref()
        .and_then(|task| data.and_then(|d| d.project(task)))
        .or_else(|| {
            let num = item.request.as_ref()?.task?;
            let task = data?.tasks.iter().find(|t| t.num == num)?;
            data?.project(task)
        });
    let sheen = project.map_or(hex("#8fa8ff"), |p| project_hue(data, p));
    card = card.radial_gradient(
        [0.5, -0.2],
        [520.0, 260.0],
        [(0.0, sheen.alpha(if plain() { 0.0 } else { 0.14 })), (1.0, Color::TRANSPARENT)],
    );
    // An agent's card carries the agent shimmer on its edge; a draft is dashed.
    if sender.agent() {
        card = card.border_gradient(1.2, hex(SCHIMMER[0]).alpha(0.7), hex(SCHIMMER[2]).alpha(0.35));
    }
    if item.kind == InboxKind::Draft {
        card = card.border(1.2, contrast().alpha(0.3)).border_dash(5.0, 5.0);
    }
    if matches!(item.kind, InboxKind::Expiry | InboxKind::ExperimentDue) {
        card = card.border(1.0, glut().alpha(0.5));
    }
    let eyebrow_color = match item.kind {
        InboxKind::Expiry => glut(),
        _ if sender.agent() => hex(SCHIMMER[0]),
        _ => text_2(),
    };
    let caption = if item.is_burst() {
        m::web_inbox_drafts_eyebrow()
    } else if item.kind == InboxKind::Request {
        requests::eyebrow(item.request.as_deref())
    } else if item.meeting.as_ref().is_some_and(|m| m.late) {
        m::web_inbox_meeting_late()
    } else {
        eyebrow(item.kind)
    };
    card = card.child(cards::sender_head(state, item, caption, eyebrow_color));
    // Sized by its content (no grow: that would zero its flex basis), shrinking only when the
    // card reaches its maximum or the window's height.
    let mut content = col()
        .key(format!("card-content-{}", item.id))
        .w_full()
        .min_h(0.0)
        .shrink()
        .gap(12.0)
        .scroll(ScrollSpec { stick_bottom: false });
    if !correcting {
        content = content.scroll_edge_fade(24.0);
    }
    // One line on the face; the opened card has it in full. A card with a correction to read
    // gives that line's room to the correction.
    if let Some(why) = cards::why_line(item, data).filter(|_| !open && !correcting) {
        content = content.child(label(why, META, text_2()).w_full().truncate());
    }
    content = content.child(label(cards::title(item), CARD, text_1()).key(format!("card-title-{}", item.id)).w_full().wrap());
    content = content.child(cards::body(state, item, interactive, open, window.map(Room::of)));
    let _ = look;
    // A short card keeps its footer at the bottom.
    card.child(content).child(el().grow(1.0)).child(footer(state, item))
}

/// What is needed from you, and the task's reference.
fn footer(state: &State, item: &InboxItem) -> El {
    let mut footer = row().w_full().gap(8.0).center_y();
    if let Some(ask) = cards::ask_line(state, item) {
        footer = footer.child(label(ask, META_STRONG, text_2()).grow(1.0).min_w(0.0).wrap());
    } else {
        footer = footer.child(el().grow(1.0));
    }
    let reference = if item.is_burst() {
        None
    } else {
        item.task.as_ref().map(|t| t.reference())
            .or_else(|| item.idea.as_ref().map(|idea| format!("I-{}", idea.num)))
            .or_else(|| item.request.as_ref().and_then(|r| r.task).map(|num| format!("Z-{num}")))
    };
    if let Some(reference) = reference {
        footer = footer.child(label(reference, MONO, text_3()));
    }
    footer
}

/// Debug scenes only: the first card of a person, of one of your agents and of a colleague's
/// agent side by side, to compare how a sender reads at a glance.
fn gallery(state: &State, look: Look, head: El) -> El {
    let Some(data) = state.model.data.as_ref() else { return wrap(col().child(head)) };
    let mut picked: Vec<&InboxItem> = Vec::new();
    let all: Vec<&InboxItem> = state.model.inbox();
    for want in [0u8, 1, 2] {
        let found = all.iter().copied().find(|item| match (want, requests::sender(item, data)) {
            (0, Sender::Person(_)) => true,
            (1, Sender::MyAgent(_)) => item.kind == InboxKind::Request,
            (2, Sender::TheirAgent(..)) => true,
            _ => false,
        });
        picked.extend(found);
    }
    let mut cards = row().key("inbox-gallery").w_full().gap(18.0).px(16.0).items_start();
    for item in picked {
        cards = cards.child(col().w(400.0).shrink().child(card_face(state, item, false, look, None).w_full()));
    }
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(28.0)
        .child(head)
        .child(cards)
}

fn outgoing(state: &State, flight: &Flight) -> El {
    card_face(state, &flight.item, false, Look { vibrancy: false, blur: false, reduced: true }, None)
        .pin(Some(16.0), Some(0.0), Some(16.0), None)
        .key(format!("flight-{}", flight.item.id))
        .live_offset(flight.offset.smooth(Spring::new(0.3, 0.0)))
}

fn undo() -> El {
    row()
        .key("undo-inbox")
        .role("button")
        .label(m::web_inbox_undo())
        .focusable(true)
        .press_on_return()
        .h(28.0)
        .px(6.0)
        .radius(8.0)
        .center_y()
        .hover_fill(fill_1())
        .on_press_tx(State::undo_last)
        .child(shortcut(&crate::keys::hint("undo"), m::web_inbox_undo()))
}

fn drag_card(state: &mut State, drag: &mut Drag, tx: &mut Tx, reduced: bool) {
    let delta = [drag.dx, drag.dy];
    match drag.phase {
        Phase::Down => {
            state.drag_begin();
            state.drag_sample = (tx.clock(), [0.0, 0.0]);
            state.velocity = [0.0, 0.0];
        }
        Phase::Move => {
            let (time, last) = state.drag_sample;
            let dt = (tx.clock() - time).max(0.008) as f32;
            state.velocity = [(delta[0] - last[0]) / dt, (delta[1] - last[1]) / dt];
            state.drag_sample = (tx.clock(), delta);
            // A refused drag does not move the card either.
            if !reduced && state.drag_face.is_some() {
                state.drag.snap(delta);
            }
        }
        Phase::Up => {
            if !state.drag_release() {
                state.drag.set([0.0, 0.0]);
                return;
            }
            let speed = if tx.clock() - state.drag_sample.0 < 0.1 {
                state.velocity
            } else {
                [0.0; 2]
            };
            let projected = [delta[0] + speed[0] * 0.08, delta[1] + speed[1] * 0.08];
            // Only sideways means something: → yes, ← no or not now. Up and down do nothing.
            let dir = (projected[0].abs() > projected[1].abs() && projected[0].abs() > THRESHOLD)
                .then(|| if projected[0] > 0.0 { Dir::Right } else { Dir::Left });
            // A press without travel opens the card in place (or closes it).
            if !drag.cancelled() && delta[0].abs() < 4.0 && delta[1].abs() < 4.0 {
                state.drag.set([0.0, 0.0]);
                state.toggle_card(tx);
                return;
            }
            let old = state.card().cloned();
            let acted = !drag.cancelled() && dir.is_some_and(|dir| state.inbox_direct(dir, tx));
            // Flies out only when it left the top (an armed option or a burst taken in part stays).
            let gone = acted && state.card().map(|c| &c.id) != old.as_ref().map(|c| &c.id);
            if gone {
                if !reduced && let (Some(item), Some(dir)) = (old, dir) {
                    let target = match dir {
                        Dir::Right => [700.0, delta[1] * 2.0],
                        Dir::Left => [-700.0, delta[1] * 2.0],
                    };
                    // Mount the departing card at the release position before its spring starts.
                    let launch_at = tx.clock() + 0.016;
                    let velocity = speed.map(|axis| axis.clamp(-4500.0, 4500.0));
                    state.flight = Some(Flight {
                        item,
                        offset: Live::new(delta),
                        launch: Some((launch_at, target, velocity)),
                        until: launch_at + DURATION,
                    });
                    tx.wake_at_key(CARD_WAKE, launch_at);
                }
                state.drag = Live::new([0.0, 0.0]);
            } else {
                state.drag.set([0.0, 0.0]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Room;
    use crate::views::inbox_cards::{TITLE_HEIGHT, correction_height};

    fn digest_line(id: &str) -> crate::api::DigestLine {
        let mut mock = crate::mock::Mock::new();
        crate::mock::inbox::stapel(&mut mock);
        let rows = crate::api::Api::snapshot(&mut mock).unwrap().inbox;
        rows.iter().filter_map(|row| row.digest.as_ref()).flat_map(|d| d.lines.iter()).find(|l| l.id == id).cloned().unwrap()
    }

    #[test]
    fn a_correction_is_taken_over_on_the_stack_only_when_it_fits_whole() {
        let (short, long) = (digest_line("d-0"), digest_line("d-8"));
        let room = Room::of((1180.0, 760.0));
        // The first correction is seen whole under the card's title, without scrolling.
        assert!(TITLE_HEIGHT + correction_height(&short, room.line_width) <= room.height, "{room:?}");
        assert!(correction_height(&long, room.line_width) > room.height, "{room:?}");
        // A tall window has room for the long one too; the smallest window for neither.
        let tall = Room::of((1180.0, 1600.0));
        assert!(correction_height(&long, tall.line_width) <= tall.height);
        let small = Room::of((820.0, 560.0));
        assert!(correction_height(&short, small.line_width) > small.height);
    }
}
