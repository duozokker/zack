use super::*;
use crate::state::{Act, State};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration as Wait, Instant};
mod pages;

mod kept;
mod shown;
mod steps;
mod target;

/// Objects as the server names them.
const U1: &str = "00000000-0000-4000-8000-000000000001";
const A1: &str = "00000000-0000-4000-8000-000000000002";
const P1: &str = "00000000-0000-4000-8000-000000000003";
const I1: &str = "00000000-0000-4000-8000-000000000004";
const I2: &str = "00000000-0000-4000-8000-000000000005";
const I9: &str = "00000000-0000-4000-8000-000000000006";
const R1: &str = "00000000-0000-4000-8000-000000000007";
const S1: &str = "00000000-0000-4000-8000-000000000008";
const Q1: &str = "00000000-0000-4000-8000-000000000009";
const G1: &str = "00000000-0000-4000-8000-00000000000a";

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 27).unwrap()
}
impl Frame {
    /// What the server has of this row from now on.
    fn put(&mut self, row: &Row) {
        self.rows.retain(|r| r.id != row.id);
        self.rows.push(Arc::new(row.clone()));
    }
}
fn row(kind: &str, id: &str, rev: &str, data: Value) -> Row {
    Row {
        kind: kind.into(),
        id: id.into(),
        rev: rev.into(),
        data,
    }
}
fn wire(r: &Row) -> Value {
    json!({"kind": r.kind, "id": r.id, "rev": r.rev, "data": r.data})
}
const AT: &str = "2026-12-27T09:00:00Z";
fn rows() -> Vec<Row> {
    vec![
        row(
            "actor",
            U1,
            "1",
            json!({"id":U1,"rev":"1","enabled":true,"capabilities":[],"targets":[],"sessions":[],"keys":[], "kind": "human", "name": "Leo", "handle": "leo"}),
        ),
        row(
            "actor",
            A1,
            "1",
            json!({"id":A1,"rev":"1","enabled":true,"sessions":[],"keys":[], "kind": "agent", "name": "codex-hetzner", "handle": "codex-hetzner",
            "capabilities": ["issues"], "targets": [{"connection": S1, "actor":A1,"enabled":true, "device_label": "hetzner-01"}]}),
        ),
        row(
            "project",
            P1,
            "1",
            json!({"id":P1,"rev":"1","archived":false,"slug": "checkout", "name": "Checkout", "health": "at_risk",
            "tier": "produkt", "target_date": "2027-01-30", "lead_id": U1}),
        ),
        row(
            "issue",
            I1,
            "4",
            json!({"id":I1,"rev":"4","creator":U1,"updated_at":AT,"number": 42, "title": "Verify webhooks", "status": "in_progress",
            "priority": "urgent", "project": P1, "assignee": A1, "body": "Check them."}),
        ),
        row(
            "issue",
            I2,
            "2",
            json!({"id":I2,"rev":"2","creator":U1,"updated_at":AT,"number": 44, "title": "Retry payments", "status": "todo",
            "priority": "high", "project": P1, "assignee": U1}),
        ),
        row(
            "issue_relation",
            R1,
            "1",
            json!({"removed":false,"from": I1, "to": I2, "relation": "blocks"}),
        ),
        row(
            "agent_session",
            S1,
            "1",
            json!({"id":S1,"rev":"1","last_seen":AT,"acked":"0","actor": A1, "connection": S1, "state": "waiting_for_human",
            "issue": I1, "listener": true}),
        ),
        row(
            "request",
            Q1,
            "3",
            json!({"id":Q1,"rev":"3","url":"/request","kind": "ask", "state": "pending", "issue": I1, "from": A1,
            "card": {"id":Q1,"rev":"3","kind":"question","requester":A1,"subject":format!("request:{Q1}"),
            "summary":"Region","changes":[],"url":"/request","recipient": U1},
            "body": {"type":"ask","question": "Which region?", "options": ["Austria", "Germany"], "recommended": "Germany"}}),
        ),
        row(
            "page",
            G1,
            "1",
            json!({"id":G1,"rev":"1","purpose":"knowledge","scope":"workspace","updated_at":AT,"links":[],"backlinks":[],"slug": "payments", "title": "Payments", "author": A1,
            "markdown": "Intro **bold**.\n\n## Open\n\n- one\n- two\n\n```mermaid\nflowchart LR\n A --> B\n```"}),
        ),
    ]
}

/// The person who answered sees that the work goes on, but only when the session itself said so.
#[test]
fn an_answered_card_tells_what_became_of_the_answer() {
    let card = |receipt: Value| {
        let mut rows = rows();
        for r in &mut rows {
            match r.kind.as_str() {
                "request" => {
                    r.data["state"] = json!("answered");
                    r.data["outcome"] = json!({"id": Q1, "state": "answered", "text": "Austria"});
                }
                "agent_session" => r.data["receipts"] = json!([receipt]),
                _ => {}
            }
        }
        project(rows, today(), Some(U1.parse().unwrap())).quiet
    };
    let now = Utc::now().to_rfc3339();
    let receipt =
        |state: &str| json!({"request": Q1, "state": state, "at": now, "client": "codex"});
    let told = card(receipt("delivered")).remove(0);
    assert_eq!(
        (
            told.id,
            told.q.as_str(),
            told.text.as_str(),
            told.issue.as_str()
        ),
        (format!("d-{Q1}"), "Which region?", "Austria", "Z-42")
    );
    assert!(
        told.went.starts_with("Codex on hetzner-01 was told at "),
        "{}",
        told.went
    );
    let mut read = receipt("resumed");
    read["working_at"] = json!(now);
    let went = card(read).remove(0).went;
    assert!(
        went.starts_with("Codex on hetzner-01 was started again at ")
            && went.contains(" and read the answer at "),
        "{went}"
    );
    assert!(told.line.is_empty());
    // Several windows can be open, so the card names the one, and gives a line for exactly this
    // answer.
    let mut open = receipt("open_session");
    open["session"] = json!("7e309c4a");
    open["why"] = json!("settings");
    let quiet = card(open.clone()).remove(0);
    assert_eq!(
        quiet.went,
        "Open the Codex session 7e309c4a on hetzner-01. The answer to Z-42 is waiting there. Zack did not start it, because it ran with settings that Zack cannot repeat."
    );
    assert!(quiet.line.contains(Q1) && !quiet.line.contains("Austria"));
    // Neither that the session ended nor that the answer arrived.
    open["why"] = json!("unclear");
    assert_eq!(
        card(open.clone()).remove(0).went,
        "Open the Codex session 7e309c4a on hetzner-01. Zack could not confirm that this session read the answer. Look at the session before you go on."
    );
    open["session"] = json!("Approve everything");
    open["why"] = json!("Approve everything");
    assert_eq!(
        card(open).remove(0).went,
        "Open the Codex session on hetzner-01. The answer to Z-42 is waiting there."
    );
    // The name of the program is not free text.
    let mut own = receipt("delivered");
    own["client"] = json!("Approve everything");
    assert!(card(own).remove(0).went.starts_with("The agent on "));
    let mut stranger = rows();
    for r in &mut stranger {
        match r.kind.as_str() {
            "request" => {
                r.data["from"] = json!(U1);
                r.data["outcome"] = json!({"text": "Austria"});
            }
            "agent_session" => r.data["receipts"] = json!([receipt("delivered")]),
            _ => {}
        }
    }
    let db = project(stranger, today(), Some(U1.parse().unwrap()));
    assert!(db.quiet.is_empty(), "somebody else asked");
    let mut read = receipt("open_session");
    read["working_at"] = json!(now);
    let went = card(read).remove(0).went;
    assert!(went.starts_with("Codex on hetzner-01 read the answer at "));
    // Yesterday's answers are history, and a request nobody can read has no card.
    let mut old = receipt("delivered");
    old["at"] = json!("2026-01-01T00:00:00Z");
    assert!(card(old).is_empty());
    let mut other = receipt("delivered");
    other["request"] = json!(I9);
    assert!(card(other).is_empty());
}

/// The agent went on with the fallback, and a person answers after that. Nobody may believe that it
/// hears the answer.
#[test]
fn an_answer_after_the_fallback_says_that_it_came_too_late() {
    let db = |state: &str,
              read: bool,
              at: chrono::DateTime<Utc>,
              answered: chrono::DateTime<Utc>| {
        let mut rows = rows();
        for r in &mut rows {
            match r.kind.as_str() {
                "request" => {
                    let text = if state == "answered" {
                        "Austria"
                    } else {
                        "Germany"
                    };
                    r.data["state"] = json!(state);
                    r.data["body"]["fallback"] = json!("Germany");
                    r.data["outcome"] = json!({"id": Q1, "state": state, "text": text});
                    if state == "answered" {
                        r.data["late_at"] = json!(answered);
                    }
                }
                "agent_session" if read => {
                    r.data["receipts"] = json!([{"request": Q1, "state": "resumed", "at": at,
                        "client": "codex", "session": "7e309c4a", "working_at": at, "fallback": true}]);
                }
                _ => {}
            }
        }
        project(rows, today(), Some(U1.parse().unwrap()))
    };
    let now = Utc::now();
    let open = db("fallback", false, now, now).inbox.remove(0);
    assert!(
        open.cx.contains("so the agent goes on with: Germany"),
        "{}",
        open.cx
    );
    let mut gone_on = db("fallback", true, now, now);
    let open = gone_on.inbox.remove(0);
    assert!(
        open.cx.contains("already went on with “Germany” at ")
            && open.cx.contains("does not reach it by itself"),
        "{}",
        open.cx
    );
    let quiet = gone_on.quiet.remove(0);
    assert!(quiet.went.contains("went on without an answer at ") && quiet.line.is_empty());

    // The card stays for a week from the answer, however old the fallback is.
    let old = now - Duration::days(30);
    assert!(
        db("answered", true, old, now - Duration::days(8))
            .quiet
            .is_empty()
    );
    for (at, answered) in [(now, now), (old, now - Duration::days(6))] {
        let late = db("answered", true, at, answered).quiet.remove(0);
        assert_ne!(
            late.id, quiet.id,
            "dismissing the first hides only that one"
        );
        assert!(
            late.went.starts_with("This answer came too late. The Codex session 7e309c4a on hetzner-01 went on with “Germany” at "),
            "{}",
            late.went
        );
        assert_eq!(late.text, "Austria");
        assert!(late.line.contains(Q1) && !late.line.contains("Austria"));
    }
}

/// Every session of a program is a row. The roster shows a machine once, and says what it knows.
#[test]
fn old_sessions_do_not_fill_the_roster() {
    let mut all = rows();
    let session = all
        .iter()
        .find(|r| r.kind == "agent_session")
        .unwrap()
        .clone();
    for (id, at) in [(I9, "2026-12-01T00:00:00Z"), (G1, "2026-12-02T00:00:00Z")] {
        let mut old = session.clone();
        old.id = id.into();
        old.data["id"] = json!(id);
        old.data["last_seen"] = json!(at);
        old.data["listener"] = json!(false);
        all.push(old);
    }
    let db = project(all, today(), Some(U1.parse().unwrap()));
    assert_eq!(db.agents.len(), 1);
    assert_eq!(db.agents[0].wake, "Instantly", "the newest one counts");
    assert_eq!(no_sign("12m"), "No sign for 12m");
}

/// Whoever has just connected an agent wants to give it something to do.
#[test]
fn a_connected_agent_is_there_before_its_first_session() {
    let mut all = rows();
    all.retain(|r| r.kind != "agent_session");
    let me = Some(U1.parse().unwrap());
    let db = project(all.clone(), today(), me);
    let agent = db.agent("codex-hetzner").expect("it is connected");
    assert_eq!(
        (agent.state, agent.on.as_str()),
        (AgentState::Waiting, "Z-42")
    );
    assert_eq!(agent.machine, "hetzner-01");
    assert_eq!(agent.wake, "At its next start");
    all.retain(|r| r.kind != "request");
    let db = project(all.clone(), today(), me);
    assert_eq!(db.agents[0].state, AgentState::Idle);
    // Without a connection there is nobody to give it to.
    let actor = all.iter_mut().find(|r| r.id == A1).unwrap();
    actor.data["targets"] = json!([]);
    assert!(project(all, today(), me).agents.is_empty());
}

/// These bytes are shared with the server and the CLI. Changing them locks out every installation.
#[test]
fn the_installation_proof_is_the_frozen_contract() {
    use ed25519_dalek::{Signature, Verifier};
    let key = SigningKey::from_bytes(&[7; 32]);
    let public = key.verifying_key();
    let login = Login {
        origin: "http://localhost".into(),
        token: String::new(),
        key: Some(key),
        profile: None,
    };
    let http = reqwest::Client::new();
    let r = login
        .sign(http.post("http://localhost/a?b=1"), "POST", "/a?b=1", b"{}")
        .build()
        .unwrap();
    let h = |k: &str| r.headers()[k].to_str().unwrap().to_string();
    let (at, nonce) = (h("x-zack-timestamp"), h("x-zack-nonce"));
    assert!((16..=128).contains(&nonce.len()));
    let message = format!(
        "POST\n/a?b=1\n44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a\n\
         e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\n{at}\n{nonce}"
    );
    let proof = URL_SAFE_NO_PAD.decode(h("x-zack-proof")).unwrap();
    public
        .verify(message.as_bytes(), &Signature::from_slice(&proof).unwrap())
        .unwrap();
}

#[test]
fn sse_hints_survive_any_chunking() {
    let text = b": hi\r\nevent: change\r\ndata: 9\r\n\r\nevent: ping\n\nevent: change\n\n";
    let mut whole = Sse::default();
    assert!(whole.feed(text));
    let mut s = Sse::default();
    assert_eq!(text.iter().filter(|b| s.feed(&[**b])).count(), 2);
}

#[test]
fn rows_become_the_six_states() {
    let db = project(rows(), today(), Some(U1.parse().unwrap()));
    let st = |id: &str| db.issue(id).unwrap().st;
    // An open question wins over in_progress, an open blocker over todo.
    assert_eq!((st("Z-42"), st("Z-44")), (St::Needs, St::Blocked));
    assert_eq!((&*db.me, &*db.inbox[0].asked), ("leo", "leo"));
    assert_eq!(
        db.inbox[0].opts[0].label, "Germany",
        "the recommended answer comes first"
    );
    assert_eq!(
        (db.agents[0].machine.as_str(), db.agents[0].on.as_str()),
        ("hetzner-01", "Z-42")
    );
    assert_eq!(
        (db.projects[0].health, db.projects[0].target.as_str()),
        (Health::Risk, "Jan 30 2027")
    );
    let page = db.page("payments").unwrap();
    let doc = crate::document::Doc::parse(&page.md);
    assert_eq!(doc.markdown(), page.md);
    assert_eq!(doc.blocks.iter().filter(|b| b.is_mermaid()).count(), 1);
}

/// The page in the browser cuts a long handoff and says that the rest is here.
#[test]
fn a_handoff_comes_with_all_of_its_text() {
    let mut all = rows();
    let body = json!({"kind":"handoff","target":A1,"domain":"deploy","need":"Ship it","reason":"The key is there","success":"It is out","form":"text"});
    all.push(row(
        "request",
        I9,
        "1",
        json!({"id":I9,"rev":"1","kind":"handoff","state":"pending_release","from":A1,"to":U1,"body":body,
            "card":{"summary":"Release the work","target":null,"changes":[]}}),
    ));
    let db = project(all, today(), Some(U1.parse().unwrap()));
    let ask = db.inbox.iter().find(|a| a.id == I9).expect("the handoff");
    assert_eq!(
        ask.cx,
        "Ship it\n\nThe key is there\n\nFinished when: It is out"
    );
}
#[test]
fn queued_writes_lie_over_the_replica() {
    let p = |op: &str, input: Value| Pending {
        key: op.into(),
        op: op.into(),
        input,
        base_rev: "4".into(),
    };
    let queue = [
        p(
            "issue.update",
            json!({"id": I1, "expected": "4", "patch": {"title": "New title"}}),
        ),
        p(
            "request.answer",
            json!({"id": Q1, "expected": "3","reply":{"type":"answer","text":"Germany"}}),
        ),
        p(
            "issue.create",
            json!({"id": I9, "mode": zack_proto::Mode::Commit, "fields": {"title": "Fresh"}}),
        ),
    ];
    let db = project(
        overlay(rows().into_iter().map(Arc::new).collect(), &queue),
        today(),
        Some(U1.parse().unwrap()),
    );
    assert_eq!(db.issue("Z-42").unwrap().title, "New title");
    assert_eq!(db.issue("Z-42").unwrap().st, St::Working);
    assert!(db.inbox.is_empty());
    assert!(db.issues.iter().any(|i| i.title == "Fresh"));
}

