//! Every sentence, as a person reads it.
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tear_pbt::prelude::*;
use zack_proto::history::{Names, Part, folded, sentence};
use zack_proto::*;

/// As a reader in London reads it in winter.
fn plain(parts: &[Part]) -> String {
    zack_proto::history::plain(parts, &chrono::Utc)
}

fn id(n: u128) -> Id {
    Id::from_u128(n)
}

const MIRA: u128 = 1;
const ADA: u128 = 2;
const Z12: u128 = 10;
const Z7: u128 = 11;
const PRIVATE: u128 = 99;

struct Reader {
    open: Option<Id>,
}

impl Names for Reader {
    fn person(&self, who: Id) -> Option<String> {
        (who == id(MIRA))
            .then(|| "Mira".into())
            .or_else(|| (who == id(ADA)).then(|| "Ada".into()))
    }
    fn issue(&self, issue: Id) -> Option<u32> {
        (issue == id(Z12))
            .then_some(12)
            .or_else(|| (issue == id(Z7)).then_some(7))
    }
    fn private(&self, issue: Id) -> bool {
        issue == id(PRIVATE)
    }
    fn name(&self, kind: &str, thing: Id) -> Option<String> {
        if thing == id(PRIVATE) {
            return None;
        }
        Some(
            match kind {
                "project" => "Website",
                "milestone" => "Beta",
                "cycle" => "Sprint 3",
                "label" => "bug",
                "saved_view" => "My week",
                "page" => "Release notes",
                "contact" => "Acme",
                "company" if thing == id(32) => "Flowers",
                "key_collection" => "deploy",
                "connector" => "GitHub",
                _ => return None,
            }
            .into(),
        )
    }
    fn open(&self) -> Option<Id> {
        self.open
    }
}

/// The history of Z-12 on screen.
const ON_Z12: Reader = Reader {
    open: Some(Id::from_u128(Z12)),
};
/// A list of what happened anywhere.
const FEED: Reader = Reader { open: None };

fn subject(kind: &str, n: u128) -> Ref {
    Ref::Object {
        kind: kind.into(),
        id: id(n),
    }
}

/// `[field, before, after]` per change, null for absent.
fn event(op: &str, kind: &str, n: u128, changes: Value) -> Event {
    let value = |v: &Value| (!v.is_null()).then(|| v.clone());
    let mut subjects = vec![subject(kind, n)];
    if kind == "comment" {
        subjects.push(subject("issue", Z12));
    }
    Event {
        id: id(1000),
        seq: Seq::ZERO,
        actor: id(MIRA),
        op: op.into(),
        subjects,
        at: Time::UNIX_EPOCH,
        changes: changes
            .as_array()
            .unwrap()
            .iter()
            .map(|c| Change {
                subject: subject(kind, n),
                field: c[0].as_str().unwrap().into(),
                before: value(&c[1]),
                after: value(&c[2]),
            })
            .collect(),
        undoable: true,
        inverse_of: None,
    }
}

fn issue(op: &str, changes: Value) -> Event {
    event(op, "issue", Z12, changes)
}

fn who(n: u128) -> String {
    id(n).to_string()
}

fn relation(kind: &str, from: u128, to: u128) -> Value {
    json!({"from": who(from), "to": who(to), "relation": kind})
}

