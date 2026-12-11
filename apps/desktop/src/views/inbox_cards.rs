//! The parts of an Inbox card that say who sent it, why it is here and what it asks, the
//! answers of an agent's request, the card opened in place, and the "Notiert" list.

use super::*;
use rune::TextStyle;
use crate::{
    api::{InboxItem, InboxKind, Snapshot, Status, Task},
    i18n::messages as m,
    requests::{self, Field, Form, Sender},
};

/// Who sent the card, at a glance: a person's face and name; an agent's spark, its handle in
/// mono and whose it is (a colleague's agent carries its owner's face); the project and age.
pub fn sender_head(state: &State, item: &InboxItem, eyebrow: &str, eyebrow_color: Color) -> El {
    let data = state.model.data.as_ref();
    let sender = data.map_or(Sender::System, |d| requests::sender(item, d));
    let handle = match &sender {
        Sender::MyAgent(h) | Sender::TheirAgent(h, _) => Some(h.as_str()),
        Sender::Person(_) => item.from.as_deref(),
        Sender::System => None,
    };
    let actor = data.and_then(|d| d.actor(None, handle));
    let mut face = el().child(avatar(actor, 40.0));
    if let Sender::TheirAgent(..) = &sender {
        let owner = data.and_then(|d| d.actor(actor.and_then(|a| a.owner_id.as_deref()), None));
        face = face.child(
            el().pin(None, None, Some(-5.0), Some(-5.0))
                .radius(999.0)
                .border(2.0, sheet_fill())
                .child(avatar(owner, 20.0)),
        );
    }
    if sender == Sender::System {
        face = el().size(40.0, 40.0).radius(20.0).center().fill(fill_1()).border(1.0, line())
            .child(icon(&icons::CLOCK, 18.0, text_2()));
    }
    let name = label(
        sender.name(),
        if sender.agent() { TextStyle::new(14.0, 500.0).lh(18.0).mono() } else { STRONG },
        text_1(),
    )
    .truncate();
    let mut sub = row().gap(6.0).center_y().min_w(0.0);
    if let Some(relation) = sender.relation() {
        sub = sub.child(label(relation, META_STRONG, hex(theme::SCHIMMER[0]).alpha(0.9)).truncate());
    }
    if let Some(agent) = &item.assignment_agent {
        let via = crate::i18n::messages::task_handover_via_agent(agent);
        sub = sub.child(label(&via, META, text_2()).truncate());
    }
    let project = item
        .task
        .as_ref()
        .and_then(|task| data.and_then(|d| d.project(task)))
        .or_else(|| {
            let num = item.request.as_ref()?.task?;
            let task = data?.tasks.iter().find(|t| t.num == num)?;
            data?.project(task)
        });
    if let Some(project) = project {
        if sender.relation().is_some() || item.assignment_agent.is_some() {
            sub = sub.child(label("·", META, text_3()));
        }
        sub = sub
            .child(bead(project_hue(data, project), 7.0))
            .child(label(&project.name, META, text_2()).min_w(48.0).truncate());
    }
    let mut side = col().gap(3.0).items_end().child(super::lists::capsule(eyebrow, eyebrow_color));
    if let Some(age) = ago(item.created_at.as_deref()) {
        side = side.child(label(age, META, text_3()));
    }
    row()
        .key("card-sender")
        .w_full()
        .gap(12.0)
        .center_y()
        .child(face)
        .child(col().grow(1.0).min_w(0.0).gap(1.0).child(name).child(sub))
        .child(side)
}

fn who(item: &InboxItem, data: Option<&Snapshot>) -> String {
    data.map_or_else(|| m::desktop_wiki_someone().into(), |d| requests::sender(item, d).name().to_string())
}

/// Line one of three: why you see this card (the web's card files say the same).
pub fn why_line(item: &InboxItem, data: Option<&Snapshot>) -> Option<String> {
    if item.is_burst() {
        return Some(crate::card::burst_origin(item));
    }
    if let Some(request) = &item.request {
        return Some(requests::why(request));
    }
    if let Some(card) = &item.meeting {
        return card.data.as_ref().map(|meeting| m::web_inbox_meeting_from(super::meetings::weekday_day(&meeting.started_at)));
    }
    let who = who(item, data);
    let noted = item.is_record();
    Some(match item.kind {
        InboxKind::Draft if noted => m::web_inbox_why_note(&who),
        InboxKind::Draft => m::web_inbox_why_draft(&who),
        InboxKind::Assigned if item.comment_id.is_some() => m::web_inbox_why_returned(&who),
        InboxKind::Assigned if noted => m::web_inbox_why_placed(&who),
        InboxKind::Assigned => m::web_inbox_why_assigned(&who),
        InboxKind::Answer => m::web_inbox_why_answer(&who),
        InboxKind::Approval => m::web_inbox_why_approval(&who),
        InboxKind::Expiry => m::web_inbox_why_expiry().into(),
        InboxKind::Suggestion => m::web_inbox_why_suggestion(&who),
        InboxKind::Mention => m::web_inbox_why_mention(&who),
        InboxKind::Request => m::desktop_inbox_why_request().into(),
        InboxKind::ExperimentDue => m::web_inbox_why_experiment().into(),
        InboxKind::IdeaRevisit => m::web_inbox_why_idea_revisit().into(),
        InboxKind::IdeaDraft => m::web_inbox_why_idea_draft(&who),
        InboxKind::IdeaSuggestion => m::web_inbox_why_idea_suggestion(&who),
        InboxKind::MemoryDigest => {
            let day = item.digest.as_ref().and_then(|d| d.day.as_deref()).map_or(m::dates_today().to_string(), berlin_day);
            m::web_inbox_memory_day(day)
        }
        // Time items have their own card and Notiert rows (`views::time::inbox_time`); the
        // rest says everything in its title.
        _ => return None,
    })
}

/// "2026-12-08" as "08.12.2026" (or "8 Dec 2026").
fn berlin_day(day: &str) -> String {
    chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .map_or_else(|_| day.to_string(), |date| date.format(m::desktop_dates_numeric_date()).to_string())
}

/// Line two of three: what is needed from you.
pub fn ask_line(state: &State, item: &InboxItem) -> Option<String> {
    if item.is_burst() {
        return Some(crate::card::burst_ask(state, item));
    }
    if let Some((review, card)) = crate::card::key_card(item) {
        let off = state.inbox_ui.unticked.get(&item.request.as_ref()?.id).map_or(&[][..], Vec::as_slice);
        let ticked: Vec<String> = review.keys.iter().filter(|k| !off.contains(k)).cloned().collect();
        let mut lines = requests::key_release_lines(card, super::keys::until);
        if !requests::key_extension(card) {
            lines.push(if ticked.is_empty() {
                m::web_inbox_no_key_chosen().into()
            } else {
                requests::key_timing(card, &ticked)
            });
        }
        return Some(lines.join("\n"));
    }
    if let Some(request) = &item.request {
        return requests::until(request);
    }
    if let Some(card) = &item.meeting {
        let external = card.data.as_ref().is_some_and(|m| m.external);
        return match card.asking() {
            true if external => Some(m::web_inbox_meeting_ask_external().into()),
            true => Some(m::web_inbox_meeting_ask_private().into()),
            // Opened, the details are on screen: only what accepting means stays.
            false if card.open() > 0 && state.inbox_ui.open.as_deref() == Some(item.id.as_str()) => {
                Some(m::desktop_inbox_meeting_ask_open().into())
            }
            false if card.open() > 0 => Some(m::web_inbox_meeting_ask().into()),
            false => None,
        };
    }
    let noted = item.is_record();
    let question = item.task.as_ref().is_some_and(|t| t.answer.is_none() && t.options.as_ref().is_some_and(|o| !o.is_empty()));
    Some(
        match item.kind {
            InboxKind::Answer | InboxKind::Assigned if question => m::web_inbox_ask_question().to_string(),
            InboxKind::Draft if noted => m::web_inbox_ask_note().into(),
            InboxKind::Draft => m::web_inbox_ask_draft().into(),
            InboxKind::Assigned if noted => m::web_inbox_ask_placed().into(),
            InboxKind::Assigned | InboxKind::Answer => m::web_inbox_ask_assigned().into(),
            InboxKind::Approval => m::web_inbox_ask_approval().into(),
            InboxKind::Expiry => {
                let left = item.task.as_ref().and_then(|t| t.expires_at).map(|at| (at - chrono::Utc::now()).num_days().max(0));
                match left {
                    None => m::web_inbox_still_relevant().into(),
                    Some(0) => m::web_inbox_expired().into(),
                    Some(n) => m::web_inbox_expires_in(n),
                }
            }
            InboxKind::Suggestion => m::web_inbox_ask_suggestion().into(),
            InboxKind::Mention => m::web_inbox_ask_mention().into(),
            InboxKind::Request => m::desktop_inbox_request_loading().into(),
            InboxKind::ExperimentDue => m::web_inbox_ask_experiment().into(),
            InboxKind::IdeaRevisit => m::web_inbox_ask_idea_revisit().into(),
            InboxKind::IdeaDraft => m::web_inbox_ask_idea_draft().into(),
            InboxKind::IdeaSuggestion => m::web_inbox_ask_idea_suggestion().into(),
            InboxKind::MemoryDigest if item.digest.as_ref().is_some_and(|d| d.open() > 0) => {
                m::web_inbox_memory_ask().into()
            }
            _ => return None,
        },
    )
}