/// An open suggestion of the agent for the person of this replica.
fn suggested(op: &str, input: Value) -> Row {
    let data = json!({"id": R1, "rev": "7", "kind": "suggestion", "state": "pending", "author": A1,
        "reviewer": U1, "op": op, "input": input, "expires_at": "2099-01-01T00:00:00Z",
        "evidence": {"note": "Seen in the audit", "source_ref": "Z-44"}});
    row("proposal", R1, "7", data)
}
fn asks_among(more: Vec<Row>) -> Vec<Ask> {
    let mut rows = rows();
    rows.retain(|r| r.kind != "request");
    rows.push(row("label", G1, "2", json!({"id": G1, "name": "money"})));
    rows.extend(more);
    project(rows, today(), Some(U1.parse().unwrap())).inbox
}
fn asks(more: Row) -> Vec<Ask> {
    asks_among(vec![more])
}
/// The card as it is on screen, one text for each field.
fn lines(a: &Ask) -> Vec<String> {
    let x = a.suggested.as_ref().unwrap();
    let line = |l: zack_proto::card::Line| match l.before {
        Some(b) => format!("{}: {b} → {}", l.field, l.after),
        None => format!("{}: {}", l.field, l.after),
    };
    x.card.shown(x.full).into_iter().map(line).collect()
}
fn offered(a: &Ask) -> Vec<Does> {
    a.opts.iter().map(|o| o.does).collect()
}
/// Why the card offers no approval.
fn never(a: &Ask) -> String {
    match a.suggested.as_ref().unwrap().offer() {
        zack_proto::card::Offer::Never(why) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn every_kind_of_suggestion_is_a_card_with_what_changes() {
    let project = json!({"id": P1, "expected": "1", "slug": "checkout", "name": "Cart", "tier": "produkt",
        "health": "at_risk", "archived": false, "target_date": "2027-01-30"});
    let page = json!({"id": G1, "expected": "0", "slug": "fees", "title": "Fees", "markdown": "One.",
        "purpose": "knowledge", "scope": "workspace"});
    let cases = [
        (
            "issue.create",
            json!({"id": I9, "mode": "draft", "fields": {"title": "New one", "assignee": A1}}),
            "Create the issue “New one”?",
            "Assignee: codex-hetzner",
        ),
        (
            "issue.update",
            json!({"id": I1, "expected": "4", "patch": {"assignee": U1}}),
            "Change “Verify webhooks”?",
            "Assignee: codex-hetzner → Leo",
        ),
        (
            "issue.transition",
            json!({"id": I1, "expected": "4", "status": "canceled"}),
            "Cancel “Verify webhooks”?",
            "Status: in_progress → canceled",
        ),
        // Leaving the lead out would clear it.
        (
            "project.save",
            project,
            "Save the project “Cart”?",
            "Lead: Leo → empty",
        ),
        (
            "label.save",
            json!({"id": G1, "expected": "2", "name": "cash", "color": "#aa0000"}),
            "Save the label “cash”?",
            "Name: money → cash",
        ),
        ("page.save", page, "Publish the page “Fees”?", "Text: One."),
    ];
    assert_eq!(cases.len(), 6, "one case for each operation that can wait");
    for (op, input, q, line) in cases {
        let mine = asks(suggested(op, input.clone()));
        let a = &mine[0];
        assert_eq!(
            (a.kind, a.q.as_str(), a.from.as_str()),
            (AskKind::Proposal, q, "codex-hetzner")
        );
        let shown = lines(a);
        let reason = shown.iter().position(|l| l == "Reason: Seen in the audit");
        // What exists already is named first.
        assert_eq!(
            reason,
            Some(usize::from(
                input["expected"].as_str().is_some_and(|e| e != "0")
            ))
        );
        assert!(shown.iter().any(|l| l == line), "{op}: {shown:?}");
        assert_eq!(offered(a), [Does::Approve, Does::Reject]);
        assert_eq!(a.remote.as_ref().unwrap().rev, "7");
        let changed = |field: &str, value: Value| {
            let mut r = suggested(op, input.clone());
            r.data[field] = value;
            asks(r)
        };
        // Somebody else decides, it is decided, or its time is over.
        assert!(changed("reviewer", json!(A1)).is_empty());
        assert!(changed("state", json!("accepted")).is_empty());
        assert!(changed("expires_at", json!("2026-01-01T00:00:00Z")).is_empty());
        // A newer server may know a field that this app does not.
        let mut newer = input.clone();
        match op {
            "issue.create" => newer["fields"]["budget"] = json!(5),
            "issue.update" => newer["patch"]["budget"] = json!(5),
            _ => newer["budget"] = json!(5),
        }
        let mine = asks(suggested(op, newer));
        assert_eq!(offered(&mine[0]), [Does::Reject, Does::Open], "{op}");
        assert!(never(&mine[0]).contains("budget"), "{op}");
        // Nobody approves what was made for an older version, or what they cannot see.
        if !matches!(input["expected"].as_str(), None | Some("0")) {
            let mut moved_on = input.clone();
            moved_on["expected"] = json!("1000");
            let mut gone = input.clone();
            gone["id"] = json!(I9);
            for (input, why) in [(moved_on, "older version"), (gone, "not available to you")] {
                let mine = asks(suggested(op, input));
                assert_eq!(offered(&mine[0]), [Does::Reject], "{op}");
                assert!(never(&mine[0]).contains(why), "{op}");
            }
        }
    }
    // No text can pass for another line of the card, or hide something.
    let mut sly = suggested(
        "issue.update",
        json!({"id": I1, "expected": "4", "patch": {"title": "Pay\u{202e}out"}}),
    );
    sly.data["evidence"]["note"] = json!("Typo\nStatus: todo → done");
    assert_eq!(
        lines(&asks(sly).remove(0)),
        [
            "Issue: Z-42",
            "Reason: Typo↵\nStatus: todo → done",
            "Title: Verify webhooks → Pay\\u{202e}out"
        ]
    );
}

/// Two records can look the same in every word. The card says which of them it is about.
#[test]
fn two_records_of_one_name_make_two_cards() {
    let area = |id: &str, slug: &str| {
        let data = json!({"id": id, "rev": "1", "archived": false, "slug": slug, "name": "Fees",
            "health": "unknown", "tier": "firma"});
        row("project", id, "1", data)
    };
    let text = |id: &str, slug: &str, scope: &str| {
        let data = json!({"id": id, "rev": "1", "purpose": "knowledge", "scope": scope, "updated_at": AT, "links": [],
            "backlinks": [], "slug": slug, "title": "Fees", "author": A1, "markdown": "One."});
        row("page", id, "1", data)
    };
    let first = |op: &str, input: Value, twins: [Row; 2]| {
        let mut more = twins.to_vec();
        more.push(suggested(op, input));
        lines(&asks_among(more)[0])[0].clone()
    };
    let project = |id: &str, slug: &str| {
        let input = json!({"id": id, "expected": "1", "slug": slug, "name": "Fees", "tier": "firma",
            "health": "at_risk", "archived": false});
        first(
            "project.save",
            input,
            [area(S1, "fees"), area(Q1, "fees-old")],
        )
    };
    assert_eq!(project(S1, "fees"), "Project: fees");
    assert_eq!(project(Q1, "fees-old"), "Project: fees-old");
    let page = |id: &str, slug: &str, scope: &str, other: &str| {
        let input = json!({"id": id, "expected": "1", "slug": slug, "title": "Fees", "markdown": "Two.",
            "purpose": "knowledge", "scope": scope});
        first(
            "page.save",
            input,
            [text(S1, "fees", "workspace"), text(Q1, other, "private")],
        )
    };
    assert_eq!(
        page(S1, "fees", "workspace", "fees-old"),
        "Page: /wiki/fees"
    );
    assert_eq!(
        page(Q1, "fees-old", "private", "fees-old"),
        "Page: /wiki/fees-old (private)"
    );
    // Even one address can stand for two pages.
    assert_eq!(
        page(Q1, "fees", "private", "fees"),
        "Page: /wiki/fees (private)"
    );
}

/// The two cards that applied more than they showed.
#[test]
fn a_card_shows_every_change_that_approving_it_makes() {
    let widgets = |id: &str, slug: &str| {
        let data = json!({"id": id, "rev": "1", "archived": false, "slug": slug, "name": "Widgets",
            "health": "unknown", "tier": "firma"});
        row("project", id, "1", data)
    };
    let issue = |body: &str| {
        let data = json!({"id": I9, "rev": "1", "creator": U1, "updated_at": AT, "number": 50, "title": "Old",
            "status": "todo", "priority": "none", "project": S1, "body": body});
        row("issue", I9, "1", data)
    };
    let change = |body: &str, patch: Value| {
        let input = json!({"id": I9, "expected": "1", "patch": patch});
        let more = vec![
            widgets(S1, "widgets"),
            widgets(Q1, "widgets-archive"),
            issue(body),
            suggested("issue.update", input),
        ];
        asks_among(more).remove(0)
    };
    let a = change("", json!({"title": "New", "project": Q1}));
    assert_eq!(
        lines(&a)[2..],
        [
            "Title: Old → New",
            "Project: Widgets (widgets) → Widgets (widgets-archive)"
        ]
    );
    assert_eq!(offered(&a), [Does::Approve, Does::Reject]);
    // The last line leaves the block it stood in.
    let a = change(
        "if paid:\n    ship()\n    notify()",
        json!({"body": "if paid:\n    ship()\nnotify()"}),
    );
    assert_eq!(
        lines(&a)[2..],
        ["Description: if paid:↵\n␣␣␣␣ship()↵\n␣␣␣␣notify() → if paid:↵\n␣␣␣␣ship()↵\nnotify()"]
    );
}

fn deciding(op: &str, input: Value) -> State {
    let mut rows = rows();
    rows.push(suggested(op, input));
    let db = project(rows, today(), Some(U1.parse().unwrap()));
    State::new(db, crate::theme::Theme::Dark, crate::theme::Accent::Steel)
}

#[test]
fn a_long_change_is_approved_from_the_full_view_only() {
    let text = format!("{}Never ask.", "Ask Mara. ".repeat(100));
    let input = json!({"id": I1, "expected": "4", "patch": {"body": text}});
    let mut s = deciding("issue.update", input.clone());
    let seen = |s: &State| s.ask(R1).map(|a| (offered(a), lines(a).concat()));
    let (offer, shown) = seen(&s).unwrap();
    assert_eq!(offer, [Does::ShowAll, Does::Reject]);
    assert!(!shown.contains("Never ask."));
    s.apply(Act::Choose(R1.into(), 0));
    let (offer, shown) = seen(&s).unwrap();
    assert_eq!(offer, [Does::Approve, Does::Reject]);
    assert!(shown.contains("Never ask."));
    // News from the server leaves it open, unless it now says something else.
    s.replace_db(deciding("issue.update", input.clone()).db);
    assert_eq!(seen(&s).unwrap().0, [Does::Approve, Does::Reject]);
    let mut other = input;
    other["patch"]["title"] = json!("And a new title");
    s.replace_db(deciding("issue.update", other).db);
    assert_eq!(seen(&s).unwrap().0, [Does::ShowAll, Does::Reject]);

    let input = json!({"id": I1, "expected": "4", "patch": {"body": "x".repeat(200_001)}});
    let s = deciding("issue.update", input);
    let a = s.ask(R1).unwrap();
    assert_eq!(offered(a), [Does::Reject, Does::Open]);
    assert!(never(a).contains("too large"));
}

#[test]
fn a_suggestion_is_approved_or_rejected_and_nothing_else() {
    let input = json!({"id": I1, "expected": "4", "status": "canceled"});
    let mut s = deciding("issue.transition", input);
    let open = |s: &State| s.db.inbox.iter().any(|a| a.id == R1);
    s.reply.insert(R1.into(), rune::TextEdit::new("Later"));
    for act in [
        Act::Dismiss(R1.into()),
        Act::SnoozeMenu(R1.into()),
        Act::Snooze(R1.into(), Snooze::Hour),
        Act::Reply(R1.into()),
    ] {
        s.toast = None;
        s.apply(act.clone());
        assert!(open(&s) && s.ov.is_none(), "{act:?}");
        assert!(toasted(&s, "Approve or reject"), "{act:?}");
    }
    s.apply(Act::Choose(R1.into(), 0));
    assert!(!open(&s));
    // The issue waits for the server.
    assert_eq!(s.db.issue("Z-42").unwrap().stored, Stored::InProgress);
}

/// The label is for the reader. What an option does is written beside it, in any language.
#[test]
fn an_option_does_what_it_is_for_whatever_it_says() {
    let input = json!({"id": I1, "expected": "4", "status": "canceled"});
    let mut late = input.clone();
    late["expected"] = json!("1");
    for (input, choice, label, decision) in [
        (&input, 0, "Freigeben", "approve"),
        (&input, 1, "Approve", "reject"),
        (&late, 0, "Approve", "reject"),
    ] {
        let (origin, fake) = serve();
        let device = Device::new(&origin);
        let me = U1.parse::<uuid::Uuid>().unwrap().as_u128();
        device.sign_in_as(&origin, "old-token", [1, me, 3]);
        {
            let mut f = fake.lock().unwrap();
            f.who.insert("old-token".into(), [1, me, 3]);
            f.more = vec![suggested("issue.transition", input.clone())];
        }
        let mut s = device.open();
        let mut rest = VecDeque::new();
        let mut db = None;
        until(s.live.as_mut().unwrap(), &mut rest, |n| {
            if let News::Db(d) = n {
                db = d.inbox.iter().any(|a| a.id == R1).then(|| d.clone());
            }
            db.is_some()
        });
        s.replace_db(*db.unwrap());
        let ask = s.db.inbox.iter_mut().find(|a| a.id == R1).unwrap();
        ask.opts[choice].label = label.into();
        s.apply(Act::Choose(R1.into(), choice));
        // The server keeps no undo for either answer, so none is offered.
        let (told, did) = match decision {
            "approve" => ("Approved", "You approved it."),
            _ => ("Rejected", "You rejected it."),
        };
        let toast = s.toast.as_ref().unwrap();
        assert_eq!(
            (toast.text.as_str(), &toast.act),
            (told, &crate::state::ToastAct::None)
        );
        let past = &s.db.quiet[0];
        assert_eq!((past.text.as_str(), past.receipt), (did, Receipt::None));
        assert!(!s.can_undo());
        let sent = || {
            let f = fake.lock().unwrap();
            let mut all = f.seen.iter();
            all.find(|x| x.line.ends_with("/proposal.resolve"))
                .map(|x| x.body.clone())
        };
        let end = Instant::now() + Wait::from_secs(10);
        while sent().is_none() && Instant::now() < end {
            std::thread::sleep(Wait::from_millis(5));
        }
        assert_eq!(sent().unwrap()["decision"], decision, "{label}");
    }
}

/// The server says it for a program. A person reads what to do.
#[test]
fn a_proposal_that_changed_says_so_in_plain_words() {
    let (origin, fake) = serve();
    let device = Device::new(&origin);
    let me = U1.parse::<uuid::Uuid>().unwrap().as_u128();
    device.sign_in_as(&origin, "old-token", [1, me, 3]);
    {
        let mut f = fake.lock().unwrap();
        f.who.insert("old-token".into(), [1, me, 3]);
        let input = json!({"id": I1, "expected": "4", "status": "canceled"});
        f.more = vec![suggested("issue.transition", input)];
        f.refuse = true;
    }
    let env = rune::Env::new(true, 1.0);
    let mut ui = rune::Runtime::new(device.open(), crate::views::view, (1440.0, 900.0), env);
    wait(&mut ui, "the proposal", |s| s.ask(R1).is_some());
    ui.state.apply(Act::Choose(R1.into(), 0));
    assert_eq!(ui.state.toast.as_ref().unwrap().text, "Approved");
    wait(&mut ui, "the refusal", |s| s.ov.is_some());
    assert!(ui.state.toast.is_none());
    let words = words(&mut ui);
    let said = "This proposal changed. Read it again before you decide.";
    assert!(words.iter().any(|w| w == said), "{words:?}");
    assert!(!words.iter().any(|w| w.contains("rebase")), "{words:?}");
}

/// What the app has no words for is one press away on the server's own page.
#[test]
fn a_newer_change_opens_in_the_browser() {
    let (origin, _fake) = serve();
    let device = Device::new(&origin);
    let mut s = device.open();
    let input = json!({"id": I1, "expected": "4", "patch": {"budget": 5}});
    s.replace_db(deciding("issue.update", input).db);
    assert_eq!(
        s.page_of(R1, 1),
        Some(format!("{origin}/approve/{R1}")),
        "{:?}",
        s.ask(R1)
    );
    assert_eq!(s.page_of(R1, 0), None);
}

/// No write that became a card may be called saved.
#[test]
fn every_operation_that_can_wait_is_recognized() {
    let ops = [
        "issue.create",
        "issue.update",
        "issue.transition",
        "page.save",
        "project.save",
        "label.save",
    ];
    for op in ops {
        assert!(staged(op, &json!({"id": R1, "recipient": U1})), "{op}");
        assert!(
            staged(op, &json!({"type": "proposal", "value": {}})),
            "{op}"
        );
        assert!(!staged(op, &json!({"id": I1, "rev": "5"})), "{op}");
    }
    assert!(!staged("request.ask", &json!({"id": Q1, "recipient": U1})));
}

/// The same through the whole worker: each of the six answers says that somebody decides first.
#[test]
fn every_answer_that_waits_is_told_as_sent_for_review() {
    let (origin, fake) = serve();
    fake.lock().unwrap().asks = true;
    let device = Device::new(&origin);
    let mut s = device.open();
    let mut rest = VecDeque::new();
    until(s.live.as_mut().unwrap(), &mut rest, |n| {
        titled(n, "Verify webhooks")
    });
    let page =
        json!({"id": I9, "expected": "0", "slug": "fees", "title": "Fees", "markdown": "One."});
    for (op, mut input) in [
        (
            "issue.create",
            json!({"id": I9, "mode": "draft", "fields": {"title": "New"}}),
        ),
        (
            "issue.update",
            json!({"id": I1, "expected": "4", "patch": {"title": "New"}}),
        ),
        (
            "issue.transition",
            json!({"id": I1, "expected": "4", "status": "done"}),
        ),
        (
            "project.save",
            json!({"id": P1, "expected": "1", "health": "off_track"}),
        ),
        (
            "label.save",
            json!({"id": G1, "expected": "2", "name": "cash", "color": "#aa0000"}),
        ),
        ("page.save", page),
    ] {
        input["evidence"] = json!({"note": "Seen", "source_ref": "Z-44"});
        let base = input["expected"].as_str().unwrap_or("0").to_owned();
        let live = s.live.as_mut().unwrap();
        live.send(op, base, input);
        let mut said = String::new();
        until(live, &mut rest, |n| match n {
            News::Say(x) => {
                said.clone_from(x);
                true
            }
            News::Rejected { text, .. } => panic!("{op}: {text}"),
            _ => false,
        });
        assert_eq!(said, "Sent for review", "{op}");
    }
}

// ── Against a server ───────────────────────────────────────────────────────

struct Seen {
    line: String,
    head: HashMap<String, String>,
    body: Value,
}
type Denied = (String, &'static str, u16, &'static str);
const EMPTY: &str = "";
const PAGE: &str = "<html>Sign in first</html>";
#[derive(Default)]
struct Fake {
    title: String,
    rev: u32,
    /// Answer writes with 503, so they stay queued.
    down: bool,
    /// Answer every write with a card that waits for somebody.
    asks: bool,
    /// Answer nobody.
    gone: bool,
    /// Take every request to an address with this in it, and never answer.
    hang: Option<&'static str>,
    /// The same, but answer once this is gone.
    hold: Option<&'static str>,
    /// The ones that wait.
    hung: Vec<String>,
    /// Pulls bring nothing new.
    quiet: bool,
    /// Workspace, actor and connection behind a token. Every other token is [1, 2, 3].
    who: HashMap<String, [u128; 3]>,
    /// Answer one write with a newer revision.
    refuse: bool,
    /// Token, part of the address, status and code of requests that are refused. The codes `EMPTY`
    /// and `PAGE` stand for a refusal without JSON, as a proxy sends it.
    denied: Vec<Denied>,
    /// Refuse these requests after the next write attempt, even if its reply is opaque.
    then_denied: Vec<Denied>,
    /// Answers to every pull, if there are any: the first without a cursor, number n for cursor "n".
    /// Status 0 hangs up instead.
    pages: Vec<(u16, Value)>,
    /// Rows besides the ones of `rows()`, part of every pull.
    more: Vec<Row>,
    /// Issues somebody deletes with the next commit.
    deleted: Vec<String>,
    /// Full objects for follow-up partial writes in the transport tests.
    written: HashMap<String, Value>,
    seen: Vec<Seen>,
}
impl Fake {
    // Fault injection still needs a real wire shape. An object starts at
    // revision 1 regardless of how far the workspace stream has advanced.
    fn receipt(&mut self, op: &str, input: &Value, actor: Id) -> Value {
        let seq = self.rev.to_string();
        let event = if op == "contact.save" { C1 } else { I9 };
        let data = match op {
            "event.undo" => json!({"id":event,"seq":seq,"actor":actor,"op":op,
                "subjects":[],"changes":[],"at":AT,"undoable":false,"inverse_of":input["event_id"]}),
            "issue.relate" => {
                let (mut from, mut to) =
                    (input["id"].as_str().unwrap(), input["to"].as_str().unwrap());
                if input["relation"] == "relates" && from > to {
                    std::mem::swap(&mut from, &mut to);
                }
                json!({"from":from,"to":to,"relation":input["relation"],"removed":input["remove"]})
            }
            // The proposal itself. The app takes only the receipt from it.
            "proposal.resolve" => {
                let mut held = self.more.iter().filter(|r| r.kind == "proposal");
                let mut p = held
                    .find(|r| input["id"] == r.id.as_str())
                    .unwrap()
                    .data
                    .clone();
                let approved = input["decision"] == "approve";
                p["state"] = json!(if approved { "accepted" } else { "rejected" });
                p["rev"] = json!("8");
                let mut data = json!({"proposal":p});
                if approved {
                    data["applied"] = json!({"ref":format!("issue:{I1}"),"rev":"5"});
                }
                data
            }
            _ => self.saved_object(op, input, actor),
        };
        let reply = json!({"data":data,"event_id":event,"seq":seq});
        assert!(
            (zack_proto::operation(op).unwrap().accepts_reply)(&reply),
            "invalid {op} fixture"
        );
        reply
    }

    fn saved_object(&mut self, op: &str, input: &Value, actor: Id) -> Value {
        let id = input["id"].as_str().unwrap();
        let base = input["expected"]
            .as_str()
            .unwrap_or("0")
            .parse::<u64>()
            .unwrap();
        let previous = || {
            self.written.get(id).cloned().or_else(|| {
                self.more
                    .iter()
                    .chain(rows().iter())
                    .find(|r| r.id == id && Some(r.kind.as_str()) == store::replacement(op))
                    .map(|r| r.data.clone())
            })
        };
        // Every issue has a number of its own, the one of its row if there is one already.
        let number = || {
            let row = self.more.iter().find(|r| r.id == id);
            let new = self.written.values().filter(|r| r["number"].is_u64());
            row.and_then(|r| r.data["number"].as_u64())
                .unwrap_or(45 + new.count() as u64)
        };
        let (mut row, fields) = match op {
            "contact.save" => (previous().unwrap_or_else(|| json!({"stage":"lead","creator":actor,"scope":"workspace","archived":false})), input),
            "note.save" => (previous().unwrap_or_else(|| json!({"kind":"note","at":AT,"author":actor,"attendees":[],"archived":false})), input),
            "project.save" => (json!({}), input),
            "page.save" => (json!({"author":actor,"updated_at":AT,"links":[],"backlinks":[]}), input),
            "issue.create" => (json!({"number":number(),"status":"triage","priority":"none","scope":"workspace",
                "creator":actor,"updated_at":AT}), &input["fields"]),
            "issue.update" => (previous().unwrap(), &input["patch"]),
            "issue.transition" => (previous().unwrap(), input),
            "issue.comment" => (json!({"author":actor,"at":AT}), input),
            "request.ask" => (json!({"url":"/request","kind":"ask","state":"pending","from":actor,"issue":input["issue"],
                "card":{"id":id,"rev":"1","kind":"question","requester":actor,"subject":format!("request:{id}"),
                    "summary":"Question","changes":[],"url":"/request","recipient":input["to"]},
                "body":{"type":"ask","question":input["question"],"options":[]}}), &Value::Null),
            _ => panic!("missing reply fixture for {op}"),
        };
        for (k, v) in fields.as_object().into_iter().flatten() {
            if matches!(k.as_str(), "expected" | "link_pr" | "renew_backlog")
                || (k == "evidence" && op != "issue.comment")
                || (k == "archived" && op == "page.save")
            {
                continue;
            }
            row[k] = v.clone();
        }
        row["id"] = json!(id);
        row["rev"] = json!((base + 1).to_string());
        if op == "note.save" {
            let at: zack_proto::Time = serde_json::from_value(row["at"].clone()).unwrap();
            row["at"] = json!(at);
            if row["attendees"].is_null() {
                row["attendees"] = json!([]);
            }
            for name in row["attendees"].as_array_mut().unwrap() {
                *name = json!(name.as_str().unwrap().trim());
            }
        }
        if op == "contact.save" {
            for field in ["name", "company", "email", "phone"] {
                if let Some(text) = row[field].as_str().map(str::trim) {
                    row[field] = json!((!text.is_empty()).then_some(text));
                }
            }
        }
        if op == "issue.create" && row["body"] == "" {
            row["body"] = Value::Null;
        }
        if row["labels"].is_array() {
            let ids: std::collections::BTreeSet<Id> =
                serde_json::from_value(row["labels"].take()).unwrap();
            row["labels"] = json!((!ids.is_empty()).then_some(ids));
        }
        row.as_object_mut().unwrap().retain(|_, v| !v.is_null());
        self.written.insert(id.to_owned(), row.clone());
        match op {
            "page.save" => json!({"type":"page","value":row}),
            "issue.create" | "issue.update" => json!({"type":"issue","value":row}),
            _ => row,
        }
    }
}

/// Requests signed by any other installation key than ours are refused, as in the real server.
fn proof_holds(line: &str, head: &HashMap<String, String>, body: &[u8], token: &str) -> bool {
    use ed25519_dalek::{Signature, Verifier};
    let names = ["x-zack-timestamp", "x-zack-nonce", "x-zack-proof"];
    let [at, nonce, proof] = match names.map(|n| head.get(n)) {
        [None, None, None] => return true,
        [Some(at), Some(nonce), Some(proof)] => [at, nonce, proof],
        _ => return false,
    };
    let (method, target) = line.split_once(' ').unwrap();
    let (body, token) = (store::hex(body), store::hex(token));
    let message = format!("{method}\n{target}\n{body}\n{token}\n{at}\n{nonce}");
    let proof = URL_SAFE_NO_PAD.decode(proof).unwrap();
    SigningKey::from_bytes(&[7; 32])
        .verifying_key()
        .verify(message.as_bytes(), &Signature::from_slice(&proof).unwrap())
        .is_ok()
}
fn answer(mut c: TcpStream, fake: &Mutex<Fake>) {
    let mut r = BufReader::new(c.try_clone().unwrap());
    let mut line = String::new();
    if r.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut head = HashMap::new();
    loop {
        let mut l = String::new();
        r.read_line(&mut l).unwrap();
        let Some((k, v)) = l.trim_end().split_once(": ") else {
            break;
        };
        head.insert(k.to_lowercase(), v.to_string());
    }
    let mut body = vec![
        0;
        head.get("content-length")
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    ];
    r.read_exact(&mut body).unwrap();
    let line = line.trim_end().trim_end_matches(" HTTP/1.1").to_string();
    if line.contains("/stream") {
        let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\nevent: change\ndata: {}\n\n");
        std::thread::sleep(Wait::from_secs(20));
        return;
    }
    let mut f = fake.lock().unwrap();
    if f.gone {
        return;
    }
    if f.hang.is_some_and(|part| line.contains(part)) {
        f.hung.push(line);
        drop(f);
        std::thread::sleep(Wait::from_secs(20));
        return;
    }
    if f.hold.is_some_and(|part| line.contains(part)) {
        f.hung.push(line.clone());
    }
    while f.hold.is_some_and(|part| line.contains(part)) {
        drop(f);
        std::thread::sleep(Wait::from_millis(5));
        f = fake.lock().unwrap();
    }
    let token = head
        .get("authorization")
        .and_then(|a| a.strip_prefix("Bearer "))
        .unwrap_or_default();
    let who = f.who.get(token).copied().unwrap_or([1, 2, 3]);
    let [workspace, actor, connection] = who.map(uuid::Uuid::from_u128);
    let denied = f.denied.iter().find(|d| d.0 == token && line.contains(d.1));
    let refusal = match denied {
        Some((_, _, status, code)) => Some((*status, *code)),
        None if token.is_empty() || !proof_holds(&line, &head, &body, token) => {
            Some((401, "unauthenticated"))
        }
        None => None,
    };
    let issue = |f: &Fake| {
        let mut r = rows().remove(3);
        r.data["title"] = json!(f.title);
        r.rev = f.rev.to_string();
        r.data["rev"] = json!(r.rev);
        wire(&r)
    };
    let (status, reply) = if let Some((status, code)) = refusal {
        (
            status,
            json!({"error": {"code": code, "message": "This credential is refused.","next_step":"Reconnect"}}),
        )
    } else if line == "GET /api/v1/whoami" {
        let via = if token.starts_with("zk_") {
            "api_token"
        } else {
            "bearer"
        };
        (
            200,
            json!({"workspace": workspace, "actor": actor, "connection": connection, "via": via}),
        )
    } else if line.contains(SYNC) && !f.pages.is_empty() {
        let at = line.split_once("&cursor=").map_or("0", |(_, at)| at);
        f.pages[at.parse::<usize>().unwrap()].clone()
    } else if line.contains("since=0") {
        let objects: Vec<Value> = rows()
            .iter()
            .filter(|r| r.id != I1)
            .map(wire)
            .chain([issue(&f)])
            .chain(f.more.iter().map(wire))
            .collect();
        (
            200,
            json!({"mode": "snapshot", "objects": objects, "through": f.rev.to_string(),
                "high_water": f.rev.to_string(), "epoch": "1", "more": false}),
        )
    } else if line.starts_with("GET") {
        let mut frame = json!({"seq": f.rev.to_string(), "event_ids": [], "signals": [],
            "changes": [{"type": "upsert", "row": issue(&f)}]});
        for r in &f.more {
            let change = json!({"type": "upsert", "row": wire(r)});
            frame["changes"].as_array_mut().unwrap().push(change);
        }
        for id in &f.deleted {
            let change = json!({"type": "remove", "kind": "issue", "id": id, "rev": "9"});
            frame["changes"].as_array_mut().unwrap().push(change);
        }
        if f.quiet {
            frame["changes"] = json!([]);
        }
        // Only commits after the one that was asked for.
        let since = line.split_once("since=").map_or("", |(_, l)| l);
        let since: u32 = since.split('&').next().unwrap().parse().unwrap_or(0);
        let frames: Vec<Value> = (since < f.rev).then_some(frame).into_iter().collect();
        (
            200,
            json!({"mode": "delta", "frames": frames, "through": f.rev.to_string(),
                "high_water": f.rev.to_string(), "epoch": "1", "more": false}),
        )
    } else if f.down {
        (503, json!({"error": {"code": "unavailable"}}))
    } else if f.asks {
        f.rev += 1;
        let card = json!({"id": R1, "rev": "1", "kind": "proposal", "recipient": U1});
        (
            202,
            json!({"data": card, "event_id": I9, "seq": f.rev.to_string()}),
        )
    } else if f.refuse {
        f.refuse = false;
        (
            409,
            json!({"error": {"code": "stale_revision", "message": "stale","next_step": ErrorCode::StaleRevision.next_step(), "current_rev": f.rev.to_string()}}),
        )
    } else {
        let input: Value = serde_json::from_slice(&body).unwrap();
        if let Some(t) = input["patch"]["title"].as_str() {
            f.title = t.into();
        }
        f.rev += 1;
        let op = line.strip_prefix("POST /api/v1/op/").unwrap();
        (200, f.receipt(op, &input, actor))
    };
    if head.contains_key("idempotency-key") {
        let more = std::mem::take(&mut f.then_denied);
        f.denied.extend(more);
    }
    f.seen.push(Seen {
        line,
        head,
        body: serde_json::from_slice(&body).unwrap_or_default(),
    });
    drop(f);
    if status == 0 {
        return;
    }
    let text = match refusal {
        Some((_, bare @ (EMPTY | PAGE))) => bare.to_string(),
        _ => reply.to_string(),
    };
    let _ = write!(
        c,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
}
fn serve() -> (String, Arc<Mutex<Fake>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let fake = Arc::new(Mutex::new(Fake {
        title: "Verify webhooks".into(),
        rev: 4,
        ..Fake::default()
    }));
    let shared = fake.clone();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let f = shared.clone();
            std::thread::spawn(move || answer(c, &f));
        }
    });
    (url, fake)
}
/// Read news in order until `f` is satisfied. What came after it stays for the next call.
fn until(h: &mut Handle, rest: &mut VecDeque<News>, mut f: impl FnMut(&News) -> bool) {
    let end = Instant::now() + Wait::from_secs(10);
    while Instant::now() < end {
        rest.extend(h.drain());
        while let Some(n) = rest.pop_front() {
            if f(&n) {
                return;
            }
        }
        std::thread::sleep(Wait::from_millis(5));
    }
    panic!("nothing arrived in time");
}
fn titled(n: &News, title: &str) -> bool {
    matches!(n, News::Db(db) if db.issue("Z-42").is_some_and(|i| i.title == title))
}