/// Event and the sentence in the history of Z-12.
fn examples() -> Vec<(Event, &'static str)> {
    let due = "2027-01-08";
    let update = |changes| issue("issue.update", changes);
    let move_to = |status: &str| {
        issue(
            "issue.transition",
            json!([["status", "todo", status], ["expires_at", null, due]]),
        )
    };
    let relate = |before: Value, after: Value| {
        let mut e = event(
            "issue.relate",
            "issue_relation",
            50,
            json!([["relation", before, after]]),
        );
        e.subjects = vec![subject("issue", Z12), subject("issue", Z7)];
        e
    };
    let undo = |changes| issue("event.undo", changes);
    let comment = |before: Value, after: Value| {
        event(
            "issue.comment",
            "comment",
            60,
            json!([["body", before, after]]),
        )
    };
    let save = |op: &str, kind: &str, changes| event(op, kind, 30, changes);
    let request = |op: &str, changes| event(op, "request", 40, changes);
    let access_for = |target: u128, state: &str, refs: usize| {
        json!([["access", null, {
            "state": state,
            "refs": vec!["x"; refs],
            "minutes": 30,
            "target": {"actor": who(target), "connection": who(5)},
        }]])
    };
    let access = |state: &str, refs: usize| access_for(ADA, state, refs);
    let lease = || json!([["lease", null, {"state": "active", "target": {"actor": who(ADA)}}]]);
    let key =
        |version: &str| json!([["key_ref", null, {"ref": "deploy/API_TOKEN", "version": version}]]);
    vec![
        (
            issue("issue.create", json!([["title", null, "x"]])),
            "Mira created it",
        ),
        (move_to("in_review"), "Mira moved it to In review"),
        (move_to("in_progress"), "Mira moved it to Working"),
        (move_to("done"), "Mira moved it to Done"),
        (
            update(json!([["assignee", null, who(ADA)]])),
            "Mira gave it to Ada",
        ),
        (
            update(json!([["assignee", null, who(MIRA)]])),
            "Mira took it on",
        ),
        (
            update(json!([["assignee", who(ADA), null]])),
            "Mira took it away from Ada",
        ),
        (
            update(json!([["assignee", who(MIRA), null]])),
            "Mira stepped back from it",
        ),
        (
            update(json!([["about", null, {"contacts": [who(31)], "companies": [who(32)]}]])),
            "Mira set the customer to Flowers",
        ),
        (
            update(json!([["about", {"companies": [who(32)]}, {"contacts": [who(31)]}]])),
            "Mira set the customer to Acme",
        ),
        (
            update(json!([["about", {"companies": [who(32)]}, null]])),
            "Mira removed the customer",
        ),
        (
            update(json!([["due_on", null, due]])),
            "Mira set the due date to Fri 8 Jan",
        ),
        (
            update(json!([["due_on", "2027-01-01", due]])),
            "Mira changed the due date to Fri 8 Jan",
        ),
        (
            update(json!([["due_on", due, null]])),
            "Mira removed the due date",
        ),
        (
            update(json!([["planned_on", null, due]])),
            "Mira planned it for Fri 8 Jan",
        ),
        (
            update(json!([["planned_on", due, null]])),
            "Mira removed the planned day",
        ),
        (
            update(json!([["priority", null, "high"]])),
            "Mira set the priority to High",
        ),
        (
            update(json!([["priority", "high", "none"]])),
            "Mira removed the priority",
        ),
        (update(json!([["title", "a", "b"]])), "Mira renamed it"),
        (
            update(json!([["body", null, "b"]])),
            "Mira added a description",
        ),
        (
            update(json!([["body", "a", "b"]])),
            "Mira edited the description",
        ),
        (
            update(json!([["body", "a", null]])),
            "Mira removed the description",
        ),
        (
            update(json!([["project", null, who(30)]])),
            "Mira moved it to the project Website",
        ),
        (
            update(json!([["project", null, who(PRIVATE)]])),
            "Mira moved it to a project",
        ),
        (
            update(json!([["project", who(30), null]])),
            "Mira took it out of its project",
        ),
        (
            update(json!([["milestone", null, who(30)]])),
            "Mira added it to the milestone Beta",
        ),
        (
            update(json!([["milestone", who(30), null]])),
            "Mira took it out of its milestone",
        ),
        (
            update(json!([["cycle", null, who(30)]])),
            "Mira planned it for the cycle Sprint 3",
        ),
        (
            update(json!([["cycle", who(30), null]])),
            "Mira took it out of its cycle",
        ),
        (
            update(json!([["labels", null, [who(30)]]])),
            "Mira added the label bug",
        ),
        (
            update(json!([["labels", [who(30)], []]])),
            "Mira removed the label bug",
        ),
        (
            update(json!([["labels", [], [who(30), who(31)]]])),
            "Mira added 2 labels",
        ),
        (
            update(json!([["labels", [who(30), who(31)], []]])),
            "Mira removed 2 labels",
        ),
        (
            update(json!([["labels", [who(30)], [who(31)]]])),
            "Mira changed the labels",
        ),
        (
            update(json!([["parent", null, who(Z7)]])),
            "Mira made it a sub-issue of Z-7",
        ),
        (
            update(json!([["parent", who(Z7), null]])),
            "Mira made it a separate issue again",
        ),
        (
            update(json!([["scope", "workspace", "private"]])),
            "Mira made it private",
        ),
        (
            update(json!([["scope", "private", "workspace"]])),
            "Mira shared it with everyone in the workspace",
        ),
        (
            update(json!([["stand", null, {"goal": "g"}]])),
            "Mira updated the progress notes",
        ),
        (
            update(json!([["side", null, "sales"]])),
            "Mira moved it to Sales",
        ),
        (
            update(json!([["side", "sales", null]])),
            "Mira took it out of Sales and Product",
        ),
        (
            update(json!([["archived", false, true]])),
            "Mira archived it",
        ),
        (
            update(json!([["archived", true, false]])),
            "Mira restored it",
        ),
        (update(json!([["sort_key", "a", "b"]])), "Mira changed it"),
        (
            update(json!([["expires_at", "2027-01-01", due]])),
            "Mira kept it in the backlog for another week",
        ),
        (
            update(json!([["evidence", null, {}]])),
            "Mira added proof to it",
        ),
        (update(json!([])), "Mira saved it"),
        (
            update(json!([
                ["priority", null, "low"],
                ["assignee", null, who(ADA)]
            ])),
            "Mira gave it to Ada and made 1 more change",
        ),
        (
            update(json!([
                ["title", "a", "b"],
                ["body", "a", "b"],
                ["due_on", null, due]
            ])),
            "Mira set the due date to Fri 8 Jan and made 2 more changes",
        ),
        (
            relate(Value::Null, relation("blocks", Z12, Z7)),
            "Mira marked it as blocking Z-7",
        ),
        (
            relate(Value::Null, relation("blocks", Z7, Z12)),
            "Mira marked it as blocked by Z-7",
        ),
        (
            relate(relation("blocks", Z12, Z7), Value::Null),
            "Mira said it no longer blocks Z-7",
        ),
        (
            relate(relation("blocks", Z7, Z12), Value::Null),
            "Mira said Z-7 no longer blocks it",
        ),
        (
            relate(Value::Null, relation("relates", Z7, Z12)),
            "Mira linked it to Z-7",
        ),
        (
            relate(relation("relates", Z12, Z7), Value::Null),
            "Mira removed the link between it and Z-7",
        ),
        (
            relate(Value::Null, relation("duplicate", Z12, Z7)),
            "Mira marked it as a duplicate of Z-7",
        ),
        (
            relate(Value::Null, relation("duplicate", Z7, Z12)),
            "Mira marked Z-7 as a duplicate of it",
        ),
        (
            relate(relation("duplicate", Z12, Z7), Value::Null),
            "Mira said it is not a duplicate of Z-7",
        ),
        (
            relate(Value::Null, relation("blocks", Z12, PRIVATE)),
            "Mira marked it as blocking a private issue",
        ),
        (comment(Value::Null, json!("hi")), "Mira commented"),
        (comment(json!("a"), json!("b")), "Mira edited a comment"),
        (comment(json!("a"), Value::Null), "Mira removed a comment"),
        (
            event(
                "issue.comment",
                "comment",
                60,
                json!([["body", null, "hi"], ["pr", null, {}]]),
            ),
            "Mira commented and linked a pull request",
        ),
        (
            undo(json!([["title", "x", null]])),
            "Mira undid creating it",
        ),
        (
            undo(json!([["status", "done", "todo"]])),
            "Mira undid a change and put it back to Todo",
        ),
        (
            undo(json!([["assignee", null, who(ADA)]])),
            "Mira undid a change and gave it back to Ada",
        ),
        (
            undo(json!([["assignee", who(ADA), null]])),
            "Mira undid assigning it",
        ),
        (
            undo(json!([["due_on", null, due]])),
            "Mira undid a change, so the due date is Fri 8 Jan again",
        ),
        (
            undo(json!([["due_on", due, null]])),
            "Mira undid setting the due date",
        ),
        (undo(json!([["title", "a", "b"]])), "Mira undid a change"),
        (
            {
                let mut e = relate(relation("blocks", Z12, Z7), Value::Null);
                e.op = "event.undo".into();
                e
            },
            "Mira undid a change and removed the link between it and Z-7",
        ),
        (
            {
                let mut e = relate(Value::Null, relation("blocks", Z12, Z7));
                e.op = "event.undo".into();
                e
            },
            "Mira undid a change and restored the link between it and Z-7",
        ),
        (
            event("event.undo", "comment", 60, json!([["body", "a", null]])),
            "Mira took back a comment",
        ),
        (
            event("event.undo", "page", 30, json!([["title", "a", null]])),
            "Mira undid creating a wiki page",
        ),
        (
            event("event.undo", "label", 30, json!([["name", "a", "b"]])),
            "Mira undid a change to a label",
        ),
        (
            event("issue.create", "proposal", 70, json!([])),
            "Mira suggested a new issue",
        ),
        (
            event("issue.update", "proposal", 70, json!([])),
            "Mira suggested a change to an issue",
        ),
        (
            event("page.save", "proposal", 70, json!([])),
            "Mira suggested a change to a wiki page",
        ),
        (
            event("project.save", "proposal", 70, json!([])),
            "Mira suggested a change to a project",
        ),
        (
            event("label.save", "proposal", 70, json!([])),
            "Mira suggested a change to a label",
        ),
        (
            event(
                "proposal.resolve",
                "proposal",
                70,
                json!([["state", "pending", "accepted"]]),
            ),
            "Mira accepted a suggestion",
        ),
        (
            event(
                "proposal.resolve",
                "proposal",
                70,
                json!([["state", "pending", "rejected"]]),
            ),
            "Mira turned down a suggestion",
        ),
        (
            save(
                "project.save",
                "project",
                json!([["name", null, "x"], ["slug", null, "x"]]),
            ),
            "Mira created the project Website",
        ),
        (
            save("project.save", "project", json!([["name", "a", "b"]])),
            "Mira renamed the project Website",
        ),
        (
            save(
                "project.save",
                "project",
                json!([["health", "on_track", "at_risk"]]),
            ),
            "Mira marked the project Website as at risk",
        ),
        (
            save(
                "project.save",
                "project",
                json!([["archived", false, true]]),
            ),
            "Mira archived the project Website",
        ),
        (
            save(
                "project.save",
                "project",
                json!([["target_date", null, due]]),
            ),
            "Mira moved the date of the project Website to Fri 8 Jan",
        ),
        (
            save("project.save", "project", json!([["goal", "a", "b"]])),
            "Mira changed the project Website",
        ),
        (
            save(
                "milestone.save",
                "milestone",
                json!([["name", null, "x"], ["project", null, "p"]]),
            ),
            "Mira created the milestone Beta",
        ),
        (
            save(
                "milestone.save",
                "milestone",
                json!([["due_on", due, null]]),
            ),
            "Mira removed the date of the milestone Beta",
        ),
        (
            save("cycle.save", "cycle", json!([["end", due, due]])),
            "Mira changed the dates of the cycle Sprint 3",
        ),
        (
            save(
                "label.save",
                "label",
                json!([["name", null, "x"], ["color", null, "red"]]),
            ),
            "Mira created the label bug",
        ),
        (
            save("label.save", "label", json!([["color", "red", "blue"]])),
            "Mira changed the label bug",
        ),
        (
            save(
                "view.save",
                "saved_view",
                json!([["name", null, "x"], ["layout", null, "list"]]),
            ),
            "Mira saved the view My week",
        ),
        (
            save(
                "view.save",
                "saved_view",
                json!([["layout", "list", "board"]]),
            ),
            "Mira changed the view My week",
        ),
        (
            save(
                "contact.save",
                "contact",
                json!([["name", null, "x"], ["project", null, "p"]]),
            ),
            "Mira added the contact Acme",
        ),
        (
            save(
                "company.save",
                "company",
                json!([["name", null, "A"], ["archived", null, false]]),
            ),
            "Mira created a company",
        ),
        (
            save("deal.save", "deal", json!([["archived", false, true]])),
            "Mira archived a deal",
        ),
        (
            save("crm.save", "crm_pipeline", json!([["name", "A", "B"]])),
            "Mira renamed a pipeline",
        ),
        (
            save("crm.merge", "company", json!([])),
            "Mira merged customer records",
        ),
        (
            save("crm.import", "crm_import", json!([])),
            "Mira imported customer data",
        ),
        (
            save("contact.save", "contact", json!([["stage", "lead", "won"]])),
            "Mira marked the contact Acme as won",
        ),
        (
            {
                let mut e = save(
                    "note.save",
                    "contact_note",
                    json!([["text", null, "x"], ["archived", null, false]]),
                );
                e.subjects.push(subject("contact", 30));
                e
            },
            "Mira wrote a note about the contact Acme",
        ),
        (
            save(
                "page.save",
                "page",
                json!([["title", null, "x"], ["markdown", null, "x"]]),
            ),
            "Mira created the wiki page Release notes",
        ),
        (
            save(
                "page.save",
                "page",
                json!([["version", "1", "2"], ["markdown", "a", "b"]]),
            ),
            "Mira edited the wiki page Release notes",
        ),
        (
            save(
                "page.save",
                "page",
                json!([["scope", "workspace", "private"]]),
            ),
            "Mira made the wiki page Release notes private",
        ),
        (
            save("fact.record", "fact", json!([])),
            "Mira recorded a fact",
        ),
        (
            save(
                "graph.link",
                "memory_edge",
                json!([["removed", null, false]]),
            ),
            "Mira linked two things in the wiki",
        ),
        (
            save(
                "graph.link",
                "memory_edge",
                json!([["removed", null, true]]),
            ),
            "Mira removed a link in the wiki",
        ),
        (
            save("memory.embed", "page", json!([])),
            "Mira updated the search index",
        ),
        (save("session.beat", "actor", json!([])), "Mira checked in"),
        (
            request("request.ask", json!([["state", null, "pending"]])),
            "Mira asked a question",
        ),
        (
            request("feedback.send", json!([["state", null, "pending"]])),
            "Mira sent feedback",
        ),
        (
            request("request.handoff", json!([["state", null, "pending"]])),
            "Mira handed work over",
        ),
        (
            request("request.claim", json!([["claimant", null, who(MIRA)]])),
            "Mira took on handed-over work",
        ),
        (
            request("request.answer", json!([["state", "open", "answered"]])),
            "Mira responded to a request",
        ),
        (
            request("request.answer", json!([["state", "open", "approved"]])),
            "Mira approved a request",
        ),
        (
            request("request.answer", json!([["state", "open", "rejected"]])),
            "Mira said no to a request",
        ),
        (
            request("request.answer", json!([["state", "open", "released"]])),
            "Mira let handed-over work go ahead",
        ),
        (
            request("request.answer", json!([])),
            "Mira responded to a request",
        ),
        (
            request(
                "request.answer",
                json!([["snoozed_until", null, "2027-01-08T09:00:00Z"]]),
            ),
            "Mira put a request off until Fri 8 Jan",
        ),
        (
            request("request.takeover", json!([])),
            "Mira asked a person to take over",
        ),
        (
            request("request.deliver", json!([])),
            "Mira delivered the result",
        ),
        (request("request.stop", json!([])), "Mira stopped a request"),
        (
            request("request.ack", json!([])),
            "Mira marked an answer as read",
        ),
        (
            save("key.collection", "key_collection", json!([])),
            "Mira saved the key collection deploy",
        ),
        (
            save("key.set", "key_collection", key("1")),
            "Mira added the key deploy/API_TOKEN",
        ),
        (
            save("key.set", "key_collection", key("2")),
            "Mira saved a new value for the key deploy/API_TOKEN",
        ),
        (
            request("key.request", access_for(MIRA, "pending", 1)),
            "Access to a key was requested for Mira",
        ),
        (
            request("key.request", access_for(MIRA, "pending", 2)),
            "Access to 2 keys was requested for Mira",
        ),
        // Asked in Ada's name, as after a handoff: who asked is not in the event.
        (
            request("key.request", access("pending", 1)),
            "Access to a key was requested for Ada",
        ),
        (
            request("key.request", access("pending", 2)),
            "Access to 2 keys was requested for Ada",
        ),
        (
            request("key.request", access("approved", 1)),
            "Ada got access to a key",
        ),
        (
            request("key.grant", access("approved", 1)),
            "Mira gave Ada access to a key",
        ),
        (
            request("key.grant", access("approved", 3)),
            "Mira gave Ada access to 3 keys",
        ),
        (
            request("key.grant", access("rejected", 1)),
            "Mira said no to a request for keys",
        ),
        (
            request("key.extend", json!([])),
            "Mira updated access to keys",
        ),
        (
            request("key.revoke", json!([])),
            "Mira ended access to keys",
        ),
        (
            request("key.extend", lease()),
            "Mira updated key access for Ada",
        ),
        (
            request("key.revoke", lease()),
            "Mira ended key access for Ada",
        ),
        (
            request(
                "key.request",
                json!([["access", null, {"state": "approved", "refs": ["x"], "target": {"actor": who(MIRA)}}]]),
            ),
            "Mira got access to a key",
        ),
        (
            request("key.redeem", json!([["redeemed", null, ["a"]]])),
            "Mira used a key",
        ),
        (
            request("key.redeem", json!([["redeemed", null, ["a", "b"]]])),
            "Mira used 2 keys",
        ),
        (
            request("key.receive", json!([])),
            "Mira received a one-time secret",
        ),
        (request("tool.call", json!([])), "Mira used a service"),
        (
            request(
                "key.extend",
                json!([["lease",
                    {"expires_at": "2027-01-08T10:00:00Z"},
                    {"expires_at": "2027-01-08T11:00:00Z", "target": {"actor": who(ADA)}}]]),
            ),
            "Mira gave Ada more time to use keys",
        ),
        (
            save("key.ssh", "actor", json!([])),
            "Mira uploaded an SSH key",
        ),
        (
            save(
                "key.ssh",
                "actor",
                json!([["ssh_key", null, {"verified": true}]]),
            ),
            "Mira confirmed an SSH key",
        ),
        (
            save("key.ssh.upload", "public_key", json!([])),
            "Mira uploaded an SSH key",
        ),
        (
            save(
                "connector.save",
                "connector",
                json!([["provider", null, "github"], ["enabled", null, true]]),
            ),
            "Mira connected GitHub",
        ),
        (
            save(
                "connector.save",
                "connector",
                json!([["enabled", true, false]]),
            ),
            "Mira switched GitHub off",
        ),
        (
            save(
                "connector.save",
                "connector",
                json!([["enabled", false, true]]),
            ),
            "Mira switched GitHub on",
        ),
        (
            save("connector.save", "connector", json!([["config", {}, {}]])),
            "Mira changed the settings of GitHub",
        ),
        (
            save("connection.create", "actor", json!([])),
            "Mira connected a new app or agent",
        ),
        (
            save("github.connect", "actor", json!([])),
            "Mira connected GitHub",
        ),
        (
            save("github.disconnect", "actor", json!([])),
            "Mira disconnected GitHub",
        ),
        (
            save("slack.connect", "actor", json!([])),
            "Mira connected Slack",
        ),
        (
            save("slack.disconnect", "actor", json!([])),
            "Mira disconnected Slack",
        ),
        (
            save("push.on", "actor", json!([])),
            "Mira turned notifications on for a device",
        ),
        (
            save("push.off", "actor", json!([])),
            "Mira turned notifications off for a device",
        ),
        (
            save("browser.open", "actor", json!([])),
            "Mira opened a browser",
        ),
        (
            save("browser.stop", "actor", json!([])),
            "Mira closed a browser",
        ),
        (
            save("browser.end", "actor", json!([])),
            "The browser of Mira ended",
        ),
        (
            save("connection.revoke", "actor", json!([])),
            "Zack ended a connection",
        ),
        (
            save("migrate.v1", "actor", json!([["imported", null, 1]])),
            "Mira brought 1 entry over from the old Zack",
        ),
        (
            save("migrate.v1", "actor", json!([["imported", null, 40]])),
            "Mira brought 40 entries over from the old Zack",
        ),
        (
            issue("sweep.backlog", json!([])),
            "Zack canceled it after a week in the backlog without a renewal",
        ),
        (
            save("sweep.customers", "deal", json!([])),
            "The update to 1.1 made a customer with a stage out of the contacts",
        ),
        (
            issue("sweep.customers", json!([])),
            "The update to 1.1 tied it to its customer",
        ),
        (
            save("sweep.proposal", "proposal", json!([])),
            "A suggestion expired because nobody decided on it",
        ),
        (request("sweep.lease", json!([])), "Access to keys ran out"),
        (
            request("sweep.credential", json!([])),
            "A one-time secret expired before anybody picked it up",
        ),
        (
            request("sweep.request", json!([["state", "open", "fallback"]])),
            "Nobody answered a question in time, so the backup answer counts",
        ),
        (
            request("sweep.request", json!([["state", "open", "expired"]])),
            "A request ran out of time",
        ),
        (
            save("saved.add", "saved", json!([])),
            "Mira saved a private chat",
        ),
        (
            save("saved.mark", "saved", json!([])),
            "Mira updated the filing of a private chat",
        ),
        (
            save("saved.redact", "saved", json!([])),
            "Mira removed text from a private chat",
        ),
        (
            save("saved.delete", "saved", json!([])),
            "Mira deleted a private chat",
        ),
        (
            save("time.save", "time_entry", json!([])),
            "Mira changed tracked time",
        ),
        (
            save("something.new", "thing", json!([])),
            "Mira changed this",
        ),
    ]
}