/// The lines under an idea card's title, as the web's `bodyOf`.
fn idea_body(item: &InboxItem, idea: &crate::api::ideas::InboxIdea) -> Option<String> {
    let join = |parts: Vec<Option<String>>, sep: &str| {
        let parts: Vec<String> = parts.into_iter().flatten().filter(|p| !p.trim().is_empty()).collect();
        (!parts.is_empty()).then(|| parts.join(sep))
    };
    match item.kind {
        InboxKind::IdeaSuggestion => idea
            .patch
            .as_ref()
            .and_then(|patch| patch.get("summary").and_then(|v| v.as_str()).map(str::to_owned))
            .or_else(|| idea.comment.clone()),
        InboxKind::ExperimentDue => join(
            vec![
                idea.experiment_title.clone(),
                idea.experiment_hypothesis.clone(),
                idea.experiment_threshold.as_ref().map(m::web_inbox_threshold),
            ],
            "\n",
        ),
        InboxKind::IdeaRevisit => join(
            vec![idea.revisit_trigger.as_ref().map(m::web_inbox_trigger), idea.body.clone()],
            "\n",
        ),
        InboxKind::IdeaDraft => join(vec![idea.body.clone(), idea.quote.as_ref().map(m::web_inbox_quoted)], "\n\n"),
        _ => idea.body.clone(),
    }
}

/// The card's headline: the one thing being decided.
pub fn title(item: &InboxItem) -> String {
    if item.is_burst() {
        return crate::card::burst_title(item);
    }
    if let Some(idea) = &item.idea {
        return idea.title.clone();
    }
    if let Some(request) = &item.request {
        let q = &request.question;
        if let Some(withdrawal) = &q.withdrawal {
            return m::web_inbox_withdrawn_title(&withdrawal.by, &q.question, &withdrawal.reason);
        }
        if request.handoff.as_ref().is_some_and(|h| h.returned_at.is_some()) {
            let why = request.answer.as_deref().unwrap_or(&q.blocker);
            return m::web_inbox_handed_back_title(&q.question, why);
        }
        if let Some((_, card)) = request.key_review() {
            return requests::key_sentence(card, &request.owner_id);
        }
        if request.form() == Form::Approval
            && let Some(payload) = request.approval.as_ref().and_then(|a| a.payload.as_ref())
        {
            return request.target_text(&payload.target, crate::i18n::lang()).into_owned();
        }
        if !q.question.trim().is_empty() {
            return q.question.clone();
        }
    }
    if let Some(card) = &item.meeting {
        let name = card.name(item.title.as_deref());
        return match card.open() {
            _ if card.asking() => name.to_string(),
            0 => m::web_inbox_meeting_settled(name),
            n => m::web_inbox_meeting_title(n as i64, name),
        };
    }
    match item.kind {
        InboxKind::MemoryDigest => {
            let open = item.digest.as_ref().map_or(0, crate::api::Digest::open);
            let hints = item.digest.as_ref().map_or(0, |d| {
                d.lines.iter().filter(|l| !l.resolved && l.kind != "more").count()
            });
            match (open, hints) {
                (0, 0) => m::web_inbox_memory_settled().into(),
                (0, n) => m::web_inbox_memory_notes(n as i64),
                (n, _) => m::web_inbox_memory_title(n as i64),
            }
        }
        InboxKind::KeyEnded => item.title.clone().unwrap_or_else(|| m::web_inbox_key_ended_fallback_title().into()),
        InboxKind::DocChange => item.title.clone().unwrap_or_else(|| m::web_inbox_doc_fallback_title().into()),
        InboxKind::AgentConnected | InboxKind::Notice => item.title.clone().unwrap_or_else(|| m::web_inbox_notice_eyebrow().into()),
        InboxKind::Request => item.title.clone().unwrap_or_else(|| m::inbox_link_eyebrow().into()),
        _ => item
            .task
            .as_ref()
            .map(|t| t.title.clone())
            .or_else(|| item.title.clone())
            .unwrap_or_else(|| item.kind_name.clone()),
    }
}

/// One answer row on a card: its number key, the answer, "Recommended" and → on the recommended
/// one. A click answers; a step (the first of several clarifications) only moves on.
fn choice_row(state: &State, item: &InboxItem, index: usize, choice: &requests::Choice, interactive: bool) -> El {
    let armed = state.inbox_ui.armed(&item.id, index, state.shell.clock);
    let mut row = row()
        .key(format!("answer-{}", index + 1))
        .w_full()
        .min_h(40.0)
        .px(14.0)
        .py(6.0)
        .gap(12.0)
        .center_y()
        .radius(12.0)
        .fill(if choice.recommended { contrast().alpha(0.09) } else { contrast().alpha(0.05) })
        .border(1.0, if choice.recommended || armed { strom().alpha(0.55) } else { line_strong() })
        .child(keycap(&(index + 1).to_string()))
        .child(label(&choice.label, LEDE, if choice.danger { glut_ink() } else { text_1() }).grow(1.0).min_w(0.0).wrap());
    if armed {
        row = row.child(label(m::inbox_waiting_confirm_again(), META_STRONG, strom()));
    } else if let Some(hint) = choice.hint {
        row = row.child(super::lists::capsule(hint, strom()));
    }
    if choice.side == Some(requests::Side::Right) {
        row = row.child(keycap("→"));
    }
    if interactive {
        let (id, step, shown) = (item.id.clone(), state.inbox_ui.step(item), choice.label.clone());
        row = row
            .role("button")
            .label(choice.label.clone())
            .focusable(true)
            .press_on_return()
            .hover_fill(fill_2())
            .press_scale(0.985)
            .on_press_tx(move |state: &mut State, tx| {
                state.option_press(&id, step, index, &shown, tx);
            });
    }
    row
}

/// A free-text answer: a quiet row that opens into a field (R), Enter sends.
fn field_row(state: &State, item: &InboxItem, field: Field, interactive: bool) -> El {
    let open = state.inbox_ui.field.as_ref().is_some_and(|(id, f)| *id == item.id && *f == field);
    let delivery = field == Field::Reply && item.request.as_ref().and_then(|r| r.handoff.as_ref()).is_some_and(|h| h.form != "question");
    if !open || !interactive {
        let caption = match field {
            Field::Reply if delivery => m::web_inbox_handover_result(),
            Field::Reply => m::web_inbox_something_else(),
            Field::Change => m::desktop_inbox_change_more(),
            Field::Credential => m::desktop_inbox_credential_more(),
            Field::Decline => m::desktop_inbox_decline_more(),
            Field::Return => m::desktop_inbox_hand_back_more(),
            Field::Cannot => crate::i18n::messages::inbox_takeover_cannot(),
        };
        let mut quiet = row()
            .key(format!("{}-open", field.key()))
            .w_full()
            .h(36.0)
            .px(14.0)
            .gap(10.0)
            .center_y()
            .radius(12.0)
            .border(1.0, line())
            .border_dash(4.0, 4.0)
            .child(label(caption, BODY, text_2()).grow(1.0));
        if field == Field::Reply {
            quiet = quiet.child(keycap("R"));
        }
        if interactive {
            let id = item.id.clone();
            quiet = quiet
                .role("button")
                .label(caption)
                .focusable(true)
                .press_on_return()
                .hover_fill(fill_1())
                .on_press_tx(move |state: &mut State, tx| {
                    if state.on_card(&id) {
                        state.request_field(Some(field), tx);
                    }
                });
        }
        return quiet;
    }
    let value = match field {
        Field::Reply => &state.inbox_ui.reply,
        Field::Change => &state.inbox_ui.change,
        Field::Credential => &state.inbox_ui.credential,
        Field::Decline => &state.inbox_ui.decline,
        Field::Return => &state.inbox_ui.give_back,
        Field::Cannot => &state.inbox_ui.decline,
    };
    let id = item.id.clone();
    let (caption,hint) = if delivery { (m::web_inbox_deliver(), m::web_inbox_handover_result()) } else { (field.caption(), field.hint()) };
    let mut input = input(value, field.key(), caption, hint)
        .max_len(if field == Field::Credential { crate::text_limits::CREDENTIAL } else { crate::text_limits::REQUEST_REPLY })
        .on_submit(move |state: &mut State, tx| {
            if state.on_card(&id) {
                state.request_send(field, tx);
            }
        });
    input = match field {
        Field::Reply => input.on_edit(|state: &mut State| &mut state.inbox_ui.reply),
        Field::Change => input.on_edit(|state: &mut State| &mut state.inbox_ui.change),
        Field::Credential => input.secure().on_edit(|state: &mut State| &mut state.inbox_ui.credential),
        Field::Decline => input.on_edit(|state: &mut State| &mut state.inbox_ui.decline),
        Field::Return => input.on_edit(|state: &mut State| &mut state.inbox_ui.give_back),
        Field::Cannot => input.on_edit(|state: &mut State| &mut state.inbox_ui.decline),
    };
    let mut column = col().w_full().gap(6.0).child(
        row().w_full().gap(6.0).center_y()
            .child(input.grow(1.0).min_w(0.0))
            .children(mic(state, crate::dictate::Spot::Card(field))),
    );
    let slot = item.request.as_ref().and_then(|r| r.credential_delivery()).flatten();
    let note = match (field, slot) {
        (Field::Credential, Some(slot)) => m::desktop_inbox_credential_slot_note(slot),
        (Field::Credential, None) => m::desktop_inbox_credential_note().into(),
        _ => m::desktop_inbox_field_note().into(),
    };
    column = column.child(label(note, META, text_3()));
    column
}

