//! What happened, as one plain sentence. The app, the phone and Slack draw the same parts, each
//! in its own way.
//!
//! No text is ever copied out of a change: a title, a comment or a name comes only from
//! [`Names`], which holds what this reader may see. The one exception is the name of a vault
//! key, and only the members of its collection ever receive that event.

use crate::{Change, Date, Event, Id, Ref, Status};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// Who did it.
    Actor {
        id: Id,
        name: String,
    },
    Text(String),
    /// An issue the reader may see.
    Issue {
        id: Id,
        number: u32,
    },
    Person {
        id: Id,
        name: String,
    },
    Status(Status),
    Day(Date),
}

/// What the reader of a sentence may see.
pub trait Names {
    fn person(&self, id: Id) -> Option<String>;
    /// The number of an issue.
    fn issue(&self, id: Id) -> Option<u32>;
    /// The name of a `project`, `milestone`, `cycle`, `label`, `saved_view`, `page`, `contact`,
    /// `connector` or `key_collection`.
    fn name(&self, kind: &str, id: Id) -> Option<String>;
    /// The issue whose history is on screen. Its sentences say "it".
    fn open(&self) -> Option<Id> {
        None
    }
    /// A template or a word in the reader's language. The `{slots}` keep their names.
    fn say(&self, english: &'static str) -> &'static str {
        english
    }
}

/// The word a person reads for a status.
pub fn status_word(status: Status) -> &'static str {
    match status {
        Status::Triage => "Triage",
        Status::Backlog => "Backlog",
        Status::Todo => "Todo",
        Status::InProgress => "Working",
        Status::InReview => "In review",
        Status::Done => "Done",
        Status::Canceled => "Canceled",
    }
}

/// The sentence as bare text, with days like `Fri 9 Jan`.
pub fn plain(parts: &[Part]) -> String {
    parts
        .iter()
        .map(|part| match part {
            Part::Actor { name, .. } | Part::Person { name, .. } | Part::Text(name) => name.clone(),
            Part::Issue { number, .. } => format!("Z-{number}"),
            Part::Status(s) => status_word(*s).into(),
            Part::Day(d) => d.format("%a %-d %b").to_string(),
        })
        .collect()
}

/// One event as one sentence. An operation this build does not know reads `changed this`.
pub fn sentence(event: &Event, names: &dyn Names) -> Vec<Part> {
    let l = Line { event, names };
    let kind = l.about().map(|a| a.0);
    match event.op.as_str() {
        // A suggestion changed nothing yet, whatever operation it asks for.
        op if kind == Some("proposal") && !matches!(op, "proposal.resolve" | "sweep.proposal") => {
            l.suggested(op)
        }
        "event.undo" => l.undone(),
        "issue.create" => l.say("{actor} created {it}", &[]),
        "issue.update" | "issue.transition" => l.edited(),
        "issue.relate" => l.related(),
        "issue.comment" => l.commented(),
        "proposal.resolve" => l.resolved(),
        "project.save" | "milestone.save" | "cycle.save" | "label.save" | "view.save"
        | "contact.save" => l.saved(),
        "note.save" => l.note(),
        "page.save" => l.page(),
        "fact.record" => l.say("{actor} recorded a fact", &[]),
        "graph.link" if l.after("removed") == Some(&Value::Bool(true)) => {
            l.say("{actor} removed a link in the wiki", &[])
        }
        "graph.link" => l.say("{actor} linked two things in the wiki", &[]),
        "memory.embed" => l.say("{actor} updated the search index", &[]),
        "session.beat" => l.say("{actor} checked in", &[]),
        "request.ask" => l.say("{actor} asked a question", &[]),
        "request.handoff" => l.say("{actor} handed work over", &[]),
        "request.claim" => l.say("{actor} took on handed-over work", &[]),
        "request.answer" => l.answered(),
        "request.takeover" => l.say("{actor} asked a person to take over", &[]),
        "request.deliver" => l.say("{actor} delivered the result", &[]),
        "request.stop" => l.say("{actor} stopped a request", &[]),
        "request.ack" => l.say("{actor} marked an answer as read", &[]),
        "key.collection" => {
            let thing = l.thing("key_collection");
            l.say("{actor} saved {thing}", &[("thing", thing)])
        }
        "key.set" => l.key_set(),
        "key.request" | "key.grant" => l.access(),
        "key.extend" => l.lease(
            "{actor} gave {person} more time to use keys",
            "{actor} gave more time to use keys",
        ),
        "key.revoke" => l.lease(
            "{actor} ended key access for {person}",
            "{actor} ended access to keys",
        ),
        "key.redeem" => {
            let n = l.after("redeemed").and_then(Value::as_array);
            l.count(
                n.map_or(1, Vec::len),
                "{actor} used a key",
                "{actor} used {n} keys",
            )
        }
        "key.receive" => l.say("{actor} received a one-time secret", &[]),
        "key.ssh" => l.say("{actor} added an SSH key", &[]),
        "connector.save" => l.connector(),
        "connection.create" => l.say("{actor} connected a new app or agent", &[]),
        "connection.revoke" => l.say("{actor} disconnected an app or agent", &[]),
        "migrate.v1" => {
            let n = l.after("imported").and_then(Value::as_u64);
            l.count(
                n.map_or(0, |n| n as usize),
                "{actor} brought 1 entry over from the old Zack",
                "{actor} brought {n} entries over from the old Zack",
            )
        }
        // The server did these on its own. Nobody is named, because nobody acted.
        "sweep.backlog" => l.say(
            "Zack canceled {it} after a week in the backlog without a renewal",
            &[],
        ),
        "sweep.proposal" => l.say("A suggestion expired because nobody decided on it", &[]),
        "sweep.lease" => l.say("Access to keys ran out", &[]),
        "sweep.credential" => l.say("A one-time secret expired before anybody picked it up", &[]),
        "sweep.request" if l.after("state").and_then(Value::as_str) == Some("fallback") => l.say(
            "Nobody answered a question in time, so the backup answer counts",
            &[],
        ),
        "sweep.request" => l.say("A request ran out of time", &[]),
        _ => l.say("{actor} changed this", &[]),
    }
}

