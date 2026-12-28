//! What happened to an issue, undo per line, comments.
use super::*;
use crate::actions::{On, Row};
use chrono::{DateTime, Local as Here};
use rune::{Key, KeyEvent};
use std::collections::{HashMap, HashSet};
use std::iter::once;
use std::ops::Range;
use zack_proto::history::{Names, Part, folded, plain, sentence};
use zack_proto::{Change as Field, Event, Id, Ref, Time};

/// How many lines show before `Show N earlier`.
pub const SHOWN: usize = 20;
/// Changes of one actor this close to the first of them are one line.
const TOGETHER: i64 = 5 * 60;
/// Entries of the `@` list, one for each digit.
const NAMES: usize = 9;

/// Every action of this part. `Act::History` carries it.
#[derive(Clone, Debug)]
pub enum Do {
    /// The open issue came on screen, or changed since: ask what happened to it.
    Load,
    /// Show the lines before the newest ones.
    Earlier,
    /// Unfold or fold changes made together.
    Fold(String),
    /// Take one change back. Carries the event.
    Undo(String),
    /// Move in the `@` list.
    Move(i32),
    /// Take an entry of the `@` list.
    Pick(usize),
    /// The typed comment changed.
    Keep,
    /// The text goes to the clipboard.
    Copy(String),
}

/// What this part remembers while the window is open.
#[derive(Clone, Debug, Default)]
pub struct Local {
    /// The issue the questions below are about.
    pub issue: String,
    /// The pages of the latest question, newest page first.
    pub asked: Vec<Token>,
    /// The question answered last. Its lines stay while a newer one is on its way.
    pub before: Vec<Token>,
    pub earlier: bool,
    pub unfolded: HashSet<String>,
    /// The marked entry of the `@` list.
    pub at: usize,
    /// Where the typed comment is kept, and what was last written there.
    draft: String,
    written: String,
}

/// One line under Activity.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Stable while the history grows.
    pub key: String,
    /// Handle of the person or agent, empty when unknown.
    pub who: String,
    pub name: String,
    /// The whole sentence, or the text of a comment.
    pub text: String,
    /// Where the sentence names its actor.
    pub strong: Range<usize>,
    pub at: String,
    pub say: bool,
    pub undone: bool,
    /// The event an Undo on this line takes back.
    pub undo: Option<String>,
    /// The changes a folded line stands for, oldest first.
    pub parts: Vec<Line>,
}

/// What the inspector draws under Activity.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    /// Oldest first.
    pub lines: Vec<Line>,
    /// Lines that `Show N earlier` brings.
    pub earlier: usize,
    /// Why there is no history.
    pub note: Option<&'static str>,
}

/// The rows for right-click, Cmd K and keys.
pub fn rows(s: &State, on: &On) -> Vec<Row> {
    let On::Line { issue, line } = on else {
        return vec![];
    };
    let Some(issue) = s.db.issue(issue) else {
        return vec![];
    };
    let row = |id, name: &str, group, act| Row {
        id,
        name: name.into(),
        words: &[],
        keys: None,
        group,
        danger: false,
        act: Act::History(act),
        more: vec![],
    };
    let timeline = s.timeline(issue);
    let all = timeline.lines.iter().flat_map(|l| once(l).chain(&l.parts));
    let Some(found) = all.into_iter().find(|l| l.key == *line) else {
        return vec![];
    };
    let mut rows = vec![];
    if found.say {
        rows.push(row(
            "comment.copy",
            "Copy comment",
            3,
            Do::Copy(found.text.clone()),
        ));
    }
    if let Some(event) = found.undo.clone().filter(|_| issue.remote.is_some()) {
        rows.push(row("change.undo", "Undo this change", 1, Do::Undo(event)));
    }
    rows
}

/// The words of the server's ids, from the replica.
struct Named<'a> {
    db: &'a Db,
    open: Option<Id>,
}

fn is(remote: &Option<Remote>, id: &str) -> bool {
    remote.as_ref().is_some_and(|r| r.id == id)
}

impl Named<'_> {
    fn handle(&self, id: Id) -> Option<&Who> {
        let id = id.to_string();
        self.db.who.iter().find(|w| is(&w.remote, &id))
    }
}