/// What a request card shows between its headline and its footer.
pub fn request_content(state: &State, item: &InboxItem, interactive: bool) -> El {
    let open = interactive && state.inbox_ui.open.as_deref() == Some(item.id.as_str());
    let (choices, mut fields) = state.request_choices(item);
    // A question with options rarely wants a secret: its credential field waits in the
    // opened card (or stays when it is the one being typed into).
    let has_options = item.request.as_ref().is_some_and(|r| !r.question.options.is_empty());
    let typing = state.inbox_ui.field.as_ref().filter(|(id, _)| *id == item.id).map(|(_, f)| *f);
    if has_options && !open {
        fields.retain(|f| *f != Field::Credential || typing == Some(Field::Credential));
    }
    let mut content = col().w_full().gap(10.0);
    if let Some(keys) = key_body(state, item, interactive) {
        content = content.child(keys);
    } else if let Some(request) = &item.request {
        // The task the request is about, under what is asked: "Zu Z-502 · <title>".
        if let (Some(num), Some(title)) = (request.task, request.task_title.as_deref()) {
            content = content.child(
                label(crate::i18n::messages::inbox_linked_task(&format!("Z-{num}"), title), META, text_2())
                    .key("request-task")
                    .truncate(),
            );
        }
        match request.form() {
            Form::Approval => {
                let facts = requests::facts(request);
                if request.complete_payload().is_none() {
                    content = content.child(
                        label(m::desktop_inbox_approval_incomplete(), LEDE, text_2())
                            .key("approval-incomplete")
                            .wrap(),
                    );
                } else {
                    let mut list = col().key("approval-facts").w_full().gap(6.0).px(14.0).py(10.0).radius(14.0)
                        .fill(shade(0.25)).border(1.0, line())
                        .child(label(m::web_inbox_facts_title(), META_STRONG, text_2()));
                    for (name, value) in facts {
                        // Never cut: two bound parameters must never read the same.
                        list = list.child(
                            col().w_full().gap(1.0)
                                .child(label(name, META, text_2()).w_full().wrap())
                                .child(label(value, TextStyle::new(13.0, 450.0).lh(18.0).mono(), text_1()).w_full().wrap()),
                        );
                    }
                    content = content.child(list);
                }
            }
            Form::Action => {
                if let Some(action) = &request.action {
                    content = content.child(
                        row().gap(8.0).center_y()
                            .child(icon(&icons::EXTERNAL, 14.0, text_2()))
                            .child(label(&action.location, LEDE, text_2()).wrap()),
                    );
                }
            }
            Form::Clarify => {
                let all = request.clarify.as_deref().unwrap_or_default();
                let step = state.inbox_ui.picked(item).len().min(all.len().saturating_sub(1));
                if all.len() > 1 {
                    content = content.child(label(m::web_inbox_question_step(step + 1, all.len()), META_STRONG, text_2()));
                }
                if let Some(current) = all.get(step) {
                    content = content.child(label(&current.question, TITLE, text_1()).wrap());
                }
            }
            Form::Ask | Form::Prompt | Form::Handoff => {
                if !open && request.handoff.is_some() {
                    content = content.child(handoff_summary(request));
                }
                // Where a credential goes, said before it is typed.
                if let Some(slot) = request.credential_delivery() {
                    let to = slot.map_or_else(
                        || m::desktop_inbox_credentials_go_private(request.who()),
                        m::desktop_inbox_credentials_go_slot,
                    );
                    content = content.child(
                        row().key("credential-destination").gap(8.0).center_y()
                            .child(icon(&icons::EXTERNAL, 14.0, text_2()))
                            .child(label(to, BODY, text_1()).wrap()),
                    );
                }
            }
        }
    }
    // Answers as rows when there is a choice; a single yes or no lives on the round actions.
    let several = choices.len() > 1 && item.request.as_ref().is_some_and(|r| {
        matches!(r.form(), Form::Ask | Form::Clarify | Form::Prompt)
    });
    if several {
        // Keyed by the question: a press or release that began on one clarification step
        // finds nothing to land on once the next is shown.
        let mut rows = col().key(format!("answers-{}", state.inbox_ui.step(item))).w_full().gap(10.0);
        for (index, choice) in choices.iter().enumerate() {
            rows = rows.child(choice_row(state, item, index, choice, interactive));
        }
        content = content.child(rows);
    }
    for field in fields {
        content = content.child(field_row(state, item, field, interactive));
    }
    content
}

/// Everything between a card's headline and its footer, by card type.
pub fn body(state: &State, item: &InboxItem, interactive: bool, open: bool, room: Option<super::inbox::Room>) -> El {
    let mut content = col().w_full().gap(12.0);
    if item.is_burst() {
        return content.child(burst_body(state, item, interactive, open));
    }
    if item.kind == InboxKind::Request {
        content = content.child(request_content(state, item, interactive));
        if open {
            content = content.child(opened(state, item));
        }
        return content;
    }
    if item.kind == InboxKind::MemoryDigest {
        return content.child(digest_body(state, item, interactive, open, room));
    }
    if let Some(change) = item.doc_change() {
        return content.child(doc_change_body(&item.id, &change, true));
    }
    if let Some(card) = &item.meeting {
        return content.child(meeting_body(state, card, interactive && open, room));
    }
    if let Some(idea) = &item.idea {
        if let Some(text) = idea_body(item, idea) {
            content = content.child(label(text, LEDE, text_2()).w_full().wrap());
        }
        return content;
    }
    let Some(task) = &item.task else {
        if let Some(comment) = item.comment.as_deref().filter(|c| !c.trim().is_empty()) {
            content = content.child(label(comment, LEDE, text_2()).w_full().wrap());
        }
        return content;
    };
    if item.kind == InboxKind::Draft && task.source_id.is_some() {
        content = content.child(label(m::desktop_inbox_from_transcript(), META, text_2()));
    }
    if let Some(stand) = &item.stand {
        content = content.child(stand_lines(stand));
    }
    if open {
        content = content.child(opened(state, item));
    }
    let options = state.card_options(item);
    let question = matches!(item.kind, InboxKind::Answer | InboxKind::Assigned)
        && task.answer.is_none()
        && task.options.as_ref().is_some_and(|o| !o.is_empty());
    if question {
        let mut rows = col().key(format!("answers-{}", item.id)).w_full().gap(10.0);
        for (index, option) in options.iter().enumerate() {
            rows = rows.child(option_row(state, item, index, option, interactive));
        }
        return content.child(rows);
    }
    match item.kind {
        InboxKind::Suggestion => content.child(super::panel::patch_view(item.patch.as_ref(), task)),
        InboxKind::Mention => match item.comment.as_deref() {
            Some(comment) => content.child(label(comment, LEDE, text_2()).w_full().wrap()),
            None => content,
        },
        _ if open => content,
        _ => match task.body.as_ref().or(task.preview.as_ref()).filter(|b| !b.trim().is_empty()) {
            Some(body) => content.child(label(body, LEDE, text_2()).w_full().max_h(120.0).wrap()),
            None => content,
        },
    }
}

/// The task's Stand on an assignment card: what comes next, what is open.
fn stand_lines(stand: &crate::api::Stand) -> El {
    let mut lines = col().key("card-stand").w_full().gap(3.0).px(12.0).py(8.0).radius(12.0).fill(shade(0.2)).border(1.0, line());
    for (name, value) in [(m::web_inbox_next(), &stand.next), (m::desktop_inbox_stand_open(), &stand.open)] {
        if let Some(value) = Some(value.as_str()).filter(|v| !v.trim().is_empty()) {
            lines = lines.child(
                row().w_full().gap(8.0)
                    .child(label(name, META_STRONG, text_2()).w(52.0))
                    .child(label(value, BODY, text_1()).grow(1.0).min_w(0.0).wrap()),
            );
        }
    }
    lines
}

/// One option of a task's question as a row inside the card, like a request's answers.
fn option_row(state: &State, item: &InboxItem, index: usize, option: &crate::card::CardOption, interactive: bool) -> El {
    let mut row = row()
        .key(format!("answer-{}", index + 1))
        .w_full()
        .min_h(44.0)
        .px(14.0)
        .py(6.0)
        .gap(12.0)
        .center_y()
        .radius(12.0)
        .fill(contrast().alpha(0.05))
        .border(1.0, line_strong())
        .child(keycap(&(index + 1).to_string()))
        .child(label(&option.label, LEDE, text_1()).grow(1.0).min_w(0.0).wrap());
    if interactive {
        let (id, step, shown) = (item.id.clone(), state.inbox_ui.step(item), option.label.clone());
        row = row
            .role("button")
            .label(option.label.clone())
            .focusable(true)
            .press_on_return()
            .hover_fill(fill_2())
            .press_scale(0.985)
            .on_press_tx(move |state: &mut State, tx| {
                state.option_press(&id, step, index, &shown, tx);
            });
    }
    row
}

