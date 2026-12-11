//! Incoming handoffs and outgoing requests on the Agents screen, as the web's `HandoffLog`
//! (`apps/web/src/inbox/RequestCards.tsx`): hand-overs with stop and block-delivery actions
//! for the people they involve, and the person's own open questions, each withdrawn with a
//! reason (`request.stop`). Pages of 15, newer and older.
use crate::i18n::messages;
use super::*;
use crate::{
    Submitted,
    api::{Edit, Loaded, Page, Result},
    requests::{HandoffTurn, Request, RequestState},
};

fn status_label(status: &str) -> &str {
    match status {
        "submitted" => messages::desktop_handoffs_waiting_for_agent(),
        "working" => messages::desktop_handoffs_working(),
        "input_required" => messages::desktop_handoffs_needs_decision(),
        "completed" => messages::desktop_handoffs_completed(),
        "rejected" => messages::desktop_handoffs_rejected(),
        "canceled" => messages::desktop_handoffs_stopped(),
        "failed" => messages::desktop_handoffs_expired(),
        _ => "",
    }
}

/// Which list and which page of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogQuery {
    pub outgoing: bool,
    pub before: Option<String>,
}

#[derive(Default)]
pub struct Handoffs {
    pub outgoing: bool,
    /// The cursors of the pages gone through, newest first; the last one is shown.
    pub cursors: Vec<String>,
    pub page: Option<Result<(Vec<Request>, Option<String>)>>,
    /// The own request whose withdrawal reason is being typed.
    pub editing: Option<String>,
    pub reason: TextEdit,
    /// A refused stop, by request.
    pub error: Option<(String, String)>,
}

impl Handoffs {
    fn query(&self) -> LogQuery {
        LogQuery { outgoing: self.outgoing, before: self.cursors.last().cloned() }
    }
}

/// Whether the person may stop this hand-over or block its delivery (the web's `canStop`).
pub fn can_stop(request: &Request, me: &str) -> bool {
    (request.owner_id == me || request.reviewer_id.as_deref() == Some(me))
        && request.stopped_at.is_none()
        && (request.state == RequestState::Pending
            || (request.state == RequestState::Answered
                && (request.secret_ref.is_some() || request.handoff.as_ref().is_some_and(|h| h.slot.is_some()))
                && request.decision.as_deref() != Some("denied")
                && request.closed_at.is_none()))
}

impl State {
    pub fn load_handoffs(&mut self) {
        self.load(Page::Requests(self.handoffs.query()));
    }

    pub fn handoffs_loaded(&mut self, query: LogQuery, result: Result<Loaded>) {
        // Only the list still asked for.
        if query != self.handoffs.query() {
            return;
        }
        self.handoffs.page = Some(result.and_then(|loaded| match loaded {
            Loaded::Requests(rows, before) => Ok((rows, before)),
            _ => Err(crate::api::ApiError::local(messages::desktop_handoffs_unexpected())),
        }));
    }

    fn handoff_list(&mut self, outgoing: bool) {
        let log = &mut self.handoffs;
        log.outgoing = outgoing;
        log.cursors.clear();
        log.editing = None;
        log.reason.clear();
        log.error = None;
        log.page = None;
        self.load_handoffs();
    }

    fn handoff_page(&mut self, older: bool) {
        let log = &mut self.handoffs;
        if older {
            let Some(before) = log.page.as_ref().and_then(|p| p.as_ref().ok()).and_then(|(_, b)| b.clone()) else { return };
            log.cursors.push(before);
        } else {
            log.cursors.pop();
        }
        log.page = None;
        self.load_handoffs();
    }

    fn stop_request(&mut self, id: String, reason: Option<String>, tx: &mut Tx) {
        self.handoffs.error = None;
        self.submit(Edit::StopRequest { id: id.clone(), reason }, Submitted::StopRequest(id), tx);
    }