impl Names for Named<'_> {
    fn person(&self, id: Id) -> Option<String> {
        self.handle(id).map(|w| w.name.clone())
    }
    fn issue(&self, id: Id) -> Option<u32> {
        let id = id.to_string();
        let found = self.db.issues.iter().find(|i| is(&i.remote, &id))?;
        found.id.rsplit('-').next()?.parse().ok()
    }
    fn name(&self, kind: &str, id: Id) -> Option<String> {
        let id = id.to_string();
        let db = self.db;
        match kind {
            "project" => db
                .projects
                .iter()
                .find(|p| is(&p.remote, &id))
                .map(|p| p.name.clone()),
            "milestone" => db
                .projects
                .iter()
                .flat_map(|p| p.ms.iter().chain(&p.undated))
                .find(|m| is(&m.remote, &id))
                .map(|m| m.name.clone()),
            "cycle" => db
                .cycles
                .iter()
                .find(|c| is(&c.remote, &id))
                .map(|c| c.name.clone()),
            "label" => db
                .label_ids
                .iter()
                .find(|(_, v)| **v == id)
                .map(|(name, _)| name.clone()),
            "saved_view" => db
                .views
                .iter()
                .find(|v| is(&v.remote, &id))
                .map(|v| v.name.clone()),
            "page" => db
                .pages
                .iter()
                .find(|p| is(&p.remote, &id))
                .map(|p| p.name.clone()),
            "contact" => db
                .contacts
                .iter()
                .find(|c| is(&c.remote, &id))
                .map(|c| c.name.clone()),
            _ => None,
        }
    }
    fn open(&self) -> Option<Id> {
        self.open
    }
}

/// `14:02` today, `8 Jan` this year, `8 Jan 2025` before.
fn clock(at: Time, now: DateTime<Here>) -> String {
    let at = at.with_timezone(&Here);
    let day = at.date_naive();
    if day == now.date_naive() {
        at.format("%H:%M").to_string()
    } else if at.format("%Y").to_string() == now.format("%Y").to_string() {
        at.format("%-d %b").to_string()
    } else {
        at.format("%-d %b %Y").to_string()
    }
}

/// The text of a comment this event added.
fn added(event: &Event) -> Option<&str> {
    if event.op != "issue.comment"
        || event
            .changes
            .iter()
            .any(|c| matches!(&c.subject, Ref::Object { kind, .. } if kind == "pr_link"))
    {
        return None;
    }
    let text = |c: &&Field| {
        c.field == "body"
            && c.before.is_none()
            && matches!(&c.subject, Ref::Object { kind, .. } if kind == "comment")
    };
    event.changes.iter().find(text)?.after.as_ref()?.as_str()
}