fn writes() -> impl Iterator<Item = &'static str> {
    OPERATIONS
        .iter()
        .filter(|o| o.kind != Kind::Read)
        .map(|o| o.name)
}

#[test]
fn every_sentence_reads_as_written() {
    for (event, expected) in examples() {
        assert_eq!(
            plain(&sentence(&event, &ON_Z12)),
            expected,
            "{} {:?}",
            event.op,
            event.changes
        );
    }
}

#[test]
fn every_write_operation_has_a_sentence_singular_and_plural() {
    let shown: BTreeSet<String> = examples().into_iter().map(|e| e.0.op).collect();
    for op in writes() {
        assert!(shown.contains(op), "{op} has no example sentence");
        let one = issue(op, json!([]));
        assert!(
            !plain(&sentence(&one, &ON_Z12)).contains("changed this"),
            "{op} has no sentence"
        );
        let many = plain(&folded(&[one.clone(), one], &ON_Z12));
        let expected = if op == "connection.revoke" {
            "2 events by Zack"
        } else {
            "2 events by Mira"
        };
        assert_eq!(many, expected, "{op}");
    }
}

/// Strings shaped like a kind of event, in quotes.
fn quoted_kinds(code: &str) -> impl Iterator<Item = &str> {
    code.char_indices().filter_map(move |(i, quote)| {
        if quote != '"' && quote != '\'' {
            return None;
        }
        // The key of a translated sentence is no event.
        let before = code[..i].trim_end();
        if ["t!(", "tn!(", "key!("].iter().any(|m| before.ends_with(m)) {
            return None;
        }
        let rest = &code[i + 1..];
        let part = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "_.".contains(c);
        let word = &rest[..rest.find(|c| !part(c))?];
        let parts: Vec<&str> = word.split('.').collect();
        let shaped = parts.len() > 1
            && parts[0].len() > 1
            && parts
                .iter()
                .all(|p| p.starts_with(|c: char| c.is_ascii_lowercase()));
        (shaped && rest[word.len()..].starts_with(quote)).then_some(word)
    })
}