/// A burst: its first drafts; opened, every draft with a box to tick and a link to it.
fn burst_body(state: &State, item: &InboxItem, interactive: bool, open: bool) -> El {
    let mut body = col().key("burst-drafts").w_full().gap(4.0);
    if !open {
        for line in crate::card::burst_preview(item) {
            body = body.child(label(line, BODY, text_2()).w_full().truncate());
        }
        return body.child(label(m::desktop_inbox_burst_open_hint(), META, text_3()).pt(4.0));
    }
    let ticked = state.burst_ticked(item);
    let all = !ticked.is_empty() && ticked.len() == item.rows.len();
    let card = item.id.clone();
    let mut head = row().w_full().gap(8.0).center_y().pb(4.0)
        .child(label(m::desktop_inbox_burst_selected(ticked.len(), item.rows.len()), META_STRONG, text_2()).grow(1.0));
    if interactive {
        head = head.child(super::ghost(
            "burst-tick-all",
            if all { m::web_inbox_select_none() } else { m::web_inbox_select_all() },
            None,
            move |s, _| s.tick_all(&card, !all),
        ));
    }
    body = body.child(head);
    for draft in &item.rows {
        let title = draft.task.as_ref().map_or(m::web_inbox_eyebrow_draft(), |t| t.title.as_str()).to_string();
        let checked = ticked.contains(&draft.id);
        let (card, row_id) = (item.id.clone(), draft.id.clone());
        let mut line = row().key(format!("burst-row-{}", draft.id)).w_full().gap(6.0).center_y()
            .child(super::time::checkbox(&format!("burst-tick-{}", draft.id), &title, checked, move |s, _| {
                s.tick_draft(&card, &row_id)
            }).grow(1.0).min_w(0.0));
        if let Some(num) = draft.task.as_ref().map(|t| t.num) {
            line = line.child(super::ghost(&format!("burst-open-{}", draft.id), &m::desktop_inbox_open_task_ref(num), None, move |s, tx| {
                s.open_task(num, tx)
            }));
        }
        body = body.child(line);
    }
    body
}

/// A key request: the keys grouped by collection, each group with when it starts to apply,
/// ticked to approve (the web's `keyGroups`); then what else was decided (another person's
/// consent, the computer, the task). A box's value is what the server offered: `collection/NAME`,
/// or a bare name on cards from before collections.
pub fn key_body(state: &State, item: &InboxItem, interactive: bool) -> Option<El> {
    let (review, card) = crate::card::key_card(item)?;
    let extension = requests::key_extension(card);
    let request = item.request.as_ref()?.id.clone();
    let off = state.inbox_ui.unticked.get(&request).map_or(&[][..], Vec::as_slice);
    let mut list = col().key("key-review").w_full().gap(2.0).px(8.0).py(6.0).radius(12.0).fill(shade(0.2)).border(1.0, line());
    for group in requests::key_groups(card, &review.keys) {
        let when = group.part.filter(|_| !extension).map(|part| match &part.next {
            None => (m::desktop_inbox_applies_now().to_string(), strom()),
            Some(next) => (m::desktop_inbox_applies_when(&next.name), text_2()),
        });
        let mut heading = row().key(format!("key-group-{}", group.heading)).w_full().gap(8.0).pt(4.0).center_y()
            .child(label(&group.heading, META_STRONG, text_2()).grow(1.0).min_w(0.0).truncate());
        if let Some((when, tone)) = when {
            heading = heading.child(label(when, META, tone));
        }
        list = list.child(heading);
        for (value, name) in group.choices {
            let checked = !off.contains(&value);
            let line = row().key(format!("key-row-{value}")).w_full().gap(8.0).center_y();
            list = list.child(if extension {
                line.child(label(name, BODY, text_1()).px(6.0).h(32.0).center_y())
            } else if interactive {
                let request = request.clone();
                let tick = value.clone();
                line.child(super::time::checkbox(&format!("key-tick-{value}"), &name, checked, move |s, _| {
                    s.tick_key(&request, &tick)
                }))
            } else {
                line.child(label(format!("{} {name}", if checked { "☑" } else { "☐" }), BODY, text_1()).px(6.0).h(32.0).center_y())
            });
        }
    }
    let mut body = col().w_full().gap(8.0).child(list);
    let collections: Vec<String> = card.items.iter().map(requests::collection_heading).collect();
    for (name, value) in requests::key_facts(card) {
        // The collections are the groups above.
        if collections.contains(&name) {
            continue;
        }
        body = body.child(
            row().w_full().gap(8.0)
                .child(label(name, META_STRONG, text_2()).w(120.0))
                .child(label(value, BODY, text_1()).grow(1.0).min_w(0.0).wrap()),
        );
    }
    Some(body)
}

/// A meeting card: closed, the first proposals by title; opened, the full, editable list where
/// accepting is (the same review as on the meeting page). Never a one-click accept of
/// something not shown in full.
fn meeting_body(state: &State, card: &crate::api::meetings::MeetingCard, open: bool, room: Option<super::inbox::Room>) -> El {
    let Some(meeting) = card.data.as_deref() else { return col() };
    if card.asking() {
        let people: Vec<String> =
            meeting.people.iter().map(|p| if p.external { m::desktop_inbox_external(&p.name) } else { p.name.clone() }).collect();
        return if people.is_empty() { col() } else { label(m::desktop_inbox_attendees(people.join(", ")), META, text_2()).w_full().wrap() };
    }
    let mine = meeting.mine();
    if open {
        // The opened card grows to the window; "Accept all" only where the whole list fits
        // under the card's title in what it shows at once.
        let seen = room.map(|room| super::meetings::Seen {
            height: room.height,
            width: room.text_width,
            // The card's title ("3 proposals from “…”") in CARD type: about 14 points a character.
            above: lines(&m::web_inbox_meeting_title(mine.len() as i64, &meeting.title), room.text_width * 8.0 / 14.0) * 34.0 + 12.0,
        });
        return super::meetings::review(state, &meeting.id, &mine, true, seen);
    }
    let mut lines = col().key("meeting-preview").w_full().gap(3.0);
    for proposal in mine.iter().take(crate::card::PREVIEW) {
        lines = lines.child(label(format!("• {}", proposal.proposed.title), LEDE, text_2()).w_full().wrap());
    }
    if mine.len() > crate::card::PREVIEW {
        lines = lines.child(label(m::web_inbox_and_more(mine.len() - crate::card::PREVIEW), META, text_3()));
    }
    lines
}

/// The day's wiki digest, as `InboxDigest.tsx`: one line per point, each settled in place or
/// opened where it is decided. A nightly correction shows passage, replacement and quote in full,
/// and only it is taken over here; the hints (tasks that look alike, a statement no source
/// backs) ask nothing.
fn digest_body(state: &State, item: &InboxItem, interactive: bool, open: bool, room: Option<super::inbox::Room>) -> El {
    let mut body = col().key("digest-lines").w_full().gap(6.0);
    let Some(digest) = &item.digest else { return body };
    if digest.lines.is_empty()
        && let Some(summary) = &digest.summary
    {
        return body.child(label(summary, BODY, text_2()).w_full().wrap());
    }
    // How far down the card's content a line starts: the title, then each line before it.
    let mut above = TITLE_HEIGHT;
    let width = room.map_or(0.0, |room| room.line_width);
    // The opened card shows the correction "Ansehen" was pressed on first.
    let mut ordered: Vec<&crate::api::DigestLine> = digest.lines.iter().collect();
    if open && let Some(first) = state.inbox_ui.look_at.as_deref() {
        ordered.sort_by_key(|line| line.id != first);
    }
    for line in ordered {
        let starts = above;
        above += line_height(line, width) + 6.0;
        let above = starts;
        if line.kind == "more" {
            // "Und n weitere Punkte – sie kommen in den nächsten Tagen.": the wiki holds them.
            body = body.child(
                row().key("digest-more").role("link").label(&line.label).focusable(true).press_on_return().py(4.0)
                    .on_press_tx(|s: &mut State, tx: &mut Tx| s.show(Screen::Wiki, tx))
                    .child(label(&line.label, META, text_2()).wrap()),
            );
            continue;
        }
        let (badge, tone) = match line.kind.as_str() {
            "doc_suggestion" => (m::web_inbox_digest_suggestion(), if plain() { bernstein() } else { hex("#e8c66a") }),
            "doc_draft" => (m::web_inbox_digest_draft(), text_2()),
            "stale_doc" => (m::web_inbox_digest_stale(), glut()),
            "dormant_project" => (m::web_inbox_digest_dormant(), text_2()),
            "task_duplicates" => (m::web_inbox_digest_duplicates(), glut()),
            "fact_flag" => (m::web_inbox_digest_fact_flag(), glut()),
            _ => (m::web_inbox_digest_lint(), text_2()),
        };
        let mut text = col().grow(1.0).min_w(0.0).gap(2.0);
        let caption = label(&line.label, BODY, text_1()).w_full().wrap();
        text = text.child(match task_ref(line) {
            // Tasks that look alike: the line opens the first of them.
            Some(num) => row().key(format!("digest-task-{}", line.id)).role("link").label(&line.label).focusable(true)
                .press_on_return().w_full()
                .on_press_tx(move |s: &mut State, tx: &mut Tx| s.open_task(num, tx))
                .child(caption),
            None => caption,
        });
        if let Some(correction) = &line.correction {
            text = text.child(correction_block(&line.id, correction));
        }
        // On the stack a correction is taken over beside its text only when the whole of it fits
        // in what the card shows at once; otherwise in the opened card, under the quote.
        // Visible from its first word to its last without scrolling: the card's title and the lines
        // above it count too.
        let whole = |line: &crate::api::DigestLine| {
            room.is_some_and(|room| above + correction_height(line, room.line_width) <= room.height)
        };
        let busy = state.pending.is_some();
        if interactive && open && !line.resolved && line.correction.is_some() {
            let (row_id, settle) = (item.id.clone(), line.clone());
            text = text.child(row().w_full().pt(6.0).child(
                super::ghost(&format!("digest-settle-{}", line.id), m::web_inbox_accept(), None, move |s, tx| {
                    s.submit(crate::api::Edit::DigestLine { row: row_id.clone(), line: settle.clone() }, crate::Submitted::None, tx);
                })
                .disabled(busy),
            ));
        }
        let mut entry = row().key(format!("digest-line-{}", line.id)).w_full().min_h(40.0).gap(10.0)
            .child(super::lists::capsule(badge, tone).mt(4.0))
            .child(text);
        if line.resolved {
            let done = match line.resolution.as_deref() {
                Some("applied") => m::web_inbox_resolved_applied(),
                Some("dismissed" | "rejected") => m::web_inbox_resolved_discarded(),
                Some("approved") => m::web_inbox_resolved_approved(),
                Some("verified") => m::web_inbox_resolved_verified(),
                Some("woken") => m::web_inbox_resolved_woken(),
                _ => m::web_inbox_done(),
            };
            entry = entry.child(row().gap(4.0).center_y().child(icon(&icons::CHECK, 13.0, strom())).child(label(done, META_STRONG, strom())));
        } else if interactive {
            let settle = |caption: &str| {
                let (row_id, settle) = (item.id.clone(), line.clone());
                super::ghost(&format!("digest-settle-{}", line.id), caption, None, move |s, tx| {
                    s.submit(crate::api::Edit::DigestLine { row: row_id.clone(), line: settle.clone() }, crate::Submitted::None, tx);
                })
                .disabled(busy)
            };
            let slug = line.reference.clone();
            entry = match line.kind.as_str() {
                "stale_doc" => entry.child(settle(m::web_inbox_still_true())),
                "dormant_project" => entry.child(settle(m::web_inbox_wake())),
                // One click, only where the whole change is shown: beside it when it fits on the
                // card, under it in the opened card, and otherwise "View" opens the card there.
                "doc_suggestion" if line.correction.is_some() && open => entry,
                "doc_suggestion" if line.correction.is_some() && whole(line) => entry.child(settle(m::web_inbox_accept())),
                "doc_suggestion" if line.correction.is_some() => {
                    let id = line.id.clone();
                    entry.child(super::ghost(&format!("digest-open-{}", line.id), m::web_inbox_view(), Some(&icons::CHEVRON), move |s, tx| {
                        s.open_card_at(&id, tx)
                    }))
                }
                // The change is decided on the page, where it is shown: a suggestion opens at the
                // page's suggestions.
                "doc_suggestion" => entry.child(super::ghost(&format!("digest-open-{}", line.id), m::web_inbox_view(), Some(&icons::CHEVRON), move |s, tx| {
                    s.wiki_open_at(&slug, "wiki-suggestions", tx)
                })),
                "doc_draft" | "fact_flag" | "lint" => {
                    let caption = if line.kind == "doc_draft" { m::web_inbox_view() } else { m::web_inbox_review() };
                    entry.child(super::ghost(&format!("digest-open-{}", line.id), caption, Some(&icons::CHEVRON), move |s, tx| s.open_doc(&slug, tx)))
                }
                _ => entry,
            };
        }
        body = body.child(entry);
    }
    body
}

