//! What a suggestion changes, as a person reads it before they decide. The Inbox of the app and the
//! page in the browser both ask here, so both hold to one rule: what a card cannot show in full
//! cannot be approved from it.
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

/// The CLI and MCP show what happened even when the page or card is too large to show.
pub fn page_outcome(op: &str, reply: &mut Value) {
    if op == "page.save" {
        let data = &reply["data"];
        let outcome = if data["kind"] == "proposal" {
            "suggested"
        } else if data["type"] == "page" {
            "saved"
        } else {
            return;
        };
        reply["page_save"] = outcome.into();
    }
}

/// A longer value is cut on the short card, and a card with more lines than this ends early.
const VALUE: usize = 600;
const LINES: usize = 20;

pub const OUTDATED: &str = "This was suggested for an older version, so it cannot be approved any more. Reject it and ask for a new one.";
pub const UNSEEN: &str =
    "The current version is not available to you, so this cannot be approved here.";
pub const HIDDEN: &str = "There are characters in this that nobody can see, so nobody can agree to it. Ask for a clean text.";
pub const TOO_LARGE: &str =
    "This change is too large to show in full here, so it cannot be approved here.";

/// What an id stands for. Two of one kind can share a name, and the handle tells them apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub kind: String,
    pub id: String,
    pub name: String,
    pub handle: String,
}

/// One changed field, drawn in full. Without `before` there was no earlier version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub field: String,
    pub before: Option<String>,
    pub after: String,
    /// The same as a difference, for a long text of many lines. Where it is there, it is drawn
    /// instead of the two texts.
    pub parts: Vec<Part>,
}
/// Whole lines of a long text, next to each other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Same(String),
    Gone(String),
    New(String),
    /// So many lines that stay as they are and are not drawn.
    Rest(usize),
}
impl Part {
    /// What stands before it, and its words.
    pub fn told(&self) -> (&'static str, Cow<'_, str>) {
        match self {
            Self::Same(s) => ("", s.into()),
            Self::Gone(s) => ("−", s.into()),
            Self::New(s) => ("+", s.into()),
            Self::Rest(1) => ("", "1 line stays as it is".into()),
            Self::Rest(n) => ("", format!("{n} lines stay as they are").into()),
        }
    }
}
/// So many lines that stay are drawn around a change.
const AROUND: usize = 1;
/// The way from one drawn text to the other. What is next to each other and only looks the same is
/// spelled out.
fn parts_of(before: &str, after: &str) -> Vec<Part> {
    let [old, new] = [before, after].map(|s| s.split('\n').collect::<Vec<_>>());
    let bare = |s: &str| s.replace(shapes, "");
    let mut out = vec![];
    let (mut y, mut x) = (0, 0);
    let mut same: Vec<&str> = vec![];
    let all = crate::diff::pairs(&old, &new);
    for (to_y, to_x) in all.into_iter().chain([(old.len(), new.len())]) {
        let (gone, come) = (&old[y..to_y], &new[x..to_x]);
        if !(gone.is_empty() && come.is_empty()) {
            if !same.is_empty() {
                out.push(Part::Same(std::mem::take(&mut same).join("\n")));
            }
            let words = |of: &[&str], other: &[&str]| {
                let line = |s: &&str| match *s {
                    "" => "↵".to_owned(),
                    s if other.iter().any(|o| bare(o) == bare(s)) => shaped_out(s),
                    s => s.to_owned(),
                };
                of.iter().map(line).collect::<Vec<_>>().join("\n")
            };
            if !gone.is_empty() {
                out.push(Part::Gone(words(gone, come)));
            }
            if !come.is_empty() {
                out.push(Part::New(words(come, gone)));
            }
        }
        same.extend(old.get(to_y));
        (y, x) = (to_y + 1, to_x + 1);
    }
    if !same.is_empty() {
        out.push(Part::Same(same.join("\n")));
    }
    out
}
/// Leaves out what stays, up to the lines around a change.
fn brief(parts: &[Part]) -> Vec<Part> {
    let mut out = vec![];
    for (n, part) in parts.iter().enumerate() {
        let Part::Same(text) = part else {
            out.push(part.clone());
            continue;
        };
        let lines: Vec<_> = text.split('\n').collect();
        let head = if n == 0 { 0 } else { AROUND };
        let tail = if n + 1 == parts.len() { 0 } else { AROUND };
        // One line takes no more room than saying that it is left out.
        if lines.len() <= head + tail + 1 {
            out.push(part.clone());
            continue;
        }
        let (first, last) = (&lines[..head], &lines[lines.len() - tail..]);
        let same = |of: &[&str]| (!of.is_empty()).then(|| Part::Same(of.join("\n")));
        out.extend(same(first));
        out.push(Part::Rest(lines.len() - head - tail));
        out.extend(same(last));
    }
    out
}
impl Line {
    fn new(field: String, before: Option<String>, after: String) -> Self {
        let mut line = Self {
            field,
            before,
            after,
            parts: vec![],
        };
        if let Some(before) = line.before.as_deref().filter(|b| *b != EMPTY)
            && line.after != EMPTY
            && line.long()
            && (before.contains('\n') || line.after.contains('\n'))
        {
            line.parts = parts_of(before, &line.after);
        }
        line
    }
    fn long(&self) -> bool {
        let long = |s: &str| s.chars().nth(VALUE).is_some();
        // A difference shows every word that comes and goes.
        self.parts.is_empty() && (long(&self.after) || self.before.as_deref().is_some_and(long))
    }
    /// The line on the short card. A long text starts shortly before its first difference.
    pub fn short(&self) -> Line {
        if !self.parts.is_empty() {
            return Line {
                parts: brief(&self.parts),
                ..self.clone()
            };
        }
        let same = self.before.as_deref().map_or(0, |b| {
            let pairs = b.chars().zip(self.after.chars());
            pairs.take_while(|(a, b)| a == b).count()
        });
        let from = if self.long() {
            same.saturating_sub(40)
        } else {
            0
        };
        let cut = |s: &str| {
            let lead = if from > 0 { "…" } else { "" };
            let more = s.chars().nth(from + VALUE).is_some();
            let text: String = s.chars().skip(from).take(VALUE).collect();
            format!("{lead}{text}{}", if more { "…" } else { "" })
        };
        Line {
            field: self.field.clone(),
            before: self.before.as_deref().map(cut),
            after: cut(&self.after),
            parts: vec![],
        }
    }
}

/// How the current version relates to the one the suggestion was made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base {
    Same,
    Moved,
    Unseen,
}

