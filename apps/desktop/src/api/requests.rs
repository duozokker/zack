//! The request operations of the desktop API layer: reading the requests the Inbox points at,
//! answering them, and keeping records. A child of `api` so it uses the same private calls.

use crate::i18n::messages;
use super::*;
use crate::requests::{Reply, Request, RequestEdit, RequestPage};
use std::collections::HashMap;

/// At most this many requests are looked up one by one per refresh (expired or settled ones
/// that `open: true` no longer lists). The rest wait, unanswerable, for the next refresh.
const LOOKUPS: usize = 8;
/// Pages of open requests read per refresh, 50 each.
const PAGES: usize = 10;

impl Http {
    /// Fills in the request every `Request` item points at. A request that is answered
    /// elsewhere leaves the pile; one this version cannot read stays a card to take note of.
    pub(super) fn attach_requests(&self, inbox: Vec<InboxItem>) -> Vec<InboxItem> {
        let wanted: Vec<String> =
            inbox.iter().filter_map(|item| item.request.as_ref().map(|r| r.id.clone())).collect();
        if wanted.is_empty() {
            return inbox;
        }
        let mut known: HashMap<String, Request> = HashMap::new();
        let mut before: Option<String> = None;
        for _ in 0..PAGES {
            let mut input = json!({ "open": true, "limit": 50 });
            if let Some(cursor) = &before {
                input["before"] = json!(cursor);
            }
            match self.call::<RequestPage>("request.list", input) {
                Ok(page) => {
                    before = page.before.clone();
                    known.extend(page.readable().into_iter().map(|r| (r.id.clone(), r)));
                }
                Err(error) => {
                    // Not read now is not gone: those cards stay, without answers, until the
                    // next refresh reads them.
                    eprintln!("request.list: {}", error.message);
                    break;
                }
            }
            if before.is_none() || wanted.iter().all(|id| known.contains_key(id)) {
                break;
            }
        }
        for id in wanted.iter().filter(|id| !known.contains_key(*id)).take(LOOKUPS).cloned().collect::<Vec<_>>() {
            if let Ok(page) = self.call::<RequestPage>("request.list", json!({ "id": id })) {
                for request in page.readable() {
                    known.insert(request.id.clone(), request);
                }
            }
        }
        inbox
            .into_iter()
            .filter_map(|mut item| {
                let Some(id) = item.request.as_ref().map(|r| r.id.clone()) else { return Some(item) };
                // The server decides whether it still waits (`role`); an answered request
                // stays a row to take note of, as on the web.
                match known.remove(&id) {
                    Some(request) => {
                        item.request = Some(Box::new(request));
                        Some(item)
                    }
                    None => {
                        item.request = None;
                        Some(item)
                    }
                }
            })
            .collect()
    }