/// Every kind of event the server can record, as found in its code.
fn recorded() -> BTreeSet<String> {
    // Database settings and other services' methods, file names, and signals that are no events.
    const ELSEWHERE: [&str; 24] = [
        "drive",
        "example",
        "files",
        "one",
        "reactions",
        "run",
        "something",
        "token",
        "zack",
        "auth",
        "chat",
        "conversations",
        "oauth",
        "users",
        "views",
        "host",
        "fcm",
        "updates",
        // Fields of customers, as the rules of a list name them.
        "about",
        "fields",
        // Words of the phone pages, of the first pipeline and under a mail.
        "contacts",
        "crm_app",
        "crm_first",
        "crm_mail",
    ];
    const FILES: [&str; 13] = [
        "rs", "sh", "css", "gz", "tags", "sql", "js", "svg", "ps1", "html", "txt", "png", "mp4",
    ];
    // Columns as the report of the import names them.
    const COLUMNS: [&str; 10] = [
        // The host of HubSpot and its names of rights.
        "api.hubapi.com",
        "crm.objects.companies.read",
        "crm.objects.contacts.read",
        "crm.objects.deals.read",
        "crm.objects.owners.read",
        "event.after",
        "event.before",
        "removed_login.email",
        "began.sync_seq",
        "cards.issue",
    ];
    const SIGNALS: [&str; 11] = [
        // What Resend calls a mail that arrived.
        "email.received",
        // Sentences of a page.
        "runner.passes",
        "runner.waits",
        "issue.made",
        // What a sealed text is for.
        "slack.answer",
        "issue.assigned",
        "issue.done",
        "issue.review",
        "request.answered",
        "request.opened",
        "sync.page",
    ];
    let reads = |kind: &str| {
        OPERATIONS
            .iter()
            .any(|o| o.kind == Kind::Read && o.name == kind)
    };
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut folders: Vec<_> = ["zack-core", "zack-vault", "zack-server"]
        .map(|name| crates.join(name).join("src"))
        .into();
    let mut found = BTreeSet::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let code = std::fs::read_to_string(path).unwrap();
                found.extend(
                    quoted_kinds(&code)
                        .filter(|kind| {
                            let (first, last) =
                                (kind.split('.').next(), kind.split('.').next_back());
                            !first.is_some_and(|p| ELSEWHERE.contains(&p))
                                && !last.is_some_and(|p| FILES.contains(&p))
                                && !SIGNALS.contains(kind)
                                && !COLUMNS.contains(kind)
                                && !reads(kind)
                        })
                        .map(String::from),
                );
            }
        }
    }
    found
}