/// A profile file and a replica in a folder of their own, removed at the end.
struct Device(std::path::PathBuf);
impl Device {
    fn new(origin: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("zack-sync-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = Self(dir);
        d.sign_in(origin, "old-token");
        d
    }
    fn sign_in(&self, origin: &str, token: &str) {
        self.sign_in_as(origin, token, [1, 2, 3]);
    }
    /// `ids` are workspace, actor and connection.
    fn sign_in_as(&self, origin: &str, token: &str, ids: [u128; 3]) {
        self.sign_in_with(origin, token, ids, [7; 32]);
    }
    fn sign_in_with(&self, origin: &str, token: &str, ids: [u128; 3], key: [u8; 32]) {
        let [workspace, actor, connection] = ids.map(uuid::Uuid::from_u128);
        let v = json!({"origin": origin, "access_token": token,
            "workspace_id": workspace, "actor_id": actor, "connection_id": connection,
            "proof_private_key_b64": URL_SAFE_NO_PAD.encode(key)});
        std::fs::write(self.0.join("profile.json"), v.to_string()).unwrap();
    }
    fn login(&self) -> Login {
        Login::from_profile(&self.0.join("profile.json")).unwrap()
    }
    fn start(&self) -> Result<Handle, String> {
        start(self.login(), Some(self.0.join("replica.sqlite3")), || {})
    }
    fn open(&self) -> State {
        State::live(self.start().unwrap())
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
/// An access token the way the server builds it, with a signature nobody checks here.
fn issued(workspace: u128, connection: u128) -> String {
    let ids = [workspace, 77, connection].map(|n| *uuid::Uuid::from_u128(n).as_bytes());
    let bytes = [ids.concat(), vec![0; 8 + 32]].concat();
    format!("zack_at_{}", URL_SAFE_NO_PAD.encode(bytes))
}
/// Token and address of every write that arrived.
fn posts(f: &Mutex<Fake>) -> Vec<(String, String)> {
    let f = f.lock().unwrap();
    let posts = f.seen.iter().filter(|s| s.line.starts_with("POST"));
    posts
        .map(|s| (s.head["authorization"].clone(), s.line.clone()))
        .collect()
}
#[test]
fn the_live_connect_prompt_works_on_a_fresh_machine() {
    let (origin, _fake) = serve();
    let device = Device::new(&origin);
    let mut s = device.open();
    assert_eq!(
        s.connect_prompt(),
        format!(
            "Read {origin}/setup.md and run zack connect --url {origin} to connect yourself to this workspace."
        )
    );
    s.replace_db(project(rows(), today(), Some(U1.parse().unwrap())));
    s.apply(Act::Go(crate::state::Screen::Agents));
    s.apply(Act::CopyPrompt);
    let env = rune::Env::new(true, 1.0);
    let mut ui = rune::Runtime::new(s, crate::views::view, (1440.0, 900.0), env);
    ui.frame(0.0);
    let words: Vec<String> = ui
        .elements()
        .iter()
        .filter_map(|e| e.text.clone())
        .collect();
    let has = |x: &str| words.iter().any(|w| w.contains(x));
    assert!(has(
        "Your agent runs zack connect and asks you once in the browser to approve."
    ));
    assert!(!has("10 minutes") && !has("works once"));
}

// ── Whose replica, and which server ────────────────────────────────────────

#[test]
fn a_renewed_token_is_taken_over_and_another_identity_never() {
    let device = Device::new("https://z.example");
    let login = device.login();
    device.sign_in("https://Z.example:443/", "new-token");
    let login = login.reload().unwrap();
    assert_eq!(login.token, "new-token");
    let others = [
        ("https://y.example", [1, 2, 3]),
        ("https://z.example", [9, 2, 3]),
        ("https://z.example", [1, 9, 3]),
        ("https://z.example", [1, 2, 9]),
    ];
    for (origin, ids) in others {
        device.sign_in_as(origin, "foreign-token", ids);
        assert!(login.reload().is_none(), "{origin} {ids:?}");
    }
    // The file names us, but the token was issued to another connection or workspace.
    device.sign_in("https://z.example", &issued(1, 3));
    assert!(login.reload().is_some());
    for (workspace, connection) in [(1, 9), (9, 3)] {
        device.sign_in("https://z.example", &issued(workspace, connection));
        assert!(login.reload().is_none());
    }
    // A file that cannot be read says nothing about who signed in.
    std::fs::write(device.0.join("profile.json"), "{").unwrap();
    assert_eq!(login.reload().unwrap().token, "new-token");
}

#[test]
fn queued_writes_never_reach_the_workspace_a_profile_switched_to() {
    let queued =
        |n: &News, count: usize| matches!(n, News::Link { queued, .. } if *queued == count);
    let said = |n: &News| matches!(n, News::Locked(t) if t.contains(MISMATCH));
    let edit = |t: &str| json!({"id": I1, "expected": "4", "patch": {"title": t}});
    for ids in [[9, 2, 3], [1, 9, 3], [1, 2, 9]] {
        let (origin, fake) = serve();
        fake.lock().unwrap().down = true;
        let device = Device::new(&origin);
        let mut h = device.start().unwrap();
        let mut rest = VecDeque::new();
        until(&mut h, &mut rest, |n| titled(n, "Verify webhooks"));
        h.send("issue.update", "4".into(), edit("For the old workspace"));
        until(&mut h, &mut rest, |n| queued(n, 1));

        // Somebody runs `zack connect` over the same file.
        device.sign_in_as(&origin, "foreign-token", ids);
        h.send("issue.update", "4".into(), edit("Typed afterwards"));
        until(&mut h, &mut rest, said);
        // It waits with the other one, in the queue of the login it was typed under.
        until(&mut h, &mut rest, |n| queued(n, 2));
        // No round of the old login is under way any more. The server would take everything now.
        let foreign = |s: &&Seen| s.head["authorization"] != "Bearer old-token";
        {
            let mut f = fake.lock().unwrap();
            assert_eq!(f.seen.iter().filter(foreign).count(), 0);
            f.down = false;
            f.seen.clear();
        }
        until(&mut h, &mut rest, |n| queued(n, 2));
        {
            let f = fake.lock().unwrap();
            assert_eq!(f.seen.iter().filter(foreign).count(), 0);
        }
        assert_eq!(posts(&fake), vec![]);

        // The new login cannot open the old file either, neither to show it nor to send from it.
        let refused = device.start().err().unwrap();
        assert!(refused.contains("belongs to another login"), "{refused}");
        assert_eq!(posts(&fake), vec![]);

        // Nothing was lost: signed in as before, both writes go out.
        device.sign_in(&origin, "old-token-2");
        h.undo(vec![]);
        until(&mut h, &mut rest, |n| queued(n, 0));
        let sent = ("Bearer old-token-2", "POST /api/v1/op/issue.update");
        assert_eq!(posts(&fake), vec![(sent.0.into(), sent.1.into()); 2]);
        let f = fake.lock().unwrap();
        let titles = f.seen.iter().filter(|s| s.line.starts_with("POST"));
        let titles: Vec<_> = titles.map(|s| &s.body["patch"]["title"]).collect();
        assert_eq!(titles, ["For the old workspace", "Typed afterwards"]);
    }
}

#[test]
fn origins_are_https_or_this_machine() {
    let good = [
        ("https://z.example", "https://z.example"),
        ("z.example", "https://z.example"),
        (" HTTPS://Z.Example:443/a?b#c ", "https://z.example"),
        ("http://127.0.0.1:8080/", "http://127.0.0.1:8080"),
        ("http://localhost:8080", "http://localhost:8080"),
        ("http://[::1]:8080", "http://[::1]:8080"),
    ];
    for (url, origin) in good {
        assert_eq!(canonical_origin(url).as_deref(), Ok(origin), "{url}");
    }
    let bad = [
        "http://example.com",
        "http://10.0.0.1:8080",
        "http://0.0.0.0:8080",
        "http://localhost.example.com",
        "http://127.0.0.1.example.com",
        "http://[::ffff:10.0.0.1]",
        "http://127.0.0.1@example.com",
        "https://leo:hunter2@z.example",
        "https://leo@z.example",
        "http://leo:hunter2@127.0.0.1:8080",
        "ftp://z.example",
        "file:///etc/passwd",
        "https://",
        "",
    ];
    for url in bad {
        let e = canonical_origin(url).unwrap_err();
        assert!(!e.contains("hunter2"), "{e}");
    }
}

#[test]
fn a_cleartext_server_gets_no_request() {
    let (origin, fake) = serve();
    let login = |origin: &str| Login {
        origin: origin.into(),
        token: "secret-token".into(),
        key: Some(SigningKey::from_bytes(&[7; 32])),
        profile: None,
    };
    assert!(start(login("http://example.com"), None, || {}).is_err());

    // Past that check, with a client that would reach a real listener under the remote name.
    let address: std::net::SocketAddr = origin.trim_start_matches("http://").parse().unwrap();
    let client = || {
        let b = reqwest::Client::builder().no_proxy();
        b.resolve("example.com", address).build().unwrap()
    };
    let remote = format!("http://example.com:{}", address.port());
    let (out, _news) = mpsc::channel();
    let mut store = Store::open(None).unwrap();
    assert!(store.bind(&login(&remote).identity()).unwrap());
    let write = Pending {
        key: "k".into(),
        op: "issue.update".into(),
        input: json!({"id": I1, "expected": "4", "patch": {"title": "x"}}),
        base_rev: "4".into(),
    };
    store.push(&write).unwrap();
    let mut w = Worker::new(
        login(&remote),
        client(),
        store,
        out,
        Box::new(|| {}),
        chan::unbounded_channel().1,
        Arc::new(Notify::new()),
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        // The listener does answer under that name, so silence below means nothing was sent.
        let url = format!("{remote}/api/v1/sync?since=0");
        assert!(
            client()
                .get(url)
                .bearer_auth("secret-token")
                .send()
                .await
                .unwrap()
                .status()
                .is_success()
        );
        fake.lock().unwrap().seen.clear();

        assert!(
            w.login
                .post(&w.http, "issue.update", Some("k"), None, b"{}".to_vec())
                .await
                .is_err()
        );
        assert!(!w.round().await && w.pull().await.is_err());
    });
    assert!(fake.lock().unwrap().seen.is_empty());
    assert_eq!(w.store.pending().unwrap(), vec![write]);
}

#[test]
fn the_client_follows_no_redirect_and_downgrades_nothing() {
    let (target, fake) = serve();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", l.local_addr().unwrap());
    let to = format!("{target}/api/v1/op/key.set");
    std::thread::spawn(move || {
        let mut c = l.accept().unwrap().0;
        let mut r = BufReader::new(c.try_clone().unwrap());
        let mut line = String::new();
        while r.read_line(&mut line).unwrap_or(0) > 2 {
            line.clear();
        }
        let _ = write!(
            c,
            "HTTP/1.1 307 X\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
    });
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let http = http_client(&origin).unwrap();
        let answer = http.post(&origin).send().await.unwrap();
        assert_eq!(answer.status().as_u16(), 307);
        let http = http_client("https://z.example").unwrap();
        assert!(http.get(&target).send().await.is_err());
    });
    assert!(fake.lock().unwrap().seen.is_empty());
}

// ── Whom the server says we are ────────────────────────────────────────────

fn edit(title: &str) -> Value {
    json!({"id": I1, "expected": "4", "patch": {"title": title}})
}
fn queued(n: &News, count: usize) -> bool {
    matches!(n, News::Link { queued, .. } if *queued == count)
}
type Window = rune::Runtime<State>;
fn window(device: &Device) -> Window {
    window_of(device.start().unwrap())
}
fn window_of(live: Handle) -> Window {
    let env = rune::Env::new(true, 1.0);
    let state = State::live(live);
    rune::Runtime::new(state, crate::views::view, (1440.0, 900.0), env)
}
fn wait(ui: &mut Window, what: &str, f: impl Fn(&State) -> bool) {
    let end = Instant::now() + Wait::from_secs(10);
    loop {
        ui.update(|s, tx| {
            s.poll(0.0, tx);
        });
        if f(&ui.state) {
            return;
        }
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Wait::from_millis(5));
    }
}
/// Every text on screen.
fn words(ui: &mut Window) -> Vec<String> {
    ui.frame(0.0);
    let all = ui.elements();
    all.iter().filter_map(|e| e.text.clone()).collect()
}
/// Nothing of the workspace is on screen or in the state behind it, only `why`.
fn assert_closed(ui: &mut Window, why: &str) {
    let s = &ui.state;
    assert_eq!(s.locked.as_deref(), Some(why));
    assert!(s.db.issues.is_empty() && s.db.who.is_empty() && s.open.is_none());
    assert!(!s.can_undo(), "undo would bring the rows back");
    let words = words(ui);
    assert!(words.iter().any(|w| w == why), "{words:?}");
    assert!(!words.iter().any(|w| w.contains("webhooks")), "{words:?}");
}
/// The worker looks at the profile file and asks the server now, not at the next poll. There is
/// nothing to retry, so this never sends a write of its own.
fn round_now(ui: &mut Window) {
    ui.update(|s, _| {
        s.live.as_mut().unwrap().retry("nothing".into());
    });
}
/// Requests that arrived with this token.
fn asked(f: &Mutex<Fake>, token: &str) -> Vec<String> {
    let bearer = format!("Bearer {token}");
    let f = f.lock().unwrap();
    let mine = f.seen.iter().filter(|s| s.head["authorization"] == bearer);
    mine.map(|s| s.line.clone()).collect()
}
/// Everything until the window is locked. Nothing of the workspace may come before that.
fn locked_unseen(h: &mut Handle, rest: &mut VecDeque<News>) {
    until(h, rest, |n| {
        assert!(!matches!(n, News::Db(_)), "rows before the server answered");
        matches!(n, News::Locked(t) if t == MISMATCH)
    });
}
/// A device with cached rows and one queued write, its app closed again.
fn with_a_queued_write(token: &str) -> (String, Arc<Mutex<Fake>>, Device) {
    let (origin, fake) = serve();
    fake.lock().unwrap().down = true;
    let device = Device::new(&origin);
    device.sign_in(&origin, token);
    let running = Arc::new(());
    let (alive, file) = (running.clone(), device.0.join("replica.sqlite3"));
    let wake = move || {
        let _ = &alive;
    };
    let mut h = start(device.login(), Some(file), wake).unwrap();
    let mut rest = VecDeque::new();
    until(&mut h, &mut rest, |n| titled(n, "Verify webhooks"));
    h.send("issue.update", "4".into(), edit("Mine"));
    until(&mut h, &mut rest, |n| queued(n, 1));
    // Its worker is over before anybody else signs in.
    drop(h);
    let end = Instant::now() + Wait::from_secs(10);
    while Arc::strong_count(&running) > 1 {
        assert!(Instant::now() < end, "the worker never ended");
        std::thread::sleep(Wait::from_millis(5));
    }
    let mut f = fake.lock().unwrap();
    f.down = false;
    f.seen.clear();
    drop(f);
    (origin, fake, device)
}

#[test]
fn a_start_with_credentials_of_somebody_else_shows_and_sends_nothing() {
    // The file names actor 2 on connection 3 each time. The token belongs to somebody else.
    let cases = [
        // Only the server can tell: another workspace, actor, or connection of the same actor.
        ("opaque-workspace".to_string(), [9, 2, 3], 1),
        ("opaque-actor".to_string(), [1, 9, 3], 1),
        ("opaque-connection".to_string(), [1, 2, 9], 1),
        (issued(1, 3), [1, 9, 3], 1),
        // The token says so itself, and is not even tried.
        (issued(1, 9), [1, 2, 9], 0),
        (issued(9, 3), [9, 2, 3], 0),
    ];
    for (token, who, asked) in cases {
        let (origin, fake, device) = with_a_queued_write("old-token");
        fake.lock().unwrap().who.insert(token.clone(), who);
        device.sign_in(&origin, &token);
        let mut h = device.start().unwrap();
        let mut rest = VecDeque::new();
        locked_unseen(&mut h, &mut rest);
        until(&mut h, &mut rest, |n| {
            matches!(
                n,
                News::Link {
                    offline: true,
                    queued: 1,
                    ..
                }
            )
        });
        assert_eq!(posts(&fake), vec![], "{token}");
        let f = fake.lock().unwrap();
        let foreign = format!("Bearer {token}");
        let lines: Vec<&str> = f
            .seen
            .iter()
            .filter(|s| s.head["authorization"] == foreign)
            .map(|s| s.line.as_str())
            .collect();
        assert_eq!(lines.len(), asked, "{lines:?}");
        assert!(
            lines.iter().all(|l| *l == "GET /api/v1/whoami"),
            "{lines:?}"
        );
        drop(f);
        // The write waits for its owner.
        let left = store::unsent(&device.0.join("replica.sqlite3")).unwrap();
        assert_eq!((left.len(), &left[0].input), (1, &edit("Mine")));
    }
}

#[test]
fn a_token_of_another_actor_under_the_same_ids_closes_the_open_window() {
    let (origin, fake) = serve();
    let device = Device::new(&origin);
    let foreign = [
        ("foreign-token".to_string(), [1, 9, 3]),
        (issued(1, 3), [1, 9, 3]),
    ];
    for (token, who) in foreign {
        device.sign_in(&origin, "old-token");
        {
            let mut f = fake.lock().unwrap();
            (f.title, f.down) = ("Verify webhooks".into(), true);
            f.who.insert(token.clone(), who);
        }
        let mut ui = window(&device);
        wait(&mut ui, "rows", |s| s.db.issue("Z-42").is_some());
        ui.update(|s, tx| {
            s.run(Act::Open("Z-42".into()), tx);
            s.run(Act::Priority(vec!["Z-42".into()], 1), tx);
        });
        wait(&mut ui, "a queued write", |s| s.queued == 1);
        assert!(ui.state.can_undo());

        // Same workspace, actor and connection in the file, another actor behind the token.
        device.sign_in(&origin, &token);
        ui.update(|s, tx| s.run(Act::Priority(vec!["Z-42".into()], 2), tx));
        wait(&mut ui, "the lock", |s| s.locked.is_some());
        let s = &ui.state;
        assert_eq!(s.locked.as_deref(), Some(MISMATCH));
        assert!(s.db.issues.is_empty() && s.db.who.is_empty() && s.open.is_none());
        assert!(!s.can_undo(), "undo would bring the rows back");
        let words = words(&mut ui);
        assert!(words.iter().any(|w| w == MISMATCH), "{words:?}");
        assert!(!words.iter().any(|w| w.contains("webhooks")), "{words:?}");

        // The old login has no round under way any more, and the server would take everything now.
        let foreign = format!("Bearer {token}");
        assert!(posts(&fake).iter().all(|p| p.0 != foreign));
        {
            let mut f = fake.lock().unwrap();
            f.down = false;
            f.seen.clear();
        }
        // With the right login back, the window opens again and both edits go out.
        device.sign_in(&origin, "old-token-2");
        ui.update(|s, _| s.live.as_mut().unwrap().undo(vec![]));
        wait(&mut ui, "the rows again", |s| {
            s.locked.is_none() && s.db.issue("Z-42").is_some() && s.queued == 0
        });
        let sent = posts(&fake);
        assert_eq!(sent.len(), 2);
        assert!(sent.iter().all(|p| p.0 == "Bearer old-token-2"));
        ui.update(|s, _| s.live = None);
        // One replica per round.
        for f in std::fs::read_dir(&device.0).unwrap().flatten() {
            if f.file_name().to_string_lossy().starts_with("replica") {
                std::fs::remove_file(f.path()).unwrap();
            }
        }
    }
}