/// The one line that stands for several events of one actor, until it is unfolded.
pub fn folded(events: &[Event], names: &dyn Names) -> Vec<Part> {
    let Some(first) = events.first() else {
        return vec![];
    };
    if events.len() == 1 {
        return sentence(first, names);
    }
    let l = Line {
        event: first,
        names,
    };
    let template = if events.iter().all(|e| e.op == "issue.comment") {
        "{actor} added {n} comments"
    } else if events.iter().all(|e| e.op.starts_with("sweep.")) {
        "Zack made {n} changes"
    } else {
        "{actor} made {n} changes"
    };
    l.say(template, &[("n", text(events.len().to_string()))])
}

/// Fields that move along with others and say nothing on their own.
const QUIET: [&str; 5] = ["expires_at", "evidence", "number", "creator", "updated_at"];
/// The first of these that changed names the sentence.
const ORDER: [&str; 17] = [
    "status",
    "archived",
    "archived_at",
    "assignee",
    "due_on",
    "planned_on",
    "priority",
    "title",
    "body",
    "project",
    "milestone",
    "cycle",
    "labels",
    "parent",
    "scope",
    "stand",
    "side",
];

fn text(value: impl Into<String>) -> Part {
    Part::Text(value.into())
}

fn id_of(value: &Value) -> Option<Id> {
    value.as_str()?.parse().ok()
}

fn ids(value: Option<&Value>) -> Vec<Id> {
    value
        .and_then(Value::as_array)
        .map(|all| all.iter().filter_map(id_of).collect())
        .unwrap_or_default()
}

/// A date, or the date of a time.
fn day(value: &Value) -> Option<Date> {
    value.as_str()?.get(..10)?.parse().ok()
}

struct Line<'a> {
    event: &'a Event,
    names: &'a dyn Names,
}