/// What a card may offer besides Reject.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    Approve,
    /// Only the full view may approve.
    ShowAll,
    /// Nobody approves it here, and why.
    Never(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub lines: Vec<Line>,
    pub base: Base,
    /// Fields whose change this version cannot put into words.
    unsaid: Vec<String>,
    /// The new text has characters that nobody sees or that turn it around. A line spells them out,
    /// but what they do elsewhere no card can show.
    hides: bool,
    /// How many of the lines say which record it is and why. They come first.
    notes: usize,
}
impl Card {
    pub fn new(base: Base) -> Self {
        Self {
            lines: vec![],
            base,
            unsaid: vec![],
            hides: false,
            notes: 0,
        }
    }
    /// Whether the short card shows a difference, so that there is a whole text to look at.
    pub fn differs(&self) -> bool {
        self.lines.iter().take(LINES).any(|l| !l.parts.is_empty())
    }
    /// Whether the short card leaves something out.
    pub fn long(&self) -> bool {
        self.lines.len() > LINES || self.lines.iter().any(Line::long)
    }
    /// The lines to draw. `full` is the view behind "Show all".
    pub fn shown(&self, full: bool) -> Vec<Line> {
        if full {
            return self.lines.clone();
        }
        self.lines.iter().take(LINES).map(Line::short).collect()
    }
    /// The one place that decides whether a card may approve. `room` is how many bytes of text the
    /// full view can draw.
    pub fn offer(&self, full: bool, room: usize) -> Offer {
        let never = |why: &str| Offer::Never(why.into());
        let size =
            |l: &Line| l.field.len() + l.before.as_ref().map_or(0, String::len) + l.after.len();
        match self.base {
            Base::Moved => never(OUTDATED),
            Base::Unseen => never(UNSEEN),
            Base::Same if !self.unsaid.is_empty() => Offer::Never(format!(
                "This card cannot show all of this change ({}), so it cannot be approved here.",
                self.unsaid.join(", ")
            )),
            Base::Same if self.hides => never(HIDDEN),
            Base::Same if self.lines.iter().map(size).sum::<usize>() > room => never(TOO_LARGE),
            Base::Same if self.long() && !full => Offer::ShowAll,
            Base::Same => Offer::Approve,
        }
    }
    fn unsaid(&mut self, field: &str) {
        let field = drawn(field);
        if !self.unsaid.contains(&field) {
            self.unsaid.push(field);
        }
    }
    /// A text that stands before the changes, like the reason for them.
    pub fn note(&mut self, field: &str, text: &str) {
        if !text.is_empty() {
            self.hides |= deceiving(text);
            let line = Line::new(field.into(), None, drawn(text));
            self.lines.insert(self.notes, line);
            self.notes += 1;
        }
    }
    /// One change in the words of whoever asks, with values of any shape.
    pub fn change(&mut self, field: &str, before: &Value, after: &Value) {
        let word = |v: &Value| match v {
            Value::String(s) => text(s),
            Value::Null => EMPTY.into(),
            other => drawn(&other.to_string()),
        };
        if before != after {
            self.put(
                &drawn(field),
                Some((before, word(before))),
                after,
                word(after),
            );
        }
    }
    /// The line for two values that differ. If nobody could tell their words apart, it shows what is
    /// stored.
    fn put(&mut self, field: &str, before: Option<(&Value, String)>, after: &Value, word: String) {
        self.hides |= hides(after);
        // A break at the very end is not seen either.
        let looks = |s: &str| s.replace(shapes, "").trim_end_matches('\n').to_owned();
        let (before, after) = match before {
            Some((old, was)) if looks(&was) == looks(&word) => (Some(raw(old)), raw(after)),
            before => (before.map(|b| b.1), word),
        };
        self.lines.push(Line::new(field.into(), before, after));
    }
}

/// A new name like this is refused: something in it cannot be seen, or it breaks the line.
pub fn deceives(name: &str) -> bool {
    name.contains(['\n', '\r', '\t']) || deceiving(name)
}
/// Whether a text holds something that nobody sees, or that turns it around. Then nobody agrees to it.
pub fn deceiving(text: &str) -> bool {
    signs(text).any(|(_, sign)| sign == Sign::Deceiving)
}
/// The same for any text in a value, like the body of a question.
pub fn hides(v: &Value) -> bool {
    holds(v, &deceiving)
}
/// The text with every sign spelled out that nobody would see, for places that keep the rest as it is.
pub fn spelled(text: &str) -> Cow<'_, str> {
    spell(text, |c, out| out.extend(c.escape_unicode()))
}
/// The same for a value that is printed as JSON. It still means the same value.
pub fn spelled_json(json: &str) -> Cow<'_, str> {
    spell(json, |c, out| {
        for unit in c.encode_utf16(&mut [0; 2]) {
            out.push_str(&format!("\\u{unit:04x}"));
        }
    })
}
fn spell(text: &str, how: impl Fn(char, &mut String)) -> Cow<'_, str> {
    if signs(text).all(|(_, sign)| sign == Sign::Plain) {
        return text.into();
    }
    let mut out = String::with_capacity(text.len() + 16);
    for (c, sign) in signs(text) {
        match sign {
            Sign::Plain => out.push(c),
            _ => how(c, &mut out),
        }
    }
    out.into()
}
/// What Zack tells, without the last sentence that only leads to a page, and the address of that
/// page. Any other text comes back as it is.
pub fn announced(text: &str) -> (&str, Option<&str>) {
    let whole = (text, None);
    let Some((words, to)) = text.trim_end().rsplit_once(' ') else {
        return whole;
    };
    if !(to.starts_with("https://") || to.starts_with("http://")) || !words.ends_with(':') {
        return whole;
    }
    match words.rfind(". ") {
        Some(end) => (&words[..=end], Some(to)),
        None => whole,
    }
}
/// The text without what nobody sees, for a page that somebody only reads.
pub fn cleaned(text: &str) -> String {
    let seen = signs(text).filter(|(_, sign)| *sign != Sign::Deceiving);
    seen.map(|(c, _)| c).collect()
}
/// Whether any text in a value is like that.
fn holds(v: &Value, is: &impl Fn(&str) -> bool) -> bool {
    match v {
        Value::String(s) => is(s),
        Value::Array(all) => all.iter().any(|v| holds(v, is)),
        Value::Object(all) => all.iter().any(|(k, v)| is(k) || holds(v, is)),
        _ => false,
    }
}