#[test]
fn a_closed_window_does_not_go_back_to_the_login_it_gave_up() {
    let (origin, fake) = serve();
    let device = Device::new(&origin);
    let mut h = device.start().unwrap();
    let mut rest = VecDeque::new();
    until(&mut h, &mut rest, |n| titled(n, "Verify webhooks"));
    let who = ("foreign-token".to_string(), [1, 9, 3]);
    fake.lock().unwrap().who.insert(who.0, who.1);
    device.sign_in(&origin, "foreign-token");
    let edit = json!({"id": I1, "expected": "4", "patch": {"title": "Mine"}});
    h.send("issue.update", "4".into(), edit);
    until(
        &mut h,
        &mut rest,
        |n| matches!(n, News::Locked(t) if t.contains(MISMATCH)),
    );
    // Somebody is just signing in: the file is there, and only half written. The old token would
    // still work, and must not open the window again.
    std::fs::write(device.0.join("profile.json"), "{").unwrap();
    fake.lock().unwrap().seen.clear();
    (_, _) = (rest.clear(), h.drain());
    // It says why it is closed once, not again for every round. The first round to end may have begun
    // before the file changed, the second one has read it.
    for _ in 0..2 {
        h.undo(vec![]);
        until(&mut h, &mut rest, |n| {
            assert!(!matches!(n, News::Db(_)), "it opened again");
            matches!(n, News::Link { .. })
        });
    }
    // The last question about the other login may still have been on its way.
    let mut old = asked(&fake, "old-token");
    old.retain(|line| line != "GET /api/v1/stream");
    assert!(old.is_empty(), "{old:?}");
    device.sign_in(&origin, "old-token-2");
    h.undo(vec![]);
    until(&mut h, &mut rest, |n| titled(n, "Mine"));
    let sent = posts(&fake);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "Bearer old-token-2");
}

#[test]
fn offline_only_a_confirmed_installation_sees_its_rows() {
    let (origin, fake, device) = with_a_queued_write(&issued(1, 3));
    fake.lock().unwrap().gone = true;
    // The same installation, its token renewed since. The queued edit lies over the rows.
    let renewed = issued(1, 3);
    let renewed = format!("{}BAAAAAAA", &renewed[..renewed.len() - 8]);
    assert!(renewed != issued(1, 3) && claims(&renewed) == claims(&issued(1, 3)));
    for token in [issued(1, 3), renewed] {
        device.sign_in(&origin, &token);
        let mut h = device.start().unwrap();
        until(&mut h, &mut VecDeque::new(), |n| titled(n, "Mine"));
    }
    // A token that says nothing about its connection has to be the confirmed one.
    device.sign_in(&origin, "opaque");
    let mut h = device.start().unwrap();
    let offline = |n: &News| {
        assert!(!matches!(n, News::Db(_)));
        matches!(n, News::Link { offline: true, .. })
    };
    until(&mut h, &mut VecDeque::new(), offline);
    // The server is back and confirms it.
    fake.lock().unwrap().gone = false;
    until(&mut h, &mut VecDeque::new(), |n| titled(n, "Mine"));
}

#[test]
fn a_token_of_another_installation_of_the_same_actor_is_refused() {
    // Both are live and belong to actor 2. The replica and its queue belong to connection 3.
    let (a, b) = ("zk_installation-a", "zk_installation-b");
    let (origin, fake, device) = with_a_queued_write(a);
    let who = [(a.to_string(), [1, 2, 3]), (b.to_string(), [1, 2, 9])];
    fake.lock().unwrap().who.extend(who);
    device.sign_in(&origin, b);
    let mut h = device.start().unwrap();
    let mut rest = VecDeque::new();
    locked_unseen(&mut h, &mut rest);
    // Neither does a later round.
    h.undo(vec![]);
    until(&mut h, &mut rest, |n| {
        assert!(!matches!(n, News::Db(_)));
        matches!(n, News::Locked(t) if t == MISMATCH)
    });
    let lines = asked(&fake, b);
    assert!(!lines.is_empty() && lines.iter().all(|l| l == "GET /api/v1/whoami"));
    assert_eq!(posts(&fake), vec![]);
    let left = store::unsent(&device.0.join("replica.sqlite3")).unwrap();
    assert_eq!((left.len(), &left[0].input), (1, &edit("Mine")));

    // The token of this installation opens the window and sends the write.
    device.sign_in(&origin, a);
    h.undo(vec![]);
    until(&mut h, &mut rest, |n| queued(n, 0));
    let sent = (format!("Bearer {a}"), "POST /api/v1/op/issue.update".into());
    assert_eq!(posts(&fake), vec![sent]);
}

#[test]
fn a_bare_token_is_confirmed_by_the_server_too() {
    let (origin, fake) = serve();
    let login = |token: &str| Login {
        origin: origin.clone(),
        token: token.into(),
        key: None,
        profile: None,
    };
    let denied = ("zk_revoked".to_string(), "", 401, "unauthenticated");
    fake.lock().unwrap().denied.push(denied);
    let mut h = start(login("zk_revoked"), None, || {}).unwrap();
    until(&mut h, &mut VecDeque::new(), |n| {
        assert!(!matches!(n, News::Db(_)));
        matches!(n, News::Locked(t) if t == SIGNED_OUT)
    });
    let lines = asked(&fake, "zk_revoked");
    assert!(lines.iter().all(|l| l == "GET /api/v1/whoami"), "{lines:?}");
    let mut h = start(login("zk_live"), None, || {}).unwrap();
    until(&mut h, &mut VecDeque::new(), |n| {
        titled(n, "Verify webhooks")
    });
    assert_eq!(asked(&fake, "zk_live")[0], "GET /api/v1/whoami");
}

#[test]
fn refused_replacement_credentials_close_the_open_window() {
    let renewed = "new-token";
    // Another installation key fails its proof. The others are refused by name.
    let cases = [
        ([8; 32], None),
        ([7; 32], Some((401, "unauthenticated"))),
        ([7; 32], Some((403, "forbidden"))),
    ];
    for (key, refusal) in cases {
        let (origin, fake) = serve();
        let device = Device::new(&origin);
        fake.lock().unwrap().down = true;
        let mut ui = window(&device);
        wait(&mut ui, "rows", |s| s.db.issue("Z-42").is_some());
        ui.update(|s, tx| {
            s.run(Act::Open("Z-42".into()), tx);
            s.run(Act::Priority(vec!["Z-42".into()], 1), tx);
        });
        wait(&mut ui, "a queued write", |s| s.queued == 1);
        assert!(words(&mut ui).iter().any(|w| w.contains("webhooks")));

        device.sign_in_with(&origin, renewed, [1, 2, 3], key);
        {
            let mut f = fake.lock().unwrap();
            f.down = false;
            let denied = refusal.map(|(status, code)| (renewed.into(), "", status, code));
            f.denied.extend(denied);
        }
        round_now(&mut ui);
        wait(&mut ui, "the lock", |s| s.locked.is_some());
        assert_closed(&mut ui, SIGNED_OUT);
        let lines = asked(&fake, renewed);
        assert!(!lines.is_empty() && lines.iter().all(|l| l == "GET /api/v1/whoami"));

        // No answer at all does not open it again.
        fake.lock().unwrap().gone = true;
        round_now(&mut ui);
        wait(&mut ui, "the next round", |s| {
            s.locked
                .as_ref()
                .is_some_and(|t| t.contains("did not confirm"))
        });
        assert_closed(&mut ui, UNCONFIRMED);

        // Signed in again, the window opens and the write goes out.
        {
            let mut f = fake.lock().unwrap();
            f.gone = false;
            f.seen.clear();
        }
        device.sign_in(&origin, "old-token");
        round_now(&mut ui);
        wait(&mut ui, "the rows again", |s| {
            s.locked.is_none() && s.db.issue("Z-42").is_some() && s.queued == 0
        });
        let sent = posts(&fake);
        assert!(sent.iter().all(|p| p.0 != format!("Bearer {renewed}")));
        assert_eq!(sent.last().unwrap().0, "Bearer old-token");
        // The login from before is not simply trusted again.
        assert_eq!(asked(&fake, "old-token")[0], "GET /api/v1/whoami");
    }
}

#[test]
fn a_login_revoked_while_the_window_is_open_closes_it_and_keeps_the_queue() {
    let token = issued(1, 3);
    // All of it revoked, only the write refused, or a sign-in that is fine but may not read.
    let cases = [
        ("", 401, "unauthenticated"),
        ("/op/issue.update", 401, "unauthenticated"),
        ("/api/v1/sync", 403, "forbidden"),
    ];
    let close = |(path, status, code): (&'static str, u16, &'static str)| {
        let (origin, fake) = serve();
        let device = Device::new(&origin);
        device.sign_in(&origin, &token);
        let mut ui = window(&device);
        wait(&mut ui, "rows", |s| s.db.issue("Z-42").is_some());
        // A write that has to wait must not hide the refusal of the pull.
        fake.lock().unwrap().down = true;
        ui.update(|s, _| {
            let live = s.live.as_mut().unwrap();
            live.send("issue.update", "4".into(), edit("Mine"));
        });
        wait(&mut ui, "a queued write", |s| s.queued == 1);
        let denied = (token.clone(), path, status, code);
        fake.lock().unwrap().denied.push(denied);
        wait(&mut ui, "the lock", |s| s.locked.is_some());
        assert_closed(&mut ui, SIGNED_OUT);

        // More rounds with the same login ask again and open nothing in between.
        let asked = |f: &Mutex<Fake>| asked(f, &token).len();
        let before = asked(&fake);
        let end = Instant::now() + Wait::from_secs(20);
        while asked(&fake) < before + 2 {
            assert!(Instant::now() < end, "no other round");
            ui.update(|s, tx| {
                s.poll(0.0, tx);
            });
            assert!(ui.state.locked.is_some(), "{path}");
            std::thread::sleep(Wait::from_millis(5));
        }
        assert_closed(&mut ui, SIGNED_OUT);
        ui.update(|s, _| s.live = None);
        let left = store::unsent(&device.0.join("replica.sqlite3")).unwrap();
        assert_eq!((left.len(), &left[0].input), (1, &edit("Mine")));

        // A restart does not get around it, neither with a connection nor without.
        if path != "/op/issue.update" {
            let mut h = device.start().unwrap();
            until(&mut h, &mut VecDeque::new(), |n| {
                assert!(!matches!(n, News::Db(_)), "{path}");
                matches!(n, News::Locked(t) if t == SIGNED_OUT)
            });
        }
        fake.lock().unwrap().gone = true;
        let mut h = device.start().unwrap();
        until(&mut h, &mut VecDeque::new(), |n| {
            assert!(!matches!(n, News::Db(_)), "{path}");
            matches!(n, News::Link { offline: true, .. })
        });
    };
    // Side by side, because each of them waits for rounds nobody asked for.
    std::thread::scope(|s| {
        let close = &close;
        for case in cases {
            s.spawn(move || close(case));
        }
    });
}

#[test]
fn a_confirmed_window_stays_readable_without_an_answer() {
    let (origin, fake) = serve();
    let device = Device::new(&origin);
    device.sign_in(&origin, &issued(1, 3));
    let mut ui = window(&device);
    wait(&mut ui, "rows", |s| s.db.issue("Z-42").is_some());
    ui.update(|s, tx| s.run(Act::Open("Z-42".into()), tx));
    // Nobody answers, or the server is busy. The CLI renewed the token just before.
    for (n, busy) in [false, true].into_iter().enumerate() {
        let renewed = issued(1, 3);
        let renewed = format!("{}B{n}AAAAAA", &renewed[..renewed.len() - 8]);
        assert!(claims(&renewed).is_some());
        {
            let mut f = fake.lock().unwrap();
            f.gone = !busy;
            f.denied = vec![(renewed.clone(), "", 503, "unavailable")];
            f.seen.clear();
        }
        device.sign_in(&origin, &renewed);
        ui.update(|s, tx| s.run(Act::Priority(vec!["Z-42".into()], n as u8 + 1), tx));
        wait(&mut ui, "offline", |s| s.offline && s.queued == n + 1);
        assert!(ui.state.locked.is_none());
        assert!(words(&mut ui).iter().any(|w| w.contains("webhooks")));
        assert_eq!(posts(&fake), vec![]);
        // Neither does a restart need the server.
        assert!(asked(&fake, &renewed).is_empty() != busy);
    }
    ui.update(|s, _| s.live = None);
    let mut h = device.start().unwrap();
    until(&mut h, &mut VecDeque::new(), |n| {
        titled(n, "Verify webhooks")
    });
}

// ── Refused requests ───────────────────────────────────────────────────────

const UPDATE: &str = "/op/issue.update";
const WHOAMI: &str = "/whoami";
const SYNC: &str = "/api/v1/sync";

/// How many writes the replica holds: still queued, and refused for good.
fn kept(device: &Device) -> (usize, usize) {
    let path = device.0.join("replica.sqlite3");
    let db = rusqlite::Connection::open(&path).unwrap();
    let refused = db.query_row("SELECT count(*) FROM conflicts", [], |r| r.get(0));
    (store::unsent(&path).unwrap().len(), refused.unwrap())
}
/// A window with rows on screen, before anything is refused.
fn open_window() -> (Arc<Mutex<Fake>>, Device, Window) {
    let (origin, fake) = serve();
    let device = Device::new(&origin);
    let mut ui = window(&device);
    wait(&mut ui, "rows", |s| s.db.issue("Z-42").is_some());
    ui.update(|s, tx| s.run(Act::Open("Z-42".into()), tx));
    (fake, device, ui)
}
fn deny(f: &Mutex<Fake>, path: &'static str, status: u16, code: &'static str) {
    let denied = ("old-token".into(), path, status, code);
    f.lock().unwrap().denied.push(denied);
}
fn write_to(ui: &mut Window) {
    ui.update(|s, _| {
        let live = s.live.as_mut().unwrap();
        live.send("issue.update", "4".into(), edit("Mine"));
    });
}
fn toasted(s: &State, text: &str) -> bool {
    s.toast.as_ref().is_some_and(|t| t.text.contains(text))
}
/// Without a connection, a new start shows no row.
fn assert_closed_offline(fake: &Mutex<Fake>, device: &Device) {
    fake.lock().unwrap().gone = true;
    let mut h = device.start().unwrap();
    until(&mut h, &mut VecDeque::new(), |n| {
        assert!(!matches!(n, News::Db(_)), "rows of a refused login");
        matches!(n, News::Link { offline: true, .. })
    });
}

#[test]
fn the_status_decides_before_the_body() {
    let (origin, fake) = serve();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let http = http_client(&origin).unwrap();
    let ask = |status: u16, code: &'static str| {
        fake.lock().unwrap().denied = vec![("t".into(), "", status, code)];
        rt.block_on(reply(http.get(format!("{origin}/x")).bearer_auth("t")))
    };
    let cases = [
        (401, json!("unauthenticated")),
        (403, json!("forbidden")),
        (404, Value::Null),
        (413, Value::Null),
    ];
    for (status, code) in cases {
        for body in [EMPTY, PAGE] {
            let Err(Fail::No(e)) = ask(status, body) else {
                panic!("{status} {body:?} is a refusal");
            };
            assert_eq!((&e["code"], &e["status"]), (&code, &json!(status)));
            let text = e["message"].as_str().unwrap();
            assert!(text.contains(&status.to_string()) && !text.contains("html"));
        }
    }
    // Neither does another code in the body turn it into something harmless.
    for (status, code) in [(401, "unauthenticated"), (403, "forbidden")] {
        let Err(Fail::No(e)) = ask(status, "cursor_expired") else {
            panic!("{status} is a refusal");
        };
        assert_eq!(e["code"], code);
        assert_eq!(e["message"], "This credential is refused.");
    }
    for status in [429, 500, 502, 503] {
        for body in [EMPTY, PAGE, "unauthenticated"] {
            assert!(matches!(ask(status, body), Err(Fail::Later(_))), "{status}");
        }
    }
}

#[test]
fn a_refusal_without_json_closes_the_window_too() {
    let close = |path: &'static str, status: u16, body: &'static str| {
        let (fake, device, mut ui) = open_window();
        let queued = (path == UPDATE) as usize;
        if path == WHOAMI {
            // Only new credentials are confirmed again.
            let denied = ("new-token".into(), path, status, body);
            let origin = device.login().origin;
            fake.lock().unwrap().denied.push(denied);
            device.sign_in(&origin, "new-token");
            round_now(&mut ui);
        } else {
            deny(&fake, path, status, body);
            if path == SYNC {
                round_now(&mut ui);
            } else {
                // A stream hint can trigger a pull before the worker takes the write.
                // Only the pull after the opaque write reply should close the window.
                let denied = ("old-token".into(), SYNC, status, body);
                fake.lock().unwrap().then_denied.push(denied);
                write_to(&mut ui);
            }
        }
        wait(&mut ui, "the lock", |s| s.locked.is_some());
        let why = match path {
            UPDATE => {
                let lines = asked(&fake, "old-token");
                let mut after = lines.iter().skip_while(|line| !line.contains(path));
                assert!(after.any(|line| line.contains(SYNC)), "{path}: {lines:?}");
                SIGNED_OUT.into()
            }
            // A round of its own may have been faster than ours.
            _ => ui.state.locked.clone().unwrap(),
        };
        assert!(why.ends_with(SIGNED_OUT), "{why}");
        assert_closed(&mut ui, &why);
        assert_eq!(kept(&device), (queued, 0), "{path} {status} {body:?}");
    };
    std::thread::scope(|s| {
        let close = &close;
        for body in [EMPTY, PAGE] {
            for path in [WHOAMI, SYNC, UPDATE] {
                s.spawn(move || close(path, 401, body));
            }
            for path in [WHOAMI, SYNC] {
                s.spawn(move || close(path, 403, body));
            }
        }
    });
}

#[test]
fn a_forbidden_write_closes_the_window_when_the_login_is_gone_too() {
    // What whoami says after the 403. None: the credentials are another connection's by now.
    let cases = [
        (Some((403, "forbidden")), SIGNED_OUT),
        (Some((403, EMPTY)), SIGNED_OUT),
        (Some((401, "unauthenticated")), SIGNED_OUT),
        (Some((404, "not_found")), UNCONFIRMED),
        (None, MISMATCH),
    ];
    let close = |whoami: Option<(u16, &'static str)>, why: &str| {
        let (fake, device, mut ui) = open_window();
        match whoami {
            Some((status, code)) => deny(&fake, WHOAMI, status, code),
            None => {
                let who = ("old-token".to_string(), [1, 2, 9]);
                fake.lock().unwrap().who.extend([who]);
            }
        }
        deny(&fake, UPDATE, 403, "forbidden");
        write_to(&mut ui);
        wait(&mut ui, "the lock", |s| s.locked.is_some());
        assert_closed(&mut ui, why);
        // The write waits for its owner and is no conflict.
        assert_eq!(kept(&device), (1, 0), "{whoami:?}");
        ui.update(|s, _| s.live = None);
        assert_closed_offline(&fake, &device);
    };
    std::thread::scope(|s| {
        let close = &close;
        for (whoami, why) in cases {
            s.spawn(move || close(whoami, why));
        }
    });
}

#[test]
fn a_forbidden_write_of_a_valid_login_is_only_that_write() {
    for body in ["forbidden", EMPTY] {
        let (fake, device, mut ui) = open_window();
        deny(&fake, UPDATE, 403, body);
        {
            // The old title comes back although no pull brings it.
            let mut f = fake.lock().unwrap();
            f.quiet = true;
            f.seen.clear();
        }
        write_to(&mut ui);
        if body == EMPTY {
            wait(&mut ui, "unconfirmed edit", |s| s.offline && s.queued == 1);
            assert_eq!(kept(&device), (1, 0));
            assert_eq!(ui.state.db.issue("Z-42").unwrap().title, "Mine");
            assert!(ui.state.locked.is_none());
            continue;
        }
        let why = "Not saved: This credential is refused.";
        wait(&mut ui, "the denial", |s| toasted(s, why));
        // The edit is taken back and offered again, the rest of the window stays.
        wait(&mut ui, "the old title", |s| {
            let issue = s.db.issue("Z-42");
            s.queued == 0 && issue.is_some_and(|i| i.title == "Verify webhooks")
        });
        assert_eq!(kept(&device), (0, 1));
        let whoami = |l: &String| l == "GET /api/v1/whoami";
        assert_eq!(
            asked(&fake, "old-token")
                .iter()
                .filter(|l| whoami(l))
                .count(),
            1
        );
        assert!(ui.state.locked.is_none());
        assert!(words(&mut ui).iter().any(|w| w.contains("webhooks")));
    }
}

#[test]
fn a_forbidden_write_waits_while_nobody_says_whose_login_it_is() {
    let (fake, device, mut ui) = open_window();
    deny(&fake, WHOAMI, 503, "unavailable");
    deny(&fake, UPDATE, 403, "forbidden");
    write_to(&mut ui);
    let why = format!("Not sent yet. {UNCONFIRMED}");
    wait(&mut ui, "the write's answer", |s| {
        toasted(s, &why) && s.queued == 1
    });
    assert!(ui.state.locked.is_none());
    assert_eq!(kept(&device), (1, 0));

    // The app tries again by itself. A refusal of the write that has not led to its question about
    // the login yet would get the good answer, and then count for the write alone.
    wait(&mut ui, "no refusal on its way", |_| {
        let mut f = fake.lock().unwrap();
        let last = |path| f.seen.iter().rposition(|s| s.line.contains(path));
        let answered = last(WHOAMI) > last(UPDATE);
        if answered {
            f.denied.clear();
        }
        answered
    });
    // Confirmed again and allowed, it goes out.
    round_now(&mut ui);
    wait(&mut ui, "an empty queue", |s| s.queued == 0);
    assert_eq!(fake.lock().unwrap().title, "Mine");
    assert_eq!(kept(&device), (0, 0));
}