/// "Z-12" of a duplicate-tasks line, the task it opens.
fn task_ref(line: &crate::api::DigestLine) -> Option<u32> {
    (line.kind == "task_duplicates").then(|| line.reference.trim_start_matches("Z-").parse().ok()).flatten()
}

/// The card's title ("6 items in the wiki") and the gap under it, above the first digest line.
pub const TITLE_HEIGHT: f32 = 42.0;

/// Lines `text` takes at `width` in BODY (15 points); 8 points a character keeps the count on the
/// safe side.
pub(super) fn lines(text: &str, width: f32) -> f32 {
    let per_line = (width / 8.0).floor().max(1.0);
    text.split('\n').map(|part| (part.chars().count() as f32 / per_line).ceil().max(1.0)).sum()
}

/// How tall a digest line is, a little more than it will be.
fn line_height(line: &crate::api::DigestLine, width: f32) -> f32 {
    if line.correction.is_some() {
        return correction_height(line, width);
    }
    (lines(&line.label, width) * 22.0).max(40.0)
}

/// How tall a digest line with its correction is, a little more than it will be: its label, the
/// three captions and the three texts at `width`, BODY's line height, and the gaps between.
pub fn correction_height(line: &crate::api::DigestLine, width: f32) -> f32 {
    let Some(correction) = &line.correction else { return 0.0 };
    let texts = lines(&line.label, width) + lines(&correction.passage, width) + lines(&correction.replacement, width)
        + lines(&m::web_inbox_quoted(&correction.quote), width - 10.0);
    texts * 22.0 + 3.0 * 19.0 + 4.0 + 2.0 * 6.0 + 2.0
}

/// A nightly correction in full: the passage, what it becomes and the source's words, unclipped.
fn correction_block(id: &str, correction: &crate::api::Correction) -> El {
    let part = |caption: String, value: El| col().w_full().gap(1.0).child(label(caption, META, text_3())).child(value);
    col().key(format!("digest-correction-{id}")).w_full().gap(6.0).pt(4.0)
        .child(part(m::web_inbox_correction_passage().into(), label(&correction.passage, BODY, text_3()).w_full().wrap()))
        .child(part(m::web_inbox_correction_replacement().into(), label(&correction.replacement, BODY, text_1()).w_full().wrap()))
        .child(part(
            m::web_inbox_correction_source(&correction.label),
            row().w_full().pl(8.0).border_sides([0.0, 0.0, 0.0, 2.0], line())
                .child(label(m::web_inbox_quoted(&correction.quote), BODY, text_2()).w_full().wrap()),
        ))
}

fn section(name: &str, body: El) -> El {
    col().w_full().gap(2.0).child(label(name, META_STRONG, text_2())).child(body)
}

fn text(value: impl AsRef<str>) -> El {
    label(value, BODY, text_1()).w_full().wrap()
}

fn handoff_summary(request: &requests::Request) -> El {
    let lines = request.handoff_fields().into_iter().map(|(name, value)| format!("{name} · {value}"))
        .chain(request.handoff_meta()).collect::<Vec<_>>().join("\n");
    text(lines)
}

fn request_sections(mut sections: El, request: &requests::Request) -> El {
    let q = &request.question;
    let blocker = request.blocker_text();
    if request.handoff.is_some() {
        for (name, value) in request.handoff_fields() {
            sections = sections.child(section(name, text(value)));
        }
    } else {
        for (name, value) in [
            (m::web_inbox_detail_reason(), q.reason.as_str()),
            (m::web_inbox_detail_blocker(), blocker.as_ref()),
            (m::web_inbox_detail_activity(), request.activity_text()),
        ] {
            if !value.trim().is_empty() { sections = sections.child(section(name, text(value))); }
        }
    }
    if !request.fallback_text().is_empty() {
        sections = sections.child(section(m::web_inbox_detail_fallback(), text(request.fallback_text())));
    }
    if let Some(at) = requests::deadline_label(&request.deadline) {
        sections = sections.child(section(m::web_inbox_detail_deadline(), text(at)));
    }
    for line in request.handoff_meta() { sections = sections.child(text(line)); }
    sections
}

/// The card opened in place: the whole text, who asked and why, the task with its state and
/// the latest comments. The pile stays where it was; Enter or Esc closes it.
pub fn opened(state: &State, item: &InboxItem) -> El {
    let data = state.model.data.as_ref();
    let mut sections = col().key("card-opened").w_full().gap(14.0);
    if !item.request.as_ref().is_some_and(|r| r.handoff.is_some()) && let Some(why) = why_line(item, data) {
        sections = sections.child(section(m::web_inbox_why_you_see(), text(why)));
    }
    if let Some(request) = &item.request {
        sections = request_sections(sections, request);
    }
    task_sections(state, sections, state.inbox_ui.detail.as_ref(), item.task.as_ref())
}

fn task_sections(state: &State, mut sections: El, detail: Option<&(Task, Vec<crate::api::Comment>)>, task: Option<&Task>) -> El {
    let data = state.model.data.as_ref();
    let task = detail.map(|(task, _)| task).or(task);
    if let Some(task) = task {
        let body = task.body.as_ref().or(task.preview.as_ref()).filter(|b| !b.trim().is_empty());
        sections = sections.child(section(
            m::web_inbox_full_text(),
            text(body.map_or(m::web_inbox_no_more_text(), String::as_str)),
        ));
        let person = |id: Option<&str>, handle: Option<&str>| {
            data.and_then(|d| d.actor(id, handle)).map(|a| a.display().to_string())
                .or_else(|| handle.map(str::to_string))
                .unwrap_or_else(|| m::web_inbox_nobody().into())
        };
        let status = if task.status == Status::Unknown { m::desktop_task_detail_unknown() } else { task.status.label() };
        sections = sections.child(section(
            m::web_inbox_task_state(),
            col().w_full().gap(2.0)
                .child(label(format!("{} · {}", task.reference(), status), STRONG, text_1()))
                .child(label(
                    format!(
                        "{} · {}",
                        m::web_inbox_created_by(person(task.creator_id.as_deref(), task.creator.as_deref())),
                        m::web_inbox_assigned_to(person(task.assignee_id.as_deref(), task.assignee.as_deref())),
                    ),
                    META,
                    text_2(),
                ).wrap()),
        ));
    }
    if let Some((_, comments)) = detail
        && !comments.is_empty()
    {
        let mut list = col().w_full().gap(6.0);
        for comment in comments.iter().rev().take(3).rev() {
            list = list.child(
                row().w_full().gap(6.0)
                    .child(label(comment.author.as_deref().unwrap_or("?"), META_STRONG, text_1()))
                    .child(label(&comment.body, META, text_2()).grow(1.0).min_w(0.0).wrap()),
            );
        }
        sections = sections.child(section(m::web_inbox_latest_comments(), list));
    }
    sections
}