    pub(super) fn answer_request(&self, edit: RequestEdit) -> Result<Outcome> {
        let RequestEdit { item, reply } = edit;
        let id = item.request.as_ref().map(|r| r.id.clone()).filter(|id| !id.is_empty());
        let events = match (&reply, id) {
            // A card a link opened has no Inbox row of its own to clear.
            (Reply::Seen, _) | (_, None) if item.id.starts_with("link:") => Vec::new(),
            (Reply::Seen, _) | (_, None) => {
                self.audited("inbox.clear", json!({ "id": item.id, "action": "seen" }))?
            }
            (Reply::Text(text), Some(id)) => {
                self.audited("request.answer", json!({ "id": id, "reply": text }))?
            }
            (Reply::ActionDone | Reply::Acknowledge, Some(id)) => {
                let code = match reply {
                    Reply::ActionDone => "Erledigt", // i18n-ignore: fixed request.answer protocol value
                    _ => "Gesehen", // i18n-ignore: fixed request.answer protocol value
                };
                self.audited("request.answer", json!({ "id": id, "reply": code }))?
            }
            (Reply::Verdict(verdict, note), Some(id)) => {
                let mut body = json!({ "id": id, "verdict": verdict });
                if let Some(note) = note {
                    body["reply"] = json!(note);
                }
                self.audited("request.answer", body)?
            }
            (Reply::Selections(picked), Some(id)) => {
                self.audited("request.answer", json!({ "id": id, "selections": picked }))?
            }
            (Reply::Credential(secret), Some(id)) => {
                // Borrowed straight from the secret: no copy of the value is made here, and
                // nothing about it is kept, logged or returned.
                #[derive(Serialize)]
                struct Private<'a> {
                    id: &'a str,
                    credential: &'a str,
                }
                self.send::<Value>("request.answer", Private { id: &id, credential: secret.expose() })?;
                Vec::new()
            }
            (Reply::Decide(decision), Some(id)) => {
                self.audited("request.decide", json!({ "id": id, "decision": decision }))?;
                Vec::new()
            }
            (Reply::Keys(keys), Some(id)) => {
                self.audited("request.answer", json!({ "id": id, "verdict": "yes", "approvedKeys": keys }))?;
                Vec::new()
            }
            (Reply::KeysDeclined(note), Some(id)) => {
                let mut body = json!({ "id": id, "verdict": "no" });
                if let Some(note) = note {
                    body["reply"] = json!(note);
                }
                self.audited("request.answer", body)?;
                Vec::new()
            }
            (Reply::Return(reason), Some(id)) => {
                self.audited("request.return", json!({ "id": id, "reason": reason }))?;
                Vec::new()
            }
        };
        // A key decision says what came of it: released, waiting for the owner, or declined.
        let notice = match (&reply, item.request.as_deref().and_then(Request::key_review)) {
            (Reply::Keys(_) | Reply::KeysDeclined(_), Some((review, card))) => {
                let agent = if card.agent.kind == "agent" { format!("@{}", card.agent.handle) } else { card.person.name.clone() };
                let next = card.items.iter().find_map(|part| part.next.as_ref()).map(|n| n.name.as_str());
                Some(self.key_outcome(&review.batch, &agent, next))
            }
            _ => None,
        };
        Ok(Outcome {
            undo: if reply.undoable() { Undo::events(events) } else { None },
            notice,
            ..Outcome::default()
        })
    }

    /// Only take note of a card: every row it stands for is cleared with `action`.
    pub(super) fn take_note(&self, item: InboxItem, action: &str) -> Result<Outcome> {
        let mut events = Vec::new();
        for id in item.row_ids() {
            match self.audited("inbox.clear", json!({ "id": id, "action": action })) {
                Ok(done) => events.splice(0..0, done).for_each(drop),
                Err(error) if events.is_empty() => return Err(error),
                Err(error) => return Ok(Outcome { undo: Undo::events(events), warning: Some(error), ..Outcome::default() }),
            }
        }
        Ok(Outcome { undo: Undo::events(events), ..Outcome::default() })
    }

    /// An agent's applied wiki change taken back in one step, as the web's doc-change card does
    /// it: the change's own event reverted, then the record cleared. One Z restores both.
    pub(super) fn revert_change(&self, item: InboxItem, event: &str) -> Result<Outcome> {
        let mut events = self.audited("history.revert", json!({ "id": event })).map_err(super::history::revert_error)?;
        for id in item.row_ids() {
            match self.audited("inbox.clear", json!({ "id": id, "action": "reverted" })) {
                Ok(done) => events.splice(0..0, done).for_each(drop),
                Err(error) => return Ok(Outcome { undo: Undo::events(events), warning: Some(error), ..Outcome::default() }),
            }
        }
        Ok(Outcome { undo: Undo::events(events), ..Outcome::default() })
    }

    /// A burst's drafts taken or discarded, one ordinary write each, so that one Z takes the
    /// whole step back (the web's chained `actions.run`). A write that got through before a
    /// later one failed is taken back first: the card returns as it was, not half decided.
    pub(super) fn decide_drafts(&self, card: &InboxItem, approve: bool, rows: &[String]) -> Result<Outcome> {
        let op = if approve { "task.approve" } else { "task.reject" };
        let mut events: Vec<String> = Vec::new();
        for task in Edit::draft_tasks(card, rows) {
            match self.audited(op, json!({ "id": task.num })) {
                Ok(done) => events.splice(0..0, done).for_each(drop),
                Err(error) => {
                    for id in &events {
                        let _ = self.audited("history.revert", json!({ "id": id }));
                    }
                    return Err(error);
                }
            }
        }
        Ok(Outcome { undo: Undo::events(events), ..Outcome::default() })
    }

    /// One digest line settled in place, as the web's digest does it (nothing to undo there).
    pub(super) fn settle_digest_line(&self, line: &DigestLine) -> Result<Outcome> {
        match line.kind.as_str() {
            "stale_doc" => self.write("doc.verify", json!({ "slug": line.action_id }))?,
            "dormant_project" => self.write("project.restore", json!({ "slug": line.action_id }))?,
            // Only a correction is taken over in place: the card shows the whole change.
            "doc_suggestion" if line.correction.is_some() => self.write("suggestion.apply", json!({ "id": line.action_id }))?,
            _ => return Err(ApiError::local(messages::desktop_requests_resolve_on_page())),
        };
        Ok(Outcome::default())
    }

    /// The result of a key decision in one sentence, from the request's batch (`key.status`),
    /// as the web says it.
    fn key_outcome(&self, batch: &str, agent: &str, next: Option<&str>) -> String {
        #[derive(Deserialize, Default)]
        #[serde(default, rename_all = "camelCase")]
        struct Item {
            state: String,
            selected: Vec<String>,
            expires_at: Option<String>,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Status {
            items: Vec<Item>,
        }
        let Ok(status) = self.call::<Status>("key.status", json!({ "id": batch })) else {
            return "Gespeichert.".into();
        };
        let ready: Vec<&Item> = status.items.iter().filter(|i| i.state == "ready" && !i.selected.is_empty()).collect();
        let waiting: Vec<&Item> = status.items.iter().filter(|i| i.state == "owner" || i.state == "person").collect();
        let mut parts = Vec::new();
        if !ready.is_empty() {
            let names: Vec<String> = ready.iter().flat_map(|i| i.selected.clone()).collect();
            let mut ends: Vec<&str> = ready.iter().filter_map(|i| i.expires_at.as_deref()).collect();
            ends.sort_unstable();
            let until = ends
                .first()
                .and_then(|at| parse_time(at))
                .map(|at| messages::desktop_requests_approved_until(at.with_timezone(&chrono::Local).format("%H:%M")))
                .unwrap_or_default();
            parts.push(messages::desktop_requests_key_approved(agent, crate::requests::list_names(&names), until));
        }
        if !waiting.is_empty() {
            let names: Vec<String> = waiting.iter().flat_map(|i| i.selected.clone()).collect();
            parts.push(messages::desktop_requests_approval_passed_on(crate::requests::list_names(&names), next.unwrap_or(messages::desktop_requests_responsible_person())));
        }
        if parts.is_empty() {
            parts.push(messages::desktop_requests_request_declined(agent));
        }
        parts.join(" ")
    }

    /// "Alle festschreiben": the drafts are kept (`task.approve`), mentions and requests that
    /// need nothing are read. Stops at the first failure and keeps what went through undoable.
    pub(super) fn keep_records(&self, items: Vec<InboxItem>) -> Result<Outcome> {
        let mut events = Vec::new();
        for item in items {
            let result = match (&item.kind, &item.task) {
                (InboxKind::Draft, Some(task)) => self.audited("task.approve", json!({ "id": task.num })),
                _ => self.audited("inbox.clear", json!({ "id": item.id, "action": "read" })),
            };
            match result {
                Ok(done) => events.splice(0..0, done).for_each(drop),
                Err(error) if events.is_empty() => return Err(error),
                Err(error) => {
                    return Ok(Outcome { undo: Undo::events(events), warning: Some(error), ..Outcome::default() });
                }
            }
        }
        Ok(Outcome { undo: Undo::events(events), ..Outcome::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::requests::RequestState;
    use std::{io::{BufRead, BufReader, Read, Write}, net::TcpListener, thread};

    /// Serves one canned reply per expected operation and hands back the bodies it received.
    fn serve(replies: Vec<(&'static str, Value)>) -> (String, thread::JoinHandle<Vec<Value>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let handle = thread::spawn(move || {
            let mut bodies = Vec::new();
            for (op, data) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with(&format!("POST /api/v1/op/{op} ")), "{line}");
                let mut length = 0;
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" { break; }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                bodies.push(serde_json::from_slice(&body).unwrap());
                let reply = json!({ "ok": true, "data": data, "events": ["e-1"] }).to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}", reply.len()).unwrap();
            }
            bodies
        });
        (url, handle)
    }

    fn http(url: String) -> Http {
        Http::new(Config { url, token: "mock".into(), id: "p1".into(), app: false }).unwrap()
    }

    fn item(id: &str, request: Option<&str>) -> InboxItem {
        InboxItem {
            id: id.into(),
            kind: InboxKind::Request,
            task: None,
            comment_id: None,
            from: None,
            from_kind: None,
            comment: None,
            patch: None,
            created_at: None,
            also: Vec::new(),
            request: request.map(|id| Box::new(Request { id: id.into(), ..Request::default() })),
            title: None,
            time_week_id: None,
            week: None,
            week_actor: None,
            time_entry_id: None,
            ..Default::default()
        }
    }

    #[test]
    fn zuruecknehmen_reverts_the_change_then_clears_its_record() {
        let (url, server) = serve(vec![("history.revert", json!({})), ("inbox.clear", json!({}))]);
        let mut row = item("c1", None);
        row.kind = InboxKind::DocChange;
        let outcome = http(url).revert_change(row, "ev-9").unwrap();
        let bodies = server.join().unwrap();
        assert_eq!(bodies, vec![json!({ "id": "ev-9" }), json!({ "id": "c1", "action": "reverted" })]);
        // One Z restores both.
        assert!(matches!(outcome.undo, Some(Undo::Remote { ref events, .. }) if events.len() == 2));
    }

    #[test]
    fn only_a_correction_is_taken_over_in_the_digest() {
        let (url, server) = serve(vec![("suggestion.apply", json!({}))]);
        let mut line = DigestLine { id: "l1".into(), kind: "doc_suggestion".into(), action_id: "sug-1".into(), ..DigestLine::default() };
        assert!(http("http://127.0.0.1:9".into()).settle_digest_line(&line).is_err(), "an ordinary suggestion is decided on its page");
        line.correction = Some(Correction { passage: "a".into(), replacement: "b".into(), label: "Quelle".into(), quote: "c".into() });
        http(url).settle_digest_line(&line).unwrap();
        assert_eq!(server.join().unwrap(), vec![json!({ "id": "sug-1" })]);
        assert_eq!(line.settled_as(), "applied");
        // Hints never wait; an unsettled suggestion does.
        assert!(line.waits());
        for kind in ["task_duplicates", "fact_flag", "more"] {
            assert!(!DigestLine { kind: kind.into(), ..DigestLine::default() }.waits(), "{kind}");
        }
    }

    #[test]
    fn an_open_request_on_a_later_page_is_read_not_dismissable() {
        let (url, server) = serve(vec![
            ("request.list", json!({ "requests": [{ "id": "new", "state": "pending" }], "before": "new" })),
            ("request.list", json!({ "requests": [{ "id": "old", "state": "pending", "question": { "question": "Alt?" } }], "before": null })),
        ]);
        let inbox = http(url).attach_requests(vec![item("i1", Some("old"))]);
        let bodies = server.join().unwrap();
        assert_eq!(bodies[1], json!({ "open": true, "limit": 50, "before": "new" }));
        assert_eq!(inbox[0].request.as_ref().unwrap().question.question, "Alt?");
    }

    #[test]
    fn requests_are_attached_and_answered_ones_stay_as_rows_to_take_note_of() {
        let (url, server) = serve(vec![
            ("request.list", json!({ "requests": [
                { "id": "open", "state": "pending", "question": { "question": "Welche?" }, "from": "bot" },
                { "id": "broken", "state": 7 }
            ]})),
            ("request.list", json!({ "requests": [{ "id": "done", "state": "answered" }] })),
            ("request.list", json!({ "requests": [] })),
        ]);
        let inbox = http(url).attach_requests(vec![
            item("i1", Some("open")),
            item("i2", Some("done")),
            item("i3", Some("gone")),
        ]);
        let bodies = server.join().unwrap();
        assert_eq!(bodies[0], json!({ "open": true, "limit": 50 }));
        // Whether a row still waits is the server's `role`; an answered request stays a row.
        assert_eq!(inbox.len(), 3);
        assert_eq!(inbox[0].request.as_ref().unwrap().question.question, "Welche?");
        assert_eq!(inbox[1].request.as_ref().unwrap().state, RequestState::Answered);
        assert!(inbox[2].request.is_none(), "an unreadable request stays a card to take note of");
    }

    #[test]
    fn answers_go_to_the_request_and_credentials_are_not_undoable() {
        let (url, server) = serve(vec![
            ("request.answer", json!({})),
            ("request.answer", json!({})),
            ("request.decide", json!({})),
            ("inbox.clear", json!({})),
        ]);
        let api = http(url);
        let answer = |reply| api.answer_request(RequestEdit { item: item("i1", Some("r1")), reply });
        assert!(answer(Reply::Text("Breit".into())).unwrap().undo.is_some());
        let secret = crate::requests::Secret::new("value-only-for-the-server".into());
        assert!(answer(Reply::Credential(secret)).unwrap().undo.is_none());
        assert!(answer(Reply::Decide("once")).unwrap().undo.is_none());
        assert!(api.answer_request(RequestEdit { item: item("i9", None), reply: Reply::Text("x".into()) }).unwrap().undo.is_some());
        let bodies = server.join().unwrap();
        assert_eq!(bodies[0], json!({ "id": "r1", "reply": "Breit" }));
        assert_eq!(bodies[1], json!({ "id": "r1", "credential": "value-only-for-the-server" }));
        assert_eq!(bodies[2], json!({ "id": "r1", "decision": "once" }));
        assert_eq!(bodies[3], json!({ "id": "i9", "action": "seen" }));
    }
}