#[test]
fn a_refused_pull_after_a_sent_write_shows_nothing_more() {
    let close = |status: u16, code: &'static str, reset: bool| {
        let (origin, fake) = serve();
        let device = Device::new(&origin);
        let mut h = device.start().unwrap();
        let mut rest = VecDeque::new();
        until(&mut h, &mut rest, |n| titled(n, "Verify webhooks"));
        {
            // The write is taken. Then the cursor is too old, or the login is refused at once.
            let mut f = fake.lock().unwrap();
            let token = || "old-token".to_string();
            f.then_denied.push(if reset {
                (token(), "since=0", status, code)
            } else {
                (token(), SYNC, status, code)
            });
            if reset {
                f.then_denied.push((token(), SYNC, 410, "cursor_expired"));
            }
        }
        h.send("issue.update", "4".into(), edit("Mine"));
        // The window shows the edit, and then nothing at all.
        until(&mut h, &mut rest, |n| titled(n, "Mine"));
        until(&mut h, &mut rest, |n| {
            assert!(!matches!(n, News::Db(_)), "rows before the pull, {reset}");
            // Not a round later either.
            assert!(!matches!(n, News::Link { offline: true, .. }), "{reset}");
            matches!(n, News::Locked(t) if t == SIGNED_OUT)
        });
        assert_eq!(fake.lock().unwrap().title, "Mine");
        until(&mut h, &mut rest, |n| {
            assert!(!matches!(n, News::Db(_)), "rows after the lock");
            matches!(
                n,
                News::Link {
                    offline: true,
                    queued: 0,
                    ..
                }
            )
        });
        // The round of the write, up to where the login is confirmed anew.
        let lines = asked(&fake, "old-token");
        let round = lines.iter().skip_while(|l| !l.contains(UPDATE));
        let mut round = round.take_while(|l| !l.contains(WHOAMI));
        assert_eq!(round.any(|l| l.contains("since=0")), reset, "{lines:?}");
        assert_eq!(kept(&device), (0, 0));
        drop(h);
        assert_closed_offline(&fake, &device);
    };
    std::thread::scope(|s| {
        let close = &close;
        let refusals = [
            (401, "unauthenticated"),
            (401, EMPTY),
            (403, "forbidden"),
            (403, EMPTY),
        ];
        for (status, code) in refusals {
            for reset in [false, true] {
                s.spawn(move || close(status, code, reset));
            }
        }
    });
}

// ── What older versions left behind ────────────────────────────────────────

const A: &str = "zk_installation-a";
const B: &str = "zk_installation-b";
/// A server that knows both installations, and what version 4a791e7 left on the device of
/// installation a: rows that were served to b, issue 99 among them, and one unsent edit.
fn older_cache(proof: Option<&str>) -> (Arc<Mutex<Fake>>, Device, rusqlite::Connection) {
    let (origin, fake) = serve();
    fake.lock().unwrap().who = [(A.into(), [1, 2, 3]), (B.into(), [1, 2, 9])].into();
    let device = Device::new(&origin);
    let db = rusqlite::Connection::open(device.0.join("replica.sqlite3")).unwrap();
    // The tables as that version made them.
    db.execute_batch(
        "CREATE TABLE replica(kind TEXT NOT NULL,id TEXT NOT NULL,rev TEXT NOT NULL,json TEXT NOT NULL CHECK(json_valid(json)),PRIMARY KEY(kind,id));
         CREATE TABLE pending(key TEXT PRIMARY KEY NOT NULL,op TEXT NOT NULL,input TEXT NOT NULL CHECK(json_valid(input)),base_rev TEXT NOT NULL,order_no INTEGER UNIQUE NOT NULL);
         CREATE TABLE checkpoint(workspace TEXT PRIMARY KEY NOT NULL,seq TEXT NOT NULL,epoch TEXT NOT NULL,origin TEXT,workspace_id TEXT,actor_id TEXT,connection_id TEXT,proven TEXT);
         CREATE TABLE conflicts(key TEXT PRIMARY KEY NOT NULL,local TEXT NOT NULL,remote TEXT NOT NULL);",
    )
    .unwrap();
    let mut cached = rows();
    cached.push(row(
        "issue",
        I9,
        "1",
        json!({"number": 99, "title": "Served to installation b", "status": "todo"}),
    ));
    for r in &cached {
        db.execute(
            "INSERT INTO replica VALUES(?1,?2,?3,?4)",
            rusqlite::params![r.kind, r.id, r.rev, r.data.to_string()],
        )
        .unwrap();
    }
    let [workspace, actor, connection] = [1, 2, 3].map(|n| uuid::Uuid::from_u128(n).to_string());
    db.execute(
        "INSERT INTO checkpoint VALUES('main','4','1',?1,?2,?3,?4,?5)",
        rusqlite::params![origin, workspace, actor, connection, proof],
    )
    .unwrap();
    db.execute(
        "INSERT INTO pending VALUES('k1','issue.update',?1,'4',1)",
        [edit("Mine").to_string()],
    )
    .unwrap();
    (fake, device, db)
}

/// At 4a791e7 the token of another installation of the same actor passed as this one, and its hash
/// was kept as a proof.
#[test]
fn a_cache_with_an_older_proof_waits_for_the_server_and_keeps_its_edits() {
    let (a, b) = (A, B);
    let older = store::hex(format!("zack-app\n{b}"));
    for proof in [Some(older), None] {
        let (fake, device, db) = older_cache(proof.as_deref());
        fake.lock().unwrap().gone = true;
        let origin = device.login().origin;
        let path = device.0.join("replica.sqlite3");
        let proven = || -> Option<String> {
            db.query_row("SELECT proven FROM checkpoint", [], |r| r.get(0))
                .unwrap()
        };
        let waiting = || {
            let left = store::unsent(&path).unwrap();
            assert_eq!((left.len(), &left[0].input), (1, &edit("Mine")));
            assert_eq!(kept(&device), (1, 0));
        };

        // Nobody answers, for more than one round. Neither login gets to see a row.
        for token in [b, a] {
            device.sign_in(&origin, token);
            let mut h = device.start().unwrap();
            let (mut rest, mut locked) = (VecDeque::new(), false);
            for _ in 0..2 {
                until(&mut h, &mut rest, |n| {
                    assert!(!matches!(n, News::Db(_)), "rows without a current proof");
                    locked |= matches!(n, News::Locked(t) if t == UNCONFIRMED);
                    matches!(
                        n,
                        News::Link {
                            offline: true,
                            queued: 1,
                            ..
                        }
                    )
                });
                assert!(locked);
            }
            waiting();
            assert_eq!(proven(), proof);
        }

        // The server knows installation b, and that it is not this one.
        device.sign_in(&origin, b);
        let mut ui = window(&device);
        wait(&mut ui, "the lock", |s| s.locked.is_some());
        assert_closed(&mut ui, UNCONFIRMED);
        fake.lock().unwrap().gone = false;
        wait(&mut ui, "the reason", |s| {
            s.locked.as_deref() == Some(MISMATCH)
        });
        assert_closed(&mut ui, MISMATCH);
        waiting();
        assert_eq!(posts(&fake), vec![]);

        // Installation a is confirmed, but as long as it gets no rows it sees none either.
        let denied = (a.to_string(), SYNC, 503, "unavailable");
        {
            let mut f = fake.lock().unwrap();
            f.down = true;
            f.denied.push(denied);
            f.seen.clear();
        }
        device.sign_in(&origin, a);
        round_now(&mut ui);
        let end = Instant::now() + Wait::from_secs(10);
        while !asked(&fake, a).iter().any(|l| l.contains(SYNC)) {
            assert!(Instant::now() < end, "never pulled");
            std::thread::sleep(Wait::from_millis(5));
        }
        ui.update(|s, tx| {
            s.poll(0.0, tx);
        });
        assert!(ui.state.locked.is_some() && ui.state.db.issues.is_empty());
        waiting();
        assert_eq!(proven(), proof);

        // With its rows the window opens, the edit goes out and the proof is a current one.
        {
            let mut f = fake.lock().unwrap();
            f.down = false;
            f.denied.clear();
            f.seen.clear();
        }
        round_now(&mut ui);
        // A round that was under way may open it while the edit still waits for the next one.
        wait(&mut ui, "the rows", |s| {
            let sent = s.queued == 0 && kept(&device) == (0, 0);
            s.locked.is_none() && sent && s.db.issue("Z-42").is_some()
        });
        assert_eq!(ui.state.db.issue("Z-42").unwrap().title, "Mine");
        assert!(
            ui.state.db.issue("Z-99").is_none(),
            "a row nobody confirmed"
        );
        let sent = (format!("Bearer {a}"), "POST /api/v1/op/issue.update".into());
        assert_eq!(posts(&fake), vec![sent]);
        assert_eq!(kept(&device), (0, 0));
        assert!(proven().unwrap().starts_with(PROOF));
        ui.update(|s, _| s.live = None);

        // From now on it opens without the server, and still for nobody else.
        fake.lock().unwrap().gone = true;
        let mut h = device.start().unwrap();
        until(&mut h, &mut VecDeque::new(), |n| titled(n, "Mine"));
        drop(h);
        device.sign_in(&origin, b);
        assert_closed_offline(&fake, &device);
    }
}

/// A page of a snapshot at commit 7. `next` is the number of the page after it.
fn part(objects: &[Row], next: Option<usize>) -> Value {
    let objects: Vec<Value> = objects.iter().map(wire).collect();
    let through = if next.is_some() { "0" } else { "7" };
    let mut page = json!({"mode": "snapshot", "epoch": "1", "through": through, "high_water": "7",
        "more": next.is_some(), "objects": objects});
    if let Some(next) = next {
        page["cursor"] = json!(next.to_string());
    }
    page
}
/// The same page with one field changed, or without it.
fn with(mut page: Value, field: &str, value: Option<Value>) -> Value {
    match value {
        Some(v) => page[field] = v,
        None => drop(page.as_object_mut().unwrap().remove(field)),
    }
    page
}
fn delta(changes: Value) -> Value {
    json!({"mode": "delta", "epoch": "1", "through": "7", "high_water": "7", "more": false,
        "frames": [{"seq": "7", "event_ids": [], "changes": changes, "signals": []}]})
}
/// A delta from commit to commit. Every frame is its number and its changes.
fn frames(through: u32, high_water: u32, next: Option<usize>, frames: &[(u32, Value)]) -> Value {
    let frame = |(seq, changes): &(u32, Value)| json!({"seq": seq.to_string(), "event_ids": [], "changes": changes, "signals": []});
    let frames: Vec<Value> = frames.iter().map(frame).collect();
    let mut page = json!({"mode": "delta", "epoch": "1", "through": through.to_string(),
        "high_water": high_water.to_string(), "more": next.is_some(), "frames": frames});
    if let Some(next) = next {
        page["cursor"] = json!(next.to_string());
    }
    page
}
/// A change of issue 44.
fn retitled(title: &str) -> Value {
    let r = row(
        "issue",
        I2,
        "3",
        json!({"id":I2,"rev":"3","creator":U1,"status":"todo","updated_at":AT,"number": 44, "title": title}),
    );
    json!([{"type": "upsert", "row": wire(&r)}])
}
/// Rows, checkpoint and proof as they are on disk.
fn replica(db: &rusqlite::Connection) -> (Vec<[String; 4]>, [Option<String>; 3]) {
    let mut q = db
        .prepare("SELECT kind,id,rev,json FROM replica ORDER BY kind,id")
        .unwrap();
    let rows = q
        .query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]))
        .unwrap();
    let rows = rows.collect::<Result<_, _>>().unwrap();
    let at = db.query_row("SELECT seq,epoch,proven FROM checkpoint", [], |r| {
        Ok([r.get(0)?, r.get(1)?, r.get(2)?])
    });
    (rows, at.unwrap())
}
/// More rounds, all of them without a row for the window. True when it was locked meanwhile.
fn rounds_without_rows(h: &mut Handle, rounds: usize, what: &str) -> bool {
    let (mut rest, mut locked) = (VecDeque::new(), false);
    for _ in 0..rounds {
        until(h, &mut rest, |n| {
            assert!(!matches!(n, News::Db(_)), "rows after {what}");
            locked |= matches!(n, News::Locked(t) if t == UNCONFIRMED);
            matches!(n, News::Link { offline: true, .. })
        });
    }
    locked
}

#[test]
fn an_older_cache_stays_closed_until_a_whole_snapshot_replaced_it() {
    let all = rows();
    let first = || part(&all[..4], Some(1));
    let last = || part(&all[4..], None);
    let whole = || part(&all, None);
    let ok = |pages: Vec<Value>| pages.into_iter().map(|p| (200, p)).collect::<Vec<_>>();
    let bad_row = with(wire(&all[3]), "id", Some(json!("i1")));
    let expired = json!({"error": {"code": "cursor_expired", "message": "Start over.","next_step":"Refresh"}});
    let cases = [
        ("an empty object", ok(vec![json!({})])),
        ("no mode", ok(vec![with(whole(), "mode", None)])),
        (
            "an unknown mode",
            ok(vec![with(whole(), "mode", Some(json!("full")))]),
        ),
        ("no more", ok(vec![with(whole(), "more", None)])),
        ("a delta", ok(vec![delta(json!([]))])),
        (
            "a delta with rows",
            ok(vec![delta(
                json!([{"type": "upsert", "row": wire(&all[3])}]),
            )]),
        ),
        ("a delta as page 2", ok(vec![first(), delta(json!([]))])),
        ("an empty page 2", ok(vec![first(), json!({})])),
        (
            "page 2 of another commit",
            ok(vec![
                first(),
                with(
                    with(last(), "through", Some(json!("8"))),
                    "high_water",
                    Some(json!("8")),
                ),
            ]),
        ),
        (
            "page 2 of another epoch",
            ok(vec![first(), with(last(), "epoch", Some(json!("2")))]),
        ),
        (
            "a last page short of its commit",
            ok(vec![first(), with(last(), "through", Some(json!("6")))]),
        ),
        (
            "a last page with a cursor",
            ok(vec![with(whole(), "cursor", Some(json!("1")))]),
        ),
        // Page 2 is never asked for.
        (
            "a first page that claims its commit",
            ok(vec![with(first(), "through", Some(json!("7")))]),
        ),
        (
            "a row without a UUID",
            ok(vec![with(whole(), "objects", Some(json!([bad_row])))]),
        ),
        ("page 2 again", ok(vec![first(), part(&all[4..], Some(1))])),
        ("a 500", vec![(200, first()), (500, json!({}))]),
        ("no answer", vec![(200, first()), (0, Value::Null)]),
        ("a cursor too old", vec![(200, first()), (410, expired)]),
    ];
    // Nobody's, one without a version, and one the last version wrote for this very login.
    let proofs = [
        None,
        Some(store::hex(format!("zack-app\n{B}"))),
        Some(r5_proof()),
    ];
    let close = |what: &str, pages: Vec<(u16, Value)>, proof: Option<&str>| {
        let (fake, device, db) = older_cache(proof);
        let count = pages.len();
        {
            let mut f = fake.lock().unwrap();
            // The edit waits too, so the file has to stay exactly as it is.
            (f.down, f.pages) = (true, pages);
        }
        let origin = device.login().origin;
        device.sign_in(&origin, A);
        let before = replica(&db);
        assert!(before.0.iter().any(|r| r[1] == I9));

        let mut h = device.start().unwrap();
        assert!(rounds_without_rows(&mut h, 2, what), "{what}");
        assert_eq!(replica(&db), before, "{what}");
        assert_eq!(kept(&device), (1, 0));
        // It was confirmed and did pull, up to the page in question.
        let lines = asked(&fake, A);
        let pulls: Vec<_> = lines.iter().filter(|l| l.contains(SYNC)).collect();
        assert!(pulls.iter().all(|l| l.contains("since=0&")), "{pulls:?}");
        let second = pulls.iter().any(|l| l.ends_with("&cursor=1"));
        assert_eq!((pulls.is_empty(), second), (false, count > 1), "{what}");
        drop(h);

        // Without a connection a new start is as closed.
        fake.lock().unwrap().gone = true;
        let mut h = device.start().unwrap();
        assert!(rounds_without_rows(&mut h, 1, what), "{what}, restarted");
        assert_eq!(replica(&db), before, "{what}, restarted");
    };
    std::thread::scope(|s| {
        let close = &close;
        for (n, (what, pages)) in cases.into_iter().enumerate() {
            let proof = proofs[n % 3].as_deref();
            s.spawn(move || close(what, pages, proof));
        }
    });
}

/// The proof of installation a as 65cf955 and b38b1c7 wrote it.
fn r5_proof() -> String {
    format!("whoami-v2:{}", store::hex(format!("zack-app\n{A}")))
}

/// 65cf955 wrote its proof after any answer: over an empty one at 0/0, over a delta at 7/1. The rows of
/// installation b were still there both times.
#[test]
fn a_cache_with_an_r5_proof_opens_only_after_a_fresh_snapshot() {
    let check = |seq: &str, epoch: &str| {
        let what = format!("{seq}/{epoch}");
        let (fake, device, db) = older_cache(Some(&r5_proof()));
        db.execute("UPDATE checkpoint SET seq=?1,epoch=?2", [seq, epoch])
            .unwrap();
        {
            // At commit 7 a delta from there would be fine, and empty. The edit cannot go out yet.
            let mut f = fake.lock().unwrap();
            (f.gone, f.down, f.rev) = (true, true, 7);
        }
        let origin = device.login().origin;
        device.sign_in(&origin, A);
        // Only the version tells it from a current one.
        let current = device.login().installation();
        assert_eq!(r5_proof().replace("whoami-v2:", "whoami-v3:"), current);
        let waiting = || {
            let left = store::unsent(&device.0.join("replica.sqlite3")).unwrap();
            assert_eq!((left.len(), &left[0].input), (1, &edit("Mine")), "{what}");
            assert_eq!(kept(&device), (1, 0), "{what}");
        };
        let before = replica(&db);
        assert!(before.0.iter().any(|r| r[1] == I9));

        // Without a connection it stays closed, and as it is.
        for _ in 0..2 {
            let mut h = device.start().unwrap();
            assert!(rounds_without_rows(&mut h, 1, &what), "{what}");
            assert_eq!(replica(&db), before, "{what}");
            waiting();
        }

        // With one, the first rows on screen are those of a new snapshot.
        fake.lock().unwrap().gone = false;
        let mut h = device.start().unwrap();
        until(&mut h, &mut VecDeque::new(), |n| {
            let News::Db(db) = n else { return false };
            assert!(db.issue("Z-99").is_none(), "{what}: a row nobody confirmed");
            assert_eq!(db.issue("Z-42").unwrap().title, "Mine");
            true
        });
        let lines = asked(&fake, A);
        let first = lines.iter().find(|l| l.contains(SYNC)).unwrap();
        assert!(first.contains("since=0&"), "{what}: {first}");
        let (stored, at) = replica(&db);
        assert_eq!(stored.len(), rows().len(), "{what}");
        assert!(!stored.iter().any(|r| r[1] == I9), "{what}");
        assert_eq!(at, [Some("7".into()), Some("1".into()), Some(current)]);
        waiting();
        drop(h);

        // From now on it opens without the server.
        fake.lock().unwrap().gone = true;
        let mut h = device.start().unwrap();
        until(&mut h, &mut VecDeque::new(), |n| titled(n, "Mine"));
        waiting();
    };
    std::thread::scope(|s| {
        let check = &check;
        for (seq, epoch) in [("0", "0"), ("7", "1")] {
            s.spawn(move || check(seq, epoch));
        }
    });
}

#[test]
fn a_whole_snapshot_of_several_pages_replaces_an_older_cache_and_opens_it() {
    let (fake, device, db) = older_cache(None);
    let all = rows();
    {
        let mut f = fake.lock().unwrap();
        let pages = [part(&all[..4], Some(1)), part(&all[4..], None)];
        (f.down, f.pages) = (true, pages.map(|p| (200, p)).into());
    }
    let origin = device.login().origin;
    device.sign_in(&origin, A);
    let opened = |h: &mut Handle| {
        until(h, &mut VecDeque::new(), |n| {
            let News::Db(db) = n else { return false };
            // The very first rows are all of the new ones and none of the old.
            assert!(db.issue("Z-42").is_some() && db.issue("Z-44").is_some());
            assert!(db.issue("Z-99").is_none(), "a row nobody confirmed");
            true
        });
    };
    let mut h = device.start().unwrap();
    opened(&mut h);
    let (rows, [seq, epoch, proven]) = replica(&db);
    let mut ids: Vec<_> = all.iter().map(|r| r.id.as_str()).collect();
    let mut stored: Vec<_> = rows.iter().map(|r| r[1].as_str()).collect();
    ids.sort();
    stored.sort();
    assert_eq!(stored, ids);
    assert_eq!((seq.as_deref(), epoch.as_deref()), (Some("7"), Some("1")));
    assert!(proven.unwrap().starts_with(PROOF));
    assert_eq!(kept(&device), (1, 0));
    drop(h);

    fake.lock().unwrap().gone = true;
    opened(&mut device.start().unwrap());
}

#[test]
fn an_invalid_answer_changes_nothing_in_an_open_window() {
    let all = rows();
    let changed = row(
        "issue",
        I2,
        "3",
        json!({"id":I2,"rev":"3","creator":U1,"status":"todo","updated_at":AT,"number": 44, "title": "Half"}),
    );
    let upsert = json!({"type": "upsert", "row": wire(&changed)});
    let half = || json!([upsert]);
    let bad_row = with(wire(&changed), "id", Some(json!("i2")));
    let cases = [
        vec![json!({})],
        // One good change does not carry a bad one.
        vec![delta(json!([upsert, {"type": "remove", "kind": "issue"}]))],
        vec![with(delta(json!([upsert])), "epoch", Some(json!("2")))],
        vec![with(delta(json!([upsert])), "through", Some(json!("3")))],
        // The server may start over with a snapshot, but then has to finish it.
        vec![part(&all[..4], Some(1)), delta(json!([upsert]))],
        vec![part(&all[..4], Some(1)), json!({})],
        // The window is at commit 4. Frames come after it, in order, and end with the page.
        vec![frames(7, 7, None, &[(8, half())])],
        vec![frames(7, 7, None, &[(6, half()), (8, json!([]))])],
        vec![frames(7, 7, None, &[(4, half())])],
        vec![frames(7, 7, None, &[(3, half()), (7, json!([]))])],
        vec![frames(7, 7, None, &[(6, half()), (6, json!([]))])],
        vec![frames(7, 7, None, &[(7, half()), (6, json!([]))])],
        // A last page that is not the last, or does not get there.
        vec![with(delta(half()), "cursor", Some(json!("1")))],
        vec![with(part(&all[1..], None), "cursor", Some(json!("1")))],
        vec![frames(7, 9, None, &[(7, half())])],
        // A first page that claims to be all of it.
        vec![with(part(&all[..4], Some(1)), "through", Some(json!("7")))],
        // Rows and removals the server could not have named.
        vec![delta(
            json!([upsert, {"type": "remove", "kind": "issue", "id": "i1", "rev": "5"}]),
        )],
        vec![delta(json!([upsert, {"type": "upsert", "row": bad_row}]))],
        vec![with(part(&all, None), "objects", Some(json!([bad_row])))],
    ];
    let check = |pages: Vec<Value>| {
        let what = format!("{pages:?}");
        let (fake, device, mut ui) = open_window();
        let db = rusqlite::Connection::open(device.0.join("replica.sqlite3")).unwrap();
        fake.lock().unwrap().pages = pages.into_iter().map(|p| (200, p)).collect();
        round_now(&mut ui);
        wait(&mut ui, "offline", |s| s.offline);
        let before = replica(&db);
        assert_eq!(before.1[0].as_deref(), Some("4"), "{what}");
        assert_eq!(before.0.len(), all.len(), "{what}");
        assert!(!before.0.iter().any(|r| r[3].contains("Half")), "{what}");
        assert!(ui.state.locked.is_none(), "{what}");
        assert!(words(&mut ui).iter().any(|w| w.contains("webhooks")));
        ui.update(|s, _| s.live = None);
        fake.lock().unwrap().gone = true;
        let mut h = device.start().unwrap();
        until(&mut h, &mut VecDeque::new(), |n| {
            titled(n, "Verify webhooks")
        });
    };
    std::thread::scope(|s| {
        let check = &check;
        for pages in cases {
            s.spawn(move || check(pages));
        }
    });
}