/// Comments from the replica and changes from the server in one list, oldest first. `events` come
/// as the server sends them, newest first. A comment stands where its event stands. One without
/// stays between its neighbours, and comes last when none with an event follows it.
pub fn lines(db: &Db, issue: &Issue, events: &[Event], now: DateTime<Here>) -> Vec<Line> {
    let names = Named {
        db,
        open: issue.remote.as_ref().and_then(|r| r.id.parse().ok()),
    };
    // The replica keeps the newest first.
    let comments: Vec<&Activity> = issue.act.iter().filter(|a| a.say).rev().collect();
    let events: Vec<&Event> = events.iter().rev().collect();

    let mut place: Vec<Option<usize>> = vec![None; comments.len()];
    let mut taken = vec![false; events.len()];
    for (c, comment) in comments.iter().enumerate() {
        let found = events.iter().enumerate().position(|(n, e)| {
            !taken[n]
                && added(e) == Some(comment.text.as_str())
                && names.handle(e.actor).is_some_and(|w| w.id == comment.who)
        });
        if let Some(n) = found {
            (place[c], taken[n]) = (Some(n), true);
        }
    }

    let comment = |c: usize, at: Option<Time>| {
        let a = comments[c];
        Line {
            key: format!("comment-{c}"),
            who: a.who.clone(),
            name: db.name(&a.who).to_string(),
            text: a.text.clone(),
            strong: 0..0,
            at: at.map_or_else(|| a.at.clone(), |at| clock(at, now)),
            say: true,
            undone: false,
            undo: None,
            parts: vec![],
        }
    };
    // The handle whose badge a sentence gets.
    let badge = |id: Option<Id>| {
        id.and_then(|id| names.handle(id))
            .map(|w| w.id.clone())
            .unwrap_or_default()
    };
    let change = |e: &Event| {
        let parts = sentence(e, &names);
        let (id, name, strong) = actor(&parts);
        Line {
            key: e.id.to_string(),
            name,
            strong,
            who: badge(id),
            text: plain(&parts, &Here),
            at: clock(e.at, now),
            say: false,
            undone: events.iter().any(|u| u.inverse_of == Some(e.id)),
            undo: e.undoable.then(|| e.id.to_string()),
            parts: vec![],
        }
    };

    // Comments without an event, by the comment they follow. `None` follows nothing placed.
    let mut after: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut first: Vec<usize> = vec![];
    let mut unsent: Vec<usize> = vec![];
    let mut last = None;
    for (c, at) in place.iter().enumerate() {
        match at {
            Some(n) => last = Some(*n),
            None => match last {
                // Nothing placed follows: not sent yet, so it is the newest there is.
                Some(n) if place[c..].iter().any(Option::is_some) => {
                    after.entry(n).or_default().push(c)
                }
                Some(_) => unsent.push(c),
                None => first.push(c),
            },
        }
    }
    let placed = last.is_some();

    let mut out: Vec<Line> = vec![];
    if placed {
        out.extend(first.iter().map(|c| comment(*c, None)));
    }
    // Changes of one actor that wait to become one line.
    let mut run: Vec<&Event> = vec![];
    let flush = |run: &mut Vec<&Event>, out: &mut Vec<Line>| {
        match run.len() {
            0 => {}
            1 => out.push(change(run[0])),
            _ => {
                let together: Vec<Event> = run.iter().map(|e| (*e).clone()).collect();
                let parts = folded(&together, &names);
                let (id, name, strong) = actor(&parts);
                out.push(Line {
                    key: format!("fold-{}", run[0].id),
                    name,
                    strong,
                    who: badge(id),
                    text: plain(&parts, &Here),
                    at: clock(run[run.len() - 1].at, now),
                    say: false,
                    undone: false,
                    undo: None,
                    parts: run.iter().map(|e| change(e)).collect(),
                });
            }
        }
        run.clear();
    };
    for (n, e) in events.iter().enumerate() {
        if taken[n] {
            flush(&mut run, &mut out);
            if let Some(c) = place.iter().position(|p| *p == Some(n)) {
                out.push(comment(c, Some(e.at)));
            }
        } else {
            if run
                .first()
                .is_some_and(|f| f.actor != e.actor || (e.at - f.at).num_seconds() > TOGETHER)
            {
                flush(&mut run, &mut out);
            }
            run.push(e);
        }
        if let Some(later) = after.get(&n) {
            flush(&mut run, &mut out);
            out.extend(later.iter().map(|c| comment(*c, None)));
        }
    }
    flush(&mut run, &mut out);
    if !placed {
        out.extend(first.iter().map(|c| comment(*c, None)));
    }
    out.extend(unsent.iter().map(|c| comment(*c, None)));
    out
}

/// Who a sentence is about: its actor, the name as it reads and where it stands. A sentence
/// without one, such as a sweep's, gets no badge and nothing bold.
fn actor(parts: &[Part]) -> (Option<Id>, String, Range<usize>) {
    let found = parts.iter().enumerate().find_map(|(n, part)| match part {
        Part::Actor { id, name } => {
            let start = plain(&parts[..n], &Here).len();
            Some((Some(*id), name.clone(), start..start + name.len()))
        }
        _ => None,
    });
    found.unwrap_or_default()
}

/// The log of this device, for an issue no server knows: the demo.
fn local(db: &Db, issue: &Issue) -> Vec<Line> {
    issue
        .act
        .iter()
        .enumerate()
        .rev()
        .map(|(n, a)| {
            let name = db.name(&a.who).to_string();
            Line {
                key: format!("{n}"),
                who: a.who.clone(),
                strong: if a.say { 0..0 } else { 0..name.len() },
                text: if a.say {
                    a.text.clone()
                } else {
                    format!("{name} {}", a.text)
                },
                name,
                at: a.at.clone(),
                say: a.say,
                undone: a.undone,
                undo: (a.undo.is_some() && !a.undone).then(|| n.to_string()),
                parts: vec![],
            }
        })
        .collect()
}

impl State {
    /// The pages that are on screen: of the latest question, else of the one before it.
    fn pages(&self) -> &[Token] {
        let ready = |t: &Token| self.answer(*t).is_some();
        if self.history.asked.first().is_some_and(ready) {
            &self.history.asked
        } else {
            &self.history.before
        }
    }