impl Line<'_> {
    /// Fill a template. `{actor}`, `{it}` and `{on}`-like slots are always there.
    fn say(&self, template: &'static str, slots: &[(&str, Part)]) -> Vec<Part> {
        let mut parts: Vec<Part> = vec![];
        let mut push = |part: Part| match (parts.last_mut(), part) {
            (Some(Part::Text(last)), Part::Text(next)) => last.push_str(&next),
            (_, Part::Text(next)) if next.is_empty() => {}
            (_, part) => parts.push(part),
        };
        let mut rest = self.names.say(template);
        while let Some((before, after)) = rest.split_once('{') {
            let Some((slot, after)) = after.split_once('}') else {
                break;
            };
            push(text(before));
            rest = after;
            match slot {
                "actor" => push(self.actor()),
                "it" => push(self.it()),
                // " on Z-12", and nothing when Z-12 is the issue on screen.
                "of" | "on" | "to" | "from" => {
                    if let Some(id) = self.target().filter(|id| self.names.open() != Some(*id)) {
                        push(text(self.names.say(match slot {
                            "of" => " of ",
                            "on" => " on ",
                            "to" => " to ",
                            _ => " from ",
                        })));
                        push(self.issue(id));
                    }
                }
                name => {
                    if let Some((_, part)) = slots.iter().find(|s| s.0 == name) {
                        push(part.clone());
                    }
                }
            }
        }
        push(text(rest));
        parts
    }

    fn count(&self, n: usize, one: &'static str, many: &'static str) -> Vec<Part> {
        let template = if n == 1 { one } else { many };
        self.say(template, &[("n", text(n.to_string()))])
    }

    fn actor(&self) -> Part {
        let id = self.event.actor;
        match self.names.person(id) {
            Some(name) => Part::Actor { id, name },
            None => text(self.names.say("Someone")),
        }
    }

    fn person(&self, id: Id) -> Part {
        match self.names.person(id) {
            Some(name) => Part::Person { id, name },
            None => text(self.names.say("someone")),
        }
    }

    fn issue(&self, id: Id) -> Part {
        if self.names.open() == Some(id) {
            return text(self.names.say("it"));
        }
        match self.names.issue(id) {
            Some(number) => Part::Issue { id, number },
            None => text(self.names.say("a private issue")),
        }
    }

    /// The kind and id of what the event is mainly about.
    fn about(&self) -> Option<(&str, Id)> {
        self.event.subjects.iter().find_map(|r| match r {
            Ref::Object { kind, id } => Some((kind.as_str(), *id)),
            _ => None,
        })
    }

    /// The issue the event is about. A comment names its issue second.
    fn target(&self) -> Option<Id> {
        self.event.subjects.iter().find_map(|r| match r {
            Ref::Object { kind, id } if kind == "issue" => Some(*id),
            _ => None,
        })
    }

    fn it(&self) -> Part {
        match self.target() {
            Some(id) => self.issue(id),
            None => text(self.names.say("an issue")),
        }
    }

    fn change(&self, field: &str) -> Option<&Change> {
        self.event.changes.iter().find(|c| c.field == field)
    }

    fn after(&self, field: &str) -> Option<&Value> {
        self.change(field)?.after.as_ref().filter(|v| !v.is_null())
    }

    fn before(&self, field: &str) -> Option<&Value> {
        self.change(field)?.before.as_ref().filter(|v| !v.is_null())
    }

    /// The field appeared with this event, so the record did too.
    fn new_field(&self, field: &str) -> bool {
        self.before(field).is_none() && self.after(field).is_some()
    }

    fn edited(&self) -> Vec<Part> {
        let rank = |c: &&Change| ORDER.iter().position(|f| *f == c.field).unwrap_or(99);
        let mut changes: Vec<&Change> = self
            .event
            .changes
            .iter()
            .filter(|c| !QUIET.contains(&c.field.as_str()))
            .collect();
        changes.sort_by_key(rank);
        let Some(first) = changes.first() else {
            return self.say(
                if self.change("expires_at").is_some() {
                    "{actor} kept {it} in the backlog for another week"
                } else if self.change("evidence").is_some() {
                    "{actor} added proof to {it}"
                } else {
                    "{actor} saved {it} without changing it"
                },
                &[],
            );
        };
        let mut parts = self.field(first);
        if changes.len() > 1 {
            let more = self.count(
                changes.len() - 1,
                " and made 1 more change",
                " and made {n} more changes",
            );
            match (parts.last_mut(), more.first()) {
                (Some(Part::Text(last)), Some(Part::Text(next))) => last.push_str(next),
                _ => parts.extend(more),
            }
        }
        parts
    }

    fn field(&self, change: &Change) -> Vec<Part> {
        let field = change.field.as_str();
        let (before, after) = (self.before(field), self.after(field));
        let say = |template| self.say(template, &[]);
        let word = |english| text(self.names.say(english));
        match field {
            "status" => match after.and_then(|v| serde_json::from_value(v.clone()).ok()) {
                Some(s) => self.say(
                    "{actor} moved {it} to {status}",
                    &[("status", Part::Status(s))],
                ),
                None => say("{actor} changed the status{of}"),
            },
            "archived" | "archived_at" => match after {
                None | Some(Value::Bool(false)) => say("{actor} restored {it}"),
                _ => say("{actor} archived {it}"),
            },
            "assignee" => match (before.and_then(id_of), after.and_then(id_of)) {
                (_, Some(p)) if p == self.event.actor => say("{actor} took {it} on"),
                (_, Some(p)) => self.say(
                    "{actor} gave {it} to {person}",
                    &[("person", self.person(p))],
                ),
                (Some(p), None) if p == self.event.actor => say("{actor} stepped back from {it}"),
                (Some(p), None) => self.say(
                    "{actor} took {it} away from {person}",
                    &[("person", self.person(p))],
                ),
                (None, None) => say("{actor} left {it} with nobody assigned"),
            },
            "due_on" => match after.and_then(day) {
                Some(d) if before.is_none() => self.say(
                    "{actor} set the due date{of} to {day}",
                    &[("day", Part::Day(d))],
                ),
                Some(d) => self.say(
                    "{actor} changed the due date{of} to {day}",
                    &[("day", Part::Day(d))],
                ),
                None => say("{actor} removed the due date{of}"),
            },
            "planned_on" => match after.and_then(day) {
                Some(d) => self.say("{actor} planned {it} for {day}", &[("day", Part::Day(d))]),
                None => say("{actor} removed the planned day{of}"),
            },
            "priority" => {
                let level = match after.and_then(Value::as_str) {
                    Some("urgent") => "Urgent",
                    Some("high") => "High",
                    Some("medium") => "Medium",
                    Some("low") => "Low",
                    _ => return say("{actor} removed the priority{of}"),
                };
                self.say(
                    "{actor} set the priority{of} to {level}",
                    &[("level", word(level))],
                )
            }
            "title" => say("{actor} renamed {it}"),
            "body" if before.is_none() => say("{actor} added a description{to}"),
            "body" if after.is_none() => say("{actor} removed the description{from}"),
            "body" => say("{actor} edited the description{of}"),
            "project" => match after.and_then(id_of) {
                Some(id) => self.say(
                    "{actor} moved {it} to {thing}",
                    &[("thing", self.named("project", id))],
                ),
                None => say("{actor} took {it} out of its project"),
            },
            "milestone" => match after.and_then(id_of) {
                Some(id) => self.say(
                    "{actor} added {it} to {thing}",
                    &[("thing", self.named("milestone", id))],
                ),
                None => say("{actor} took {it} out of its milestone"),
            },
            "cycle" => match after.and_then(id_of) {
                Some(id) => self.say(
                    "{actor} planned {it} for {thing}",
                    &[("thing", self.named("cycle", id))],
                ),
                None => say("{actor} took {it} out of its cycle"),
            },
            "labels" => self.labels(ids(before), ids(after)),
            "parent" => match after.and_then(id_of) {
                Some(id) => self.say(
                    "{actor} made {it} a sub-issue of {other}",
                    &[("other", self.issue(id))],
                ),
                None => say("{actor} made {it} a separate issue again"),
            },
            "scope" if after.and_then(Value::as_str) == Some("private") => {
                say("{actor} made {it} private")
            }
            "scope" => say("{actor} shared {it} with everyone in the workspace"),
            "stand" => say("{actor} updated the progress notes{of}"),
            "side" => match after.and_then(Value::as_str) {
                Some("sales") => say("{actor} moved {it} to Sales"),
                Some("produkt") => say("{actor} moved {it} to Product"),
                _ => say("{actor} took {it} out of Sales and Product"),
            },
            _ => say("{actor} changed {it}"),
        }
    }

    fn labels(&self, before: Vec<Id>, after: Vec<Id>) -> Vec<Part> {
        let added: Vec<Id> = after
            .iter()
            .filter(|l| !before.contains(l))
            .copied()
            .collect();
        let removed: Vec<Id> = before
            .iter()
            .filter(|l| !after.contains(l))
            .copied()
            .collect();
        let one = |id: Id, named, unnamed| match self.names.name("label", id) {
            Some(name) => self.say(named, &[("name", text(name))]),
            None => self.say(unnamed, &[]),
        };
        match (added.as_slice(), removed.as_slice()) {
            ([id], []) => one(
                *id,
                "{actor} added the label {name}{to}",
                "{actor} added a label{to}",
            ),
            ([], [id]) => one(
                *id,
                "{actor} removed the label {name}{from}",
                "{actor} removed a label{from}",
            ),
            (many, []) if !many.is_empty() => self.count(
                many.len(),
                "{actor} added a label{to}",
                "{actor} added {n} labels{to}",
            ),
            ([], many) if !many.is_empty() => self.count(
                many.len(),
                "{actor} removed a label{from}",
                "{actor} removed {n} labels{from}",
            ),
            _ => self.say("{actor} changed the labels{of}", &[]),
        }
    }

    fn commented(&self) -> Vec<Part> {
        if self.change("pr").is_some() {
            return self.say("{actor} commented{on} and linked a pull request", &[]);
        }
        let template = match (self.before("body"), self.after("body")) {
            (Some(_), Some(_)) => "{actor} edited a comment{on}",
            (Some(_), None) => "{actor} removed a comment{from}",
            _ => "{actor} commented{on}",
        };
        self.say(template, &[])
    }

    fn related(&self) -> Vec<Part> {
        let edge = self.after("relation").or(self.before("relation"));
        let end = |name: &str| edge.and_then(|e| e.get(name)).and_then(id_of);
        let (Some(from), Some(to)) = (end("from"), end("to")) else {
            return self.say("{actor} changed a link between two issues", &[]);
        };
        let removed = self.after("relation").is_none();
        // The sentence starts from the issue on screen.
        let reversed = self.names.open() == Some(to);
        let (it, other) = if reversed { (to, from) } else { (from, to) };
        let template = match (
            edge.and_then(|e| e.get("relation")).and_then(Value::as_str),
            removed,
            reversed,
        ) {
            (Some("blocks"), false, false) => "{actor} marked {one} as blocking {other}",
            (Some("blocks"), false, true) => "{actor} marked {one} as blocked by {other}",
            (Some("blocks"), true, false) => "{actor} said {one} no longer blocks {other}",
            (Some("blocks"), true, true) => "{actor} said {other} no longer blocks {one}",
            (Some("duplicate"), false, false) => "{actor} marked {one} as a duplicate of {other}",
            (Some("duplicate"), false, true) => "{actor} marked {other} as a duplicate of {one}",
            (Some("duplicate"), true, false) => "{actor} said {one} is not a duplicate of {other}",
            (Some("duplicate"), true, true) => "{actor} said {other} is not a duplicate of {one}",
            (_, false, _) => "{actor} linked {one} to {other}",
            (_, true, _) => "{actor} removed the link between {one} and {other}",
        };
        self.say(
            template,
            &[("one", self.issue(it)), ("other", self.issue(other))],
        )
    }

    fn undone(&self) -> Vec<Part> {
        let say = |template| self.say(template, &[]);
        let edge = self.before("relation").or(self.after("relation"));
        let end = |name: &str| edge.and_then(|e| e.get(name)).and_then(id_of);
        if let (Some(from), Some(to)) = (end("from"), end("to")) {
            let (one, other) = if self.names.open() == Some(to) {
                (to, from)
            } else {
                (from, to)
            };
            return self.say(
                "{actor} undid a link between {one} and {other}",
                &[("one", self.issue(one)), ("other", self.issue(other))],
            );
        }
        match self.about().map(|a| a.0) {
            Some("issue") => {}
            Some("comment") => return say("{actor} took back a comment"),
            Some("page") if self.before("title").is_some() && self.after("title").is_none() => {
                return say("{actor} undid creating a wiki page");
            }
            Some(kind) => {
                let thing = text(self.names.say(one_of(kind)));
                return self.say("{actor} undid a change to {thing}", &[("thing", thing)]);
            }
            None => return say("{actor} undid a change"),
        }
        if self.before("title").is_some() && self.after("title").is_none() {
            return say("{actor} undid creating {it}");
        }
        if let Some(s) = self
            .after("status")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
        {
            return self.say(
                "{actor} undid a change and put {it} back to {status}",
                &[("status", Part::Status(s))],
            );
        }
        if self.change("assignee").is_some() {
            return match self.after("assignee").and_then(id_of) {
                Some(p) => self.say(
                    "{actor} undid a change and gave {it} back to {person}",
                    &[("person", self.person(p))],
                ),
                None => say("{actor} undid assigning {it}"),
            };
        }
        if self.change("due_on").is_some() {
            return match self.after("due_on").and_then(day) {
                Some(d) => self.say(
                    "{actor} undid a change, so the due date{of} is {day} again",
                    &[("day", Part::Day(d))],
                ),
                None => say("{actor} undid setting the due date{of}"),
            };
        }
        say("{actor} undid a change{on}")
    }

    fn suggested(&self, op: &str) -> Vec<Part> {
        let template = match op {
            "issue.create" => "{actor} suggested a new issue",
            "issue.update" | "issue.transition" => "{actor} suggested a change to an issue",
            "page.save" => "{actor} suggested a change to a wiki page",
            "project.save" => "{actor} suggested a change to a project",
            "label.save" => "{actor} suggested a change to a label",
            _ => "{actor} made a suggestion",
        };
        self.say(template, &[])
    }

    fn resolved(&self) -> Vec<Part> {
        let template = match self.after("state").and_then(Value::as_str) {
            Some("accepted") => "{actor} accepted a suggestion",
            Some("rejected") => "{actor} turned down a suggestion",
            _ => "{actor} decided on a suggestion",
        };
        self.say(template, &[])
    }

    /// "the project Website", or "a project" when the reader may not see it.
    fn named(&self, kind: &str, id: Id) -> Part {
        match self.names.name(kind, id) {
            Some(name) => text(format!("{} {name}", self.names.say(the(kind)))),
            None => text(self.names.say(one_of(kind))),
        }
    }

    /// The same for what the event is about.
    fn thing(&self, kind: &str) -> Part {
        match self.event.subjects.iter().find_map(|r| match r {
            Ref::Object { kind: k, id } if k == kind => Some(*id),
            _ => None,
        }) {
            Some(id) => self.named(kind, id),
            None => text(self.names.say(one_of(kind))),
        }
    }

    fn saved(&self) -> Vec<Part> {
        let kind = self.about().map_or(
            match self.event.op.as_str() {
                "view.save" => "saved_view",
                op => op.split('.').next().unwrap_or(op),
            },
            |a| a.0,
        );
        let thing = self.thing(kind);
        let say = |template| self.say(template, &[("thing", thing.clone())]);
        if self.new_field("name") {
            return say(match kind {
                "contact" => "{actor} added {thing}",
                "saved_view" => "{actor} saved {thing}",
                _ => "{actor} created {thing}",
            });
        }
        if self.change("archived").is_some() {
            return say(match self.after("archived") {
                Some(Value::Bool(true)) => "{actor} archived {thing}",
                _ => "{actor} restored {thing}",
            });
        }
        if let Some(health) = self.change("health").and_then(|c| c.after.as_ref()) {
            return say(match health.as_str() {
                Some("on_track") => "{actor} marked {thing} as on track",
                Some("at_risk") => "{actor} marked {thing} as at risk",
                Some("off_track") => "{actor} marked {thing} as off track",
                _ => "{actor} cleared the health of {thing}",
            });
        }
        for field in ["target_date", "due_on"] {
            if self.change(field).is_some() {
                return match self.after(field).and_then(day) {
                    Some(d) => self.say(
                        "{actor} moved the date of {thing} to {day}",
                        &[("thing", thing.clone()), ("day", Part::Day(d))],
                    ),
                    None => say("{actor} removed the date of {thing}"),
                };
            }
        }
        if self.change("start").is_some() || self.change("end").is_some() {
            return say("{actor} changed the dates of {thing}");
        }
        if let Some(stage) = self.after("stage").and_then(Value::as_str) {
            return say(match stage {
                "lead" => "{actor} marked {thing} as a lead",
                "talking" => "{actor} marked {thing} as in talks",
                "offer" => "{actor} marked {thing} as having an offer",
                "won" => "{actor} marked {thing} as won",
                "lost" => "{actor} marked {thing} as lost",
                _ => "{actor} changed {thing}",
            });
        }
        say(if self.change("name").is_some() {
            "{actor} renamed {thing}"
        } else {
            "{actor} changed {thing}"
        })
    }

    fn note(&self) -> Vec<Part> {
        let thing = self.thing("contact");
        let template = if self.after("archived") == Some(&Value::Bool(true)) {
            "{actor} removed a note from {thing}"
        } else if self.new_field("text") {
            "{actor} wrote a note about {thing}"
        } else {
            "{actor} edited a note about {thing}"
        };
        self.say(template, &[("thing", thing)])
    }

    fn page(&self) -> Vec<Part> {
        let thing = self.thing("page");
        let template = if self.new_field("title") {
            "{actor} created {thing}"
        } else if self.after("scope").and_then(Value::as_str) == Some("private") {
            "{actor} made {thing} private"
        } else {
            "{actor} edited {thing}"
        };
        self.say(template, &[("thing", thing)])
    }

    fn answered(&self) -> Vec<Part> {
        if let Some(d) = self.after("snoozed_until").and_then(day) {
            return self.say(
                "{actor} put a request off until {day}",
                &[("day", Part::Day(d))],
            );
        }
        let template = match self.after("state").and_then(Value::as_str) {
            Some("answered") => "{actor} answered a question",
            Some("approved") => "{actor} approved a request",
            Some("rejected") => "{actor} said no to a request",
            Some("released") => "{actor} let handed-over work go ahead",
            _ => "{actor} replied to a request",
        };
        self.say(template, &[])
    }

    fn key_set(&self) -> Vec<Part> {
        let key = self.after("key_ref");
        let Some(name) = key.and_then(|k| k.get("ref")).and_then(Value::as_str) else {
            return self.say("{actor} saved a key", &[]);
        };
        let first = key.and_then(|k| k.get("version")).and_then(Value::as_str) == Some("1");
        self.say(
            if first {
                "{actor} added the key {name}"
            } else {
                "{actor} saved a new value for the key {name}"
            },
            &[("name", text(name))],
        )
    }

    fn access(&self) -> Vec<Part> {
        let access = self.after("access");
        let field = |name| access.and_then(|a| a.get(name));
        let n = field("refs").and_then(Value::as_array).map_or(1, Vec::len);
        let to = field("target").and_then(|t| t.get("actor")).and_then(id_of);
        match field("state").and_then(Value::as_str) {
            // Granted to the one who did it: nobody hands themselves anything.
            Some("approved") if to == Some(self.event.actor) => self.count(
                n,
                "{actor} got access to a key",
                "{actor} got access to {n} keys",
            ),
            Some("approved") => {
                let person = to.map_or(text(self.names.say("someone")), |p| self.person(p));
                let template = if n == 1 {
                    "{actor} gave {person} access to a key"
                } else {
                    "{actor} gave {person} access to {n} keys"
                };
                self.say(template, &[("person", person), ("n", text(n.to_string()))])
            }
            Some("rejected") => self.say("{actor} said no to a request for keys", &[]),
            _ if self.event.op == "key.grant" => {
                self.say("{actor} decided on a request for keys", &[])
            }
            _ => self.count(
                n,
                "{actor} asked for access to a key",
                "{actor} asked for access to {n} keys",
            ),
        }
    }

    fn lease(&self, named: &'static str, unnamed: &'static str) -> Vec<Part> {
        let target = self.after("lease").and_then(|l| l.get("target"));
        match target.and_then(|t| t.get("actor")).and_then(id_of) {
            Some(p) => self.say(named, &[("person", self.person(p))]),
            None => self.say(unnamed, &[]),
        }
    }

    fn connector(&self) -> Vec<Part> {
        let name = self
            .about()
            .and_then(|(_, id)| self.names.name("connector", id));
        let name = text(name.unwrap_or_else(|| self.names.say("a connected service").into()));
        let template = if self.new_field("provider") {
            "{actor} connected {name}"
        } else {
            match self.after("enabled") {
                Some(Value::Bool(false)) => "{actor} switched {name} off",
                Some(Value::Bool(true)) => "{actor} switched {name} on",
                _ => "{actor} changed the settings of {name}",
            }
        };
        self.say(template, &[("name", name)])
    }
}

/// The word before a name.
fn the(kind: &str) -> &'static str {
    match kind {
        "project" => "the project",
        "milestone" => "the milestone",
        "cycle" => "the cycle",
        "label" => "the label",
        "saved_view" => "the view",
        "page" => "the wiki page",
        "contact" => "the contact",
        "key_collection" => "the key collection",
        _ => "the entry",
    }
}

/// The words for something without a name the reader may see.
fn one_of(kind: &str) -> &'static str {
    match kind {
        "project" => "a project",
        "milestone" => "a milestone",
        "cycle" => "a cycle",
        "label" => "a label",
        "saved_view" => "a view",
        "page" => "a wiki page",
        "contact" => "a contact",
        "key_collection" => "a key collection",
        _ => "an entry",
    }
}