#[test]
fn every_event_the_server_records_has_a_sentence() {
    let kinds = recorded();
    assert!(kinds.len() >= 45, "{kinds:?}");
    let told = |op: &String| plain(&sentence(&issue(op, json!([])), &ON_Z12));
    let mute: Vec<_> = kinds
        .iter()
        .filter(|op| told(op).contains("changed this"))
        .collect();
    assert!(mute.is_empty(), "{mute:?}");
    let unknown = issue("thing.explode", json!([]));
    assert_eq!(plain(&sentence(&unknown, &ON_Z12)), "Mira changed this");
}

#[test]
fn a_key_is_named_only_to_who_still_sees_its_collection() {
    let set = event(
        "key.set",
        "key_collection",
        PRIVATE,
        json!([["key_ref", null, {"ref": "ops/DEPLOY", "version": "1"}]]),
    );
    assert_eq!(plain(&sentence(&set, &FEED)), "Mira saved a key");
}

#[test]
fn an_issue_is_private_only_if_the_server_said_so() {
    let undone = event(
        "event.undo",
        "issue",
        77,
        json!([["title", "a", null], ["scope", "workspace", null]]),
    );
    assert_eq!(
        plain(&sentence(&undone, &FEED)),
        "Mira undid creating an issue"
    );
}