const EMPTY: &str = "empty";
enum Sort {
    Text,
    Flag,
    Number,
    /// The id of one record of this kind.
    One(&'static str),
    /// Many of them, in no order.
    Many(&'static str),
    /// An instruction, which has no current value.
    Order,
}
use Sort::{Flag, Many, Number, One, Order, Text};
/// The path of a value in the record, what a person calls it, and how to read it.
type Fields = &'static [(&'static str, &'static str, Sort)];

const ISSUE: Fields = &[
    ("title", "Title", Text),
    ("project", "Project", One("project")),
    ("side", "Side", Text),
    ("priority", "Priority", Text),
    ("assignee", "Assignee", One("actor")),
    ("parent", "Parent", One("issue")),
    ("labels", "Labels", Many("label")),
    ("milestone", "Milestone", One("milestone")),
    ("cycle", "Cycle", One("cycle")),
    ("scope", "Scope", Text),
    ("due_on", "Due", Text),
    ("due_time", "Due time", Text),
    ("task", "Task type", Text),
    ("about.contacts", "Contacts", Many("contact")),
    ("about.companies", "Companies", Many("company")),
    ("about.deals", "Deals", Many("deal")),
    ("planned_on", "Planned", Text),
    ("renew_backlog", "Renew backlog", Order),
    ("archived", "Archived", Flag),
    ("position", "Place in the order set by hand", Number),
    ("body", "Description", Text),
    ("stand.goal", "Goal", Text),
    ("stand.done", "Done", Text),
    ("stand.next", "Next", Text),
    ("stand.where", "Where", Text),
    ("stand.open", "Open", Text),
];
const MOVE: Fields = &[("status", "Status", Text)];
const PROJECT: Fields = &[
    ("name", "Name", Text),
    ("slug", "Slug", Text),
    ("tier", "Tier", Text),
    ("side", "Side", Text),
    ("lead_id", "Lead", One("actor")),
    ("health", "Health", Text),
    ("start_date", "Start date", Text),
    ("target_date", "Target date", Text),
    ("archived", "Archived", Flag),
    ("color", "Color", Text),
    ("goal", "Goal", Text),
];
const LABEL: Fields = &[("name", "Name", Text), ("color", "Color", Text)];
const PAGE: Fields = &[
    ("title", "Title", Text),
    ("slug", "Slug", Text),
    ("project", "Project", One("project")),
    ("purpose", "Purpose", Text),
    ("scope", "Scope", Text),
    ("archived", "Archived", Flag),
    ("markdown", "Text", Text),
];
/// Parts of a write that say which record it means and why, not what changes.
const FRAME: [&str; 4] = ["id", "expected", "mode", "evidence"];
/// What the server keeps itself. No write can change it.
const KEPT: [&str; 6] = ["id", "rev", "author", "updated_at", "links", "backlinks"];

/// The ids in a suggestion and in the current version, for whoever has to look their names up.
pub fn ids(op: &str, input: &Value, now: Option<&Value>) -> BTreeSet<String> {
    let Some((fields, sent, _)) = parts(op, input) else {
        return BTreeSet::new();
    };
    let mut found = BTreeSet::new();
    for (name, _, sort) in fields {
        let (root, child) = name
            .split_once('.')
            .map_or((*name, None), |(root, child)| (root, Some(child)));
        for v in [sent.get(root), now.and_then(|n| n.get(root))]
            .into_iter()
            .flatten()
        {
            let v = child.map_or(v, |key| &v[key]);
            match sort {
                One(_) => found.extend(v.as_str().map(str::to_owned)),
                Many(_) => found.extend(list(v).map(str::to_owned)),
                _ => {}
            }
        }
    }
    found
}

/// The known fields of an operation, what it sends for them, and whether it saves the record whole,
/// so that what it leaves out is cleared.
fn parts<'a>(op: &str, input: &'a Value) -> Option<(Fields, &'a Map<String, Value>, bool)> {
    let (fields, sent, whole) = match op {
        "issue.create" => (ISSUE, &input["fields"], false),
        "issue.update" => (ISSUE, &input["patch"], false),
        "issue.transition" => (MOVE, input, false),
        "project.save" => (PROJECT, input, true),
        "label.save" => (LABEL, input, true),
        "page.save" => (PAGE, input, true),
        _ => return None,
    };
    Some((fields, sent.as_object()?, whole))
}

type Path = Vec<String>;
/// Every value of a record by its path. What is not there reads as null.
fn leaves(v: &Value, at: &mut Path, out: &mut BTreeMap<Path, Value>) {
    match v {
        Value::Object(m) if !m.is_empty() => {
            for (k, v) in m {
                at.push(k.clone());
                leaves(v, at, out);
                at.pop();
            }
        }
        v => {
            out.insert(at.clone(), v.clone());
        }
    }
}

/// Which record this is about, in a way that no second one shares: names and titles repeat.
fn which(op: &str, input: &Value, now: &Value) -> Line {
    let id = input["id"].as_str().unwrap_or_default();
    let slug = now["slug"].as_str().filter(|s| !s.is_empty());
    let (field, handle) = match op {
        "project.save" => ("Project", slug.map(str::to_owned)),
        // Somebody can have a private page of the same name beside the shared one.
        "page.save" => {
            let private = now["scope"] == "private";
            let path = |s| format!("/wiki/{s}{}", if private { " (private)" } else { "" });
            ("Page", slug.map(path))
        }
        "label.save" => ("Label", None),
        _ => ("Issue", now["number"].as_u64().map(|n| format!("Z-{n}"))),
    };
    let after = drawn(&handle.unwrap_or_else(|| id.into()));
    Line::new(field.into(), None, after)
}

/// Every change of a suggestion. `now` is the current record, None for a new one and for one that
/// this person cannot see. `names` holds everything the ids can mean, and whatever shares a name
/// with one of those.
///
/// It compares what is stored, path by path. Each path that differs ends up as a line or takes the
/// approval away, so a change that this version does not know cannot pass unseen.
pub fn suggestion(
    op: &str,
    input: &Value,
    now: Option<&Value>,
    base: Base,
    names: &[Named],
) -> Card {
    let mut card = Card::new(base);
    let Some((fields, sent, whole)) = parts(op, input) else {
        card.unsaid(op);
        return card;
    };
    if let Some(now) = now {
        card.lines.push(which(op, input, now));
        card.notes = 1;
    }
    let inner = matches!(op, "issue.create" | "issue.update");
    let (mut old, mut new) = (BTreeMap::new(), BTreeMap::new());
    let framed = |k: &str| !inner && FRAME.contains(&k);
    for (k, v) in sent {
        if !framed(k) {
            leaves(v, &mut vec![k.clone()], &mut new);
        }
    }
    // Left out of a patch means unchanged.
    for (k, v) in now.and_then(Value::as_object).into_iter().flatten() {
        if !framed(k) && (sent.contains_key(k) || whole && !KEPT.contains(&k.as_str())) {
            leaves(v, &mut vec![k.clone()], &mut old);
        }
    }
    let is = |path: &Path, name: &str| name.split('.').eq(path.iter().map(String::as_str));
    for (name, title, sort) in fields {
        let of = |all: &BTreeMap<Path, Value>| {
            let found = all.iter().find(|(path, _)| is(path, name));
            found.map_or(Value::Null, |(_, v)| v.clone())
        };
        let (before, after) = (now.map(|_| of(&old)), of(&new));
        let before = match sort {
            Order if new.keys().any(|path| is(path, name)) => None,
            Order => continue,
            _ => before,
        };
        let same = match &before {
            Some(before) => sort.same(before, &after),
            // A new record starts with what it says. Nothing said is no line.
            None => blank(&after) && !matches!(sort, Order),
        };
        if same {
            continue;
        }
        let was = before.as_ref().map(|v| Some((v, sort.word(v, names)?)));
        match (was, sort.word(&after, names)) {
            (Some(None), _) | (_, None) => card.unsaid(title),
            (was, Some(word)) => card.put(title, was.flatten(), &after, word),
        }
    }
    // A newer server can know more than this version. What it sends is never passed over, and what a
    // whole record would lose is a change as well.
    let known = |path: &Path| fields.iter().any(|f| is(path, f.0));
    // An object that is cleared or was not there: its parts are compared above.
    let above = |path: &Path, v: Option<&Value>| {
        let part = |f: &str| f.split('.').next().is_some_and(|root| path[..] == [root]);
        v.is_none_or(Value::is_null) && fields.iter().any(|f| part(f.0))
    };
    for path in new.keys().chain(old.keys()).collect::<BTreeSet<_>>() {
        let (was, will) = (old.get(path), new.get(path));
        let parent = above(path, was) && above(path, will);
        let nothing = will.is_none() && was.is_none_or(Value::is_null);
        if !known(path) && !parent && !nothing {
            card.unsaid(&path.join("."));
        }
    }
    if inner {
        for k in input.as_object().into_iter().flatten().map(|(k, _)| k) {
            if !matches!(k.as_str(), "fields" | "patch") && !FRAME.contains(&k.as_str()) {
                card.unsaid(k);
            }
        }
    }
    card
}

impl Sort {
    fn same(&self, a: &Value, b: &Value) -> bool {
        // Labels are a set: neither their order nor one named twice is stored.
        let set = |v: &Value| match v {
            Value::Null => Some(BTreeSet::new()),
            v => {
                let all = v.as_array()?.iter().map(|v| v.as_str().map(str::to_owned));
                all.collect::<Option<BTreeSet<_>>>()
            }
        };
        a == b || matches!(self, Many(_)) && set(a).is_some_and(|a| Some(a) == set(b))
    }
    /// The value as a person reads it. None if this version cannot say it.
    fn word(&self, v: &Value, names: &[Named]) -> Option<String> {
        match (self, v) {
            (Order, v) => v.as_bool().map(yes),
            (_, Value::Null) => Some(EMPTY.into()),
            (Text, Value::String(s)) => Some(text(s)),
            (Flag, v) => v.as_bool().map(yes),
            (Number, v) => v.is_number().then(|| v.to_string()),
            (One(kind), Value::String(id)) => tell(names, kind, id),
            (Many(kind), Value::Array(all)) => {
                let ids = all
                    .iter()
                    .map(Value::as_str)
                    .collect::<Option<BTreeSet<_>>>()?;
                let all = ids.into_iter().map(|id| tell(names, kind, id));
                let mut all = all.collect::<Option<Vec<_>>>()?;
                all.sort();
                Some(if all.is_empty() {
                    EMPTY.into()
                } else {
                    all.join(", ")
                })
            }
            _ => None,
        }
    }
}

fn yes(b: bool) -> String {
    if b { "yes" } else { "no" }.into()
}
/// Null, an empty text and an empty list all mean that there is nothing.
fn blank(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Array(l) => l.is_empty(),
        _ => false,
    }
}
fn list(v: &Value) -> impl Iterator<Item = &str> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str)
}
/// A stored text as a value. One that reads like a cleared field gets quotes, and so does one that
/// already looks like that.
fn text(s: &str) -> String {
    match drawn(s) {
        s if s.is_empty() => EMPTY.into(),
        s if s
            .trim_start_matches('“')
            .trim_end_matches('”')
            .eq_ignore_ascii_case(EMPTY) =>
        {
            format!("“{s}”")
        }
        s => s,
    }
}
/// What is stored, with every sign spelled out that has no shape of its own.
fn raw(v: &Value) -> String {
    shaped_out(&drawn(&v.to_string()))
}
fn shaped_out(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if shapes(c) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}
/// The name of a record, and what sets it apart if another one could be meant.
fn tell(names: &[Named], kind: &str, id: &str) -> Option<String> {
    let of = |n: &Named| (drawn(&n.name).to_lowercase(), n.handle.clone());
    let one = names.iter().find(|n| n.kind == kind && n.id == id)?;
    let (name, handle) = of(one);
    let twins: Vec<_> = names
        .iter()
        .filter(|n| n.kind == kind && n.id != id && of(n).0 == name)
        .collect();
    let plain = twins.is_empty() && name != EMPTY && !name.is_empty() && !name.contains([',', '(']);
    let name = drawn(&one.name);
    Some(if plain {
        name
    } else if handle.is_empty() || twins.iter().any(|n| n.handle == handle) {
        format!("{name} ({id})")
    } else {
        format!("{name} ({})", drawn(&handle))
    })
}

