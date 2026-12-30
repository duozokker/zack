//! What happened to the open issue, as the server recorded it, and the undo of one line of it.
use super::*;
use chrono::Local as Here;
use std::collections::HashSet;
use zack_i18n::worded;
use zack_proto::history::{Names, Part, folded, plain, sentence, status_word};
use zack_proto::{Event, Id};

/// Changes of one person this close to each other, and at least this many of them, are one line.
const TOGETHER: i64 = 5 * 60;
const MANY: usize = 3;

/// What was asked about the open issue. Its lines stay while a newer answer is on its way.
#[derive(Clone, Debug, Default)]
pub struct Local {
    /// The issue at the version somebody asked about it.
    pub of: Option<Remote>,
    pub events: Vec<Event>,
    /// There is more before these.
    pub more: bool,
    /// How many pages of it are wanted.
    pages: usize,
    pub failed: bool,
    /// Lines that show each of their changes, by the first of them.
    pub open: HashSet<Id>,
    /// Asked to be taken back, and the server has not said yet whether it is.
    asked: HashSet<Id>,
}

/// One line under Activity.
pub struct Line {
    pub key: String,
    pub who: String,
    /// The name at the start of `text`, if somebody did it.
    pub name: usize,
    pub text: String,
    pub at: String,
    /// The change that an undo of this line takes back.
    pub undo: Option<Id>,
    pub undone: bool,
    /// What it folds: the first change, how many, and whether they are shown.
    pub fold: Option<(Id, usize, bool)>,
    /// Belongs to the folded line above.
    pub inner: bool,
}

struct Named<'a>(&'a Db, Option<Id>);
impl Named<'_> {
    fn is(remote: &Option<Remote>, id: &str) -> bool {
        remote.as_ref().is_some_and(|r| r.id == id)
    }
}
impl Names for Named<'_> {
    fn person(&self, id: Id) -> Option<String> {
        let id = id.to_string();
        let who = self.0.who.iter().find(|w| Self::is(&w.remote, &id))?;
        Some(who.name.clone())
    }
    fn issue(&self, id: Id) -> Option<u32> {
        let i = self.0.issue(&id.to_string())?;
        i.id.rsplit('-').next()?.parse().ok()
    }
    fn issue_key(&self, id: Id) -> Option<String> {
        self.0.issue(&id.to_string()).map(|i| i.number().into())
    }
    fn name(&self, kind: &str, id: Id) -> Option<String> {
        let id = id.to_string();
        let is = |r: &Option<Remote>| Self::is(r, &id);
        let db = self.0;
        match kind {
            "project" => db.project(&id).map(|p| p.name.clone()),
            "milestone" => {
                let mut all = db.projects.iter().flat_map(Project::milestones);
                all.find(|m| m.id == id).map(|m| m.name.clone())
            }
            "cycle" => {
                let c = db.cycles.iter().find(|c| c.id == id);
                c.map(|c| c.name.clone())
            }
            "label" => {
                let l = db.labels.iter().find(|l| l.id == id);
                l.map(|l| l.name.clone())
            }
            "page" => {
                let p = db.pages.iter().find(|p| is(&p.remote));
                p.map(|p| p.name.clone())
            }
            "contact" => {
                let c = db.contacts.iter().find(|c| is(&c.remote));
                c.map(|c| c.name.clone())
            }
            "company" => db.company(&id).map(|c| c.name.clone()),
            "deal" => db.deal(&id).map(|d| d.name.clone()),
            _ => None,
        }
    }
    fn open(&self) -> Option<Id> {
        self.1
    }
    fn say(&self, english: &'static str) -> &'static str {
        zack_i18n::told(english)
    }
}
/// A status and a day in the language of this window.
fn in_words(part: Part) -> Part {
    let day = |d: chrono::NaiveDate| worded(&d.format("%a, %b %-d").to_string()).into_owned();
    match part {
        _ if zack_i18n::now() == 0 => part,
        Part::Status(s) => Part::Text(worded(status_word(s)).into_owned()),
        Part::Day(d) => Part::Text(day(d)),
        Part::Time(t) => Part::Text(day(t.with_timezone(&Here).date_naive())),
        _ => part,
    }
}