#[test]
fn an_incomplete_or_empty_record_is_only_saved() {
    let thing = |op: &str, kind: &str, changes| event(op, kind, 30, changes);
    let note = |changes| {
        let mut e = thing("note.save", "contact_note", changes);
        e.subjects.push(subject("contact", 30));
        e
    };
    for (event, expected) in [
        (
            thing("label.save", "label", json!([])),
            "Mira saved the label bug",
        ),
        (
            thing("connector.save", "connector", json!([])),
            "Mira saved GitHub",
        ),
        (
            thing("page.save", "page", json!([["version", "1", "2"]])),
            "Mira saved the wiki page Release notes",
        ),
        (
            thing("project.save", "project", json!([["name", null, "x"]])),
            "Mira saved the project Website",
        ),
        (note(json!([])), "Mira saved a note about the contact Acme"),
        (
            note(json!([["archived", true, false]])),
            "Mira restored a note about the contact Acme",
        ),
        (
            note(json!([["archived", false, true]])),
            "Mira removed a note from the contact Acme",
        ),
    ] {
        assert_eq!(plain(&sentence(&event, &FEED)), expected);
    }
}

#[test]
fn several_suggestions_are_no_changes() {
    let suggestion = event("issue.create", "proposal", 70, json!([]));
    assert_eq!(
        plain(&folded(&[suggestion.clone(), suggestion], &FEED)),
        "2 events by Mira"
    );
    let comment = |before: Value| {
        event(
            "issue.comment",
            "comment",
            60,
            json!([["body", before, "x"]]),
        )
    };
    assert_eq!(
        plain(&folded(
            &[comment(Value::Null), comment(Value::Null)],
            &FEED
        )),
        "Mira added 2 comments"
    );
    assert_eq!(
        plain(&folded(&[comment(Value::Null), comment(json!("a"))], &FEED)),
        "2 events by Mira"
    );
}