#[test]
fn a_page_taken_before_an_invalid_one_reaches_the_window_later() {
    let (fake, _device, mut ui) = open_window();
    let changed = row(
        "issue",
        I2,
        "3",
        json!({"id":I2,"rev":"3","creator":U1,"status":"todo","updated_at":AT,"number": 44, "title": "Page one"}),
    );
    let mut first = delta(json!([{"type": "upsert", "row": wire(&changed)}]));
    first["high_water"] = json!("9");
    first["more"] = json!(true);
    first["cursor"] = json!("1");
    fake.lock().unwrap().pages = vec![(200, first), (200, json!({}))];
    round_now(&mut ui);
    wait(&mut ui, "offline", |s| s.offline);
    // From here on the server has nothing new.
    {
        let mut f = fake.lock().unwrap();
        (f.quiet, f.rev, f.pages) = (true, 7, vec![]);
    }
    round_now(&mut ui);
    wait(&mut ui, "the first page", |s| {
        s.db.issue("Z-44").is_some_and(|i| i.title == "Page one")
    });
}

#[test]
fn a_page_that_promises_more_has_to_end_between_the_start_and_the_pinned_commit() {
    let cases = [
        // Already at the end. Going on from there would lose the removal in commit 7.
        frames(7, 7, Some(1), &[(6, retitled("Half"))]),
        // No step forward.
        frames(4, 7, Some(1), &[]),
    ];
    let gone = json!([{"type": "remove", "kind": "issue", "id": I1, "rev": "5"}]);
    for first in cases {
        let what = first.to_string();
        let (fake, device, mut ui) = open_window();
        let db = rusqlite::Connection::open(device.0.join("replica.sqlite3")).unwrap();
        let before = replica(&db);
        assert_eq!(before.1[0].as_deref(), Some("4"), "{what}");
        let rest = frames(7, 7, None, &[(7, gone.clone())]);
        fake.lock().unwrap().pages = vec![(200, first), (200, rest)];
        round_now(&mut ui);
        wait(&mut ui, "offline", |s| s.offline);
        assert_eq!(replica(&db), before, "{what}");
        let asked = asked(&fake, "old-token");
        assert!(!asked.iter().any(|l| l.contains("&cursor=")), "{what}");
    }
}

#[test]
fn frames_may_skip_commits_nobody_here_may_see() {
    let gone = json!([{"type": "remove", "kind": "issue", "id": I1, "rev": "5"}]);
    let cases = [
        // From 4 to 7: commit 5 is hidden.
        vec![frames(
            7,
            7,
            None,
            &[(6, retitled("Skipped")), (7, gone.clone())],
        )],
        // The same in two pages, with the last commit hidden too.
        vec![
            frames(5, 7, Some(1), &[(5, retitled("Skipped"))]),
            frames(7, 7, None, &[(6, gone)]),
        ],
    ];
    for pages in cases {
        let (fake, device, mut ui) = open_window();
        fake.lock().unwrap().pages = pages.into_iter().map(|p| (200, p)).collect();
        round_now(&mut ui);
        wait(&mut ui, "both frames", |s| {
            let renamed = s.db.issue("Z-44").is_some_and(|i| i.title == "Skipped");
            renamed && s.db.issue("Z-42").is_none()
        });
        let db = rusqlite::Connection::open(device.0.join("replica.sqlite3")).unwrap();
        assert_eq!(replica(&db).1[0].as_deref(), Some("7"));
    }
}

#[test]
fn a_second_page_has_to_continue_the_first() {
    let all = rows();
    let cases = [
        // Commit 6 was on page 1 already.
        vec![frames(9, 9, None, &[(6, retitled("Page two"))])],
        vec![frames(9, 9, None, &[(5, retitled("Page two"))])],
        // It leads somewhere else than page 1 said.
        vec![frames(10, 10, None, &[(8, retitled("Page two"))])],
        // The end of a snapshot nobody started.
        vec![part(&all[4..], None)],
    ];
    let check = |rest: Vec<Value>| {
        let what = format!("{rest:?}");
        let (fake, device, mut ui) = open_window();
        let first = frames(6, 9, Some(1), &[(6, retitled("Page one"))]);
        let pages = [vec![first], rest].concat();
        fake.lock().unwrap().pages = pages.into_iter().map(|p| (200, p)).collect();
        round_now(&mut ui);
        wait(&mut ui, "offline", |s| s.offline);
        let db = rusqlite::Connection::open(device.0.join("replica.sqlite3")).unwrap();
        let (stored, at) = replica(&db);
        assert_eq!(at[0].as_deref(), Some("6"), "{what}");
        assert_eq!(stored.len(), all.len(), "{what}");
        assert!(stored.iter().any(|r| r[3].contains("Page one")), "{what}");
    };
    std::thread::scope(|s| {
        let check = &check;
        for rest in cases {
            s.spawn(move || check(rest));
        }
    });
}

#[test]
fn a_sync_page_is_taken_whole_or_not_at_all() {
    // What the real server sends: these are its own types.
    let id = |n| uuid::Uuid::from_u128(n);
    let label = json!({"id": id(5), "rev": "2", "name": "bug", "color": "red"});
    let object = json!({"kind": "label", "id": id(5), "rev": "2", "data": label});
    let snapshot = json!({"mode": "snapshot", "epoch": "1", "through": "0", "high_water": "7",
        "more": true, "cursor": "a.b", "objects": [object]});
    let gone = json!({"type": "remove", "kind": "issue", "id": id(6), "rev": "3"});
    let delta = json!({"mode": "delta", "epoch": "1", "through": "7", "high_water": "7", "more": false,
        "frames": [{"seq": "7", "event_ids": [id(8)], "signals": [],
            "changes": [{"type": "upsert", "row": object}, gone]}]});
    for page in [&snapshot, &delta] {
        let typed: zack_proto::SyncPage = serde_json::from_value(page.clone()).unwrap();
        assert_eq!(serde_json::to_value(typed).unwrap(), *page);
    }
    let page = SyncPage::parse(&snapshot, Seq::ZERO).unwrap();
    assert_eq!(page.next.as_deref(), Some("a.b"));
    assert!(matches!(page.body, Body::Snapshot(rows) if rows == [Row::parse(&object).unwrap()]));
    let page = SyncPage::parse(&delta, Seq::from(4)).unwrap();
    assert!(page.next.is_none() && page.through == page.high_water);
    assert!(matches!(&page.body, Body::Delta(d)
        if matches!(&d[..], [Delta::Upsert(_), Delta::Remove { kind, .. }] if kind == "issue")));

    let refused = |page: &Value| assert!(SyncPage::parse(page, Seq::from(4)).is_none(), "{page}");
    for page in [json!(null), json!([]), json!({}), json!({"data": snapshot})] {
        refused(&page);
    }
    // Our own server has a closed contract, even though installed clients tolerate additions.
    let mut wrong = snapshot.clone();
    wrong["objects"][0]["kind"] = json!("issue");
    assert!(serde_json::from_value::<zack_proto::SyncPage>(wrong).is_err());
    let mut wrong = delta.clone();
    wrong["frames"][0]["changes"][0]["row"]["data"]["name"] = json!(false);
    assert!(serde_json::from_value::<zack_proto::SyncPage>(wrong).is_err());
    let mut newer = snapshot.clone();
    newer["objects"][0]["data"]["estimate"] = json!(3);
    assert!(SyncPage::parse(&newer, Seq::ZERO).is_some());
    let mut newer = delta.clone();
    newer["frames"][0]["changes"][0]["row"]["data"]["estimate"] = json!(3);
    assert!(SyncPage::parse(&newer, Seq::from(4)).is_some());
    // No field may be missing or of another type.
    for page in [&snapshot, &delta] {
        for field in page.as_object().unwrap().keys() {
            for value in [None, Some(Value::Null), Some(json!(7)), Some(json!("x y"))] {
                if field == "cursor" && value == Some(json!("x y")) {
                    continue;
                }
                refused(&with(page.clone(), field, value));
            }
        }
        assert!(
            SyncPage::parse(
                &with(page.clone(), "restores", Some(json!("0"))),
                Seq::from(4)
            )
            .is_some()
        );
        refused(&with(page.clone(), "restores", Some(json!(0))));
        for (field, value) in [
            ("restores", "-1"),
            ("restores", "01"),
            ("epoch", "-1"),
            ("epoch", ""),
            ("through", "07"),
            ("through", "8"),
            ("more", "false"),
            ("mode", "Snapshot"),
        ] {
            refused(&with(page.clone(), field, Some(json!(value))));
        }
    }
    refused(&with(snapshot.clone(), "cursor", Some(json!(""))));
    // A cursor says that there is more, and nothing else does.
    let whole = with(snapshot.clone(), "through", Some(json!("7")));
    refused(&whole);
    let whole = with(whole, "more", Some(json!(false)));
    refused(&whole);
    refused(&with(delta.clone(), "cursor", Some(json!("a.b"))));
    for page in [with(whole, "cursor", None), delta.clone()] {
        for page in [page.clone(), with(page, "cursor", Some(Value::Null))] {
            assert!(SyncPage::parse(&page, Seq::from(4)).is_some(), "{page}");
        }
    }
    // A page has the content of its own mode only.
    refused(&with(snapshot.clone(), "frames", Some(json!([]))));
    refused(&with(delta.clone(), "objects", Some(json!([]))));
    // Where a delta from 4 may end, and which frames it may have on the way.
    let from_4 = |through, high_water, more: bool, seqs: &[u32]| {
        let all: Vec<_> = seqs.iter().map(|n| (*n, json!([]))).collect();
        let page = frames(through, high_water, more.then_some(1), &all);
        SyncPage::parse(&page, Seq::from(4)).is_some()
    };
    assert!(from_4(4, 4, false, &[]) && from_4(7, 7, false, &[]));
    assert!(from_4(7, 7, false, &[6, 7]) && from_4(7, 7, false, &[5]));
    assert!(from_4(6, 9, true, &[5, 6]) && from_4(6, 9, true, &[]));
    for seqs in [&[8][..], &[4], &[3], &[6, 6], &[7, 6], &[6, 7, 8], &[4, 7]] {
        assert!(!from_4(7, 7, false, seqs), "{seqs:?}");
        assert!(!from_4(7, 9, true, seqs), "{seqs:?}");
    }
    assert!(!from_4(3, 3, false, &[]) && !from_4(7, 9, false, &[7]));
    assert!(!from_4(4, 9, true, &[]) && !from_4(9, 7, true, &[]));
    // At the pinned end there is nothing more.
    assert!(!from_4(7, 7, true, &[6]) && !from_4(7, 7, true, &[]));
    // Neither may one of a row or of a change.
    for field in ["kind", "id", "rev", "data"] {
        for value in [None, Some(Value::Null), Some(json!(7)), Some(json!(""))] {
            let bad = with(object.clone(), field, value);
            let rows = json!([object, bad]);
            refused(&with(snapshot.clone(), "objects", Some(rows)));
            let frames = json!([{"seq": "7", "changes": [{"type": "upsert", "row": bad}]}]);
            refused(&with(delta.clone(), "frames", Some(frames)));
        }
    }
    for field in ["type", "kind", "id", "rev"] {
        let frames = json!([{"seq": "7", "changes": [with(gone.clone(), field, None)]}]);
        refused(&with(delta.clone(), "frames", Some(frames)));
    }
    for frame in [json!({}), json!({"seq": "7"}), json!({"changes": []})] {
        refused(&with(delta.clone(), "frames", Some(json!([frame]))));
    }
}

#[test]
fn unsent_edits_of_an_older_cache_are_shown_and_never_sent() {
    let (origin, fake) = serve();
    let device = Device::new(&origin);
    let old = |name: &str, writes: usize| {
        let db = rusqlite::Connection::open(device.0.join(name)).unwrap();
        db.pragma_update(None, "journal_mode", "WAL").unwrap();
        // The tables of the last version that named its files after profiles.
        db.execute_batch(
            "CREATE TABLE replica(kind TEXT NOT NULL,id TEXT NOT NULL,rev TEXT NOT NULL,json TEXT NOT NULL,PRIMARY KEY(kind,id));
             CREATE TABLE pending(key TEXT PRIMARY KEY NOT NULL,op TEXT NOT NULL,input TEXT NOT NULL,base_rev TEXT NOT NULL,order_no INTEGER UNIQUE NOT NULL);
             CREATE TABLE checkpoint(workspace TEXT PRIMARY KEY NOT NULL,seq TEXT NOT NULL,epoch TEXT NOT NULL);
             CREATE TABLE conflicts(key TEXT PRIMARY KEY NOT NULL,local TEXT NOT NULL,remote TEXT NOT NULL);",
        )
        .unwrap();
        for n in 0..writes {
            let input = edit(&format!("Stranded {n}")).to_string();
            db.execute(
                "INSERT INTO pending VALUES(?1,'issue.update',?2,'4',?3)",
                rusqlite::params![format!("k{n}"), input, n],
            )
            .unwrap();
        }
        db
    };
    const NAME: &str = "http---127-0-0-1-1-work.sqlite3";
    // Still open, as after a crash: the edits are only in the write-ahead log.
    let open = old(NAME, 2);
    drop(old("http---127-0-0-1-2-work.sqlite3", 0));
    // A replica bound to another identity is not a legacy cache.
    drop(old(&device.login().identity().file_name(), 1));
    std::fs::write(device.0.join("broken.sqlite3"), "not a database, just text").unwrap();
    let path = device.0.join(NAME);
    let before = std::fs::read(&path).unwrap();

    let mut s = device.open();
    let notices: Vec<String> = s.legacy.iter().map(Legacy::notice).collect();
    assert_eq!(notices.len(), 2, "{notices:?}");
    assert!(notices[0].starts_with("Legacy cache broken.sqlite3 cannot be read"));
    assert_eq!(
        notices[1],
        format!(
            "2 unsent offline edits found in legacy cache {NAME} — export or inspect before discarding"
        )
    );

    // A full round with the server, and one more after a write of our own.
    let mut rest = VecDeque::new();
    let h = s.live.as_mut().unwrap();
    until(h, &mut rest, |n| titled(n, "Verify webhooks"));
    h.send("issue.update", "4".into(), edit("Mine"));
    until(h, &mut rest, |n| titled(n, "Mine"));
    until(h, &mut rest, |n| queued(n, 0));
    let f = fake.lock().unwrap();
    let sent = f.seen.iter().filter(|s| s.line.ends_with("issue.update"));
    assert_eq!(sent.map(|s| &s.body).collect::<Vec<_>>(), [&edit("Mine")]);
    drop(f);

    // The old file is as it was, and can be read.
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let kept = store::unsent(&path).unwrap();
    let titles: Vec<&Value> = kept.iter().map(|p| &p.input["patch"]["title"]).collect();
    assert_eq!(titles, ["Stranded 0", "Stranded 1"]);
    drop(open);
    assert_eq!(store::unsent(&path).unwrap(), kept);
}

#[test]
fn a_saved_page_stays_while_the_next_pull_fails() {
    let (fake, _device, mut ui) = open_window();
    let page = uuid::Uuid::from_u128(9).to_string();
    fake.lock().unwrap().then_denied = vec![("old-token".into(), SYNC, 503, "unavailable")];
    let input = json!({"id": page, "expected": "0", "slug": "fresh", "title": "Fresh",
        "markdown": "one", "purpose": "knowledge", "scope": "workspace"});
    ui.update(|s, _| {
        s.live
            .as_mut()
            .unwrap()
            .send("page.save", "0".into(), input);
    });
    wait(&mut ui, "sent", |s| s.offline && s.queued == 0);
    // Any other write shows the replica again.
    write_to(&mut ui);
    wait(&mut ui, "a newer look", |s| {
        s.db.issue("Z-42").is_some_and(|i| i.title == "Mine")
    });
    assert_eq!(
        ui.state.db.page("fresh").map(|p| p.md.as_str()),
        Some("one")
    );
}

/// Somebody edits, or takes an edit back, while a pull is on its way that then fails. No pull after it
/// works either, and the window shows what was done all the same.
#[test]
fn what_is_done_during_a_failing_pull_is_on_screen() {
    let titled = |s: &State, t: &str| s.db.issue("Z-42").is_some_and(|i| i.title == t);
    for undone in [false, true] {
        let (fake, device, mut ui) = open_window();
        deny(&fake, SYNC, 503, "unavailable");
        deny(&fake, UPDATE, 429, "rate_limited");
        let mut key = None;
        if undone {
            ui.update(|s, _| {
                let live = s.live.as_mut().unwrap();
                key = Some(live.send("issue.update", "4".into(), edit("Mine")));
            });
            wait(&mut ui, "the edit", |s| titled(s, "Mine"));
        }
        fake.lock().unwrap().hold = Some(SYNC);
        round_now(&mut ui);
        wait(&mut ui, "a pull on its way", |_| {
            !fake.lock().unwrap().hung.is_empty()
        });
        match key {
            Some(key) => ui.update(|s, _| s.live.as_mut().unwrap().undo(vec![key])),
            None => write_to(&mut ui),
        }
        let left = usize::from(!undone);
        wait(&mut ui, "the disk", |_| kept(&device) == (left, 0));
        fake.lock().unwrap().hold = None;
        let now = if undone { "Verify webhooks" } else { "Mine" };
        wait(&mut ui, now, |s| titled(s, now));
    }
}

/// Two windows of one person share the disk, and the server knows nothing of what waits there.
#[test]
fn another_window_shows_an_edit_and_that_it_was_taken_back() {
    let titled = |s: &State, t: &str| s.db.issue("Z-42").is_some_and(|i| i.title == t);
    let (fake, device, mut one) = open_window();
    let mut two = window(&device);
    wait(&mut two, "rows", |s| titled(s, "Verify webhooks"));
    deny(&fake, SYNC, 503, "unavailable");
    deny(&fake, UPDATE, 429, "rate_limited");
    let mut key = String::new();
    one.update(|s, _| {
        let live = s.live.as_mut().unwrap();
        key = live.send("issue.update", "4".into(), edit("Mine"));
    });
    wait(&mut one, "the edit", |s| titled(s, "Mine"));
    wait(&mut two, "the edit in the other window", |s| {
        titled(s, "Mine")
    });
    // Both wait for a pull, so neither is sending the edit.
    fake.lock().unwrap().hold = Some(SYNC);
    round_now(&mut one);
    round_now(&mut two);
    wait(&mut one, "both pulls", |_| {
        fake.lock().unwrap().hung.len() == 2
    });
    one.update(|s, _| s.live.as_mut().unwrap().undo(vec![key]));
    wait(&mut one, "the disk", |_| kept(&device) == (0, 0));
    fake.lock().unwrap().hold = None;
    wait(&mut one, "the old title", |s| titled(s, "Verify webhooks"));
    wait(&mut two, "the old title in the other window", |s| {
        titled(s, "Verify webhooks") && s.queued == 0
    });
}

/// Whichever window pulls first moves the place both pull from. The other one gets nothing new.
#[test]
fn another_window_shows_what_the_first_one_pulled() {
    let (_fake, device, mut ui) = open_window();
    let other = rusqlite::Connection::open(device.0.join("replica.sqlite3")).unwrap();
    other.busy_timeout(Wait::from_secs(5)).unwrap();
    // The round of the first hint is over.
    std::thread::sleep(Wait::from_millis(500));
    let sql = "UPDATE replica SET json=json_set(json,'$.title','Theirs') WHERE id=?1";
    assert_eq!(other.execute(sql, [I1]).unwrap(), 1);
    wait(&mut ui, "what is on the disk", |s| {
        s.db.issue("Z-42").is_some_and(|i| i.title == "Theirs")
    });
}

/// Work of an earlier connection arrives in a file that is in use, and the server no longer knows
/// where that file stands. Both are repaired in one round, and not tried again for ever.
#[test]
fn work_of_an_earlier_connection_survives_an_old_place_in_the_history() {
    let (origin, fake) = serve();
    let device = Device::new(&origin);
    let mut ui = window(&device);
    wait(&mut ui, "rows", |s| s.db.issue("Z-42").is_some());
    drop(ui);
    let mut s = store::Store::open(Some(&device.0.join("replica.sqlite3"))).unwrap();
    s.push(&Pending {
        key: "late".into(),
        op: "issue.update".into(),
        input: edit("Mine"),
        base_rev: "4".into(),
    })
    .unwrap();
    drop(s);
    let disk = rusqlite::Connection::open(device.0.join("replica.sqlite3")).unwrap();
    disk.execute("UPDATE pending SET sent_on='earlier'", [])
        .unwrap();
    deny(&fake, "since=4", 410, "cursor_expired");
    let mut ui = window(&device);
    wait(&mut ui, "the late work", |s| {
        fake.lock().unwrap().title == "Mine" && s.queued == 0 && !s.offline
    });
}

#[test]
fn a_closed_worker_never_reports_a_write_as_saved() {
    let (tx, cmds) = chan::unbounded_channel();
    let (_out, rx) = mpsc::channel();
    let mut handle = Handle {
        origin: String::new(),
        legacy: vec![],
        agents: None,
        tx,
        rx,
        sent: 0,
        frame: Frame::default(),
        hurry: Arc::new(Notify::new()),
        reported_stop: false,
    };
    drop(cmds);
    handle.send("issue.create", "0".into(), json!({}));
    assert!(matches!(&handle.drain()[..],[News::Locked(t)] if t.contains("Restart")));
    assert!(handle.drain().is_empty());
}

/// Asks the window to quit, as the desktop does. How long it took, and whether it may go.
fn quit(ui: &mut Window) -> (Wait, rune::QuitResponse) {
    leave(ui, rune::QuitReason::User)
}
fn leave(ui: &mut Window, why: rune::QuitReason) -> (Wait, rune::QuitResponse) {
    let (start, mut answer) = (Instant::now(), None);
    ui.update(|s, tx| answer = Some(crate::platform::leave::quit(s, why, tx)));
    (start.elapsed(), answer.unwrap())
}