    /// The events of `issue`, newest first, and how many older ones the server holds. An answer
    /// about another issue is never read.
    fn events(&self, issue: &str) -> Result<(Vec<Event>, usize), ()> {
        let (mut events, mut older): (Vec<Event>, usize) = (vec![], 0);
        if self.history.issue != issue {
            return Ok((events, older));
        }
        for token in self.pages() {
            let Some(answer) = self.answer(*token) else {
                break;
            };
            let page = answer.as_ref().map_err(|_| ())?;
            let items: Vec<Event> =
                serde_json::from_value(page["items"].clone()).map_err(|_| ())?;
            events.extend(items);
            older = match page["cursor"].as_str() {
                Some(_) => (page["total_count"].as_u64().unwrap_or_default() as usize)
                    .saturating_sub(events.len()),
                None => 0,
            };
        }
        Ok((events, older))
    }

    pub fn timeline(&self, issue: &Issue) -> Timeline {
        let mut note = None;
        let (all, older) = if issue.remote.is_none() {
            (local(&self.db, issue), 0)
        } else {
            let (events, older) = match self.events(&issue.id) {
                Ok(found) if !self.offline => found,
                _ => {
                    note = Some("History needs a connection");
                    (vec![], 0)
                }
            };
            (lines(&self.db, issue, &events, Here::now()), older)
        };
        let hidden = if self.history.earlier && self.history.issue == issue.id {
            0
        } else {
            all.len().saturating_sub(SHOWN)
        };
        Timeline {
            lines: all.into_iter().skip(hidden).collect(),
            earlier: hidden + older,
            note,
        }
    }