impl State {
    /// Asks what happened to the open issue, once for each of its versions.
    pub(super) fn trace(&mut self) {
        let open = self.open.as_deref().and_then(|id| self.db.issue(id));
        let want = open.filter(|i| !i.draft).and_then(|i| i.remote.clone());
        // Of a customer it is what happened to the deal: who moved it, and when.
        let deal = self.record().and_then(|r| self.db.deal(&r.id));
        let (id, rev) = deal.map(|d| (d.id.clone(), d.rev.clone())).unzip();
        let want = want.or_else(|| Some(Remote { id: id?, rev: rev? }));
        // Revision 0 is not on the server yet.
        let want = want.filter(|r| r.rev != "0");
        if self.past.of == want {
            return;
        }
        let same = |a: &Option<Remote>| a.as_ref().map(|r| &r.id) == want.as_ref().map(|r| &r.id);
        if !same(&self.past.of) {
            self.past = Local::default();
        }
        self.past.of = want;
        self.ask_past();
    }
    fn ask_past(&mut self) {
        self.past.pages = self.past.pages.max(1);
        if let (Some(live), Some(r)) = (&mut self.live, &self.past.of) {
            live.trace(r.id.clone(), self.past.pages);
        }
    }
    /// The connection is back, so what could not be loaded is asked for again.
    pub(super) fn trace_again(&mut self) {
        if self.past.failed {
            self.past.failed = false;
            self.ask_past();
        }
    }
    pub(super) fn traced(&mut self, issue: &str, found: Option<(Vec<Event>, bool)>) {
        if self.past.of.as_ref().is_none_or(|r| r.id != issue) {
            return;
        }
        match found {
            Some((events, more)) => {
                (self.past.events, self.past.more) = (events, more);
                self.past.failed = false;
            }
            None => self.past.failed = true,
        }
    }
    pub(super) fn earlier_past(&mut self) {
        self.past.pages += 1;
        self.ask_past();
    }
    pub(super) fn fold_past(&mut self, id: Id) {
        if !self.past.open.remove(&id) {
            self.past.open.insert(id);
        }
    }
    pub(super) fn undo_event(&mut self, id: Id) {
        if self.past.events.iter().any(|e| e.id == id && e.undoable) && self.past.asked.insert(id) {
            self.say(t!("state.undo_requested"), ToastAct::None);
            self.send("event.undo", None, json!({ "event_id": id }));
        }
    }

    /// The server did not take it back, so the line is as it was, below whatever is newer.
    pub(super) fn not_undone(&mut self, event: &Value) {
        let id = event.as_str().and_then(|e| e.parse().ok());
        if id.is_some_and(|id| self.past.asked.remove(&id)) {
            self.ask_past();
        }
    }

    fn line(&self, events: &[Event], inner: bool) -> Option<Line> {
        let first = events.first()?;
        let issue = self.past.of.as_ref().and_then(|r| r.id.parse().ok());
        let names = Named(&self.db, issue);
        let to = match events {
            [one] if one.op == "deal.save" => one.changes.iter().find(|c| c.field == "stage"),
            _ => None,
        };
        let to = to.and_then(|c| self.db.stage(c.after.as_ref()?.as_str()?));
        let parts = match events {
            [one] if let Some(to) = to => {
                let who = sentence(one, &names).into_iter().next();
                let words = format!(" {}", t!("crm_box.moved_to", stage = to.name.to_string()));
                who.into_iter().chain([Part::Text(words)]).collect()
            }
            [one] => sentence(one, &names),
            many => folded(many, &names),
        };
        let parts: Vec<Part> = parts.into_iter().map(in_words).collect();
        let name = match parts.first() {
            Some(Part::Actor { name, .. }) => name.len(),
            _ => 0,
        };
        let one = events.len() == 1;
        let taken = |id| self.past.events.iter().any(|e| e.inverse_of == Some(id));
        let undone = one && taken(first.id);
        let open = one && first.undoable && !undone && !self.past.asked.contains(&first.id);
        let who = self.db.lasting_person(&first.actor.to_string());
        Some(Line {
            key: first.id.to_string(),
            who: self.db.person(&who).map_or(who, |w| w.id.clone()),
            name,
            text: plain(&parts, &Here),
            at: first.at.to_rfc3339(),
            undo: open.then_some(first.id),
            undone,
            fold: (!one).then(|| (first.id, events.len(), self.past.open.contains(&first.id))),
            inner,
        })
    }
    /// The history without the comments, which stand between its lines as they were written. Newest
    /// first. `said` are the times of the comments: a fold never reaches over one.
    pub fn past_lines(&self, said: &[String]) -> Vec<Line> {
        // A new comment is there in its own words.
        let told = |e: &&Event| {
            let words = ["issue.comment", "note.save"].contains(&&*e.op);
            !words || e.inverse_of.is_some()
        };
        let events: Vec<Event> = self.past.events.iter().filter(told).cloned().collect();
        let time = |s: &String| chrono::DateTime::parse_from_rfc3339(s).ok();
        let said: Vec<_> = said.iter().filter_map(time).collect();
        let close = |a: &Event, b: &Event| {
            let between = said.iter().any(|t| b.at <= *t && *t <= a.at);
            a.actor == b.actor && (a.at - b.at).num_seconds() <= TOGETHER && !between
        };
        let mut lines = vec![];
        for group in events.chunk_by(close) {
            if group.len() < MANY {
                let each = group.iter();
                lines.extend(each.filter_map(|e| self.line(std::slice::from_ref(e), false)));
                continue;
            }
            lines.extend(self.line(group, false));
            if self.past.open.contains(&group[0].id) {
                let each = group.iter();
                lines.extend(each.filter_map(|e| self.line(std::slice::from_ref(e), true)));
            }
        }
        lines
    }
}