/// "Für dich" and "Notiert": the pile and the records list, never mistaken for each other.
pub fn switch(state: &State) -> El {
    let waiting = state.model.waiting();
    let review = state.model.data.as_ref().is_some_and(|data| data.area_review.is_some());
    let noted = state.model.records().len() + state.model.harvests().len() + usize::from(review);
    let pill = |key: &'static str, caption: String, active: bool, agents: bool| {
        let mut pill = row()
            .key(key)
            .role("tab")
            .label(caption.clone())
            .a11y_selected(active)
            .focusable(true)
            .press_on_return()
            .h(32.0)
            .px(13.0)
            .gap(7.0)
            .center_y()
            .radius(999.0)
            .hover_fill(fill_1())
            .on_press_tx(move |state: &mut State, tx| {
                if state.inbox_ui.notiert != (key == "inbox-tab-notiert") {
                    state.toggle_records(tx);
                }
            });
        if agents {
            pill = pill.child(icon(&icons::SPARK, 12.0, hex(theme::SCHIMMER[0])));
        }
        pill = pill.child(label(caption, META_STRONG, if active { text_1() } else { text_2() }));
        if active { lit(pill) } else { pill }
    };
    row()
        .key("inbox-switch")
        .w_full()
        .px(16.0)
        .pb(14.0)
        .gap(6.0)
        .center_y()
        .child(pill("inbox-tab-pile", crate::i18n::messages::inbox_for_you(waiting as i64), !state.inbox_ui.notiert, false))
        .child(pill("inbox-tab-notiert", crate::i18n::messages::inbox_noted_tab(noted as i64), state.inbox_ui.notiert, true))

}

/// A request a link opened that no longer waits (`zack://inbox/<id>`): the asking agent's
/// words, how it ended, its task, and the way back to the pile, above the pile as on the web.
pub fn linked(state: &State) -> Option<El> {
    let (_, loaded) = state.inbox_ui.linked.as_ref()?;
    let eyebrow = match loaded { Some(Ok(r)) if r.handoff.is_some() => r.handoff_badge(crate::i18n::lang()), _ => m::inbox_link_eyebrow() };
    let mut card = tile(col().key("inbox-linked").w_full().gap(8.0).px(16.0).py(14.0).radius(18.0))
        .role("group")
        .label(eyebrow)
        .child(label(eyebrow, EYEBROW, text_2()));
    let mut buttons = row().w_full().justify_end().gap(6.0);
    match loaded {
        None => card = card.child(label(m::inbox_link_loading(), BODY, text_2())),
        Some(Err(error)) => card = card.child(label(error.one_line(), BODY, text_2()).wrap()),
        Some(Ok(request)) => {
            card = card.child(label(request.question_text(crate::i18n::lang()), TITLE, text_1()).wrap());
            let (status, lines) = requests::linked_outcome(request);
            if let Some(status) = status {
                card = card.child(label(status, BODY, strom()).wrap());
            }
            if request.has_link_details() {
                let details = if state.inbox_ui.linked_collapsed { handoff_summary(request) } else {
                    let mut sections = request_sections(col().w_full().gap(12.0), request);
                    if let Some(num) = request.task {
                        sections = task_sections(state, sections, state.inbox_ui.linked_detail.as_ref(), None);
                        sections = sections.child(super::task_detail::linked_history(state, num));
                    }
                    sections
                };
                card = card.child(details.key("inbox-linked-fields"));
                buttons = buttons.child(super::ghost("inbox-linked-details", if state.inbox_ui.linked_collapsed {
                    m::web_inbox_details()
                } else { m::web_inbox_less() }, None, |state, _| {
                    state.inbox_ui.linked_collapsed = !state.inbox_ui.linked_collapsed;
                }));
            }
            for line in lines {
                card = card.child(label(line, BODY, text_1()).wrap());
            }
            if let Some(num) = request.task {
                let task = format!("Z-{num}");
                let line = match &request.task_title {
                    Some(title) => m::inbox_linked_task(&task, title),
                    None => task,
                };
                card = card.child(label(line, META, text_2()).truncate());
            }
        }
    }
    let close = super::ghost("inbox-linked-close", m::inbox_link_close(), None, |state, _| {
        state.inbox_ui.linked = None;
        state.inbox_ui.linked_detail = None;
        state.inbox_ui.linked_history = None;
    });
    Some(col().w_full().px(16.0).pb(12.0).child(card.child(buttons.child(close))))
}

/// Where the last answer went, under the pile: "„Breit“ · claude-toni arbeitet weiter".
pub fn receipt(state: &State) -> Option<El> {
    let receipt = state.inbox_ui.receipt.as_ref()?;
    let (glyph, color, line) = if receipt.sending {
        (&icons::CLOCK, text_2(), m::desktop_inbox_sending(&receipt.title))
    } else {
        (&icons::CHECK, strom(), receipt.text.clone())
    };
    Some(
        row()
            .key("inbox-receipt")
            .role("status")
            .w_full()
            .px(18.0)
            .pb(12.0)
            .gap(8.0)
            .center_y()
            .child(icon(glyph, 14.0, color))
            .child(label(line, META_STRONG, text_2()).grow(1.0).min_w(0.0).truncate()),
    )
}

/// The "Notiert" list: what agents noted for their own work, grouped by agent and project,
/// visibly agent-made, with one action for all and one per row.
pub fn records(state: &State, look: Look) -> El {
    let data = state.model.data.as_ref();
    let records = state.model.records();
    let mut column = col().key("inbox-records").w_full().gap(10.0).px(16.0);
    let intro = col().grow(1.0).min_w(0.0).gap(4.0)
        .child(label(m::web_inbox_noted(), TITLE, text_1()))
        .child(label(
            m::web_inbox_noted_sentence(),
            BODY,
            text_2(),
        ).wrap());
    let mut top = row().w_full().gap(16.0).center_y().child(intro);
    let single: Vec<_> = records.iter().filter_map(|item| state.keep_of(item)).collect();
    if !single.is_empty() {
        // The web's header action: "Keep all" when every row keeps a draft.
        let caption = if single.iter().all(|option| option.label == m::web_inbox_option_keep()) { m::web_inbox_keep_all() } else { m::web_inbox_tick_all() };
        top = top.child(super::ghost("records-keep-all", caption, Some(&icons::CHECK), |state, tx| {
            state.keep_all_records(tx)
        }));
    }
    column = column.child(top.pb(6.0));
    let harvests = state.model.harvests();
    let review = data.and_then(|data| data.area_review.clone());
    if records.is_empty() && harvests.is_empty() && review.is_none() {
        return column.child(super::empty(m::desktop_inbox_nothing_noted(), "records-empty"));
    }
    let mut list = col().w_full().gap(14.0).scroll(rune::ScrollSpec { stick_bottom: false }).scroll_edge_fade(24.0).min_h(0.0).shrink();
    // "Bereiche prüfen": one-time recommendation for owners, never waiting in the pile.
    if let Some(id) = review {
        let dismiss = super::ghost(
            "review-areas-dismiss",
            crate::i18n::messages::memory_upkeep_areas_done(),
            Some(&icons::CHECK),
            move |state, tx| {
                state.submit(crate::api::Edit::DismissAreaReview(id.clone()), crate::Submitted::None, tx);
            },
        )
        .disabled(state.pending.is_some());
        list = list.child(
            tile(col().key("record-review-areas").w_full().gap(8.0).px(14.0).py(12.0).radius(14.0))
                .border_dash(4.0, 4.0)
                .child(label(crate::i18n::messages::memory_upkeep_areas_title(), BODY, text_1()))
                .child(label(crate::i18n::messages::memory_upkeep_areas_body(), META, text_2()).wrap())
                .child(
                    row()
                        .gap(8.0)
                        .child(super::ghost(
                            "review-areas-settings",
                            crate::i18n::messages::memory_upkeep_areas_open_settings(),
                            None,
                            State::open_settings,
                        ))
                        .child(dismiss),
                ),
        );
    }
    // A harvest is one row with one action, as on the web: "Durchsehen" shows its drafts here,
    // and only then is "Alle übernehmen" offered. "Alle festschreiben" leaves it alone.
    for (source, items) in &harvests {
        let count = items.len();
        let from = items.first().map(|item| who(item, data)).unwrap_or_default();
        // A harvest by its source; an agent's own drafts for the person by the agent.
        let (caption, hint) = match source.strip_prefix("drafts:") {
            Some(agent) => (
                crate::i18n::messages::inbox_draft_bundle(agent, count as i64),
                crate::i18n::messages::inbox_draft_bundle_hint().to_string(),
            ),
            None => (
                crate::i18n::messages::inbox_harvest_bundle(count as i64),
                crate::i18n::messages::inbox_harvest_hint(&from),
            ),
        };
        let open = state.inbox_ui.harvests.iter().any(|s| s == source);
        let toggle = source.clone();
        let mut batch = col().key(format!("harvest-{source}")).w_full().gap(6.0).child(
            tile(row().w_full().min_h(52.0).px(12.0).py(8.0).gap(10.0).center_y().radius(14.0))
                .child(icon(&icons::SPARK, 14.0, hex(theme::SCHIMMER[0])))
                .child(
                    col().grow(1.0).min_w(0.0).gap(1.0)
                        .child(label(caption, BODY, text_1()).truncate())
                        .child(label(hint, META, text_2()).truncate()),
                )
                .child(super::ghost(
                    &format!("harvest-review-{source}"),
                    if open { crate::i18n::messages::inbox_fold() } else { crate::i18n::messages::inbox_review() },
                    Some(&icons::CHEVRON),
                    move |s, _| s.review_harvest(&toggle),
                )),
        );
        if open {
            for item in items {
                batch = batch.child(record_row(state, item, look));
            }
            let accept = source.clone();
            batch = batch.child(
                row().w_full().justify_end().child(super::ghost(
                    &format!("harvest-accept-{source}"),
                    crate::i18n::messages::inbox_adopt_all(),
                    Some(&icons::CHECK),
                    move |s, tx| s.accept_harvest(&accept, tx),
                )),
            );
        }
        list = list.child(batch);
    }
    let mut current: Option<String> = None;
    let mut group = col().w_full().gap(6.0);
    for item in records {
        let sender = data.map_or(Sender::System, |d| requests::sender(item, d));
        let name = sender.name().to_string();
        if current.as_ref() != Some(&name) {
            if current.is_some() {
                list = list.child(group);
            }
            let actor = data.and_then(|d| d.actor(None, item.from.as_deref()));
            let mut head = row().w_full().gap(8.0).center_y().pt(4.0)
                .child(avatar(actor, 24.0))
                .child(label(&name, if sender.agent() { TextStyle::new(13.5, 500.0).lh(18.0).mono() } else { META_STRONG }, text_1()));
            if let Some(relation) = sender.relation() {
                head = head.child(label(relation, META, hex(theme::SCHIMMER[0]).alpha(0.85)));
            }
            group = col().key(format!("records-from-{name}")).w_full().gap(6.0).child(head);
            current = Some(name);
        }
        group = group.child(record_row(state, item, look));
    }
    if current.is_some() {
        list = list.child(group);
    }
    column.child(list).grow(1.0).min_h(0.0)
}