/// What a character is to somebody who reads the text around it. Every place that draws a text, or
/// lets a person agree to one, asks here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sign {
    /// It can be seen, or it does its work in an emoji or a script that needs it.
    Plain,
    /// It may be right here, and nobody would notice it. It is spelled out, so it was seen.
    Marked,
    /// It has no work here. It is spelled out, and nobody agrees to the text.
    Deceiving,
}
fn signs(text: &str) -> impl Iterator<Item = (char, Sign)> {
    let mut rest = text.chars();
    let mut before = None;
    // Whether the last sign gave an emoji its colours, and how much of a flag is still to come.
    let (mut coloured, mut flag) = (false, 0);
    std::iter::from_fn(move || {
        let c = rest.next()?;
        // Nearly every character ends here.
        if matches!(c, ' '..='~' | '\n' | '\t') {
            (before, coloured, flag) = (Some(c), false, 0);
            return Some((c, Sign::Plain));
        }
        let next = rest.clone().next();
        let sign = if flag > 0 {
            flag -= 1;
            Sign::Plain
        } else {
            sign(before, coloured, c, next)
        };
        if c == '🏴' {
            let tags = FLAGS.iter().find(|tags| rest.as_str().starts_with(**tags));
            flag = tags.map_or(0, |tags| tags.chars().count());
        }
        coloured = c == '\u{fe0f}' && sign == Sign::Plain && before.is_some_and(emoji);
        before = Some(c);
        Some((c, sign))
    })
}
/// `before` and `next` are the characters around it.
fn sign(before: Option<char>, coloured: bool, c: char, next: Option<char>) -> Sign {
    use Sign::*;
    let was = |is: fn(char) -> bool| before.is_some_and(is);
    let comes = |is: fn(char) -> bool| next.is_some_and(is);
    match c {
        '\u{200d}' if (coloured || was(emoji)) && comes(emoji) => Plain,
        '\u{200d}' if (coloured || was(emoji)) && comes(either) => Marked,
        '\u{200c}' | '\u{200d}' => match (before.and_then(script), next.and_then(script)) {
            (Some(a), Some(b)) if a == b => Plain,
            (None, None) if !was(shaped) && !comes(shaped) => Deceiving,
            _ => Marked,
        },
        '\u{fe0f}' if was(emoji) || was(either) => Plain,
        '\u{fe0f}' if was(|c| matches!(c, '0'..='9' | '#' | '*')) && next == Some('\u{20e3}') => {
            Plain
        }
        '\u{fe0e}' if was(emoji) || was(either) => Marked,
        '\u{fe00}'..='\u{fe02}' | '\u{e0100}'..='\u{e01ef}' if was(ideograph) => Marked,
        '\u{180b}'..='\u{180f}' if was(mongolian) => Marked,
        // The end of a line in a text from Windows.
        '\r' if next == Some('\n') => Plain,
        '\r' => Marked,
        '\u{ad}'
        | '\u{34f}'
        | '\u{61c}'
        | '\u{115f}'
        | '\u{1160}'
        | '\u{17b4}'
        | '\u{17b5}'
        | '\u{180b}'..='\u{180f}'
        | '\u{200b}'
        | '\u{200e}'
        | '\u{200f}'
        | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}'
        | '\u{2800}'
        | '\u{3164}'
        | '\u{fe00}'..='\u{fe0f}'
        | '\u{feff}'
        | '\u{ffa0}'
        | '\u{fff0}'..='\u{fffb}'
        | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}'
        | '\u{e0000}'..='\u{e0fff}' => Deceiving,
        c if c.is_control() => Deceiving,
        _ => Plain,
    }
}
/// Signs without a shape of their own that can be right where they stand.
fn shapes(c: char) -> bool {
    matches!(
        c,
        '\u{200c}' | '\u{200d}' | '\u{fe0f}' | '\u{e0020}'..='\u{e007f}'
    )
}
/// The script of a letter, if its letters join or stack, so that a joiner between two of them works.
fn script(c: char) -> Option<u32> {
    let known = match c {
        '\u{600}'..='\u{6ff}'
        | '\u{750}'..='\u{77f}'
        | '\u{870}'..='\u{8ff}'
        | '\u{fb50}'..='\u{fdff}'
        | '\u{fe70}'..='\u{fefc}' => 1,
        '\u{700}'..='\u{74f}' => 2,
        '\u{7c0}'..='\u{7ff}' => 3,
        '\u{840}'..='\u{85f}' => 4,
        '\u{1000}'..='\u{109f}' => 5,
        '\u{1780}'..='\u{17ff}' => 6,
        '\u{1800}'..='\u{18af}' => 7,
        // From Devanagari to Sinhala each script has a block of the same size.
        '\u{900}'..='\u{dff}' => 0x100 + u32::from(c) / 0x80,
        _ => return None,
    };
    // The signs that take a vowel away or put a dot under a letter belong to it.
    let stacks = matches!(c, '\u{1039}' | '\u{103a}' | '\u{17d2}' | '\u{dca}')
        || known >= 0x100 && matches!(u32::from(c) % 0x80, 0x3c | 0x4d);
    (c.is_alphabetic() || stacks).then_some(known)
}
/// A letter of any script of which this does not know whether a joiner works there.
fn shaped(c: char) -> bool {
    script(c).is_some()
        || c.is_alphabetic()
            && matches!(c, '\u{590}'..='\u{109f}' | '\u{1700}'..='\u{1cff}' | '\u{a800}'..='\u{abff}'
                | '\u{fb1d}'..='\u{fdff}' | '\u{10a00}'..='\u{11fff}' | '\u{1e900}'..='\u{1e95f}')
}
fn mongolian(c: char) -> bool {
    script(c) == Some(7)
}
fn ideograph(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}')
}

