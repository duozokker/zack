//! What a suggestion changes, as a person reads it before they decide. The Inbox of the app and the
//! page in the browser both ask here, so both hold to one rule: what a card cannot show in full
//! cannot be approved from it.
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// A longer value is cut on the short card, and a card with more lines than this ends early.
const VALUE: usize = 600;
const LINES: usize = 20;

pub const OUTDATED: &str = "This was suggested for an older version, so it cannot be approved any more. Reject it and ask for a fresh suggestion.";
pub const UNSEEN: &str =
    "The current version is not available to you, so this cannot be approved here.";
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
}
impl Line {
    fn long(&self) -> bool {
        let long = |s: &str| s.chars().nth(VALUE).is_some();
        long(&self.after) || self.before.as_deref().is_some_and(long)
    }
    /// The line on the short card. A long text starts shortly before its first difference.
    pub fn short(&self) -> Line {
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
    /// How many of the lines say which record it is and why. They come first.
    notes: usize,
}
impl Card {
    pub fn new(base: Base) -> Self {
        Self {
            lines: vec![],
            base,
            unsaid: vec![],
            notes: 0,
        }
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
            let line = Line {
                field: field.into(),
                before: None,
                after: drawn(text),
            };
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
        let looks = |s: &str| s.replace(JOINS, "");
        let (before, after) = match before {
            Some((old, was)) if looks(&was) == looks(&word) => (Some(raw(old)), raw(after)),
            before => (before.map(|b| b.1), word),
        };
        self.lines.push(Line {
            field: field.into(),
            before,
            after,
        });
    }
}

const EMPTY: &str = "empty";
enum Sort {
    Text,
    Flag,
    /// The id of one record of this kind.
    One(&'static str),
    /// Many of them, in no order.
    Many(&'static str),
    /// The record it goes behind. What it stood behind until now is not said.
    Next(&'static str),
    /// An instruction, which has no current value.
    Order,
}
use Sort::{Flag, Many, Next, One, Order, Text};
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
    ("planned_on", "Planned", Text),
    ("renew_backlog", "Renew backlog", Order),
    ("after", "Move behind", Next("issue")),
    ("first", "Move to the top", Order),
    ("archived", "Archived", Flag),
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
    ("goal", "Goal", Text),
];
const LABEL: Fields = &[
    ("name", "Name", Text),
    ("color", "Color", Text),
    ("archived", "Archived", Flag),
];
const PAGE: Fields = &[
    ("title", "Title", Text),
    ("slug", "Slug", Text),
    ("project", "Project", One("project")),
    ("purpose", "Purpose", Text),
    ("scope", "Scope", Text),
    ("markdown", "Text", Text),
];
/// Parts of a write that say which record it means and why, not what changes.
const FRAME: [&str; 4] = ["id", "expected", "mode", "evidence"];
/// What the server keeps itself. No write can change it.
const KEPT: [&str; 7] = [
    "id",
    "rev",
    "author",
    "updated_at",
    "links",
    "backlinks",
    "quiet",
];

/// The ids in a suggestion and in the current version, for whoever has to look their names up.
pub fn ids(op: &str, input: &Value, now: Option<&Value>) -> BTreeSet<String> {
    let Some((fields, sent, _)) = parts(op, input) else {
        return BTreeSet::new();
    };
    let mut found = BTreeSet::new();
    for (name, _, sort) in fields {
        for v in [sent.get(*name), now.map(|n| &n[*name])]
            .into_iter()
            .flatten()
        {
            match sort {
                One(_) | Next(_) => found.extend(v.as_str().map(str::to_owned)),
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
    Line {
        field: field.into(),
        before: None,
        after: drawn(&handle.unwrap_or_else(|| id.into())),
    }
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
            Order | Next(_) if new.keys().any(|path| is(path, name)) => None,
            Order | Next(_) => continue,
            _ => before,
        };
        let same = match &before {
            Some(before) => sort.same(before, &after),
            // A new record starts with what it says. Nothing said is no line.
            None => blank(&after) && !matches!(sort, Order | Next(_)),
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
            (Next(_), Value::Null) => None,
            (_, Value::Null) => Some(EMPTY.into()),
            (Text, Value::String(s)) => Some(text(s)),
            (Flag, v) => v.as_bool().map(yes),
            (One(kind) | Next(kind), Value::String(id)) => tell(names, kind, id),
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
    let mut out = String::new();
    for c in drawn(&v.to_string()).chars() {
        if JOINS.contains(&c) {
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

/// These two shape an emoji. Anywhere else they hide something.
const JOINS: [char; 2] = ['\u{200d}', '\u{fe0f}'];
/// The first and the last sign of each range of emoji, after Unicode. Arrows, geometric forms, letters
/// and digits are left out, although some of them can be drawn as one.
const EMOJI: &str = "⌚⌛⌨⌨⏏⏏⏩⏳⏸⏺☀☄☎☎☑☑☔☕☘☘☝☝☠☠☢☣☦☦☪☪☮☯☸☺♀♀♂♂♈♓♟♠♣♣♥♦♨♨♻♻♾♿⚒⚗⚙⚙⚛⚜⚠⚡⚧⚧⚪⚫⚰⚱⚽⚾⛄⛅⛈⛈⛎⛏⛑⛑⛓⛔⛩⛪⛰⛵⛷⛺⛽⛽✂✂✅✅✈✍✏✏✒✒✔✔✖✖✝✝✡✡✨✨✳✴❄❄❇❇❌❌❎❎❓❕❗❗❣❤➕➗➰➰➿➿⭐⭐⭕⭕🀄🀄🃏🃏🌀🌡🌤🎓🎖🎗🎙🎛🎞🏰🏳🏵🏷📽📿🔽🕉🕎🕐🕧🕯🕰🕳🕺🖇🖇🖊🖍🖐🖐🖕🖖🖤🖥🖨🖨🖱🖲🖼🖼🗂🗄🗑🗓🗜🗞🗡🗡🗣🗣🗨🗨🗯🗯🗳🗳🗺🙏🚀🛅🛋🛒🛕🛗🛜🛥🛩🛩🛫🛬🛰🛰🛳🛼🟠🟫🟰🟰🤌🤺🤼🥅🥇🧿🩰🩼🪀🪉🪏🫆🫎🫜🫟🫩🫰🫸";
fn emoji(c: char) -> bool {
    let mut ends = EMOJI.chars();
    while let (Some(first), Some(last)) = (ends.next(), ends.next()) {
        if (first..=last).contains(&c) {
            return true;
        }
    }
    false
}

/// A text with nothing invisible in it. Two different texts never come out the same: line breaks,
/// tabs and spaces that nobody would see get a mark, and what has no shape is spelled out.
pub fn drawn(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut before = None;
    // Whether an emoji ends here, with or without the sign that gives it its colours.
    let mut drew = false;
    let mut rest = s.chars().peekable();
    while let Some(c) = rest.next() {
        let next = rest.peek().copied();
        let edge = |c: Option<char>| c.is_none_or(|c| matches!(c, ' ' | '\n' | '\t'));
        let spelled = match c {
            ' ' if edge(before) || edge(next) => {
                out.push('␣');
                false
            }
            ' ' => {
                out.push(' ');
                false
            }
            '\n' => {
                out.push_str("↵\n");
                false
            }
            '\t' => {
                out.push('⇥');
                false
            }
            '␣' | '↵' | '⇥' => true,
            '\\' => next == Some('u'),
            '\u{fe0f}' => !before.is_some_and(emoji),
            '\u{200d}' => !(drew && next.is_some_and(emoji)),
            '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{115f}'
            | '\u{1160}'
            | '\u{17b4}'
            | '\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{2800}'
            | '\u{3164}'
            | '\u{fe00}'..='\u{fe0e}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff0}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e0fff}' => true,
            c => c.is_control() || c.is_whitespace(),
        };
        if spelled {
            out.extend(c.escape_unicode());
        } else if !matches!(c, ' ' | '\n' | '\t') {
            out.push(c);
        }
        drew = emoji(c) || c == '\u{fe0f}' && !spelled;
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

    #[test]
    fn a_place_and_a_quiet_project_can_be_approved() {
        let names = [named("issue", "i2", "Z-2 Paint", "")];
        let (behind, now) = (json!({"after": "i2"}), json!({"position": 7.0}));
        let card = update(behind.clone(), now.clone(), &names);
        assert_eq!(lines(&card), ["Issue: i", "Move behind: Z-2 Paint"]);
        assert_eq!(card.offer(false, 9_000), Offer::Approve);
        let input = json!({"patch": behind});
        assert!(ids("issue.update", &input, None).contains("i2"));
        let card = update(behind, now.clone(), &[]);
        assert!(matches!(card.offer(false, 9_000), Offer::Never(_)));
        let card = update(json!({"first": true}), now, &[]);
        assert_eq!(lines(&card), ["Issue: i", "Move to the top: yes"]);
        assert_eq!(card.offer(false, 9_000), Offer::Approve);
        let input = json!({"id": "p", "expected": "2", "name": "B", "archived": false});
        let now =
            json!({"id": "p", "rev": "2", "name": "A", "archived": true, "quiet": "2026-01-02"});
        let card = suggestion("project.save", &input, Some(&now), Base::Same, &[]);
        assert_eq!(
            lines(&card),
            ["Project: p", "Name: A → B", "Archived: yes → no"]
        );
        assert_eq!(card.offer(false, 9_000), Offer::Approve);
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
                "Description: if paid:↵\n␣␣␣␣ship()↵\n␣␣␣␣notify() → if paid:↵\n␣␣␣␣ship()↵\nnotify()",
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
        let names: Vec<Named> = ["project", "actor", "issue", "label", "milestone", "cycle"]
            .iter()
            .flat_map(|kind| {
                [("r1", "Twin"), ("r2", "Twin"), ("r3", "empty")]
                    .map(|(id, name)| named(kind, id, name, "same"))
            })
            .collect();
        let looks = |s: &str| s.replace(JOINS, "");
        let (mut fields, mut never) = (0, vec![]);
        for (op, all) in written() {
            for name in all {
                if FRAME.contains(&name.as_str()) {
                    continue;
                }
                let parts = match name.as_str() {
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
                            } else if name == "labels" {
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