    fn withdraw_own(&mut self, tx: &mut Tx) {
        let Some(id) = self.handoffs.editing.clone() else { return };
        let reason = self.handoffs.reason.text.trim().to_string();
        if reason.is_empty() {
            return;
        }
        self.stop_request(id, Some(reason), tx);
    }

    pub fn request_stopped(&mut self) {
        self.handoffs.editing = None;
        self.handoffs.reason.clear();
        self.load_handoffs();
    }

    pub fn request_stop_failed(&mut self, id: &str, message: String) -> bool {
        if self.model.screen != Screen::Agents {
            return false;
        }
        self.handoffs.error = Some((id.to_string(), message));
        true
    }
}

pub fn view(state: &State) -> El {
    let log = &state.handoffs;
    let busy = state.pending.is_some();
    let data = state.model.data.as_ref();
    let me = data.map(|d| d.me.id.clone()).unwrap_or_default();
    let mut tabs = row().key("handoff-tabs").gap(6.0);
    for (key, caption, outgoing) in [("handoffs-in", messages::desktop_handoffs_handoffs(), false), ("handoffs-out", messages::desktop_handoffs_outgoing(), true)] {
        let on = log.outgoing == outgoing;
        let mut tab = ghost(key, caption, None, move |s, _| {
            if s.handoffs.outgoing != outgoing {
                s.handoff_list(outgoing);
            }
        })
        .checked(on);
        if on {
            tab = tab.fill(fill_2()).border(1.0, line_strong());
        }
        tabs = tabs.child(tab);
    }
    let mut list = col().key("handoff-list").w_full().gap(8.0);
    match &log.page {
        None => list = list.child(label(messages::desktop_handoffs_loading(), META, text_2())),
        Some(Err(error)) => list = list.child(label(error.one_line(), META, glut()).role("alert").wrap()),
        Some(Ok((rows, _))) if rows.is_empty() => {
            list = list.child(label(if log.outgoing { messages::desktop_handoffs_no_outgoing() } else { messages::desktop_handoffs_no_handoffs() }, META, text_2()))
        }
        Some(Ok((rows, _))) => {
            for request in rows {
                list = list.child(entry(state, request, &me, busy));
            }
        }
    }
    let mut pages = row().gap(8.0);
    if !log.cursors.is_empty() {
        pages = pages.child(ghost("handoffs-newer", messages::desktop_handoffs_newer(), None, |s, _| s.handoff_page(false)));
    }
    if log.page.as_ref().and_then(|p| p.as_ref().ok()).is_some_and(|(_, before)| before.is_some()) {
        pages = pages.child(ghost("handoffs-older", messages::desktop_handoffs_older(), None, |s, _| s.handoff_page(true)));
    }
    col().key("handoffs").w_full().gap(10.0).child(tabs).child(list).child(pages)
}