/// The regions that have a flag: England, Scotland and Wales, in signs that nobody sees.
const FLAGS: [&str; 3] = [
    "\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
    "\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
    "\u{e0067}\u{e0062}\u{e0077}\u{e006c}\u{e0073}\u{e007f}",
];
/// The first and the last sign of each range of emoji, after Unicode. Arrows, geometric forms, letters
/// and digits are left out, although some of them can be drawn as one.
const EMOJI: &str = "⌚⌛⌨⌨⏏⏏⏩⏳⏸⏺☀☄☎☎☑☑☔☕☘☘☝☝☠☠☢☣☦☦☪☪☮☯☸☺♀♀♂♂♈♓♟♠♣♣♥♦♨♨♻♻♾♿⚒⚗⚙⚙⚛⚜⚠⚡⚧⚧⚪⚫⚰⚱⚽⚾⛄⛅⛈⛈⛎⛏⛑⛑⛓⛔⛩⛪⛰⛵⛷⛺⛽⛽✂✂✅✅✈✍✏✏✒✒✔✔✖✖✝✝✡✡✨✨✳✴❄❄❇❇❌❌❎❎❓❕❗❗❣❤➕➗➰➰➿➿⭐⭐⭕⭕🀄🀄🃏🃏🌀🌡🌤🎓🎖🎗🎙🎛🎞🏰🏳🏵🏷📽📿🔽🕉🕎🕐🕧🕯🕰🕳🕺🖇🖇🖊🖍🖐🖐🖕🖖🖤🖥🖨🖨🖱🖲🖼🖼🗂🗄🗑🗓🗜🗞🗡🗡🗣🗣🗨🗨🗯🗯🗳🗳🗺🙏🚀🛅🛋🛒🛕🛗🛜🛥🛩🛩🛫🛬🛰🛰🛳🛼🟠🟫🟰🟰🤌🤺🤼🥅🥇🧿🩰🩼🪀🪉🪏🫆🫎🫜🫟🫩🫰🫸";
/// The same for those that can be drawn as an emoji or as a plain sign.
const EITHER: &str = "©©®®‼‼⁉⁉™™ℹℹ↔↙↩↪ⓂⓂ▪▫▶▶◀◀◻◾➡➡⤴⤵⬅⬇⬛⬜〰〰〽〽㊗㊗㊙㊙🅰🅱🅾🅿🈂🈂🈚🈚🈯🈯🈷🈷";
fn emoji(c: char) -> bool {
    within(EMOJI, c)
}
fn either(c: char) -> bool {
    within(EITHER, c)
}
fn within(ranges: &str, c: char) -> bool {
    let mut ends = ranges.chars();
    while let (Some(first), Some(last)) = (ends.next(), ends.next()) {
        if (first..=last).contains(&c) {
            return true;
        }
    }
    false
}