/// An hour after 23:30 in Berlin is the next day there, and still the old one in London.
#[test]
fn a_time_is_a_day_only_where_it_is_read() {
    let snooze = event(
        "request.answer",
        "request",
        40,
        json!([["snoozed_until", null, "2026-12-28T23:30:00Z"]]),
    );
    let line = sentence(&snooze, &FEED);
    let berlin = chrono::FixedOffset::east_opt(3600).unwrap();
    assert_eq!(
        zack_proto::history::plain(&line, &berlin),
        "Mira put a request off until Tue 29 Dec"
    );
    assert_eq!(plain(&line), "Mira put a request off until Mon 28 Dec");
}

#[test]
fn a_name_stays_on_its_line() {
    struct Odd(String);
    impl Names for Odd {
        fn person(&self, _: Id) -> Option<String> {
            Some("Mi\nra\u{202e}".into())
        }
        fn issue(&self, _: Id) -> Option<u32> {
            None
        }
        fn name(&self, _: &str, _: Id) -> Option<String> {
            Some(self.0.clone())
        }
    }
    let edit = event("page.save", "page", 30, json!([["markdown", "a", "b"]]));
    let read = |title: &str| plain(&sentence(&edit, &Odd(title.into())));
    assert_eq!(read(""), "Mi ra edited the wiki page Untitled");
    assert_eq!(read("a\n\u{202e}b\tc"), "Mi ra edited the wiki page a b c");
    let long = read(&"x".repeat(400));
    assert!(long.ends_with("x…") && long.chars().count() < 120, "{long}");
}

#[test]
fn away_from_the_issue_its_number_is_named() {
    let due = issue("issue.update", json!([["due_on", null, "2027-01-08"]]));
    assert_eq!(
        plain(&sentence(&due, &FEED)),
        "Mira set the due date of Z-12 to Fri 8 Jan"
    );
    for (event, expected) in [
        (
            issue("issue.update", json!([["labels", null, [who(30)]]])),
            "Mira added the label bug to Z-12",
        ),
        (
            event("issue.comment", "comment", 60, json!([["body", null, "x"]])),
            "Mira commented on Z-12",
        ),
        (
            event(
                "issue.update",
                "issue",
                PRIVATE,
                json!([["title", "a", "b"]]),
            ),
            "Mira renamed a private issue",
        ),
    ] {
        assert_eq!(plain(&sentence(&event, &FEED)), expected);
    }
}

#[test]
fn the_parts_carry_what_a_screen_needs_to_draw_them() {
    let e = issue(
        "issue.update",
        json!([["assignee", null, who(ADA)], ["title", "a", "b"]]),
    );
    assert_eq!(
        sentence(&e, &FEED),
        [
            Part::Actor {
                id: id(MIRA),
                name: "Mira".into()
            },
            Part::Text(" gave ".into()),
            Part::Issue {
                id: id(Z12),
                number: 12
            },
            Part::Text(" to ".into()),
            Part::Person {
                id: id(ADA),
                name: "Ada".into()
            },
            Part::Text(" and made 1 more change".into()),
        ]
    );
}

#[test]
fn a_folded_line_unfolds_to_something() {
    assert!(folded(&[], &FEED).is_empty());
    let done = issue("sweep.backlog", json!([]));
    assert_eq!(
        plain(&folded(&[done.clone(), done], &FEED)),
        "2 events by Zack"
    );
}