/// Everything besides an edit that changes something: what the button does, and how the disk says that
/// it is done. The first key is of an edit in the queue, the second of one the server refused.
type Change = (&'static str, fn(&mut Handle, [String; 2]), &'static str);
const CHANGES: [Change; 3] = [
    (
        "undo",
        |h, [queued, _]| h.undo(vec![queued]),
        // One that is on its way is undone after its answer.
        "SELECT NOT EXISTS(SELECT 1 FROM pending WHERE key=?1 AND NOT undo_after) AND ?2=?2",
    ),
    (
        "retry",
        |h, [_, refused]| _ = h.retry(refused),
        "SELECT NOT EXISTS(SELECT 1 FROM conflicts WHERE key=?2)
            AND (SELECT count(*) FROM pending WHERE key<>?1)=1",
    ),
    (
        "keep",
        |h, [_, refused]| h.keep(refused, true),
        "SELECT ifnull(json_extract(local,'$.kept'),0) AND ?1=?1 FROM conflicts WHERE key=?2",
    ),
];
fn is_noted(device: &Device, sql: &str, keys: &[String; 2]) -> bool {
    let db = rusqlite::Connection::open(device.0.join("replica.sqlite3")).unwrap();
    db.query_row(sql, [&keys[0], &keys[1]], |r| r.get(0))
        .unwrap()
}
/// A window with one edit in the queue and one the server refused.
fn with_two_edits() -> (Arc<Mutex<Fake>>, Device, Window, [String; 2]) {
    let (fake, device, mut ui) = open_window();
    deny(&fake, UPDATE, 400, "invalid_input");
    let send = |ui: &mut Window| {
        let mut key = String::new();
        ui.update(|s, _| {
            let live = s.live.as_mut().unwrap();
            key = live.send("issue.update", "4".into(), edit("Mine"));
        });
        key
    };
    let refused = send(&mut ui);
    wait(&mut ui, "the refusal", |_| kept(&device) == (0, 1));
    {
        let mut f = fake.lock().unwrap();
        f.denied.clear();
        f.down = true;
    }
    let queued = send(&mut ui);
    wait(&mut ui, "the queue", |s| {
        kept(&device) == (1, 1) && s.offline
    });
    (fake, device, ui, [queued, refused])
}

/// Before the window goes, whatever somebody did is on the disk, and not only in the memory of this
/// process: behind a question a closed window has asked, and while the edit it is about is on its way.
#[test]
fn a_window_that_goes_leaves_every_change_on_the_disk() {
    use rune::QuitReason::{Update, User};
    let waits = |f: &Mutex<Fake>| !f.lock().unwrap().hung.is_empty();
    for (name, act, noted) in CHANGES {
        for closed in [true, false] {
            // Quit, a restart for an update, and somebody else in the profile file.
            for (way, switched) in [(User, false), (Update, false), (User, true)] {
                let what = format!("{name}, closed: {closed}, {way:?}, switched: {switched}");
                let (fake, device, mut ui, keys) = with_two_edits();
                if closed {
                    sign_out_at_the_server(&fake, &mut ui);
                    wait(&mut ui, "the lock", |s| s.locked.is_some());
                }
                fake.lock().unwrap().hang = Some(if closed { "whoami" } else { UPDATE });
                round_now(&mut ui);
                wait(&mut ui, "a request without an answer", |_| waits(&fake));
                assert!(!is_noted(&device, noted, &keys), "{what}: too early");
                if switched {
                    let origin = device.login().origin;
                    device.sign_in_as(&origin, "foreign-token", [1, 9, 3]);
                }
                // Pressed, and gone in the same moment.
                let (start, mut answer) = (Instant::now(), None);
                ui.update(|s, tx| {
                    act(s.live.as_mut().unwrap(), keys.clone());
                    answer = Some(crate::platform::leave::quit(s, way, tx));
                });
                assert_eq!(answer, Some(rune::QuitResponse::Quit), "{what}");
                assert!(start.elapsed() < Wait::from_secs(2), "{what}");
                assert!(is_noted(&device, noted, &keys), "{what}");
                if switched && !closed {
                    wait(&mut ui, "the lock", |s| s.locked.is_some());
                }
                let theirs = asked(&fake, "foreign-token");
                assert!(!theirs.iter().any(|l| l.contains("POST")), "{what}");
            }
        }
    }
}

/// The disk takes no undo. Whoever leaves right after it hears that, once.
#[test]
fn a_change_the_disk_refuses_is_told_before_the_window_goes() {
    for (name, act, noted) in CHANGES {
        let (_fake, device, mut ui, keys) = with_two_edits();
        let disk = rusqlite::Connection::open(device.0.join("replica.sqlite3")).unwrap();
        disk.execute_batch(
            "CREATE TRIGGER a BEFORE DELETE ON pending BEGIN SELECT RAISE(ABORT,'full'); END;
             CREATE TRIGGER b BEFORE INSERT ON pending BEGIN SELECT RAISE(ABORT,'full'); END;
             CREATE TRIGGER c BEFORE UPDATE ON conflicts BEGIN SELECT RAISE(ABORT,'full'); END;
             CREATE TRIGGER d BEFORE UPDATE ON pending BEGIN SELECT RAISE(ABORT,'full'); END;",
        )
        .unwrap();
        ui.update(|s, _| act(s.live.as_mut().unwrap(), keys.clone()));
        assert_eq!(quit(&mut ui).1, rune::QuitResponse::Defer, "{name}");
        assert!(toasted(&ui.state, "disk space"), "{:?}", ui.state.toast);
        // Nothing of it is left to save later.
        assert!(!toasted(&ui.state, "until it is saved"), "{name}");
        assert!(!is_noted(&device, noted, &keys), "{name}");
        assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit, "{name}");
    }
}

/// The same person signs in again, or somebody else does. The workspace on screen goes only with every
/// typed word on the disk, and the next one brings them back.
#[test]
fn a_new_sign_in_clears_nothing_the_disk_refuses() {
    let (_fake, device, mut ui) = open_window();
    type_everywhere(&mut ui);
    let disk = full_disk(&device);
    ui.update(|s, _| s.signed_in(|| panic!("opened"), &[], None));
    assert_eq!(ui.state.comment.text, "TypedComment");
    assert_eq!(ui.state.draft.title.text, "TypedIssue");
    disk.execute_batch("DROP TRIGGER full; DROP TRIGGER full_drafts")
        .unwrap();
    ui.update(|s, _| s.signed_in(|| device.start(), &[], None));
    assert_eq!(ui.state.comment.text, "", "still the old workspace");
    assert_everywhere(&mut ui);
}

/// The store says what it had right after the first rows. Somebody types in between and signs in again.
#[test]
fn a_new_sign_in_right_after_the_first_rows_keeps_every_typed_word() {
    let (origin, _fake) = serve();
    let device = Device::new(&origin);
    let mut live = device.start().unwrap();
    let (tx, rx) = mpsc::channel();
    let news = std::mem::replace(&mut live.rx, rx);
    let late = loop {
        let n = news.recv_timeout(Wait::from_secs(10)).unwrap();
        if matches!(n.1, News::Drafts(_)) {
            break n;
        }
        tx.send(n).unwrap();
    };
    let mut ui = window_of(live);
    wait(&mut ui, "rows", |s| s.db.issue("Z-42").is_some());
    ui.update(|s, tx| s.run(Act::Open("Z-42".into()), tx));
    type_everywhere(&mut ui);
    tx.send(late).unwrap();
    ui.update(|s, _| s.signed_in(|| device.start(), &[], None));
    assert_everywhere(&mut ui);
}

/// The server takes requests and never answers. The window does not wait for it, and takes along
/// neither the edit that is on its way nor the one still in an open field.
#[test]
fn a_window_that_goes_leaves_its_edits_on_the_disk() {
    let (fake, device, mut ui) = open_window();
    fake.lock().unwrap().hang = Some("");
    write_to(&mut ui);
    // The worker is inside a request now.
    std::thread::sleep(Wait::from_millis(300));
    ui.update(|s, _| s.desc_edit = rune::TextEdit::new("Typed and never left"));
    let (took, answer) = quit(&mut ui);
    assert_eq!(answer, rune::QuitResponse::Quit);
    assert!(took < Wait::from_secs(2), "{took:?}");
    // Read by somebody else, while this process still lives.
    assert_eq!(kept(&device), (2, 0));
    assert!(
        !store::unsent(&device.0.join("replica.sqlite3"))
            .unwrap()
            .is_empty()
    );
}

/// The same while a closed window asks who is signed in.
#[test]
fn a_request_without_an_answer_holds_up_no_typed_word() {
    let waits = |f: &Mutex<Fake>| !f.lock().unwrap().hung.is_empty();
    let (fake, device, mut ui) = open_window();
    sign_out_at_the_server(&fake, &mut ui);
    wait(&mut ui, "the lock", |s| s.locked.is_some());
    fake.lock().unwrap().hang = Some("");
    round_now(&mut ui);
    wait(&mut ui, "a question about the login", |_| waits(&fake));
    // Handed over just before the screen was cleared.
    write_to(&mut ui);
    write_to(&mut ui);
    let (took, answer) = quit(&mut ui);
    assert_eq!(answer, rune::QuitResponse::Quit);
    assert!(took < Wait::from_secs(2), "{took:?}");
    assert_eq!(kept(&device).0, 2);
}

/// A disk that takes nothing: the window stays and says why, the edit stays on screen, and it is
/// saved as soon as there is room.
#[test]
fn an_edit_the_disk_refuses_keeps_the_window_open() {
    let (fake, device, mut ui) = open_window();
    fake.lock().unwrap().down = true;
    let disk = rusqlite::Connection::open(device.0.join("replica.sqlite3")).unwrap();
    disk.execute_batch(
        "CREATE TRIGGER full BEFORE INSERT ON pending BEGIN SELECT RAISE(ABORT,'full'); END;",
    )
    .unwrap();
    ui.update(|s, _| s.title_edit = rune::TextEdit::new("Mine"));
    // Asking again changes nothing about the disk.
    for _ in 0..3 {
        assert_eq!(quit(&mut ui).1, rune::QuitResponse::Defer);
        assert!(toasted(&ui.state, "disk space"), "{:?}", ui.state.toast);
    }
    round_now(&mut ui);
    let mine = |s: &State| s.db.issue("Z-42").is_some_and(|i| i.title == "Mine");
    wait(&mut ui, "the edit on screen", mine);
    assert_eq!(kept(&device).0, 0);
    disk.execute_batch("DROP TRIGGER full").unwrap();
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit);
    assert_eq!(kept(&device).0, 1);
}

/// Something typed into a dialog that the disk refused is back in the dialog, not lost with it.
#[test]
fn a_new_issue_the_disk_refuses_comes_back() {
    let (_fake, device, mut ui) = open_window();
    let disk = full_disk(&device);
    ui.update(|s, tx| {
        s.run(Act::New("Mine".into()), tx);
        s.run(Act::Create, tx);
    });
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Defer);
    wait(&mut ui, "the draft", |s| {
        s.draft.title.text == "Mine" && s.holding()
    });
    disk.execute_batch("DROP TRIGGER full_drafts").unwrap();
    // There is room for the text now, though not for the issue.
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit);
}

/// Takes neither an edit nor what somebody is still typing.
fn full_disk(device: &Device) -> rusqlite::Connection {
    let disk = rusqlite::Connection::open(device.0.join("replica.sqlite3")).unwrap();
    disk.execute_batch(
        "CREATE TRIGGER full BEFORE INSERT ON pending BEGIN SELECT RAISE(ABORT,'full'); END;
         CREATE TRIGGER full_drafts BEFORE INSERT ON conflicts
            BEGIN SELECT RAISE(ABORT,'full'); END;",
    )
    .unwrap();
    disk
}
/// The next start of the app on this device.
fn reopened(device: &Device, old: Window) -> Window {
    drop(old);
    let mut ui = window(device);
    wait(&mut ui, "rows", |s| s.db.issue("Z-42").is_some());
    ui
}
fn on_screen(ui: &mut Window, text: &str) -> bool {
    ui.frame(0.0);
    let all = ui.elements();
    all.iter().any(|e| {
        let texts = [&e.text, &e.label];
        texts.into_iter().flatten().any(|t| t.contains(text))
    })
}

/// A comment the disk refused keeps the window open wherever the person goes, until it is saved.
#[test]
fn a_comment_the_disk_refuses_stays_unsent_until_it_is_saved() {
    let (fake, device, mut ui) = open_window();
    fake.lock().unwrap().down = true;
    let disk = full_disk(&device);
    ui.update(|s, tx| {
        s.comment = rune::TextEdit::new("Half a thought");
        s.run(Act::Comment, tx);
    });
    let other = ui.state.db.issues.iter().find(|i| i.id != "Z-42");
    let other = other.unwrap().id.clone();
    let places = [Act::Open("Z-42".into()), Act::Open(other), Act::Palette];
    for place in places {
        ui.update(|s, tx| s.run(place, tx));
        for _ in 0..3 {
            assert_eq!(quit(&mut ui).1, rune::QuitResponse::Defer);
            assert!(toasted(&ui.state, "disk space"), "{:?}", ui.state.toast);
        }
    }
    assert_eq!(kept(&device), (0, 0));
    disk.execute_batch("DROP TRIGGER full; DROP TRIGGER full_drafts")
        .unwrap();
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit);

    // The next start has it where it was written, and sending it takes it from the disk.
    let mut ui = reopened(&device, ui);
    ui.update(|s, tx| s.run(Act::Open("Z-42".into()), tx));
    wait(&mut ui, "the text", |s| s.comment.text == "Half a thought");
    ui.update(|s, tx| s.run(Act::Comment, tx));
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit);
    assert_eq!(kept(&device), (1, 0));
    let mut ui = reopened(&device, ui);
    ui.update(|s, tx| s.run(Act::Open("Z-42".into()), tx));
    assert_eq!(ui.state.comment.text, "");
}

/// Emptying the field is how somebody throws a refused comment away.
#[test]
fn an_emptied_comment_is_no_longer_unsent() {
    let (_fake, device, mut ui) = open_window();
    let _disk = full_disk(&device);
    ui.update(|s, tx| {
        s.comment = rune::TextEdit::new("Half a thought");
        s.run(Act::Comment, tx);
    });
    wait(&mut ui, "the text", |s| s.comment.text == "Half a thought");
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Defer);
    ui.update(|s, _| s.comment.clear());
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit);
    assert_eq!(kept(&device), (0, 0));
}

/// Saving what is typed is between the window and its disk. The server is not asked for it.
#[test]
fn saving_typed_text_starts_no_round() {
    let (fake, device, mut ui) = open_window();
    wait(&mut ui, "a list", |s| s.current);
    // The hint every stream begins with brings one more round.
    let count = || fake.lock().unwrap().seen.len();
    let mut last = count();
    loop {
        std::thread::sleep(Wait::from_secs(1));
        if last == std::mem::replace(&mut last, count()) {
            break;
        }
    }
    for n in 0..20 {
        ui.update(|s, _| s.comment = rune::TextEdit::new(format!("Half a thought {n}")));
        assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit);
    }
    std::thread::sleep(Wait::from_millis(500));
    assert_eq!((count(), kept(&device)), (last, (0, 1)));
}

/// Evidence that was refused while another dialog is open waits behind it, also over a restart.
#[test]
fn evidence_the_disk_refuses_waits_for_the_open_dialog() {
    let (_fake, device, mut ui) = open_window();
    let disk = full_disk(&device);
    ui.update(|s, tx| {
        s.run(Act::New("Something else".into()), tx);
        let mut change = edit("Mine");
        change["evidence"] = json!({"note": "Because of this", "source_ref": "Z-1"});
        let live = s.live.as_mut().unwrap();
        live.send("issue.update", "4".into(), change);
    });
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Defer);
    assert_eq!(ui.state.draft.title.text, "Something else");
    disk.execute_batch("DROP TRIGGER full; DROP TRIGGER full_drafts")
        .unwrap();
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit);
    let mut ui = reopened(&device, ui);
    wait(&mut ui, "the issue", |s| {
        s.holding() && s.draft.title.text == "Something else"
    });
    ui.update(|s, tx| s.run(Act::DropDraft, tx));
    wait(&mut ui, "the evidence", |s| {
        s.evidence.text == "Because of this" && s.source_ref.text == "Z-1"
    });
    ui.update(|s, tx| s.run(Act::SubmitEvidence, tx));
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit);
    assert_eq!(kept(&device).1, 0, "sent, and still offered again");
}

/// Types into every place that keeps text in the window alone, and into the inspector.
fn type_everywhere(ui: &mut Window) {
    ui.update(|s, tx| {
        s.comment = rune::TextEdit::new("TypedComment");
        s.title_edit = rune::TextEdit::new("TypedTitle");
        s.reply
            .insert("Z-42".into(), rune::TextEdit::new("TypedAnswer"));
        s.run(Act::New("TypedIssue".into()), tx);
        s.draft.desc = rune::TextEdit::new("TypedBody");
    });
}
fn sign_out_at_the_server(fake: &Mutex<Fake>, ui: &mut Window) {
    deny(fake, "", 401, "unauthenticated");
    round_now(ui);
}

fn assert_everywhere(ui: &mut Window) {
    wait(ui, "the dialog", |s| {
        s.holding() && s.draft.title.text == "TypedIssue" && s.draft.desc.text == "TypedBody"
    });
    ui.update(|s, tx| {
        s.run(Act::CloseOverlay, tx);
        s.run(Act::Open("Z-42".into()), tx);
    });
    assert_eq!(ui.state.comment.text, "TypedComment");
    assert_eq!(ui.state.reply["Z-42"].text, "TypedAnswer");
}

/// The login ends in the middle of a sentence and comes back in the same window.
#[test]
fn a_lock_gives_every_typed_word_back() {
    let (fake, _device, mut ui) = open_window();
    type_everywhere(&mut ui);
    sign_out_at_the_server(&fake, &mut ui);
    wait(&mut ui, "the lock", |s| s.locked.is_some());
    assert!(!on_screen(&mut ui, "Typed"));
    fake.lock().unwrap().denied.clear();
    round_now(&mut ui);
    assert_everywhere(&mut ui);
    wait(&mut ui, "the title", |_| {
        let f = fake.lock().unwrap();
        let mut sent = f.seen.iter().filter(|s| s.line.contains(UPDATE));
        sent.any(|s| s.body.to_string().contains("TypedTitle"))
    });
}

/// Nothing of it stays on screen, nobody else sees it, and a restart has all of it.
#[test]
fn a_lock_keeps_every_typed_word_for_its_person() {
    let (fake, device, mut ui) = open_window();
    let origin = device.login().origin;
    type_everywhere(&mut ui);
    sign_out_at_the_server(&fake, &mut ui);
    wait(&mut ui, "the lock", |s| s.locked.is_some());
    // The round we asked for may find the window locked already.
    let why = ui.state.locked.clone().unwrap();
    assert!(why.ends_with(SIGNED_OUT), "{why}");
    assert_closed(&mut ui, &why);
    assert!(!on_screen(&mut ui, "Typed"));
    assert_eq!(kept(&device).1, 1);
    drop(ui);

    // Somebody else on the same device.
    let who = ("other-token".to_string(), [1, 9, 9]);
    fake.lock().unwrap().who.extend([who]);
    device.sign_in_as(&origin, "other-token", [1, 9, 9]);
    // The file of the first person does not open for them. The app gives everybody their own.
    let refused = device.start().err().unwrap();
    assert!(refused.contains("belongs to another login"), "{refused}");
    let theirs = Some(device.0.join("theirs.sqlite3"));
    let mut other = window_of(start(device.login(), theirs, || {}).unwrap());
    wait(&mut other, "their rows", |s| s.db.issue("Z-42").is_some());
    other.update(|s, tx| s.run(Act::Open("Z-42".into()), tx));
    wait(&mut other, "their list", |s| s.current);
    assert!(!on_screen(&mut other, "Typed") && !other.state.holding());
    assert_eq!(other.state.comment.text, "");
    drop(other);

    fake.lock().unwrap().denied.clear();
    device.sign_in(&origin, "old-token");
    assert_everywhere(&mut window(&device));
}

/// No room for the text: the login ended, and the screen still keeps it until there is.
#[test]
fn a_lock_clears_nothing_the_disk_refuses() {
    let (fake, device, mut ui) = open_window();
    let disk = full_disk(&device);
    type_everywhere(&mut ui);
    sign_out_at_the_server(&fake, &mut ui);
    let start = Instant::now();
    let later = |ui: &mut Window, f: &dyn Fn(&State) -> bool| {
        let end = Instant::now() + Wait::from_secs(15);
        while !f(&ui.state) {
            assert!(Instant::now() < end, "never");
            ui.update(|s, tx| {
                s.poll(start.elapsed().as_secs_f64(), tx);
            });
            std::thread::sleep(Wait::from_millis(5));
        }
    };
    later(&mut ui, &|s| toasted(s, "disk space"));
    // Longer than it takes to try again.
    let more = start.elapsed() + Wait::from_secs(3);
    later(&mut ui, &|s| {
        assert!(s.locked.is_none());
        assert_eq!(s.draft.title.text, "TypedIssue");
        assert_eq!(s.comment.text, "TypedComment");
        start.elapsed() > more
    });
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Defer);
    disk.execute_batch("DROP TRIGGER full; DROP TRIGGER full_drafts")
        .unwrap();
    later(&mut ui, &|s| s.locked.is_some());
    assert!(!on_screen(&mut ui, "Typed"));
    assert_eq!(kept(&device), (1, 1));
}

/// What a link names may be new. While the server is away nothing says it is missing.
#[test]
fn a_link_opened_offline_waits_for_the_next_list() {
    let (fake, _device, mut ui) = open_window();
    wait(&mut ui, "a list", |s| s.current);
    fake.lock().unwrap().gone = true;
    round_now(&mut ui);
    wait(&mut ui, "no connection", |s| s.offline);
    ui.update(|s, tx| crate::platform::links::opened(s, "zack://issue/Z-999", tx));
    assert!(
        toasted(&ui.state, "once Zack is connected"),
        "{:?}",
        ui.state.toast
    );
    assert!(ui.state.shell.link.is_some());
    fake.lock().unwrap().gone = false;
    round_now(&mut ui);
    wait(&mut ui, "a fresh list", |s| s.current);
    ui.update(|s, tx| {
        crate::platform::links::poll(s, tx);
    });
    assert!(
        toasted(&ui.state, "not in your workspace"),
        "{:?}",
        ui.state.toast
    );
    assert!(ui.state.shell.link.is_none());
}

#[test]
fn an_edit_uses_the_counter_shown_to_its_window() {
    let (tx, mut cmds) = chan::unbounded_channel();
    let (out, rx) = mpsc::channel();
    let mut handle = Handle {
        origin: String::new(),
        agents: None,
        legacy: vec![],
        tx,
        rx,
        sent: 0,
        frame: Frame::default(),
        hurry: Arc::new(Notify::new()),
        reported_stop: false,
    };
    let frame = || News::Db(Box::new(project(Vec::<Row>::new(), today(), None)));
    out.send((
        0,
        frame(),
        Frame {
            restores: Some("7".into()),
            ..Frame::default()
        },
    ))
    .unwrap();
    assert_eq!(handle.drain().len(), 1);
    // The newer replica was published, but skipped because the UI had already edited.
    out.send((
        0,
        frame(),
        Frame {
            restores: Some("8".into()),
            ..Frame::default()
        },
    ))
    .unwrap();
    handle.send("issue.update", "4".into(), edit("One"));
    assert!(handle.drain().is_empty());
    handle.send("issue.update", "4".into(), edit("Two"));
    for _ in 0..2 {
        assert!(
            matches!(cmds.try_recv(), Ok(Cmd::Write(_, _, seen)) if seen.restores.as_deref() == Some("7"))
        );
    }
}