/// A text with nothing invisible in it. Two different texts never come out the same: tabs and spaces
/// that nobody would see get a mark, and what has no shape is spelled out. A line break is one.
pub fn drawn(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut before = None;
    let mut rest = signs(s).peekable();
    while let Some((c, sign)) = rest.next() {
        let next = rest.peek().map(|(c, _)| *c);
        let edge = |c: Option<char>| c.is_none_or(|c| matches!(c, ' ' | '\n' | '\t'));
        match c {
            ' ' if edge(before) || edge(next) => out.push('␣'),
            ' ' => out.push(' '),
            '\n' => out.push('\n'),
            '\t' => out.push('⇥'),
            '␣' | '↵' | '⇥' => out.extend(c.escape_unicode()),
            '\\' if next == Some('u') => out.extend(c.escape_unicode()),
            c if sign != Sign::Plain || c.is_whitespace() => out.extend(c.escape_unicode()),
            c => out.push(c),
        }
        before = Some(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn named(kind: &str, id: &str, name: &str, handle: &str) -> Named {
        Named {
            kind: kind.into(),
            id: id.into(),
            name: name.into(),
            handle: handle.into(),
        }
    }
    fn lines(c: &Card) -> Vec<String> {
        let line = |l: &Line| match &l.before {
            Some(b) => format!("{}: {b} → {}", l.field, l.after),
            None => format!("{}: {}", l.field, l.after),
        };
        c.lines.iter().map(line).collect()
    }
    fn update(patch: Value, now: Value, names: &[Named]) -> Card {
        let input = json!({"id": "i", "expected": "1", "patch": patch});
        suggestion("issue.update", &input, Some(&now), Base::Same, names)
    }

    #[test]
    fn what_zack_tells_has_its_address_apart() {
        let told = "Acme answered “A. B”. Read it: https://zack.example.com/outside/1";
        let to = "https://zack.example.com/outside/1";
        assert_eq!(announced(told), ("Acme answered “A. B”.", Some(to)));
        for same in [
            "Look at https://example.com",
            "Read it: later",
            "",
            "One. Two",
        ] {
            assert_eq!(announced(same), (same, None));
        }
    }
    #[test]
    fn records_with_one_name_are_told_apart() {
        let names = [
            named("project", "p1", "Widgets", "widgets"),
            named("project", "p2", "widgets", "widgets-archive"),
            named("actor", "a1", "Ada", "ada"),
            named("actor", "a2", "Ada", "ada-codex"),
            named("actor", "a3", "Widgets", "robot"),
            named("milestone", "m1", "Beta", "widgets"),
            named("milestone", "m2", "Beta", "widgets"),
            named("label", "l1", "a", ""),
            named("label", "l2", "b", ""),
            named("label", "l3", "a, b", ""),
            named("project", "p3", "empty", "nothing"),
        ];
        let card = update(
            json!({"project": "p2", "assignee": "a2", "milestone": "m2", "labels": ["l3"]}),
            json!({"project": "p1", "assignee": "a1", "milestone": "m1", "labels": ["l2", "l1"]}),
            &names,
        );
        assert_eq!(
            lines(&card),
            [
                "Issue: i",
                "Project: Widgets (widgets) → widgets (widgets-archive)",
                "Assignee: Ada (ada) → Ada (ada-codex)",
                "Labels: a, b → a, b (l3)",
                "Milestone: Beta (m1) → Beta (m2)",
            ]
        );
        assert_eq!(card.offer(false, 9_000), Offer::Approve);
        // A name of its own needs nothing beside it, and no name passes for a cleared field.
        let card = update(
            json!({"assignee": "a3", "project": "p3"}),
            json!({"assignee": null, "project": null}),
            &names,
        );
        assert_eq!(
            lines(&card),
            [
                "Issue: i",
                "Project: empty → empty (nothing)",
                "Assignee: empty → Widgets"
            ]
        );
        // The order of labels means nothing.
        let card = update(
            json!({"labels": ["l1", "l2"]}),
            json!({"labels": ["l2", "l1"]}),
            &names,
        );
        assert_eq!(lines(&card), ["Issue: i"]);
        assert_eq!(card.offer(false, 9_000), Offer::Approve);
    }

    /// A line spells such a character out, and still nobody approves it. Taking one away is fine.
    #[test]
    fn a_text_that_hides_something_is_not_approved() {
        let offer = |before: &str, after: &str| {
            let card = update(json!({"body": after}), json!({"body": before}), &[]);
            [false, true].map(|full| card.offer(full, 9_000))
        };
        let never = || Offer::Never(HIDDEN.into());
        for text in [
            "safe \u{202E}lave",
            "Pay\u{200B} Alice",
            "Pay \u{200F}Alice\u{61C}",
        ] {
            assert_eq!(offer("a", text), [never(), never()]);
            assert_eq!(offer(text, "a"), [Offer::Approve, Offer::Approve]);
        }
        let family = "two\r\n\tlines \u{1F468}\u{200D}\u{1F469}";
        assert_eq!(offer("a", family), [Offer::Approve, Offer::Approve]);
        let mut card = Card::new(Base::Same);
        card.note("Why", "Good\u{202E}");
        assert_eq!(card.offer(true, 9_000), never());
    }
    /// One table of characters for all that draw a text or let somebody agree to it. The tests of the
    /// pages and of the app read the same file.
    #[test]
    fn every_sign_is_seen_or_refused() {
        let table: Value = serde_json::from_str(include_str!("../tests/signs.json")).unwrap();
        let of = |sort: &str| list(&table[sort]).map(str::to_owned).collect::<Vec<_>>();
        for text in of("plain") {
            assert!(!deceiving(&text), "{text:?}");
            assert_eq!(spelled(&text), text);
        }
        for text in of("marked") {
            assert!(
                !deceiving(&text) && spelled(&text).contains("\\u{"),
                "{text:?}"
            );
            assert!(drawn(&text).contains("\\u{"), "{text:?}");
        }
        for text in of("deceiving") {
            assert!(deceiving(&text) && deceives(&text), "{text:?}");
            assert!(spelled(&text).contains("\\u{") && drawn(&text).contains("\\u{"));
            assert!(!deceiving(&cleaned(&text)), "{text:?}");
        }
        // Whatever refuses a text also shows why, for every character there is.
        for c in '\0'..=char::MAX {
            for text in [format!("a{c}b"), format!("€{c}1"), format!("👩{c}ש")] {
                let shown = drawn(&text) != text;
                assert!(shown || !deceiving(&text), "{text:?}");
                assert_eq!(
                    deceiving(&text),
                    deceiving(&format!("x {text}")),
                    "{text:?}"
                );
            }
        }
        // Printed as JSON every one of them can be seen, and the value is the same.
        let printed = table.to_string();
        let seen = spelled_json(&printed);
        assert!(!deceiving(&seen) && seen.contains("\\u202e") && seen.contains("\\udb40\\udc67"));
        assert_eq!(serde_json::from_str::<Value>(&seen).unwrap(), table);
        // What is spelled out already stays as it is.
        for text in of("deceiving").iter().chain(&of("marked")) {
            assert_eq!(spelled(&drawn(text)), drawn(text));
        }
    }
    #[test]
    fn a_text_shows_what_nobody_would_see() {
        let card = update(
            json!({"body": "if paid:\n    ship()\nnotify()", "title": "empty"}),
            json!({"body": "if paid:\n    ship()\n    notify()", "title": ""}),
            &[],
        );
        assert_eq!(
            lines(&card),
            [
                "Issue: i",
                "Title: empty → “empty”",
                "Description: if paid:\n␣␣␣␣ship()\n␣␣␣␣notify() → if paid:\n␣␣␣␣ship()\nnotify()",
            ]
        );
        // No two texts look the same.
        let all = [
            "a b",
            "a  b",
            " a b",
            "a b ",
            "a\tb",
            "a\nb",
            "a\r\nb",
            "a\u{a0}b",
            "a\u{200b}b",
            "a\u{200d}b",
            "a␣b",
            "a↵\nb",
            "a⇥b",
            "a\\u{200b}b",
            "a\u{202e}b",
            "a\\b",
            "ab",
            "a\u{fe0f}b",
            "a\u{3164}b",
        ];
        let seen: BTreeSet<String> = all.iter().map(|s| drawn(s)).collect();
        assert_eq!(seen.len(), all.len(), "{seen:?}");
        assert!(
            seen.iter()
                .all(|s| !s.contains(['\r', '\u{202e}', '\u{200b}', '\u{200d}']))
        );
        // The joiner and the colour sign stay where they shape an emoji, and only there.
        for real in [
            "Fine ❤\u{fe0f} · ok",
            "👩\u{200d}💻",
            "👩🏽\u{200d}💻",
            "🏳\u{fe0f}\u{200d}🌈",
            "👩\u{200d}❤\u{fe0f}\u{200d}👨",
        ] {
            assert_eq!(drawn(real), real);
        }
        for hidden in [
            "Pay →\u{200d} now",
            "Pay →\u{fe0f} now",
            "→\u{200d}💻",
            "👩\u{200d}",
            "👩\u{200d} 💻",
            "👩\u{200d}\u{200d}💻",
            "👩\u{fe0f}\u{fe0f}",
            "✓\u{200d}✓",
            "1\u{fe0f}",
            "\u{fe0f}",
        ] {
            assert!(drawn(hidden).contains("\\u{"), "{hidden:?}");
        }
        // Every short text out of the signs that could pass for each other.
        let signs = [
            ' ', '\n', 'a', '👩', '❤', '→', '\u{200d}', '\u{fe0f}', '\\', 'u', '␣', '↵',
        ];
        let mut texts = vec![String::new()];
        for _ in 0..4 {
            let longer = texts
                .iter()
                .flat_map(|t| signs.map(|c| format!("{t}{c}")))
                .collect::<Vec<_>>();
            texts.extend(longer);
            texts.sort();
            texts.dedup();
        }
        let seen: BTreeSet<String> = texts.iter().map(|t| drawn(t)).collect();
        assert_eq!(seen.len(), texts.len());
    }

    #[test]
    fn a_card_says_which_record_it_means() {
        let project = |id: &str, slug: &str, name: &str| {
            let now = json!({"id": id, "rev": "1", "name": "Widgets", "slug": slug, "tier": "firma",
                "health": "on_track", "archived": false});
            let mut input = now.clone();
            input["expected"] = json!("1");
            input["name"] = json!(name);
            input["health"] = json!("at_risk");
            input.as_object_mut().unwrap().remove("rev");
            let mut card = suggestion("project.save", &input, Some(&now), Base::Same, &[]);
            card.note("Reason", "Late");
            card
        };
        assert_eq!(
            lines(&project("p1", "widgets", "Widgets")),
            [
                "Project: widgets",
                "Reason: Late",
                "Health: on_track → at_risk"
            ]
        );
        assert_eq!(
            lines(&project("p2", "widgets-archive", "Widgets"))[0],
            "Project: widgets-archive"
        );
        let page = |scope: &str| {
            let now = json!({"title": "Plan", "slug": "plan", "markdown": "a", "scope": scope});
            let mut input = now.clone();
            input["markdown"] = json!("b");
            lines(&suggestion(
                "page.save",
                &input,
                Some(&now),
                Base::Same,
                &[],
            ))
        };
        assert_eq!(page("workspace"), ["Page: /wiki/plan", "Text: a → b"]);
        assert_eq!(page("private")[0], "Page: /wiki/plan (private)");
        let step = json!({"id": "i", "status": "canceled"});
        let now = json!({"number": 12, "status": "todo"});
        let card = suggestion("issue.transition", &step, Some(&now), Base::Same, &[]);
        assert_eq!(lines(&card), ["Issue: Z-12", "Status: todo → canceled"]);
        let label = json!({"id": "l7", "name": "a", "color": "#fff"});
        let card = suggestion("label.save", &label, Some(&label), Base::Moved, &[]);
        assert_eq!(lines(&card), ["Label: l7"]);
        // What does not exist yet cannot be mixed up with anything.
        let card = suggestion("label.save", &label, None, Base::Same, &[]);
        assert_eq!(lines(&card), ["Name: a", "Color: #fff"]);
    }

    /// Any change of any field, also to a value that no server sends today, is on the card or takes
    /// the approval away.
    #[test]
    fn no_change_of_any_field_passes_unseen() {
        let values = [
            json!(null),
            json!(""),
            json!("empty"),
            json!("“empty”"),
            json!("““empty””"),
            json!("Empty"),
            json!("null"),
            json!("yes"),
            json!("❤"),
            json!("❤\u{fe0f}"),
            json!("a"),
            json!("a "),
            json!("a\u{200d}"),
            json!("r1"),
            json!("r2"),
            json!("r3"),
            json!(true),
            json!(false),
            json!(1),
            json!([]),
            json!(["r1"]),
            json!(["r1", "r2"]),
            json!(["r3"]),
            json!([1]),
            json!({}),
            json!({"goal": "a"}),
        ];
        // Two of each kind that nothing tells apart, and one that is called like nothing.
        let names: Vec<Named> = [
            "project",
            "actor",
            "issue",
            "label",
            "milestone",
            "cycle",
            "contact",
            "company",
            "deal",
        ]
        .iter()
        .flat_map(|kind| {
            [("r1", "Twin"), ("r2", "Twin"), ("r3", "empty")]
                .map(|(id, name)| named(kind, id, name, "same"))
        })
        .collect();
        let looks = |s: &str| s.replace(shapes, "");
        let (mut fields, mut never) = (0, vec![]);
        for (op, all) in written() {
            for name in all {
                if FRAME.contains(&name.as_str()) {
                    continue;
                }
                let parts = match name.as_str() {
                    "about" => vec!["contacts", "companies", "deals"],
                    "stand" => vec!["goal", "done", "next", "where", "open", "mood"],
                    _ => vec![""],
                };
                for part in parts {
                    fields += 1;
                    let holds = |v: &Value| match part {
                        "" => json!({ (name.as_str()): v }),
                        part => json!({ (name.as_str()): { (part): v } }),
                    };
                    let mut offers = false;
                    let sends = |v: &Value| match op {
                        "issue.create" => json!({"id": "i", "fields": holds(v)}),
                        "issue.update" => json!({"id": "i", "patch": holds(v)}),
                        _ => {
                            let mut whole = holds(v);
                            whole["id"] = json!("i");
                            whole["expected"] = json!("1");
                            whole
                        }
                    };
                    for old in &values {
                        for new in &values {
                            let mut now = holds(old);
                            for kept in KEPT {
                                now[kept] = json!("i");
                            }
                            let now = (op != "issue.create").then_some(&now);
                            let card = suggestion(op, &sends(new), now, Base::Same, &names);
                            let set = |v: &Value| match v {
                                Value::Null => json!([]),
                                Value::Array(l) => {
                                    json!(l.iter().map(Value::to_string).collect::<BTreeSet<_>>())
                                }
                                v => v.clone(),
                            };
                            let same = if op == "issue.create" {
                                blank(new)
                            } else if matches!(name.as_str(), "labels" | "about") {
                                set(old) == set(new)
                            } else {
                                old == new
                            };
                            let offered = card.offer(true, 9_000) == Offer::Approve;
                            offers |= offered && !same;
                            // The identity stands first and is no change.
                            let told = card.lines.iter().skip(card.notes).any(|l| {
                                l.before
                                    .as_ref()
                                    .is_none_or(|b| looks(b) != looks(&l.after))
                                    || l.after.contains("\\u{")
                            });
                            assert!(
                                same || told || !offered,
                                "{op} {name} {part}: {old} → {new} {card:?}"
                            );
                        }
                    }
                    if !offers {
                        never.push(format!("{op} {name} {part}"));
                    }
                }
            }
        }
        assert!(fields > 50, "{fields}");
        // Every field that this version knows can be approved.
        assert_eq!(
            never,
            ["issue.create stand mood", "issue.update stand mood"]
        );
    }

    #[test]
    fn a_long_text_needs_the_full_view() {
        let (old, new) = (
            "Ask. ".repeat(200),
            format!("{}Never ask.", "Ask. ".repeat(200)),
        );
        let card = update(json!({"body": new}), json!({"body": old}), &[]);
        assert_eq!(card.offer(false, 9_000), Offer::ShowAll);
        assert_eq!(card.offer(true, 9_000), Offer::Approve);
        assert_eq!(card.offer(true, 900), Offer::Never(TOO_LARGE.into()));
        assert_eq!(card.shown(true)[1].after, drawn(&new));
        // The short card shows where it differs.
        let short = &card.shown(false)[1];
        assert!(short.after.starts_with('…') && short.after.ends_with("Never ask."));
        let many = json!({"id": "i", "expected": "1", "patch": {"body": "x".repeat(601)}});
        let card = suggestion("issue.update", &many, Some(&json!({})), Base::Same, &[]);
        assert_eq!(card.shown(false)[1].after.chars().count(), 601);
        assert_eq!(card.offer(false, 9_000), Offer::ShowAll);
    }

    /// A long text of many lines shows what comes and what goes, and nothing of it is left out.
    #[test]
    fn a_long_text_of_many_lines_is_a_difference() {
        let old: Vec<String> = (0..80).map(|n| format!("Paragraph {n} stays.")).collect();
        let mut new = old.clone();
        new[40] = "Paragraph 40 is new.".into();
        new.insert(60, String::new());
        new.push("One more at the end.".into());
        let card = |new: &[String]| {
            update(
                json!({"body": new.join("\n")}),
                json!({"body": old.join("\n")}),
                &[],
            )
        };
        let c = card(&new);
        assert!(c.differs());
        assert_eq!(c.offer(false, 20_000), Offer::Approve);
        let same = |n: usize| Part::Same(old[n].clone());
        assert_eq!(
            c.shown(false)[1].parts,
            [
                Part::Rest(39),
                same(39),
                Part::Gone(old[40].clone()),
                Part::New(new[40].clone()),
                same(41),
                Part::Rest(17),
                same(59),
                Part::New("↵".into()),
                same(60),
                Part::Rest(18),
                same(79),
                Part::New("One more at the end.".into()),
            ]
        );
        // The whole text is the new one, with what goes in its place.
        let whole = &c.shown(true)[1].parts;
        assert!(!whole.iter().any(|p| matches!(p, Part::Rest(_))));
        let of = |keep: fn(&Part) -> bool| {
            let words = whole.iter().filter(|p| keep(p)).map(|p| p.told().1);
            words.collect::<Vec<_>>().join("\n").replace('↵', "")
        };
        assert_eq!(of(|p| !matches!(p, Part::Gone(_))), new.join("\n"));
        assert_eq!(of(|p| !matches!(p, Part::New(_))), old.join("\n"));
        // Two lines that look the same are told apart.
        let mut new = old.clone();
        new[7] = format!("{}\u{200c}", "نامه");
        let mut old = old.clone();
        old[7] = "نامه".into();
        let c = update(
            json!({"body": new.join("\n")}),
            json!({"body": old.join("\n")}),
            &[],
        );
        let parts = &c.shown(false)[1].parts;
        assert!(parts.iter().any(|p| p.told().1.contains("\\u{200c}")));
        // What nobody can see is refused here as well.
        new[9] = "safe \u{202E}lave".into();
        let c = update(
            json!({"body": new.join("\n")}),
            json!({"body": old.join("\n")}),
            &[],
        );
        assert_eq!(c.offer(false, 20_000), Offer::Never(HIDDEN.into()));
    }

    #[test]
    fn what_has_no_words_is_never_approved() {
        let never = |c: Card, field: &str| {
            let Offer::Never(why) = c.offer(true, 90_000) else {
                panic!("{c:?}")
            };
            assert!(why.contains(field), "{why}");
        };
        let now = json!({"title": "A", "project": null, "stand": null});
        never(
            update(json!({"budget": 5, "title": "B"}), now.clone(), &[]),
            "budget",
        );
        never(update(json!({"budget": null}), now.clone(), &[]), "budget");
        never(
            update(json!({"title": {"de": "B"}}), now.clone(), &[]),
            "title.de",
        );
        never(
            update(json!({"project": "p9"}), now.clone(), &[]),
            "Project",
        );
        never(
            update(json!({"project": null}), json!({"project": "p9"}), &[]),
            "Project",
        );
        never(
            update(json!({"stand": {"mood": "fine"}}), now, &[]),
            "stand.mood",
        );
        let put = |op: &str, input: Value, now: Value| {
            suggestion(op, &input, Some(&now), Base::Same, &[])
        };
        never(
            put("issue.merge", json!({"id": "i"}), json!({})),
            "issue.merge",
        );
        never(
            put(
                "issue.transition",
                json!({"id": "i", "status": "canceled", "silent": true}),
                json!({"status": "todo"}),
            ),
            "silent",
        );
        // It saves the record whole, so a field it does not send is lost.
        let label = json!({"id": "l", "name": "a", "color": "#fff"});
        never(
            put(
                "label.save",
                label.clone(),
                json!({"id": "l", "rev": "2", "name": "a", "icon": "star"}),
            ),
            "icon",
        );
        let input = json!({"id": "i", "expected": "1", "patch": {"title": "B"}});
        for (base, why) in [(Base::Moved, OUTDATED), (Base::Unseen, UNSEEN)] {
            let card = suggestion("issue.update", &input, None, base, &[]);
            assert_eq!(card.offer(true, 90_000), Offer::Never(why.into()));
        }
    }

    /// Every field that a write of these operations can carry.
    fn written() -> Vec<(&'static str, Vec<String>)> {
        use crate::{
            Fields, IssueTransitionInput, LabelSaveInput, PageSaveInput, Patch, ProjectSaveInput,
        };
        let names = |schema: schemars::Schema| {
            let v = serde_json::to_value(schema).unwrap();
            let all = v["properties"].as_object().unwrap();
            all.keys().cloned().collect::<Vec<_>>()
        };
        vec![
            ("issue.create", names(schemars::schema_for!(Fields))),
            ("issue.update", names(schemars::schema_for!(Patch))),
            (
                "issue.transition",
                names(schemars::schema_for!(IssueTransitionInput)),
            ),
            (
                "project.save",
                names(schemars::schema_for!(ProjectSaveInput)),
            ),
            ("label.save", names(schemars::schema_for!(LabelSaveInput))),
            ("page.save", names(schemars::schema_for!(PageSaveInput))),
        ]
    }

    #[test]
    fn every_field_of_a_write_is_known() {
        for (op, all) in written() {
            let any = json!({"fields": {}, "patch": {}});
            let known = parts(op, &any).unwrap().0;
            for name in all {
                let framed = FRAME.contains(&name.as_str());
                let named = |f: &str| f.split('.').next() == Some(&name);
                assert!(framed || known.iter().any(|f| named(f.0)), "{op}: {name}");
            }
        }
        // Each part of a stand has its line.
        let stand = serde_json::to_value(schemars::schema_for!(crate::Stand)).unwrap();
        for part in stand["properties"].as_object().unwrap().keys() {
            let path = format!("stand.{part}");
            assert!(ISSUE.iter().any(|f| f.0 == path), "{path}");
        }
    }
}