fn record_row(state: &State, item: &InboxItem, look: Look) -> El {
    let data = state.model.data.as_ref();
    let id = item.id.clone();
    let mut text = col().grow(1.0).min_w(0.0).gap(1.0);
    let headline = match (item.kind, &item.task) {
        (InboxKind::Mention, _) => item.comment.clone().unwrap_or_else(|| m::web_inbox_eyebrow_mention().into()),
        (_, Some(task)) => task.title.clone(),
        _ => title(item),
    };
    text = text.child(label(headline, BODY, text_1()).w_full().min_w(0.0).truncate());
    // One line that ends before the buttons, with an ellipsis where it has to.
    let mut meta = row().w_full().min_w(0.0).gap(6.0).center_y();
    let mut facts: Vec<String> = Vec::new();
    if let Some(task) = &item.task {
        if let Some(project) = data.and_then(|d| d.project(task)) {
            meta = meta.child(bead(project_hue(data, project), 6.0));
            facts.push(project.name.clone());
        }
        facts.push(task.reference());
        if let Some(at) = task.expires_at {
            let days = (at - chrono::Utc::now()).num_days().max(0);
            facts.push(m::desktop_inbox_expires_in_days(days));
        }
    }
    let kind = match item.kind {
        InboxKind::Draft => m::web_inbox_noted(),
        InboxKind::Assigned => m::web_inbox_ask_placed(),
        InboxKind::Mention => m::web_inbox_eyebrow_mention(),
        InboxKind::KeyEnded => m::web_inbox_key_ended_eyebrow(),
        InboxKind::MemoryDigest => m::web_inbox_memory_eyebrow(),
        InboxKind::DocChange => m::web_inbox_doc_eyebrow(),
        _ => m::desktop_inbox_for_info(),
    };
    facts.push(kind.into());
    if let Some(page) = item.doc_change().and_then(|change| change.doc_title.or(change.doc)) {
        facts.push(m::web_inbox_quoted(page));
    }
    if let Some(age) = ago(item.created_at.as_deref()) {
        facts.push(age);
    }
    // An answered request: who answered, when, through which door.
    if let Some(line) = item.request.as_deref().and_then(requests::settled_line) {
        facts.push(line);
    }
    meta = meta.child(label(facts.join(" · "), META, text_3()).key(format!("record-meta-{id}")).min_w(0.0).shrink().truncate());
    text = text.child(meta);
    // The card's own options: its right-hand one, and its left-hand one when it has one.
    let mut actions = row().key(format!("record-actions-{id}")).gap(6.0).center_y();
    if let Some(keep) = state.keep_of(item) {
        let keep_id = id.clone();
        actions = actions.child(super::ghost(&format!("record-keep-{id}"), &keep.label, Some(&icons::CHECK), move |s, tx| {
            s.record_action(&keep_id, true, tx)
        }));
    }
    if let Some(drop) = state.drop_of(item) {
        let drop_id = id.clone();
        let press = move |s: &mut State, tx: &mut Tx| s.record_action(&drop_id, false, tx);
        // Taking a change back is a decision in words, not an ✕.
        actions = actions.child(if item.kind == InboxKind::DocChange {
            super::ghost(&format!("record-drop-{id}"), &drop.label, None, press).border(1.0, glut().alpha(0.55))
        } else {
            super::round(&format!("record-drop-{id}"), &drop.label, &icons::CLOSE, press)
        });
    }
    if let Some(slug) = item.doc_change().and_then(|change| change.doc) {
        actions = actions.child(super::round(&format!("record-open-{id}"), m::desktop_wiki_open_page(), &icons::CHEVRON, move |s, tx| {
            s.open_doc(&slug, tx)
        }));
    }
    if let Some(num) = item.task.as_ref().map(|t| t.num) {
        actions = actions.child(super::round(&format!("record-open-{id}"), m::web_inbox_open(), &icons::CHEVRON, move |s, tx| {
            s.open_task(num, tx)
        }));
    }
    let _ = look;
    let line = tile(
        row().key(format!("record-{id}")).w_full().min_h(52.0).px(12.0).py(8.0).gap(10.0).center_y().radius(14.0),
    )
    .border_dash(4.0, 4.0)
    .child(el().size(16.0, 16.0).radius(8.0).border(1.4, contrast().alpha(0.4)).border_dash(2.5, 2.5))
    .child(text)
    .child(actions);
    if let Some(change) = item.doc_change() {
        // The change itself under its row: source, fields, before and after, the quote.
        col().w_full().gap(6.0).child(line).child(doc_change_body(&item.id, &change, false).pl(38.0).pr(12.0))
    } else if item.kind == InboxKind::MemoryDigest && item.digest.is_some() {
        // Settled or hint-only wiki digest: keep remaining hints and Wake actions readable in Notiert.
        col().w_full().gap(6.0).child(line).child(digest_body(state, item, true, true, None).pl(38.0).pr(12.0))
    } else {
        line
    }
}

/// A changed field's name, as the web's `fieldName`.
fn field_name(field: &str) -> Option<&'static str> {
    Some(match field {
        "title" => m::web_inbox_field_title(),
        "standMd" => m::web_inbox_field_stand(),
        "standSources" => m::web_inbox_field_sources(),
        "agentNotes" => m::web_inbox_field_agent_notes(),
        "bodyMd" => m::web_inbox_field_body(),
        "kind" => m::web_inbox_field_kind(),
        "playbook" => m::web_inbox_field_playbook(),
        _ => return None,
    })
}

/// An agent's applied change, as `doc-change.card.tsx` shows it: "Source: … · Changed: …",
/// then the Stand before and now and the source's words. `full` adds the page link (the pile's
/// card; a Notiert row has its own open button).
pub fn doc_change_body(id: &str, change: &crate::api::DocChange, full: bool) -> El {
    let mut body = col().key(format!("doc-change-{id}")).w_full().gap(8.0);
    let mut facts = Vec::new();
    if let Some(source) = change.source.as_deref().filter(|s| !s.is_empty()) {
        facts.push(m::web_inbox_doc_source(source));
    }
    if !change.fields.is_empty() {
        let names: Vec<&str> = change
            .fields
            .iter()
            .map(|field| field_name(field).unwrap_or(field.as_str()))
            .collect();
        facts.push(m::web_inbox_doc_fields(names.join(", ")));
    }
    if !facts.is_empty() {
        body = body.child(label(facts.join(" · "), META, text_2()).w_full().wrap());
    }
    let block = |caption: &str, text: &str, color: Color| {
        col().w_full().gap(2.0)
            .child(label(caption, META, text_2()))
            .child(label(if text.is_empty() { "–" } else { text }, BODY, color).w_full().wrap())
    };
    if change.stand_changed() {
        body = body
            .child(block(m::web_inbox_doc_before(), change.before.as_deref().unwrap_or_default(), text_2()).key(format!("doc-change-before-{id}")))
            .child(block(m::web_inbox_doc_after(), change.after.as_deref().unwrap_or_default(), text_1()).key(format!("doc-change-after-{id}")));
    }
    if let Some(quote) = change.quote.as_deref().filter(|q| !q.is_empty()) {
        body = body.child(
            row().w_full().pl(10.0).border_sides([0.0, 0.0, 0.0, 2.0], line())
                .child(label(m::desktop_inbox_doc_quote_line(quote), BODY, text_2()).w_full().wrap()),
        );
    }
    if full && let Some(slug) = change.doc.clone() {
        body = body.child(super::ghost(&format!("doc-change-open-{id}"), m::desktop_wiki_open_page(), Some(&icons::CHEVRON), move |s, tx| s.open_doc(&slug, tx)));
    }
    body
}