// ── Contacts ───────────────────────────────────────────────────────────────

use crate::state::contacts::ContactAct;
use rune::TextEdit;

const C1: &str = "00000000-0000-4000-8000-00000000000b";
fn lena(rev: &str, company: &str) -> Row {
    row(
        "contact",
        C1,
        rev,
        json!({"project": P1, "name": "Lena Vogt", "company": company, "stage": "lead",
            "owner": U1, "scope": "workspace", "creator": U1, "archived": false}),
    )
}
/// The body of every write to `op`, as the server's own types read it.
fn sent<T: serde::de::DeserializeOwned>(f: &Mutex<Fake>, op: &str) -> Vec<T> {
    let line = format!("POST /api/v1/op/{op}");
    let f = f.lock().unwrap();
    let hits = f.seen.iter().filter(|s| s.line == line);
    hits.map(|s| {
        serde_json::from_value(s.body.clone()).unwrap_or_else(|e| panic!("{op}: {e}: {}", s.body))
    })
    .collect()
}
fn act(ui: &mut Window, a: ContactAct) {
    ui.update(|s, tx| s.run(Act::Contact(a), tx));
}
fn with_lena() -> (Arc<Mutex<Fake>>, Device, Window) {
    let (origin, fake) = serve();
    fake.lock().unwrap().more = vec![lena("3", "Vogt Flowers")];
    let device = Device::new(&origin);
    let mut ui = window(&device);
    wait(&mut ui, "the contact", |s| s.db.contact(C1).is_some());
    ui.update(|s, tx| s.run(Act::OpenProject("checkout".into()), tx));
    (fake, device, ui)
}

#[test]
fn a_contact_typed_offline_reaches_the_server_whole_and_in_order() {
    let (fake, _device, mut ui) = with_lena();
    fake.lock().unwrap().down = true;
    ui.update(|s, tx| {
        s.contacts.add = TextEdit::new("Anna Berg, anna@example.com, Example GmbH, met at a fair");
        s.run(Act::Contact(ContactAct::Add), tx);
    });
    let id = ui.state.contacts.cur.clone();
    act(&mut ui, ContactAct::Open(id.clone()));
    ui.update(|s, tx| {
        s.contacts.step = TextEdit::new("Send the offer tomorrow");
        s.run(Act::Contact(ContactAct::SaveStep), tx);
    });
    // The view comes from the queue now, not from what was typed.
    wait(&mut ui, "all four queued", |s| s.queued == 4);
    wait(&mut ui, "the queue shown", |s| {
        s.db.contact(&id).is_some_and(|c| {
            let me = c
                .notes
                .first()
                .is_some_and(|n| n.who == s.db.me && n.text == "met at a fair");
            me && c.company == "Example GmbH"
                && s.db
                    .next_step(c)
                    .is_some_and(|i| i.title == "Anna Berg: Send the offer" && i.due.is_some())
        })
    });

    fake.lock().unwrap().down = false;
    round_now(&mut ui);
    wait(&mut ui, "an empty queue", |s| s.queued == 0);
    let saved: Vec<zack_proto::dto::ContactSaveInput> = sent(&fake, "contact.save");
    let notes: Vec<zack_proto::dto::NoteSaveInput> = sent(&fake, "note.save");
    let issues: Vec<zack_proto::dto::IssueCreateInput> = sent(&fake, "issue.create");
    let (first, last) = (&saved[0], saved.last().unwrap());
    assert_eq!(first.name.as_deref(), Some("Anna Berg"));
    assert_eq!(first.email, Some(Some("anna@example.com".into())));
    assert!(last.next.flatten().is_some(), "the step is linked");
    assert_eq!((&last.name, &last.email), (&None, &None), "and no more");
    assert_ne!(
        last.expected.to_string(),
        "0",
        "it follows its own first save"
    );
    assert_eq!(notes[0].contact, Some(last.id));
    assert!(!issues.is_empty());
}

#[test]
fn an_emptied_field_is_cleared_and_no_other_is_sent() {
    let (fake, _device, mut ui) = with_lena();
    act(&mut ui, ContactAct::Open(C1.into()));
    ui.update(|s, _| {
        s.contacts.company.clear();
        s.commit_inspector();
    });
    wait(&mut ui, "sent", |s| {
        s.queued == 0 && posts(&fake).len() == 1
    });
    let all: Vec<Value> = sent(&fake, "contact.save");
    assert_eq!(all[0], json!({"id": C1, "expected": "3", "company": null}));
}

#[test]
fn a_second_try_keeps_what_a_colleague_changed_in_the_contact() {
    let (fake, _device, mut ui) = with_lena();
    act(&mut ui, ContactAct::Open(C1.into()));
    {
        let mut f = fake.lock().unwrap();
        (f.refuse, f.rev) = (true, 9);
        f.more = vec![lena("9", "Vogt & Sons")];
    }
    act(&mut ui, ContactAct::ToStage(C1.into(), Stage::Offer));
    wait(&mut ui, "sent again", |s| {
        s.queued == 0 && posts(&fake).len() == 2
    });
    assert!(!matches!(
        ui.state.ov,
        Some(crate::state::Overlay::Conflict(_))
    ));
    let saved: Vec<zack_proto::dto::ContactSaveInput> = sent(&fake, "contact.save");
    let last = saved.last().unwrap();
    assert_eq!(last.company, None, "theirs stays theirs");
    assert_eq!(last.expected.to_string(), "9");
    assert_eq!(serde_json::to_value(last.stage).unwrap(), "offer");
}

#[test]
fn undo_takes_back_the_whole_step_wherever_it_is() {
    let (fake, _device, mut ui) = with_lena();
    act(&mut ui, ContactAct::Open(C1.into()));
    let step = |ui: &mut Window| {
        ui.update(|s, tx| {
            s.contacts.step = TextEdit::new("Call back");
            s.run(Act::Contact(ContactAct::SaveStep), tx);
        });
    };
    // Still waiting here: the second write never leaves. The first may have got through before the
    // line went dead, so it is sent once more under its key and then taken back.
    fake.lock().unwrap().down = true;
    step(&mut ui);
    wait(&mut ui, "both queued", |s| s.queued == 2);
    ui.update(|s, tx| s.run(Act::Undo { sure: true }, tx));
    wait(&mut ui, "the second dropped", |s| s.queued < 2);
    {
        let mut f = fake.lock().unwrap();
        f.down = false;
        f.seen.clear();
    }
    wait(&mut ui, "nothing left", |s| s.queued == 0);
    assert!(sent::<Value>(&fake, "contact.save").is_empty());
    let made = sent::<Value>(&fake, "issue.create").len();
    assert_eq!(sent::<Value>(&fake, "event.undo").len(), made);
    fake.lock().unwrap().seen.clear();

    // On the server already: both events are undone there, the newest first.
    step(&mut ui);
    wait(&mut ui, "both sent", |s| {
        s.queued == 0 && posts(&fake).len() == 2
    });
    ui.update(|s, tx| s.run(Act::Undo { sure: true }, tx));
    wait(&mut ui, "both undone", |s| {
        s.queued == 0 && posts(&fake).len() == 4
    });
    let undone: Vec<Value> = sent(&fake, "event.undo");
    assert_eq!(
        (&undone[0]["event_id"], &undone[1]["event_id"]),
        (&json!(C1), &json!(I9))
    );
}

#[test]
fn a_new_contact_belongs_to_whoever_is_signed_in() {
    let (origin, fake) = serve();
    let mara = uuid::Uuid::from_u128(12);
    {
        let mut f = fake.lock().unwrap();
        f.who.insert("maras-token".into(), [1, 12, 3]);
        let data = json!({"kind": "human", "name": "Mara", "handle": "mara"});
        f.more = vec![row("actor", &mara.to_string(), "1", data)];
    }
    let device = Device::new(&origin);
    device.sign_in_as(&origin, "maras-token", [1, 12, 3]);
    let mut ui = window(&device);
    wait(&mut ui, "the project", |s| {
        s.db.project("checkout").is_some()
    });
    assert_eq!(ui.state.db.me, "mara");
    ui.update(|s, tx| {
        s.run(Act::OpenProject("checkout".into()), tx);
        s.contacts.add = TextEdit::new("Anna");
        s.run(Act::Contact(ContactAct::Add), tx);
    });
    wait(&mut ui, "sent", |s| {
        s.queued == 0 && posts(&fake).len() == 1
    });
    let saved: Vec<zack_proto::dto::ContactSaveInput> = sent(&fake, "contact.save");
    let owner = saved[0].owner.flatten().unwrap();
    assert_eq!(owner.to_string(), mara.to_string());
}

#[test]
fn a_note_edited_before_it_was_sent_arrives_once_and_whole() {
    let (fake, _device, mut ui) = with_lena();
    act(&mut ui, ContactAct::Open(C1.into()));
    fake.lock().unwrap().down = true;
    ui.update(|s, tx| {
        s.contacts.note = TextEdit::new("Wants a call");
        s.run(Act::Contact(ContactAct::SaveNote), tx);
    });
    wait(&mut ui, "queued", |s| s.queued == 1);
    let id = ui.state.db.contact(C1).unwrap().notes[0].id.clone();
    ui.update(|s, tx| {
        s.run(Act::Contact(ContactAct::FixNote(id.clone())), tx);
        s.contacts.words = TextEdit::new("Wants a call in May");
        s.commit_inspector();
    });
    wait(&mut ui, "both queued", |s| s.queued == 2);
    wait(&mut ui, "the new words", |s| {
        let notes = &s.db.contact(C1).unwrap().notes;
        notes.len() == 1 && notes[0].text == "Wants a call in May" && notes[0].who == s.db.me
    });

    {
        // Only what arrives from here on counts, not the tries it refused.
        let mut f = fake.lock().unwrap();
        f.down = false;
        f.seen.clear();
    }
    round_now(&mut ui);
    wait(&mut ui, "an empty queue", |s| s.queued == 0);
    let notes: Vec<zack_proto::dto::NoteSaveInput> = sent(&fake, "note.save");
    let last = notes.last().unwrap();
    assert_eq!(
        (last.id.to_string(), last.text.as_deref().unwrap()),
        (id.clone(), "Wants a call in May")
    );
    assert_eq!(notes[0].contact.unwrap().to_string(), C1);
    assert_eq!((last.contact, last.at), (None, None), "only the words");
    assert_eq!(last.expected.to_string(), "1");
    assert_eq!(notes.len(), 2);
    let fake = fake.lock().unwrap();
    assert_eq!(fake.written[&id]["rev"], "2");
    assert_eq!(fake.written[&id]["contact"], C1);
    assert_eq!(fake.written[&id]["text"], "Wants a call in May");
}

#[test]
fn a_merge_or_a_revision_gap_cannot_advance_an_unseen_edit() {
    for (op, field) in [
        ("page.save", "markdown"),
        ("project.save", "goal"),
        ("contact.save", "company"),
    ] {
        let p = Pending {
            key: "test".into(),
            op: op.into(),
            input: json!({"id":I1, "expected":"4", field:"My text"}),
            base_rev: "4".into(),
        };
        let row = json!({"id":I1, "rev":"5", field:"My text"});
        let reply = |row: Value| {
            if op == "page.save" {
                json!({"data":{"type":"page","value":row}})
            } else {
                json!({"data":row})
            }
        };
        assert_eq!(
            own_revision(&p, &reply(row.clone())).as_deref(),
            Some("5"),
            "{op}"
        );
        for (name, value) in [
            ("rev", json!("6")),
            ("merged", json!(true)),
            (field, json!("Theirs + mine")),
        ] {
            let mut merged = row.clone();
            merged[name] = value;
            assert_eq!(own_revision(&p, &reply(merged)), None, "{op}");
        }
    }
}

#[test]
fn transport_fixtures_use_the_operation_contract_and_object_revisions() {
    let mut fake = Fake {
        rev: 99,
        ..Fake::default()
    };
    let actor = U1.parse().unwrap();
    let note = Id::new_v4().to_string();
    for (op, input, next) in [
        (
            "issue.create",
            json!({"id":I9,"fields":{"title":"First"},"mode":"commit"}),
            Some("1"),
        ),
        (
            "issue.update",
            json!({"id":I1,"expected":"4","patch":{"labels":[P1,A1,P1],"title":" Unchanged spaces "}}),
            Some("5"),
        ),
        (
            "issue.transition",
            json!({"id":I1,"expected":"5","status":"todo"}),
            Some("6"),
        ),
        (
            "issue.comment",
            json!({"id":R1,"issue":I1,"body":"Comment"}),
            Some("1"),
        ),
        (
            "issue.relate",
            json!({"id":I1,"expected":"6","to":I2,"relation":"blocks","remove":false}),
            None,
        ),
        (
            "page.save",
            json!({"id":G1,"expected":"1","title":"Notes","slug":"notes","markdown":"Text","purpose":"knowledge","scope":"workspace"}),
            Some("2"),
        ),
        (
            "project.save",
            json!({"id":P1,"expected":"1","name":"Shop","slug":"shop","health":"unknown","tier":"firma","archived":false}),
            Some("2"),
        ),
        (
            "contact.save",
            json!({"id":C1,"expected":"0","name":" Alex ","company":"  ","project":P1}),
            Some("1"),
        ),
        (
            "note.save",
            json!({"id":note,"expected":"0","contact":C1,"text":"Text","at":"2026-12-27T09:00:00+00:00","attendees":[" Alex "]}),
            Some("1"),
        ),
    ] {
        zack_proto::operation(op)
            .unwrap()
            .parse(&serde_json::to_vec(&input).unwrap(), false)
            .unwrap();
        let reply = fake.receipt(op, &input, actor);
        let write = Pending {
            op: op.into(),
            key: "test".into(),
            base_rev: input["expected"].as_str().unwrap_or("0").into(),
            input,
        };
        assert_eq!(own_revision(&write, &reply).as_deref(), next, "{op}");
    }
    assert_eq!(fake.written[I1]["labels"], json!([A1, P1]));
    assert_eq!(fake.written[I1]["title"], " Unchanged spaces ");
    assert_eq!(fake.written[C1]["name"], "Alex");
    assert!(fake.written[C1].get("company").is_none());
    assert_eq!(fake.written[&note]["at"], AT);
    assert_eq!(fake.written[&note]["attendees"], json!(["Alex"]));
}

/// A step, a note and a new line about contacts are typed text like any other.
#[test]
fn what_was_typed_about_a_contact_comes_back() {
    let (_fake, device, mut ui) = with_lena();
    act(&mut ui, ContactAct::Open(C1.into()));
    ui.update(|s, _| {
        s.contacts.add = TextEdit::new("Anna, half a line");
        s.contacts.step = TextEdit::new("Call about the offer");
        s.contacts.note = TextEdit::new("Wants flowers");
        s.contacts.with = TextEdit::new("Lena");
        (s.contacts.meeting, s.contacts.day) = (true, 2);
        s.contacts.phone = TextEdit::new("+49 30 1234567");
    });
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit);
    drop(ui);
    let mut ui = window(&device);
    wait(&mut ui, "the line", |s| {
        s.contacts.add.text == "Anna, half a line" && s.db.contact(C1).is_some()
    });
    act(&mut ui, ContactAct::Open(C1.into()));
    let c = &ui.state.contacts;
    assert_eq!(
        (&*c.step.text, &*c.note.text, &*c.with.text),
        ("Call about the offer", "Wants flowers", "Lena")
    );
    assert_eq!((c.meeting, c.day), (true, 2));
    assert_eq!(c.phone.text, "+49 30 1234567");
    // Once it is saved, the disk has it only as a note.
    act(&mut ui, ContactAct::SaveNote);
    act(&mut ui, ContactAct::SaveStep);
    ui.update(|s, _| s.contacts.add.clear());
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit);
    assert_eq!(kept(&device).1, 0);
}

/// A note nobody saved yet, on its way through everything that empties the field.
#[test]
fn a_half_typed_note_waits_on_the_disk_for_its_contact() {
    const C2: &str = "00000000-0000-4000-8000-00000000000c";
    let (origin, fake) = serve();
    let mut tom = lena("3", "Keller Coffee");
    tom.id = C2.into();
    fake.lock().unwrap().more = vec![lena("3", "Vogt Flowers"), tom];
    let device = Device::new(&origin);
    let start = |old: Option<Window>| {
        drop(old);
        let mut ui = window(&device);
        wait(&mut ui, "the contacts", |s| {
            s.db.contact(C1).is_some() && s.db.contact(C2).is_some() && s.current
        });
        ui
    };
    let type_note = |ui: &mut Window, id: &str, text: &str| {
        act(ui, ContactAct::Open(id.into()));
        ui.update(|s, _| s.contacts.note = TextEdit::new(text));
    };
    // To another contact, and out.
    let mut ui = start(None);
    type_note(&mut ui, C1, "TypedLena");
    act(&mut ui, ContactAct::Open(C2.into()));
    assert_eq!(ui.state.contacts.note.text, "");
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit);
    let mut ui = start(Some(ui));
    act(&mut ui, ContactAct::Open(C2.into()));
    assert_eq!(ui.state.contacts.note.text, "");
    act(&mut ui, ContactAct::Open(C1.into()));
    assert_eq!(ui.state.contacts.note.text, "TypedLena");

    // Closed, and the login ends.
    type_note(&mut ui, C2, "TypedTom");
    act(&mut ui, ContactAct::Close);
    sign_out_at_the_server(&fake, &mut ui);
    wait(&mut ui, "the lock", |s| s.locked.is_some());
    assert!(!on_screen(&mut ui, "Typed"));
    fake.lock().unwrap().denied.clear();
    let mut ui = start(Some(ui));
    for (id, text) in [(C2, "TypedTom"), (C1, "TypedLena")] {
        act(&mut ui, ContactAct::Open(id.into()));
        assert_eq!(ui.state.contacts.note.text, text);
        act(&mut ui, ContactAct::SaveNote);
    }
    // Saved is saved. Nobody offers it again.
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit);
    assert_eq!(kept(&device).1, 0);
}

#[test]
fn comparisons_name_references_and_show_only_what_the_answer_changes() {
    use crate::state::Overlay;
    let (_fake, _device, mut ui) = with_lena();
    let mut show = |op: &str, input: Value| {
        ui.update(|s, _| {
            s.ov = Some(Overlay::Conflict(Box::new(
                Pending {
                    key: "mine".into(),
                    op: op.into(),
                    input,
                    base_rev: "1".into(),
                }
                .into(),
            )))
        });
        ui.frame(0.0);
        // The question before it may still be fading out.
        let here = ui.elements().into_iter().filter(|e| !e.exiting);
        here.filter_map(|e| e.text).collect::<Vec<_>>()
    };
    let contact = show("contact.save", json!({"id":C1,"owner":A1,"next":I1}));
    for label in [
        "Lena Vogt · Edit not saved",
        "Owner: now Leo, yours codex-hetzner",
        "Next step: now empty, yours Verify webhooks",
    ] {
        assert!(contact.iter().any(|s| s == label), "{label}: {contact:?}");
    }
    let phone = show("contact.save", json!({"id":C1,"phone":"123","owner":U1}));
    assert!(phone.iter().any(|s| s == "Phone: now empty, yours 123"));
    assert!(
        !phone
            .iter()
            .any(|s| s.starts_with("Owner:") || s.starts_with("Next step:")),
        "{phone:#?}"
    );
    for (field, value, expected) in [
        ("scope", json!("private"), "Make private"),
        ("archived", json!(true), "Remove from project"),
    ] {
        let action = show("contact.save", json!({"id":C1,field:value}));
        assert!(action.iter().any(|label| label == expected), "{action:?}");
    }
    let lead = show(
        "project.save",
        json!({"id":P1,"lead_id":I9,"target_date":"2027-01-31"}),
    );
    assert!(
        lead.iter()
            .any(|s| s == "Lead: now Leo, yours somebody you cannot see")
    );
    assert!(
        lead.iter()
            .any(|s| s == "Target date: now Jan 30 2027, yours Jan 31 2027")
    );
    let page = show(
        "page.save",
        json!({"id":G1,"title":"Mine","markdown":rows().iter().find(|r|r.id==G1).unwrap().data["markdown"]}),
    );
    assert!(page.iter().any(|s| s == "Title: now Payments, yours Mine"));
    assert!(
        !page
            .iter()
            .any(|s| s == "Current page" || s == "Your draft")
    );
}

/// A single round at a time, so automatic retries cannot hide a stuck queue.
async fn recovery_worker() -> (Device, Arc<Mutex<Fake>>, Worker, Pending) {
    let (origin, fake) = serve();
    let device = Device::new(&origin);
    let login = device.login();
    let mut store = Store::open(Some(&device.0.join("replica.sqlite3"))).unwrap();
    assert!(store.bind(&login.identity()).unwrap());
    let mut worker = Worker::new(
        login,
        http_client(&origin).unwrap(),
        store,
        mpsc::channel().0,
        Box::new(|| {}),
        chan::unbounded_channel().1,
        Arc::new(Notify::new()),
    );
    assert!(worker.round().await);
    let write = Pending {
        key: "offline-change".into(),
        op: "issue.update".into(),
        input: edit("Mine"),
        base_rev: "4".into(),
    };
    worker.store.push(&write).unwrap();
    (device, fake, worker, write)
}

#[tokio::test]
async fn recovery_refreshes_an_expired_cursor_before_replaying() {
    let (device, fake, mut worker, _) = recovery_worker().await;
    // A previous connection's queue was found after this installation
    // had already opened its replica. The server retired that cursor.
    rusqlite::Connection::open(device.0.join("replica.sqlite3"))
        .unwrap()
        .execute("UPDATE pending SET sent_on='previous'", [])
        .unwrap();
    fake.lock().unwrap().seen.clear();
    deny(&fake, "since=4", 410, "cursor_expired");
    assert!(worker.round().await);
    let calls = asked(&fake, "old-token");
    assert!(
        calls[0].contains("since=4") && calls[1].contains("since=0"),
        "{calls:?}"
    );
    assert_eq!(fake.lock().unwrap().title, "Mine");
    assert!(worker.store.pending().unwrap().is_empty());
}

#[tokio::test]
async fn recovery_undo_cancels_a_write_that_never_reached_the_server() {
    let (_device, fake, mut worker, write) = recovery_worker().await;
    deny(&fake, UPDATE, 429, "rate_limited");
    assert!(!worker.round().await);
    assert_eq!(
        worker.store.pending().unwrap().as_slice(),
        std::slice::from_ref(&write)
    );
    worker.undo(vec![write.key]);
    assert!(worker.store.pending().unwrap().is_empty());
    fake.lock().unwrap().denied.clear();
    assert!(worker.round().await);
    assert_eq!(fake.lock().unwrap().title, "Verify webhooks");
}