    /// What is typed after an `@`, and where the `@` stands.
    fn mention(&self) -> Option<(usize, &str)> {
        if !self.comment.focused {
            return None;
        }
        let typed = self.comment.text.get(..self.comment.focus)?;
        let at = typed.rfind('@')?;
        let starts = typed[..at]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace);
        let query = &typed[at + 1..];
        (starts && !query.contains(char::is_whitespace)).then_some((at, query))
    }

    fn named(&self, query: &str) -> Vec<&Who> {
        let query = query.to_lowercase();
        self.db
            .who
            .iter()
            // Nobody calls themselves.
            .filter(|w| w.id != self.db.me)
            .filter(|w| {
                let name = w.name.to_lowercase();
                name.starts_with(&query) || name.split_whitespace().any(|p| p.starts_with(&query))
            })
            .take(NAMES)
            .collect()
    }

    /// The `@` list under the cursor. Empty when there is none.
    pub fn mentions(&self) -> Vec<&Who> {
        self.mention()
            .map(|(_, q)| self.named(q))
            .unwrap_or_default()
    }

    /// Keys of the comment field while the `@` list shows. `true` uses the key up. `⌘↵` stays
    /// with the field and sends.
    pub fn mention_key(&mut self, e: &KeyEvent, tx: &mut rune::Tx) -> bool {
        let Some((_, query)) = self.mention() else {
            return false;
        };
        let count = self.named(query).len();
        if count == 0 || e.mods.cmd || e.mods.ctrl || e.mods.alt {
            return false;
        }
        let act = match &e.key {
            Key::Down => Do::Move(1),
            Key::Up => Do::Move(-1),
            Key::Enter if !e.mods.shift => Do::Pick(self.history.at.min(count - 1)),
            Key::Tab if !e.mods.shift => Do::Pick(self.history.at.min(count - 1)),
            // A digit that still belongs to a name is typing.
            Key::Text(t) => match t.parse::<usize>() {
                Ok(n)
                    if (1..=count).contains(&n)
                        && self.named(&format!("{query}{t}")).is_empty() =>
                {
                    Do::Pick(n - 1)
                }
                _ => {
                    self.history.at = 0;
                    return false;
                }
            },
            _ => return false,
        };
        tx.instant();
        self.run(Act::History(act), tx);
        true
    }

    /// The key of the typed comment. The server's id, because the numbers of issues made offline
    /// change.
    fn draft_key(&self, issue: &str) -> String {
        let remote = self.db.issue(issue).and_then(|i| i.remote.as_ref());
        format!("comment/{}", remote.map_or(issue, |r| &r.id))
    }

    /// Keep what is typed, also over a restart.
    fn keep_comment(&mut self) {
        if self.history.draft.is_empty() || self.comment.text == self.history.written {
            return;
        }
        let (key, text) = (self.history.draft.clone(), self.comment.text.clone());
        self.keep_draft(&key, &text);
        self.history.written = text;
    }

    /// Another issue is open now, or none. The comment box belongs to the one that is.
    pub(super) fn history_switch(&mut self) {
        let open = self.open.clone().unwrap_or_default();
        let key = match open.as_str() {
            "" => String::new(),
            id => self.draft_key(id),
        };
        self.history.issue = open;
        if key == self.history.draft {
            return;
        }
        // A comment the server refused is kept with its write, not a second time here. What was
        // changed in it goes back there first, also when the issue only closed.
        if let Some(edited) = self.editing_comment.take()
            && let Some(p) = self.refused_comments.iter_mut().find(|p| p.key == edited)
        {
            p.input["body"] = json!(self.comment.text);
        }
        let text = self.comment.text.as_str();
        if self
            .refused_comments
            .iter()
            .any(|p| p.input["body"] == text)
        {
            self.comment.clear();
        }
        // The box may have been cleared on the way here. What was typed is kept as it is typed, an
        // emptied box too, so an empty one says nothing now.
        if !self.comment.text.is_empty() {
            self.keep_comment();
        }
        self.history.draft = key.clone();
        self.history.written = self.draft(&key).unwrap_or_default();
        self.comment = TextEdit::new(self.history.written.clone());
        self.forget();
    }

    /// The server refused an undo: say what changed since.
    pub(super) fn history_refused(&mut self, write: &Pending) {
        let Some(open) = self.open.clone() else {
            return;
        };
        let Some(issue) = self.db.issue(&open) else {
            return;
        };
        let Ok((events, _)) = self.events(&open) else {
            return;
        };
        let target = write.input["event_id"].as_str().unwrap_or_default();
        let Some(at) = events.iter().position(|e| e.id.to_string() == target) else {
            return;
        };
        let touched = |e: &Event| {
            e.changes.iter().any(|c| {
                events[at]
                    .changes
                    .iter()
                    .any(|t| t.subject == c.subject && t.field == c.field)
            })
        };
        let names = Named {
            db: &self.db,
            open: None,
        };
        let text = match events[..at].iter().find(|e| touched(e)) {
            Some(e) => format!("Not undone: {} since", plain(&sentence(e, &names), &Here)),
            None => format!("Not undone: {} changed since", issue.id),
        };
        self.say(text, ToastAct::None);
    }

    fn forget(&mut self) {
        self.history.asked.clear();
        self.history.before.clear();
        self.history.unfolded.clear();
        self.history.earlier = false;
        self.history.at = 0;
    }

    fn page(&mut self, cursor: Option<String>) {
        let Some(r) = self
            .db
            .issue(&self.history.issue)
            .and_then(|i| i.remote.as_ref())
        else {
            return;
        };
        let mut input = json!({"subject": format!("issue:{}", r.id), "limit": 100});
        if let Some(cursor) = cursor {
            input["cursor"] = json!(cursor);
        }
        let token = self.ask("event.list", input);
        self.history.asked.push(token);
    }

    pub(super) fn history(&mut self, act: Do) {
        match act {
            Do::Load => {
                let Some(open) = self.open.clone() else {
                    return;
                };
                // Some ways to an issue do not say that they changed it.
                if self.history.issue != open {
                    self.history_switch();
                }
                let asked = std::mem::take(&mut self.history.asked);
                if asked.first().is_some_and(|t| self.answer(*t).is_some()) {
                    self.history.before = asked;
                }
                self.page(None);
            }
            Do::Earlier => {
                self.history.earlier = true;
                let next = self
                    .history
                    .asked
                    .last()
                    .and_then(|t| self.answer(*t))
                    .and_then(|a| a.as_ref().ok())
                    .and_then(|v| v["cursor"].as_str())
                    .map(String::from);
                if next.is_some() {
                    self.page(next);
                }
            }
            Do::Fold(key) => {
                if !self.history.unfolded.remove(&key) {
                    self.history.unfolded.insert(key);
                }
            }
            Do::Undo(event) => {
                // Not a step of its own for Z, and never part of the step before it.
                let guard = std::mem::replace(&mut self.guard, true);
                self.send("event.undo", None, json!({"event_id": event}));
                self.guard = guard;
                self.say("Undo requested", ToastAct::None);
            }
            Do::Move(by) => {
                let count = self.mentions().len().max(1) as i32;
                self.history.at = (self.history.at as i32 + by).rem_euclid(count) as usize;
            }
            Do::Keep => self.keep_comment(),
            // `State::run` has the clipboard.
            Do::Copy(_) => {}
            Do::Pick(n) => {
                let Some((at, _)) = self.mention() else {
                    return;
                };
                let Some(name) = self.mentions().get(n).map(|w| w.name.clone()) else {
                    return;
                };
                let end = self.comment.focus;
                self.comment.set_selection(at, end);
                self.comment.insert(&format!("@{name} "));
                self.history.at = 0;
            }
        }
    }
}