/// Titles, comments and names in a change never reach a sentence, whatever the event looks like.
#[tear_pbt::test]
fn no_text_of_a_change_is_ever_shown() {
    const FIELDS: [&str; 26] = [
        "title",
        "body",
        "stand",
        "name",
        "status",
        "state",
        "assignee",
        "due_on",
        "planned_on",
        "priority",
        "project",
        "milestone",
        "cycle",
        "labels",
        "parent",
        "scope",
        "side",
        "relation",
        "health",
        "stage",
        "provider",
        "archived",
        "removed",
        "text",
        "reason",
        "slug",
    ];
    let ops: Vec<&'static str> = writes()
        .chain([
            "sweep.backlog",
            "sweep.request",
            "migrate.v1",
            "contact.save",
            "note.save",
        ])
        .collect();
    let kinds = [
        "issue",
        "comment",
        "page",
        "project",
        "proposal",
        "request",
        "issue_relation",
    ];
    property(
        gens::tuple((
            gens::usize_range(0..=ops.len() - 1),
            gens::usize_range(0..=kinds.len() - 1),
            gens::vec(
                gens::tuple((
                    gens::usize_range(0..=FIELDS.len() - 1),
                    gens::u8_range(0..=3),
                )),
                0..=4,
            ),
        )),
        move |_, (op, kind, fields)| {
            const SECRET: &str = "SECRET-TITLE";
            let changes: Vec<Value> = fields
                .iter()
                .map(|(field, shape)| {
                    let value = match shape {
                        0 => Value::Null,
                        1 => json!(SECRET),
                        2 => json!([SECRET, who(PRIVATE)]),
                        _ => json!({"from": who(Z12), "to": who(PRIVATE), "relation": SECRET,
                            "title": SECRET, "state": SECRET, "actor": SECRET}),
                    };
                    json!([FIELDS[*field], value, value])
                })
                .collect();
            let e = event(ops[op], kinds[kind], PRIVATE, json!(changes));
            for reader in [FEED, ON_Z12] {
                let line = plain(&sentence(&e, &reader));
                assert!(!line.contains(SECRET), "{line}");
                assert!(!line.contains('{'), "unfilled slot: {line}");
            }
        },
    )
    .runs(2000)
    .check();
}

/// A translation replaces templates and words, and may put the slots in another order.
#[test]
fn a_translation_can_reorder_the_slots() {
    struct German;
    impl Names for German {
        fn person(&self, who: Id) -> Option<String> {
            FEED.person(who)
        }
        fn issue(&self, issue: Id) -> Option<u32> {
            FEED.issue(issue)
        }
        fn name(&self, kind: &str, thing: Id) -> Option<String> {
            FEED.name(kind, thing)
        }
        fn say(&self, english: &'static str) -> &'static str {
            match english {
                "{actor} moved {it} to {status}" => "{actor} hat {it} nach {status} verschoben",
                other => other,
            }
        }
    }
    let e = issue("issue.transition", json!([["status", "todo", "done"]]));
    assert_eq!(
        plain(&sentence(&e, &German)),
        "Mira hat Z-12 nach Done verschoben"
    );
}

/// The German of the catalog, for a reader who sees what `reader` sees.
struct German<'a> {
    reader: &'a Reader,
    words: &'a BTreeMap<String, String>,
}
impl Names for German<'_> {
    fn person(&self, who: Id) -> Option<String> {
        self.reader.person(who)
    }
    fn issue(&self, issue: Id) -> Option<u32> {
        self.reader.issue(issue)
    }
    fn private(&self, issue: Id) -> bool {
        self.reader.private(issue)
    }
    fn name(&self, kind: &str, thing: Id) -> Option<String> {
        self.reader.name(kind, thing)
    }
    fn open(&self) -> Option<Id> {
        self.reader.open()
    }
    fn say(&self, english: &'static str) -> &'static str {
        let german = self.words.get(english);
        let german = german.unwrap_or_else(|| panic!("no key `history.*` says “{english}”"));
        assert_ne!(german, english);
        german.clone().leak()
    }
}
fn german() -> BTreeMap<String, String> {
    let read = |language: &str| -> BTreeMap<String, String> {
        let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("../zack-i18n/locales/all");
        let all = std::fs::read_to_string(all.join(language)).unwrap();
        serde_json::from_str(&all).unwrap()
    };
    let (english, german) = (read("en.json"), read("de.json"));
    let told = english
        .into_iter()
        .filter(|(key, _)| key.starts_with("history."));
    told.map(|(key, english)| (english, german[&key].clone()))
        .collect()
}

/// Every known event, alone and folded, in the feed and on the issue itself. A person, an issue
/// or a thing that this reader does not see has its German word too.
#[test]
fn every_event_has_its_german() {
    let words = german();
    for (event, english) in examples() {
        for reader in [FEED, ON_Z12] {
            let unseen = Event {
                actor: id(PRIVATE),
                ..event.clone()
            };
            let reader = German {
                reader: &reader,
                words: &words,
            };
            for all in [
                sentence(&event, &reader),
                sentence(&unseen, &reader),
                folded(&[event.clone(), event.clone()], &reader),
                folded(&[event.clone(), unseen.clone()], &reader),
            ] {
                let said = plain(&all);
                assert!(!said.contains('{') && said != english, "{said}");
            }
        }
    }
}

/// The German has no slot that the English does not fill, and nothing in the source is left out.
#[test]
fn the_german_of_the_history_fits_its_source() {
    let words = german();
    let slots = |text: &str| -> BTreeSet<String> {
        let all = text.split('{').skip(1);
        all.map(|slot| slot.split('}').next().unwrap().to_owned())
            .collect()
    };
    let source = include_str!("../src/history.rs");
    for (english, german) in &words {
        assert!(
            source.contains(&format!("{english:?}")),
            "nobody says “{english}”"
        );
        // These come from the event itself and are always there.
        let mut known = slots(english);
        known.extend(["actor", "it", "of", "on", "to", "from"].map(String::from));
        assert!(slots(german).is_subset(&known), "{german}");
    }
    let code = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"));
    let texts = code.flat_map(|line| line.split('"').skip(1).step_by(2));
    for text in texts.filter(|text| text.contains("{actor}") || text.contains("{n}")) {
        assert!(words.contains_key(text), "no key `history.*` says “{text}”");
    }
}