/// Debug scenes on the made-up team of `mock::inbox::fragen`.
pub mod scenes {
    use crate::{State, api::Api, i18n::messages as m, state::Screen};
    use rune::Tx;

    fn team(state: &mut State) {
        if let Some(mock) = &mut state.mock {
            crate::mock::inbox::fragen(mock);
            if let Ok(snapshot) = mock.snapshot() {
                state.model.replace(snapshot);
            }
        }
        state.model.show(Screen::Inbox);
    }

    /// The agent's question on top: the people's cards (Mara's, Jonas's) come first and are
    /// put back.
    pub fn question(state: &mut State) {
        team(state);
        while let Some(id) = state.card().filter(|c| c.id != "in-r1").map(|c| c.id.clone()) {
            state.model.skip(&id);
        }
    }

    pub fn shared_handoff(state: &mut State) {
        use crate::{api::{Actor, InboxItem, InboxKind}, requests::{Handoff, Question, Request}};
        let Some(mock) = &mut state.mock else { return };
        let created = (chrono::Utc::now() - chrono::TimeDelta::minutes(12)).to_rfc3339();
        mock.data.actors.push(Actor {
            id: "codex-jonas".into(),
            handle: "codex-jonas".into(),
            name: "codex-jonas".into(),
            kind: "agent".into(),
            owner_id: Some("jonas".into()),
            ..Default::default()
        });
        let request = Request {
            id: "r1".into(),
            from: Some("codex-jonas".into()),
            to: Some("claude-toni".into()),
            owner_id: "jonas".into(),
            reviewer_id: Some(mock.data.me.id.clone()),
            created_at: created.clone(),
            deadline: (chrono::Utc::now() + chrono::TimeDelta::hours(5)).to_rfc3339(),
            asks_you: true,
            question: Question {
                question: m::desktop_inbox_mock_share_question().into(),
                activity: m::desktop_inbox_mock_share_reason().into(),
                blocker: m::server_inbox_handoff_agent_can_take_over().into(),
                fallback: m::desktop_inbox_mock_share_fallback().into(),
                ..Default::default()
            },
            handoff: Some(Handoff {
                shared: true,
                form: "text".into(),
                capability: Some("lichtplan".into()),
                evidence_needed: m::desktop_inbox_mock_evidence().into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        mock.data.inbox.insert(0, InboxItem {
            id: "in-r1".into(),
            kind: InboxKind::Request,
            card: "request:r1".into(),
            created_at: Some(created),
            from: request.from.clone(),
            from_kind: Some("agent".into()),
            request: Some(Box::new(request)),
            ..Default::default()
        });
        if let Ok(snapshot) = mock.snapshot() { state.model.replace(snapshot); }
        state.model.show(Screen::Inbox);
        while let Some(id) = state.card().filter(|c| c.id != "in-r1").map(|c| c.id.clone()) {
            state.model.skip(&id);
        }
    }

    pub fn opened(state: &mut State) {
        question(state);
        state.toggle_card(&mut Tx::default());
    }

    pub fn answered(state: &mut State) {
        question(state);
        state.assume_presented();
        state.inbox_option(1, &mut Tx::default());
    }

    /// The question as a two-step clarification (`request.clarify`).
    pub fn clarify(state: &mut State) {
        question(state);
        if let Some(request) = state.model.data.as_mut().and_then(|d| d.inbox.iter_mut().find(|c| c.id == "in-r1"))
            .and_then(|card| card.request.as_mut())
        {
            request.clarify = Some(vec![
                crate::requests::Clarify {
                    question: m::desktop_inbox_mock_width_question().into(),
                    options: vec![m::desktop_inbox_mock_narrow().into(), m::desktop_inbox_mock_wide().into()],
                    recommended: m::desktop_inbox_mock_wide().into(),
                },
                crate::requests::Clarify {
                    question: m::desktop_inbox_mock_sidebar_question().into(),
                    options: vec![m::web_inbox_yes().into(), m::web_inbox_no().into()],
                    recommended: m::web_inbox_no().into(),
                },
            ]);
        }
    }

    /// The approval on top, one of its bound values arrived without a value.
    pub fn incomplete(state: &mut State) {
        team(state);
        if let Some(data) = state.model.data.as_mut()
            && let Some(payload) = data.inbox.iter_mut().find(|c| c.id == "in-r2")
                .and_then(|card| card.request.as_mut()?.approval.as_mut()?.payload.as_mut())
        {
            payload.values[1].value = serde_json::Value::Null;
        }
        state.bring_card("in-r2");
    }

    /// The key request on top with its private field open.
    pub fn credential(state: &mut State) {
        team(state);
        state.bring_card("in-r4");
        state.request_field(Some(crate::requests::Field::Credential), &mut Tx::default());
    }

    pub fn notiert(state: &mut State) {
        team(state);
        state.inbox_ui.notiert = true;
    }

    /// The full pile (`mock::inbox::stapel`): eight cards for 54 rows.
    pub fn stapel(state: &mut State) {
        if let Some(mock) = &mut state.mock {
            crate::mock::inbox::stapel(mock);
            if let Ok(snapshot) = mock.snapshot() {
                state.model.replace(snapshot);
            }
        }
        state.model.show(Screen::Inbox);
    }

    /// The first go of 25 drafts on top, opened, three of them ticked.
    pub fn burst(state: &mut State) {
        stapel(state);
        let Some(card) = state.model.inbox().into_iter().find(|c| c.rows.len() == 25).cloned() else { return };
        state.bring_card(&card.id);
        state.toggle_card(&mut Tx::default());
        for row in card.rows.iter().take(3) {
            state.tick_draft(&card.id, &row.id);
        }
    }

    /// The key request on top: every key with its collection and when it applies.
    pub fn keys(state: &mut State) {
        stapel(state);
        state.bring_card("in-k1");
    }

    /// The day's wiki digest on top, its lines decided in place.
    pub fn digest(state: &mut State) {
        stapel(state);
        let id = state.model.inbox().into_iter().find(|c| c.kind == crate::api::InboxKind::MemoryDigest).map(|c| c.id.clone());
        if let Some(id) = id {
            state.bring_card(&id);
        }
    }

    pub fn stapel_notiert(state: &mut State) {
        stapel(state);
        state.inbox_ui.notiert = true;
    }

    /// The morning's mix (`mock::inbox::morgen`): 4 waiting cards and 4 Notiert items.
    pub fn morgen(state: &mut State) {
        if let Some(mock) = &mut state.mock {
            crate::mock::inbox::morgen(mock);
            if let Ok(snapshot) = mock.snapshot() {
                state.model.replace(snapshot);
            }
        }
        state.model.show(Screen::Inbox);
    }

    pub fn morgen_notiert(state: &mut State) {
        morgen(state);
        state.inbox_ui.notiert = true;
    }

    pub fn senders(state: &mut State) {
        team(state);
        state.inbox_ui.gallery = true;
    }

    /// Show the four waiting cards and group agent drafts in the Notiert tab.
    pub fn annahme(state: &mut State) {
        if let Some(mock) = &mut state.mock {
            crate::mock::inbox::annahme(mock);
            if let Ok(snapshot) = mock.snapshot() {
                state.model.replace(snapshot);
            }
        }
        state.model.show(Screen::Inbox);
    }

    pub fn annahme_notiert(state: &mut State) {
        annahme(state);
        state.inbox_ui.notiert = true;
    }

    fn follow(state: &mut State, link: &str) {
        if let Some(target) = crate::desktop::parse_link(link) {
            state.go_to(target, &mut Tx::default());
        }
    }

    /// The takeover's link, as `request.takeover` returns it: its card on top, opened.
    pub fn annahme_link(state: &mut State) {
        annahme(state);
        follow(state, "zack://inbox/6b0c8f8e-3f2a-4a8e-9a39-2f3c1f0b7d21");
    }

    /// The link of an approval Toni already declined: read by its id, it says what happened.
    pub fn annahme_settled(state: &mut State) {
        annahme(state);
        follow(state, "zack://inbox/5d1e2f30-7a4b-4c5d-8e6f-000000000001");
    }

    /// A key review opened by its request id, as the Keys page and its link open it.
    pub fn annahme_key_link(state: &mut State) {
        annahme(state);
        state.go_to(crate::desktop::Target::InboxRequest("a-k0".into()), &mut Tx::default());
    }

    /// The link of a takeover that waits but is not among the loaded cards: read by its id, it
    /// is the ordinary card, on top and open.
    pub fn annahme_unloaded(state: &mut State) {
        annahme(state);
        follow(state, "zack://inbox/5d1e2f30-7a4b-4c5d-8e6f-000000000007");
    }

    /// The link of a hand-over Toni only reads (Mara decides it): read-only, nothing to press
    /// but "Schließen", nothing counted.
    pub fn annahme_read_only(state: &mut State) {
        annahme(state);
        follow(state, "zack://inbox/5d1e2f30-7a4b-4c5d-8e6f-000000000009");
    }

    /// The link of a takeover that ran out: what the agent did instead, nothing to answer.
    pub fn annahme_expired(state: &mut State) {
        annahme(state);
        follow(state, "zack://inbox/5d1e2f30-7a4b-4c5d-8e6f-000000000008");
    }
}