fn entry(state: &State, request: &Request, me: &str, busy: bool) -> El {
    let log = &state.handoffs;
    let data = state.model.data.as_ref();
    let to = match (&request.to, &request.handoff) {
        (Some(to), _) => format!(" → @{to}"),
        (None, None) => data.and_then(|d| d.actor(Some(&request.owner_id), None)).map(|a| format!(" → @{}", a.handle)).unwrap_or_default(),
        _ => String::new(),
    };
    let status = if request.question.withdrawal.is_some() {
        messages::desktop_handoffs_withdrawn()
    } else {
        request.status.as_deref().map_or("", status_label)
    };
    let mut meta = format!("@{}{to}", request.from.as_deref().unwrap_or("?"));
    if !status.is_empty() {
        meta.push_str(&format!(" · {status}"));
    }
    if let Some(at) = crate::api::parse_time(&request.created_at) {
        meta.push_str(&format!(" · {}", at.with_timezone(&chrono::Local).format(messages::desktop_handoffs_timestamp())));
    }
    let id = request.id.clone();
    let mut tile_body = col().key(format!("handoff-{}", request.id)).w_full().gap(4.0)
        .child(label(request.question_text(crate::i18n::lang()), STRONG, text_1()).wrap())
        .child(label(meta, META, text_2()).wrap());
    if let Some(preset) = &request.autonomy {
        let words = crate::api::agents::AUTONOMY.iter()
            .find(|(id, _)| *id == preset)
            .map_or(preset.as_str(), |(_, caption)| caption());
        tile_body = tile_body.child(label(words, META, text_2()));
    }
    match request.handoff.as_ref() {
        Some(h) if h.slot.is_some() => tile_body = tile_body.child(label(messages::desktop_handoffs_destination(h.slot.as_deref().unwrap_or_default()), META, text_2())),
        Some(h) if h.form == "credential" => {
            tile_body = tile_body.child(label(messages::desktop_handoffs_private_destination(request.from.as_deref().unwrap_or("?")), META, text_2()))
        }
        _ => {}
    }
    if let Some(w) = &request.question.withdrawal {
        tile_body = tile_body.child(label(messages::desktop_handoffs_withdrawn_by(&w.by, &w.reason), BODY, text_2()).wrap());
    }
    let thread = request.handoff.as_ref().map(|h| h.thread.as_slice()).unwrap_or_default();
    if !thread.is_empty() {
        tile_body = tile_body.child(self::thread(&request.id, thread));
    }
    if let Some(answer) = request.answer_text().filter(|_| !thread.last().is_some_and(|turn| turn.r#final)) {
        tile_body = tile_body.child(label(answer, BODY, text_2()).wrap());
    }
    if let Some(evidence) = &request.evidence {
        tile_body = tile_body.child(label(evidence, META, text_2()).wrap());
    }
    if log.outgoing {
        if log.editing.as_deref() == Some(request.id.as_str()) {
            let ready = !log.reason.text.trim().is_empty();
            tile_body = tile_body
                .child(label(messages::desktop_handoffs_reason(), META, text_2()))
                .child(input(&log.reason, "handoff-reason", messages::desktop_handoffs_reason(), messages::desktop_handoffs_reason())
                    .max_len(crate::text_limits::REQUEST_STOP_REASON)
                    .on_edit(|s: &mut State| &mut s.handoffs.reason)
                    .on_submit(|s: &mut State, tx| s.withdraw_own(tx)))
                .child(row().gap(8.0)
                    .child(ghost("handoff-withdraw-confirm", messages::desktop_handoffs_confirm_withdraw(), None, |s, tx| s.withdraw_own(tx)).disabled(!ready || busy))
                    .child(ghost("handoff-withdraw-cancel", messages::desktop_handoffs_cancel(), None, |s, _| s.handoffs.editing = None)));
        } else if request.question.withdrawal.is_none() {
            tile_body = tile_body.child(row().child(ghost(&format!("handoff-withdraw-{}", request.id), messages::desktop_handoffs_withdraw(), None, move |s, tx| {
                s.handoffs.editing = Some(id.clone());
                s.handoffs.reason.clear();
                s.handoffs.error = None;
                tx.focus("handoff-reason", true);
            })));
        }
    } else if can_stop(request, me) {
        let caption = if request.state == RequestState::Pending { messages::desktop_handoffs_stop() } else { messages::desktop_handoffs_block_delivery() };
        tile_body = tile_body.child(row().child(ghost(&format!("handoff-stop-{}", request.id), caption, None, move |s, tx| {
            s.stop_request(id.clone(), None, tx)
        }).disabled(busy)));
    }
    if let Some((_, message)) = log.error.as_ref().filter(|(rid, _)| *rid == request.id) {
        tile_body = tile_body.child(label(message, META, glut()).role("alert").wrap());
    }
    tile(tile_body.padding(12.0).radius(14.0))
}

/// A hand-over's replies as one thread, as the web's `HandoffThread`.
fn thread(id: &str, turns: &[HandoffTurn]) -> El {
    let mut list = col().key(format!("handoff-thread-{id}")).w_full().gap(6.0)
        .child(label(messages::handoff_thread_title(turns.len() as i64), META, text_2()));
    for turn in turns {
        let mut meta = format!("@{} · {}", turn.by, messages::handoff_thread_side(&turn.side));
        if let Some(at) = crate::api::parse_time(&turn.at) {
            let pattern = if crate::i18n::lang() == crate::i18n::Lang::De { "%d.%m., %H:%M" } else { "%d %b, %H:%M" };
            meta.push_str(&format!(" · {}", at.with_timezone(&chrono::Local).format(pattern)));
        }
        if turn.r#final {
            meta.push_str(&format!(" · {}", messages::handoff_thread_final()));
        }
        list = list.child(label(meta, META, text_2()).wrap()).child(label(&turn.text, BODY, text_1()).wrap());
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(value: serde_json::Value) -> Request {
        serde_json::from_value(value).expect("request")
    }

    #[test]
    fn only_an_involved_owner_stops_and_only_while_there_is_something_to_stop() {
        let waiting = request(serde_json::json!({ "id": "a", "ownerId": "me", "state": "pending", "handoff": { "form": "task" } }));
        assert!(can_stop(&waiting, "me"));
        assert!(!can_stop(&waiting, "someone"));
        let delivered = request(serde_json::json!({
            "id": "b", "ownerId": "x", "reviewerId": "me", "state": "answered", "secretRef": "ref",
            "handoff": { "form": "credential" },
        }));
        assert!(can_stop(&delivered, "me"));
        let denied = request(serde_json::json!({ "id": "c", "ownerId": "me", "state": "answered", "secretRef": "ref", "decision": "denied" }));
        assert!(!can_stop(&denied, "me"));
        let answered = request(serde_json::json!({ "id": "d", "ownerId": "me", "state": "answered" }));
        assert!(!can_stop(&answered, "me"));
        let stopped = request(serde_json::json!({ "id": "e", "ownerId": "me", "state": "pending", "stoppedAt": "2026-12-01T10:00:00Z" }));
        assert!(!can_stop(&stopped, "me"));
    }

    #[test]
    fn a_delivered_credential_is_known_by_its_presence_only() {
        let delivered = request(serde_json::json!({ "id": "b", "secretRef": "kept-nowhere", "state": "answered" }));
        assert!(delivered.secret_ref.is_some());
        assert!(!format!("{delivered:?}").contains("kept-nowhere"));
    }

    #[test]
    fn a_hand_over_reads_its_replies_in_order_with_the_one_that_settled_it() {
        let asked = request(serde_json::json!({
            "id": "f", "ownerId": "me", "state": "answered", "answer": "Postgres 18.1",
            "handoff": { "form": "question", "thread": [
                { "by": "claude-sasha", "actorId": "s", "at": "2026-12-09T10:01:00Z", "text": "Staging?", "side": "receiver" },
                { "by": "claude-toni", "actorId": "t", "at": "2026-12-09T10:02:00Z", "text": "Ja.", "side": "asker" },
                { "by": "claude-sasha", "actorId": "s", "at": "2026-12-09T10:03:00Z", "text": "Postgres 18.1", "side": "receiver", "final": true },
            ] },
        }));
        let thread = &asked.handoff.as_ref().expect("handoff").thread;
        assert_eq!(thread.iter().map(|turn| turn.side.as_str()).collect::<Vec<_>>(), ["receiver", "asker", "receiver"]);
        assert!(thread.last().is_some_and(|turn| turn.r#final));
        assert_eq!(messages::handoff_thread_side_in(crate::i18n::Lang::De, "asker"), "fragt");
        assert_eq!(messages::handoff_thread_title_in(crate::i18n::Lang::En, 3), "Thread · 3 replies");
    }
}
