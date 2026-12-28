//! Contacts of the open project: what is typed there, and every action on them.
use super::*;
use crate::store::CONTACT_FIELDS as WIRE;
use chrono::{Datelike, Days, Local, NaiveDate, NaiveTime, TimeZone, Weekday};

#[derive(Clone, Debug)]
pub enum ContactAct {
    /// The project's own menu, as long as it has no contact.
    ProjectMenu,
    /// Go to the contacts of the open project and start typing.
    Start,
    Tab(bool),
    Board(bool),
    Fold(Stage),
    Add,
    Open(String),
    Close,
    StageMenu(String),
    ToStage(String, Stage),
    OwnerMenu(String),
    ToOwner(String, String),
    MoreMenu(String),
    Private(String, bool),
    Archive(String),
    /// The typed next step becomes an issue.
    SaveStep,
    Meeting(bool),
    DayMenu,
    Day(u32),
    SaveNote,
    /// What can be done with one note.
    NoteMenu(String),
    FixNote(String),
    RemoveNote(String),
}

/// View state and typed text. Lives as long as the window.
#[derive(Clone, Debug)]
pub struct Contacts {
    /// The project shows its contacts instead of its issues.
    pub on: bool,
    pub board: bool,
    pub fold: HashSet<Stage>,
    pub open: Option<String>,
    pub cur: String,
    pub drop_on: Option<Stage>,
    pub add: TextEdit,
    pub name: TextEdit,
    pub company: TextEdit,
    pub email: TextEdit,
    pub phone: TextEdit,
    /// The four fields as they were before anybody typed in them.
    was: [String; 4],
    seen: Option<sync::Seen>,
    note_seen: Option<sync::Seen>,
    pub step: TextEdit,
    pub note: TextEdit,
    /// How high the field for a note and its buttons are drawn. A message stands above them.
    pub foot: f32,
    pub meeting: bool,
    pub with: TextEdit,
    /// Days since the meeting.
    pub day: u32,
    /// The note whose words are being corrected, and those words.
    pub fix: Option<String>,
    pub words: TextEdit,
    /// The note as it was before anybody typed in it.
    words_was: String,
    /// The field to put the caret in after the current action.
    pub focus: Option<&'static str>,
    /// Half-typed text about contacts that are not open, until they are.
    pub half: Vec<Value>,
}
impl Default for Contacts {
    fn default() -> Self {
        Self {
            on: false,
            board: false,
            fold: HashSet::from([Stage::Lost]),
            open: None,
            cur: String::new(),
            drop_on: None,
            add: TextEdit::default(),
            name: TextEdit::default(),
            company: TextEdit::default(),
            email: TextEdit::default(),
            phone: TextEdit::default(),
            was: Default::default(),
            seen: None,
            note_seen: None,
            step: TextEdit::default(),
            note: TextEdit::default(),
            foot: 98.0,
            meeting: false,
            with: TextEdit::default(),
            day: 0,
            fix: None,
            words: TextEdit::default(),
            words_was: String::new(),
            focus: None,
            half: vec![],
        }
    }
}
impl Contacts {
    /// What nobody saved yet about the open contact.
    pub fn typed_half(&self) -> Option<Value> {
        let id = self.open.as_ref()?;
        let fix = self.fix.as_ref().map(|n| json!([n, self.words.text]));
        let any = [&self.step, &self.note, &self.with].map(typed);
        (any.contains(&true) || fix.is_some()).then(|| {
            json!({"contact": id, "step": self.step.text, "note": self.note.text,
                "with": self.with.text, "meeting": self.meeting, "day": self.day, "fix": fix})
        })
    }
    /// Lays it aside. Every way to clear these fields, to leave the contact or to switch to another
    /// one begins here.
    fn park(&mut self) {
        self.half.extend(self.typed_half());
        for e in [&mut self.step, &mut self.note, &mut self.with] {
            e.clear();
        }
        (self.meeting, self.day, self.fix) = (false, 0, None);
    }
    /// No contact is open.
    fn shut(&mut self) {
        self.park();
        self.open = None;
    }
    /// Puts it back once that contact is open.
    pub fn take_half(&mut self) {
        if self.typed_half().is_some() {
            return;
        }
        let of = |v: &Value| self.open.as_ref().is_some_and(|id| v["contact"] == **id);
        let Some(at) = self.half.iter().position(of) else {
            return;
        };
        let v = self.half.remove(at);
        for (k, edit) in ["step", "note", "with"].into_iter().zip([
            &mut self.step,
            &mut self.note,
            &mut self.with,
        ]) {
            caret::put(edit, v[k].as_str().unwrap_or_default());
        }
        self.meeting = v["meeting"] == true;
        self.day = v["day"].as_u64().unwrap_or(0) as u32;
        if let Some(id) = v["fix"][0].as_str() {
            let words = v["fix"][1].as_str().unwrap_or_default();
            (self.fix, self.words) = (Some(id.into()), TextEdit::new(words));
            // Words that come back count as typed.
            self.words_was.clear();
        }
    }
    pub fn leave(&mut self) {
        self.on = false;
        self.shut();
    }
    fn typed(&self) -> [String; 4] {
        [&self.name, &self.company, &self.email, &self.phone].map(|e| e.text.trim().to_string())
    }
    fn edits(&mut self) -> [&mut TextEdit; 4] {
        [
            &mut self.name,
            &mut self.company,
            &mut self.email,
            &mut self.phone,
        ]
    }
    fn load(&mut self, c: &Contact) {
        self.was = fields(c).map(String::from);
        let new = self.was.clone().map(TextEdit::new);
        [self.name, self.company, self.email, self.phone] = new;
    }
    /// Which fields somebody typed in.
    fn touched(&self) -> [bool; 4] {
        let typed = self.typed();
        std::array::from_fn(|n| typed[n] != self.was[n].trim())
    }
    /// The contact changed underneath. What is being typed stays, every other field shows the news.
    fn follow(&mut self, c: &Contact, latest: Option<sync::Seen>) {
        let mut touched = self.touched();
        for (on, edit) in touched.iter_mut().zip(self.edits()) {
            *on |= edit.is_composing();
        }
        if let Some(latest) = latest {
            self.seen
                .get_or_insert_default()
                .follow(&latest, WIRE, touched);
        }
        for n in (0..4).filter(|n| !touched[*n]) {
            let new = fields(c)[n];
            if self.was[n] != new {
                self.was[n] = new.into();
                caret::put(self.edits()[n], new);
            }
        }
    }
}

fn fields(c: &Contact) -> [&str; 4] {
    [&c.name, &c.company, &c.email, &c.phone]
}
/// What the server takes, in characters.
const MOST: [usize; 4] = [180, 160, 254, 60];
const NOTE: usize = 20_000;
const TOO_LONG: &str = "That is too long for one note. 20,000 characters fit.";

/// What one typed or pasted line says about a contact.
#[derive(Debug, Default, PartialEq)]
pub struct Line {
    pub name: String,
    pub company: String,
    pub email: String,
    pub phone: String,
    /// What is not clearly one of the above. Nothing that was typed gets lost.
    pub rest: Vec<String>,
}

fn is_email(w: &str) -> bool {
    w.split_once('@').is_some_and(|(a, b)| {
        !a.is_empty() && !b.contains('@') && b.contains('.') && !b.starts_with('.')
    })
}
/// "2026-12-27", "27.12.2026" or "12/27/26".
fn is_date(p: &str) -> bool {
    ['-', '.', '/'].iter().any(|sep| {
        let l: Vec<&str> = p.trim_end_matches('.').split(*sep).map(str::trim).collect();
        let digits = l.iter().all(|x| x.chars().all(|c| c.is_ascii_digit()));
        let sizes: Vec<usize> = l.iter().map(|x| x.len()).collect();
        digits && matches!(sizes[..], [4, 1..=2, 1..=2] | [1..=2, 1..=2, 2 | 4])
    })
}
/// A phone number that cannot be read as anything else, without the word in front of it. A bare
/// number could be an order or a postcode, so it takes a "+", a "0" or gaps.
fn phone(p: &str) -> Option<&str> {
    const LABELS: [&str; 9] = [
        "tel", "phone", "telefon", "fon", "mobile", "mobil", "cell", "handy", "t",
    ];
    let at = p.find(|c: char| !c.is_alphabetic()).unwrap_or(p.len());
    let (word, after) = p.split_at(at);
    let sign = after.starts_with(['.', ':']);
    let labelled = LABELS.contains(&word.to_lowercase().as_str()) && (sign || word.len() > 1);
    let p = if labelled {
        after.trim_start_matches(['.', ':', ' '])
    } else {
        p
    };
    // An extension is part of the number: "ext 9", "x42".
    let low = p.to_ascii_lowercase();
    let end = low.find(|c: char| c.is_ascii_alphabetic());
    let (number, ext) = low.split_at(end.unwrap_or(low.len()));
    let digits = ["ext", "x"].iter().find_map(|w| ext.strip_prefix(w));
    let digits = digits.map(|d| d.trim_start_matches(['.', ':']).trim());
    let whole = digits.map_or(ext.is_empty(), |d| {
        !d.is_empty() && d.len() < 7 && d.chars().all(|c| c.is_ascii_digit())
    });
    let count = number.chars().filter(char::is_ascii_digit).count();
    let shape = number
        .chars()
        .all(|c| c.is_ascii_digit() || " +-/().".contains(c));
    let number = number.trim();
    let clear = labelled
        || number.starts_with(['+', '0', '('])
        || (count >= 7 && number.contains([' ', '-', '/', '.']));
    (whole && shape && clear && (6..=15).contains(&count) && !is_date(number)).then_some(p.trim())
}
/// Whether a legal form stands behind the first word. The short ones are ordinary letters in some
/// language, so they count only as a company writes them: "Example AG", "Example e.V.".
fn is_company(p: &str) -> bool {
    const FORMS: [&str; 11] = [
        "gmbh", "mbh", "ohg", "gbr", "kgaa", "inc", "llc", "ltd", "corp", "plc", "srl",
    ];
    const SHORT: [&str; 12] = [
        "AG", "KG", "UG", "SE", "SA", "BV", "NV", "OY", "AB", "eG", "eV", "eK",
    ];
    let words: Vec<&str> = p
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .collect();
    (1..words.len()).any(|n| {
        let bare = words[n].replace('.', "");
        FORMS.contains(&bare.to_lowercase().as_str())
            || SHORT.contains(&bare.as_str())
            || (n > 1 && words[n - 1] == "&" && bare.eq_ignore_ascii_case("co"))
    })
}
fn letters(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Reads "Anna Berg, anna@example.com, Example GmbH" by rules alone. What they do not settle is
/// left for a note instead of being guessed into a field.
pub fn read_line(text: &str) -> Line {
    let mut out = Line::default();
    let mut words: Vec<String> = vec![];
    for part in text.split([',', ';', '|', '\t', '<', '>', '\n']) {
        // An address may stand among other words, a number behind them.
        let mut left = vec![];
        for w in part.split_whitespace() {
            let mail = w
                .trim_start_matches("mailto:")
                .trim_matches(['(', ')', '"', '.', ':']);
            if out.email.is_empty() && is_email(mail) {
                out.email = mail.into();
            } else {
                left.push(w);
            }
        }
        if out.phone.is_empty() {
            for n in 0..left.len() {
                let tail = left[n..].join(" ");
                // Behind other words only what could be nothing else: not "Order 1234-5678".
                let odd = n > 0 && tail.starts_with(|c: char| ('1'..='9').contains(&c));
                let fax = n > 0 && letters(left[n - 1]) == "fax";
                if let Some(p) = phone(&tail).filter(|_| !odd && !fax) {
                    out.phone = p.into();
                    left.truncate(n);
                    break;
                }
            }
        }
        if !left.is_empty() {
            words.push(left.join(" "));
        }
    }
    // "Example, Inc." is one name.
    if let Some(n) = (1..words.len())
        .find(|n| is_company(&format!("x {}", words[*n])) && !words[*n].contains(' '))
    {
        let form = words.remove(n);
        words[n - 1] = format!("{}, {form}", words[n - 1]);
    }

    let named = |w: &String| w.chars().any(char::is_alphabetic) && !w.contains('@');
    // The address says which company it is, as long as somebody else is named beside it.
    let (user, host) = out.email.split_once('@').unwrap_or_default();
    let host = letters(host.rsplit('.').nth(1).unwrap_or_default());
    let user = user.to_lowercase();
    let theirs = |n: usize| {
        !host.is_empty()
            && letters(&words[n]) == host
            && (n > 0
                || words[1..].iter().any(|w| {
                    let mut l = w.split_whitespace().map(letters);
                    l.any(|x| x.chars().count() > 1 && user.contains(&x))
                }))
    };
    let firm = words
        .iter()
        .position(|w| is_company(w))
        .or_else(|| (0..words.len()).find(|n| theirs(*n)));
    if let Some(n) = firm {
        out.company = words.remove(n);
    }
    if let Some(n) = words.iter().position(named) {
        out.name = words.remove(n);
    }
    out.rest = words;
    if out.name.is_empty() {
        out.name = match out.email.split_once('@') {
            // A company alone is the contact itself.
            _ if !out.company.is_empty() => std::mem::take(&mut out.company),
            Some((a, _)) => a
                .split(['.', '_', '-', '+'])
                .filter(|x| !x.is_empty())
                .map(|x| {
                    let mut c = x.chars();
                    c.next()
                        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>()
                .join(" "),
            None if !out.phone.is_empty() => std::mem::take(&mut out.phone),
            None if !out.rest.is_empty() => out.rest.remove(0),
            None => String::new(),
        };
    }
    out
}
/// Every line is a contact of its own.
pub fn read_lines(text: &str) -> Vec<Line> {
    text.lines()
        .map(read_line)
        .filter(|l| !l.name.is_empty())
        .collect()
}

fn weekday(w: &str) -> Option<Weekday> {
    use Weekday::*;
    const NAMES: [(Weekday, &str, &str); 7] = [
        (Mon, "monday", "montag"),
        (Tue, "tuesday", "dienstag"),
        (Wed, "wednesday", "mittwoch"),
        (Thu, "thursday", "donnerstag"),
        (Fri, "friday", "freitag"),
        (Sat, "saturday", "samstag"),
        (Sun, "sunday", "sonntag"),
    ];
    NAMES.iter().find(|n| n.1 == w || n.2 == w).map(|n| n.0)
}
fn month(w: &str) -> Option<u32> {
    const NAMES: [(&str, &str); 12] = [
        ("january", "januar"),
        ("february", "februar"),
        ("march", "märz"),
        ("april", "april"),
        ("may", "mai"),
        ("june", "juni"),
        ("july", "juli"),
        ("august", "august"),
        ("september", "september"),
        ("october", "oktober"),
        ("november", "november"),
        ("december", "dezember"),
    ];
    let w = w.trim_end_matches('.');
    let hit = |n: &str| n == w || (w.chars().count() == 3 && n.starts_with(w));
    NAMES
        .iter()
        .position(|n| hit(n.0) || hit(n.1))
        .map(|n| n as u32 + 1)
}
/// A day in words. Without a year it is the next one.
fn day_of(words: &[String], today: NaiveDate) -> Option<NaiveDate> {
    let ahead = |n: u32| today.checked_add_days(Days::new(n.into()));
    let coming = |m: u32, d: u32| {
        NaiveDate::from_ymd_opt(today.year(), m, d)
            .filter(|x| *x >= today)
            .or_else(|| NaiveDate::from_ymd_opt(today.year() + 1, m, d))
    };
    let until = |w: Weekday| {
        let n = (7 + w.num_days_from_monday() - today.weekday().num_days_from_monday()) % 7;
        if n == 0 { 7 } else { n }
    };
    let number = |w: &str| w.trim_end_matches('.').parse::<u32>().ok();
    match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["today" | "heute"] => Some(today),
        ["tomorrow" | "morgen"] => ahead(1),
        ["next", "week"] | ["nächste", "woche"] => ahead(until(Weekday::Mon)),
        ["in", n, "days" | "day" | "tagen" | "tag"] => ahead(number(n).filter(|n| *n < 1000)?),
        ["in", n, "weeks" | "week" | "wochen" | "woche"] => {
            ahead(number(n).filter(|n| *n < 150)? * 7)
        }
        [one] => {
            if let Some(w) = weekday(one) {
                return ahead(until(w));
            }
            if let Ok(d) = one.parse() {
                return Some(d);
            }
            // "8.1." or "8.1.2027". Without the last dot it could be a version.
            let p: Vec<&str> = one.split('.').collect();
            match p[..] {
                [d, m, ""] => coming(m.parse().ok()?, d.parse().ok()?),
                [d, m, y] if y.len() == 4 => {
                    NaiveDate::from_ymd_opt(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)
                }
                _ => None,
            }
        }
        [a, b] => match (month(a), number(b), number(a), month(b)) {
            (Some(m), Some(d), ..) | (_, _, Some(d), Some(m)) => coming(m, d),
            _ => None,
        },
        _ => None,
    }
}
/// "Send the offer on Friday" is what to do and when.
pub fn read_step(text: &str, today: NaiveDate) -> (String, Option<NaiveDate>) {
    let words: Vec<&str> = text.split_whitespace().collect();
    for n in (1..=3).rev().filter(|n| *n < words.len()) {
        let (head, tail) = words.split_at(words.len() - n);
        let tail: Vec<String> = tail
            .iter()
            .map(|w| w.trim_end_matches([',', '!']).to_lowercase())
            .collect();
        let Some(day) = day_of(&tail, today) else {
            continue;
        };
        let mut head = head.to_vec();
        if head.len() > 1
            && let Some("on" | "by" | "until" | "am" | "bis") =
                head.last().map(|w| w.to_lowercase()).as_deref()
        {
            head.pop();
        }
        return (head.join(" ").trim_end_matches(',').to_string(), Some(day));
    }
    (words.join(" "), None)
}

/// The first characters, at most `n`.
fn first(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}
/// The name in a message. It leaves room for what happened.
fn brief(name: &str) -> String {
    match first(name, 32) {
        s if s == name => s,
        s => format!("{}…", s.trim_end()),
    }
}
/// What stands in front of a next step in every list of issues.
fn prefix(c: &Contact) -> String {
    format!("{}: ", first(&c.name, 60).trim_end())
}
/// The step without the name, which stands beside it already.
pub fn step_title<'a>(c: &Contact, title: &'a str) -> &'a str {
    title.strip_prefix(&prefix(c)).unwrap_or(title)
}

impl State {
    pub fn on_contacts(&self) -> bool {
        self.screen == Screen::Projects && self.proj.is_some() && self.contacts.on
    }
    /// The demo stands still on its own day.
    pub fn today(&self) -> NaiveDate {
        if self.live.is_some() {
            return Local::now().date_naive();
        }
        NaiveDate::from_ymd_opt(2026, 12, 27).unwrap_or_default()
    }
    /// Contacts of the open project by stage, the nearest next step first: where each one stands in
    /// the workspace, and where the issue of its next step does, unless that is done.
    pub fn stage_rows(&self) -> [Vec<(usize, Option<usize>)>; 5] {
        let project = self.proj.as_deref().unwrap_or_default();
        let ahead: HashMap<&str, usize> = self
            .db
            .issues
            .iter()
            .enumerate()
            .filter(|(_, i)| i.st != St::Done)
            .map(|(n, i)| (i.id.as_str(), n))
            .collect();
        let mut lists: [Vec<_>; 5] = Default::default();
        let all = self.db.contacts.iter().enumerate();
        for (n, c) in all.filter(|(_, c)| c.project == project) {
            let next = ahead.get(c.next.as_str()).copied();
            let due = next.and_then(|i| self.db.issues[i].due.as_ref());
            let day = due.map_or(i32::MAX, |d| d.day);
            lists[c.stage as usize].push(((day, c.name.to_lowercase(), &c.id), (n, next)));
        }
        lists.map(|mut l| {
            l.sort();
            l.into_iter().map(|x| x.1).collect()
        })
    }
    pub fn stage_lists(&self) -> [Vec<&Contact>; 5] {
        let of = |l: Vec<(usize, _)>| l.into_iter().map(|(n, _)| &self.db.contacts[n]).collect();
        self.stage_rows().map(of)
    }
    /// Contact IDs in the order they are drawn, folded groups left out.
    pub fn contact_order(&self) -> Vec<String> {
        self.contact_rows().into_iter().map(str::to_owned).collect()
    }
    pub(super) fn contact_rows(&self) -> Vec<&str> {
        let c = &self.contacts;
        let lists = self.stage_lists();
        Stage::ALL
            .into_iter()
            .zip(lists)
            .filter(|(s, _)| !c.fold.contains(s) || (c.board && *s != Stage::Lost))
            .flat_map(|(_, l)| l.into_iter().map(|c| c.id.as_str()))
            .collect()
    }
    /// Contacts that match, the ones called `q` first.
    pub(super) fn contact_results(&self, q: &str, hit: &dyn Fn(&str) -> bool) -> Vec<PalItem> {
        let mut found: Vec<&Contact> = self
            .db
            .contacts
            .iter()
            .filter(|c| hit(&format!("{} {} {}", c.name, c.company, c.email)))
            .collect();
        found.sort_by_key(|c| !c.name.to_lowercase().starts_with(q));
        found
            .into_iter()
            .take(6)
            .map(|c| PalItem {
                glyph: Glyph::Icon(&icons::USER),
                text: if c.company.is_empty() {
                    c.name.clone()
                } else {
                    format!("{}, {}", c.name, c.company)
                },
                number: String::new(),
                draft: false,
                keys: "",
                act: Act::Contact(ContactAct::Open(c.id.clone())),
            })
            .collect()
    }

    // ── Typed text ─────────────────────────────────────────────────────────

    /// Write back what was typed in the open contact once the person leaves the field. Only the
    /// fields they touched: a colleague may have changed the others meanwhile.
    pub(super) fn commit_contact(&mut self) {
        self.commit_note();
        let Some(edit) = self.edited_contact() else {
            return;
        };
        let touched = self.contacts.touched();
        for n in (0..4).filter(|n| touched[*n]) {
            // The field shows what is kept, or the next save would bring the rest back.
            let kept = edit["fields"][n].as_str().unwrap_or_default();
            caret::put(self.contacts.edits()[n], kept);
            self.contacts.was[n] = kept.into();
        }
        self.save_details(&edit);
    }
    /// The change that leaving the details of the open contact would make.
    pub(super) fn edited_contact(&self) -> Option<Value> {
        let c = self.db.contact(self.contacts.open.as_ref()?)?;
        let touched = self.contacts.touched();
        if touched == [false; 4] {
            return None;
        }
        let mut fields: Vec<Value> = vec![Value::Null; 4];
        for (n, typed) in self.contacts.typed().iter().enumerate() {
            if touched[n] {
                let kept = first(typed, MOST[n]);
                // A contact without a name cannot be found again.
                let none = n == 0 && kept.is_empty();
                fields[n] = json!(if none { c.name.clone() } else { kept });
            }
        }
        let seen = self.contacts.seen.as_ref().map(sync::Seen::written);
        Some(json!({"contact": c.id, "fields": fields, "seen": seen}))
    }
    /// The same for a change of the last window, which has seen its own version of the contact.
    pub(super) fn finish_details(&mut self, edit: &Value, seen: Option<sync::Seen>) {
        let own = std::mem::replace(&mut self.contacts.seen, seen);
        self.save_details(edit);
        self.contacts.seen = own;
    }
    fn save_details(&mut self, edit: &Value) {
        let id = edit["contact"].as_str().unwrap_or_default();
        let Some(c) = self.db.contact(id).cloned() else {
            return;
        };
        let new: [Option<String>; 4] =
            std::array::from_fn(|n| edit["fields"][n].as_str().map(String::from));
        let mut patch = json!({});
        for (n, new) in new.iter().enumerate() {
            if let Some(new) = new.as_ref().filter(|new| fields(&c)[n] != **new) {
                patch[WIRE[n]] = if new.is_empty() {
                    Value::Null
                } else {
                    json!(new)
                };
            }
        }
        if patch == json!({}) {
            return;
        }
        let name = brief(new[0].as_ref().unwrap_or(&c.name));
        self.save_contact(&c, format!("{name} edited"), patch, |c| {
            let all = [&mut c.name, &mut c.company, &mut c.email, &mut c.phone];
            for (old, new) in all.into_iter().zip(new) {
                if let Some(new) = new {
                    *old = new;
                }
            }
        });
    }
    fn commit_note(&mut self) {
        let Some(id) = self.contacts.fix.take() else {
            return;
        };
        let text = self.contacts.words.text.trim().to_string();
        let Some((on, note)) = self.note(&id) else {
            return;
        };
        if text.is_empty() || text == note.text.trim() {
            return;
        }
        if text.chars().count() > NOTE {
            self.contacts.fix = Some(id);
            return self.say(TOO_LONG, ToastAct::None);
        }
        let patch = json!({ "text": text });
        self.change("Note edited", |db| {
            let notes = db.contact_mut(&on).map(|c| &mut c.notes);
            if let Some(n) = notes.and_then(|l| l.iter_mut().find(|n| n.id == id)) {
                n.text = text;
            }
        });
        self.patch_note(&note, patch);
    }
    /// A note of the open contact, with the ID of that contact.
    pub(super) fn note(&self, id: &str) -> Option<(String, Note)> {
        let c = self.db.contact(self.contacts.open.as_ref()?)?;
        let n = c.notes.iter().find(|n| n.id == id)?;
        Some((c.id.clone(), n.clone()))
    }
    /// Drop references to contacts that no longer exist.
    pub(super) fn repair_contacts(&mut self) {
        match self.contacts.open.as_ref().map(|id| self.db.contact(id)) {
            Some(Some(c)) => {
                let latest = self.live.as_ref().map(|h| h.seen(&c.id));
                self.contacts.follow(c, latest);
                let fix = self.contacts.fix.take();
                let gone = fix.is_some();
                self.contacts.fix = fix.filter(|id| c.notes.iter().any(|n| n.id == *id));
                // Somebody removed the note while this person corrected it. The words become a new one.
                if gone && self.contacts.fix.is_none() {
                    let new = [&self.contacts.note, &self.contacts.words].map(|e| e.text.trim());
                    let new = new.into_iter().filter(|t| !t.is_empty());
                    let new = new.collect::<Vec<_>>().join("\n");
                    let writing = std::mem::take(&mut self.contacts.words.focused);
                    caret::put(&mut self.contacts.note, &new);
                    self.contacts.note.focused |= writing;
                    let end = self.contacts.note.text.len();
                    (self.contacts.note.anchor, self.contacts.note.focus) = (end, end);
                }
                // Nobody typed in it yet: it shows what the note says now.
                let on = self.contacts.fix.as_ref();
                if let Some(n) = on.and_then(|id| c.notes.iter().find(|n| n.id == *id))
                    && n.text != self.contacts.words_was
                    && !caret::busy(&self.contacts.words, &self.contacts.words_was)
                {
                    caret::put(&mut self.contacts.words, &n.text);
                    self.contacts.words_was.clone_from(&n.text);
                    self.contacts.note_seen = self.live.as_ref().map(|h| h.seen(&n.id));
                }
            }
            _ => self.contacts.shut(),
        }
        if self.on_contacts() && self.db.contact(&self.contacts.cur).is_none() {
            self.contacts.cur = self.contact_order().into_iter().next().unwrap_or_default();
        }
    }

    // ── Writing ────────────────────────────────────────────────────────────

    /// One change to one contact. Only the touched fields travel.
    fn save_contact(
        &mut self,
        c: &Contact,
        msg: String,
        patch: Value,
        f: impl FnOnce(&mut Contact),
    ) {
        self.change(msg, |db| {
            if let Some(c) = db.contact_mut(&c.id) {
                f(c);
            }
        });
        self.send_contact(c, patch);
    }
    fn send_contact(&mut self, c: &Contact, patch: Value) {
        // The ID is ours from the start, so a contact can be edited before the server has it.
        let known = c.remote.clone().unwrap_or(Remote {
            id: c.id.clone(),
            rev: "0".into(),
        });
        let seen = patch
            .as_object()
            .filter(|p| WIRE.iter().any(|k| p.contains_key(*k)))
            .and_then(|_| self.contacts.seen.clone());
        self.send_seen("contact.save", Some(known), patch, seen);
    }
    fn patch_note(&mut self, n: &Note, patch: Value) {
        let known = Remote {
            id: n.id.clone(),
            rev: n.rev.clone(),
        };
        let seen = patch
            .get("text")
            .and_then(|_| self.contacts.note_seen.take());
        self.send_seen("note.save", Some(known), patch, seen);
    }
    fn new_note(&self, at: String, text: String) -> Note {
        Note {
            id: uuid::Uuid::new_v4().to_string(),
            rev: "0".into(),
            meeting: false,
            at,
            text,
            with: vec![],
            who: self.db.me.clone(),
        }
    }
    fn send_note(&mut self, contact: &str, n: &Note, at: Option<String>) {
        let mut input = json!({"id": n.id, "expected": "0", "contact": contact, "text": n.text,
            "kind": if n.meeting { "meeting" } else { "note" }, "attendees": n.with, "archived": false});
        if let Some(at) = at {
            input["at"] = json!(at);
        }
        self.send("note.save", None, input);
    }

    /// Every typed or pasted line is one contact, all of them together are one step to undo.
    fn add_contacts(&mut self) {
        let Some(project) = self.proj.clone() else {
            return;
        };
        let lines = read_lines(&self.contacts.add.text);
        if lines.is_empty() {
            return;
        }
        if lines.len() > 100 {
            let all = lines.len();
            return self.say(
                format!("That would be {all} contacts. Paste at most 100 lines at a time."),
                ToastAct::None,
            );
        }
        for l in &lines {
            let parts = [&l.name, &l.company, &l.email, &l.phone, &l.rest.join(", ")];
            let names = ["name", "company", "address", "phone number", "line"];
            let most = MOST.into_iter().chain([NOTE]);
            let mut all = parts.iter().zip(names).zip(most);
            if let Some(((_, what), _)) = all.find(|((t, _), most)| t.chars().count() > *most) {
                return self.say(format!("That {what} is too long"), ToastAct::None);
            }
        }
        self.contacts.add.clear();
        self.contacts.focus = Some("contact-add");

        let mail = |m: &str| m.to_lowercase();
        let mut here: HashMap<String, (String, String)> = self
            .db
            .contacts
            .iter()
            .filter(|c| c.project == project && !c.email.is_empty())
            .map(|c| (mail(&c.email), (c.id.clone(), c.name.clone())))
            .collect();
        let (mut new, mut known) = (vec![], vec![]);
        for line in lines {
            if let Some(old) = here.get(&mail(&line.email)) {
                known.push(old.clone());
                continue;
            }
            let mut c = Contact {
                id: uuid::Uuid::new_v4().to_string(),
                project: project.clone(),
                name: line.name,
                company: line.company,
                email: line.email,
                phone: line.phone,
                stage: Stage::Lead,
                owner: self.db.me.clone(),
                creator: self.db.me.clone(),
                next: String::new(),
                private: false,
                notes: vec![],
                up: String::new(),
                remote: None,
            };
            if !line.rest.is_empty() {
                let today = self.day_label(self.today());
                c.notes.push(self.new_note(today, line.rest.join(", ")));
                c.up = "now".into();
            }
            if !c.email.is_empty() {
                here.insert(mail(&c.email), (c.id.clone(), c.name.clone()));
            }
            new.push(c);
        }
        let skipped = match &known[..] {
            [] => String::new(),
            [(_, name)] => format!("{} is already here", brief(name)),
            more => format!("{} are already here", more.len()),
        };
        let Some(last) = new.last() else {
            if let [(id, _)] = &known[..] {
                self.contact(ContactAct::Open(id.clone()));
                self.contacts.focus = None;
            }
            return self.say(skipped, ToastAct::None);
        };
        self.contacts.cur = last.id.clone();
        let mut msg = match &new[..] {
            [c] => format!("{} added", brief(&c.name)),
            all => format!("{} contacts added", all.len()),
        };
        if !skipped.is_empty() {
            msg = format!("{msg}, {skipped}");
        }
        let all = new.clone();
        self.change(msg, |db| db.contacts.extend(all));
        for c in &new {
            let mut input = json!({"project": self.project_id(&project), "stage": "lead",
                "scope": "workspace", "archived": false, "owner": self.person_id(&c.owner)});
            for (key, text) in WIRE.iter().zip(fields(c)).filter(|x| !x.1.is_empty()) {
                input[*key] = json!(text);
            }
            self.send_contact(c, input);
            for n in &c.notes {
                self.send_note(&c.id, n, None);
            }
        }
    }

    fn add_step(&mut self) {
        let open = self.contacts.open.clone();
        let Some(c) = open.and_then(|id| self.db.contact(&id)).cloned() else {
            return;
        };
        let (what, day) = read_step(&self.contacts.step.text, self.today());
        if what.is_empty() {
            return;
        }
        self.contacts.step.clear();
        let head = prefix(&c);
        let title = format!("{head}{what}");
        // A title holds 180 characters. The whole sentence is kept in the text.
        let body = (title.chars().count() > 180).then(|| what.clone());
        let title = first(&title, 180);
        let me = self.db.me.clone();
        let who = if c.private || c.owner.is_empty() {
            me
        } else {
            c.owner.clone()
        };
        // Only a product tells sales work from product work. Everywhere else the server wants no side.
        let sales = self.db.project(&c.project).is_some_and(|p| p.product);
        self.seq += 1;
        let (id, known) = self.new_issue_id();
        let issue = Issue {
            project: c.project.clone(),
            who: who.clone(),
            up: "now".into(),
            side: if sales { Side::Sales } else { Side::Product },
            desc: body.clone().unwrap_or_default(),
            due: day.map(|d| Due {
                label: self.day_label(d),
                day: self.db.timeline.today + (d - self.today()).num_days() as i32,
            }),
            remote: known.clone(),
            ..Issue::new(&id, &title, Stored::Triage)
        };
        let name = issue.called();
        let remote = known.map(|r| r.id);
        let mut input = json!({"title": title, "project": self.project_id(&c.project),
            "assignee": self.person_id(&who), "scope": if c.private { "private" } else { "workspace" }});
        if sales {
            input["side"] = json!("sales");
        }
        if let Some(b) = body {
            input["body"] = json!(b);
        }
        if let Some(d) = day {
            input["due_on"] = json!(d.to_string());
        }
        if let Some(o) = input.as_object_mut() {
            o.retain(|_, v| !v.is_null());
        }
        let on = c.id.clone();
        self.change(format!("{name} created"), |db| {
            db.issues.insert(0, issue);
            if let Some(c) = db.contact_mut(&on) {
                c.next = id;
            }
        });
        self.send(
            "issue.create",
            None,
            json!({"id": remote, "mode": "commit", "fields": input}),
        );
        self.send_contact(&c, json!({ "next": remote }));
    }

    fn add_note(&mut self) {
        let text = self.contacts.note.text.trim().to_string();
        let open = self.contacts.open.clone();
        let Some(c) = open.and_then(|id| self.db.contact(&id)).cloned() else {
            return;
        };
        if text.is_empty() {
            return;
        }
        if text.chars().count() > NOTE {
            return self.say(TOO_LONG, ToastAct::None);
        }
        let meeting = self.contacts.meeting;
        let ago = if meeting { self.contacts.day } else { 0 };
        let day = self.today() - Days::new(ago.into());
        let note = Note {
            meeting,
            with: self
                .contacts
                .with
                .text
                .split([',', ';'])
                .map(|p| first(p.trim(), 180))
                .filter(|p| meeting && !p.is_empty())
                .take(50)
                .collect(),
            ..self.new_note(self.day_label(day), text)
        };
        let at = (ago > 0).then(|| {
            let noon = day.and_time(NaiveTime::from_hms_opt(12, 0, 0).unwrap_or_default());
            let at = Local.from_local_datetime(&noon).earliest();
            at.unwrap_or_else(Local::now).to_utc().to_rfc3339()
        });
        self.contacts.note.clear();
        self.contacts.with.clear();
        (self.contacts.meeting, self.contacts.day) = (false, 0);
        let (on, new) = (c.id.clone(), note.clone());
        self.change("", |db| {
            if let Some(c) = db.contact_mut(&on) {
                c.up = if ago == 0 {
                    "now".into()
                } else {
                    format!("{ago}d")
                };
                c.notes.insert(0, new);
            }
        });
        self.send_note(&c.id, &note, at);
    }
    fn day_label(&self, d: NaiveDate) -> String {
        d.format("%b %-d").to_string()
    }

    // ── Actions ────────────────────────────────────────────────────────────

    pub(super) fn contact(&mut self, act: ContactAct) {
        use ContactAct::*;
        let row = |glyph, text: &str, on, act| MenuItem {
            glyph,
            text: text.into(),
            on,
            act: Act::Contact(act),
        };
        match act {
            ProjectMenu => {
                let items = vec![row(Glyph::Icon(&icons::USERS), "Add contact", false, Start)];
                self.menu(About::Nothing, "", "project-menu", items);
            }
            Start => {
                self.contact(Tab(true));
                self.contacts.focus = Some("contact-add");
            }
            Tab(on) => {
                self.commit_inspector();
                self.contacts.on = on;
                self.contacts.shut();
                self.open = None;
                self.repair_contacts();
                if !on {
                    self.cur = self.first();
                }
            }
            Board(b) => self.contacts.board = b,
            Fold(s) => {
                if !self.contacts.fold.remove(&s) {
                    self.contacts.fold.insert(s);
                }
            }
            Add => self.add_contacts(),
            Open(id) => {
                let Some(c) = self.db.contact(&id).cloned() else {
                    return;
                };
                if self.proj.as_ref() != Some(&c.project) || self.screen != Screen::Projects {
                    self.apply(Act::OpenProject(c.project.clone()));
                }
                self.commit_inspector();
                // A half-typed note belongs to the contact it was typed for.
                if self.contacts.open.as_ref() != Some(&id) {
                    self.contacts.shut();
                }
                let c = self.db.contact(&id).cloned().unwrap_or(c);
                self.contacts.seen = self.live.as_ref().map(|h| h.seen(&id));
                self.contacts.load(&c);
                self.contacts.on = true;
                self.contacts.cur = id.clone();
                self.contacts.open = Some(id);
                self.contacts.take_half();
                self.open = None;
                self.ov = None;
                self.team = false;
            }
            Close => {
                self.commit_contact();
                self.contacts.shut();
            }
            StageMenu(id) => {
                let Some(now) = self.db.contact(&id).map(|c| c.stage) else {
                    return;
                };
                let items = Stage::ALL
                    .map(|s| row(Glyph::Stage(s), s.name(), s == now, ToStage(id.clone(), s)))
                    .to_vec();
                let (title, anchor) = self.contact_menu("Stage", &id);
                self.menu(About::Stage(id), &title, &anchor, items);
            }
            ToStage(id, to) => {
                let Some(c) = self.db.contact(&id).filter(|c| c.stage != to).cloned() else {
                    return;
                };
                self.save_contact(
                    &c,
                    format!("{} moved to {}", brief(&c.name), to.name()),
                    json!({"stage": to.wire()}),
                    |c| c.stage = to,
                );
            }
            OwnerMenu(id) => {
                let Some(c) = self.db.contact(&id) else {
                    return;
                };
                let now = &c.owner;
                // Nobody looks after a contact that is hidden from them.
                let items = self
                    .db
                    .who
                    .iter()
                    .filter(|w| w.human && (!c.private || self.db.is_mine(&w.id)))
                    .map(|w| {
                        let act = ToOwner(id.clone(), w.id.clone());
                        row(Glyph::Badge(w.id.clone()), &w.name, w.id == *now, act)
                    })
                    .collect();
                let (title, anchor) = self.contact_menu("Owner", &id);
                self.menu(About::Owner(id), &title, &anchor, items);
            }
            ToOwner(id, who) => {
                let Some(c) = self.db.contact(&id).filter(|c| c.owner != who).cloned() else {
                    return;
                };
                let msg = format!("{} belongs to {}", brief(&c.name), self.db.name(&who));
                let patch = json!({"owner": self.person_id(&who)});
                self.save_contact(&c, msg, patch, |c| c.owner = who);
            }
            MoreMenu(id) => {
                let Some(c) = self.db.contact(&id) else {
                    return;
                };
                let (private, name) = (c.private, brief(&c.name));
                let scope = if private {
                    "Share with everyone"
                } else {
                    "Make private"
                };
                // Private means whoever added it alone, so nobody else may look after it.
                let mine = private || c.owner.is_empty() || self.db.is_mine(&c.owner);
                let mine = mine && self.db.is_mine(&c.creator);
                let lock = Glyph::Icon(&icons::LOCK);
                let mut items = vec![];
                if mine {
                    items.push(row(lock, scope, false, Private(id.clone(), !private)));
                }
                items.push(row(
                    Glyph::Icon(&icons::X),
                    "Remove from project",
                    false,
                    Archive(id.clone()),
                ));
                self.menu(About::Contact(id), &name, "contact-more", items);
            }
            Private(id, on) => {
                let Some(c) = self.db.contact(&id).cloned() else {
                    return;
                };
                let (msg, scope) = if on {
                    (format!("Only you see {}", brief(&c.name)), "private")
                } else {
                    (format!("Everyone sees {}", brief(&c.name)), "workspace")
                };
                self.save_contact(&c, msg, json!({ "scope": scope }), |c| c.private = on);
            }
            Archive(id) => {
                let Some(c) = self.db.contact(&id).cloned() else {
                    return;
                };
                self.commit_contact();
                self.contacts.shut();
                self.change(format!("{} removed", brief(&c.name)), |db| {
                    db.contacts.retain(|x| x.id != id)
                });
                self.repair_contacts();
                self.send_contact(&c, json!({"archived": true}));
            }
            SaveStep => self.add_step(),
            Meeting(on) => {
                self.contacts.meeting = on;
                if on && self.contacts.with.text.is_empty() {
                    let them = self.contacts.open.as_ref().and_then(|c| self.db.contact(c));
                    let names = [
                        them.map(|c| c.name.replace(',', "")).unwrap_or_default(),
                        self.db.name(&self.db.me).to_string(),
                    ];
                    self.contacts.with = TextEdit::new(names.join(", "));
                }
                self.contacts.focus = Some("contact-note");
            }
            DayMenu => {
                let today = self.today();
                let items = (0..7)
                    .map(|n| {
                        let d = today - Days::new(n.into());
                        let name = match n {
                            0 => "Today".into(),
                            1 => "Yesterday".into(),
                            _ => d.format("%A").to_string(),
                        };
                        let act = Act::Contact(Day(n));
                        MenuItem {
                            glyph: Glyph::None,
                            text: name,
                            on: self.contacts.day == n,
                            act,
                        }
                    })
                    .collect();
                self.menu(About::Nothing, "When was it?", "contact-day", items);
            }
            Day(n) => self.contacts.day = n,
            SaveNote => self.add_note(),
            NoteMenu(id) => {
                let Some((_, n)) = self.note(&id) else {
                    return;
                };
                let mut items = vec![];
                if self.db.is_mine(&n.who) {
                    let act = FixNote(id.clone());
                    items.push(row(Glyph::Icon(&icons::COMMENT), "Edit", false, act));
                }
                let act = RemoveNote(id.clone());
                items.push(row(Glyph::Icon(&icons::X), "Remove", false, act));
                let anchor = format!("note-more-{id}");
                self.menu(About::Note(id), "", &anchor, items);
            }
            FixNote(id) => {
                self.commit_contact();
                let Some((_, n)) = self.note(&id) else {
                    return;
                };
                self.contacts.note_seen = self.live.as_ref().map(|h| h.seen(&id));
                self.contacts.words = TextEdit::new(n.text.clone());
                self.contacts.words_was = n.text;
                self.contacts.fix = Some(id);
                self.contacts.focus = Some("contact-fix");
            }
            RemoveNote(id) => {
                let Some((on, n)) = self.note(&id) else {
                    return;
                };
                // The correction of another note goes on.
                self.contacts.fix = self.contacts.fix.take().filter(|n| *n != id);
                self.change("Note removed", |db| {
                    if let Some(c) = db.contact_mut(&on) {
                        c.notes.retain(|n| n.id != id);
                    }
                });
                self.patch_note(&n, json!({"archived": true}));
            }
        }
    }
    /// Where a menu for a contact hangs: on its chip in the drawer, otherwise on its row.
    /// Title and anchor of a menu for one field of a contact.
    fn contact_menu(&self, field: &str, id: &str) -> (String, String) {
        let name = self.db.contact(id).map(|c| brief(&c.name));
        let anchor = if self.contacts.open.as_deref() == Some(id) {
            format!("contact-{}", field.to_lowercase())
        } else {
            format!("contact-{id}")
        };
        (format!("{field}, {}", name.unwrap_or_default()), anchor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> [String; 4] {
        let l = read_line(text);
        assert_eq!(l.rest, Vec::<String>::new(), "{text}");
        [l.name, l.company, l.email, l.phone]
    }

    #[test]
    fn one_line_fills_the_fields() {
        let anna = ["Anna Berg", "Example GmbH", "anna@example.com", ""].map(String::from);
        for text in [
            "Anna Berg, anna@example.com, Example GmbH",
            "Example GmbH; Anna Berg; anna@example.com",
            "Anna Berg <anna@example.com>, Example GmbH",
            "Anna Berg anna@example.com, Example GmbH",
            "  Anna Berg\tExample GmbH\tmailto:anna@example.com ",
        ] {
            assert_eq!(line(text), anna, "{text}");
        }
        for (text, want) in [
            ("Anna", ["Anna", "", "", ""]),
            (
                "Anna Berg, Example, anna@example.com",
                ["Anna Berg", "Example", "anna@example.com", ""],
            ),
            (
                "Example, Anna Berg, anna@example.com",
                ["Anna Berg", "Example", "anna@example.com", ""],
            ),
            (
                "Anna Berg 030 123456, Example & Co",
                ["Anna Berg", "Example & Co", "", "030 123456"],
            ),
            (
                "Anna, +49 30 123456 ext 9",
                ["Anna", "", "", "+49 30 123456 ext 9"],
            ),
            (
                "Anna, Acme GmbH, Tel. 555-0100 x42",
                ["Anna", "Acme GmbH", "", "555-0100 x42"],
            ),
            (
                "Anna, +49 (0)30 123456-78",
                ["Anna", "", "", "+49 (0)30 123456-78"],
            ),
            ("Example GmbH", ["Example GmbH", "", "", ""]),
            ("Jo Ray, Example, Inc.", ["Jo Ray", "Example, Inc.", "", ""]),
            (
                "Anna Berg, +49 30 123456, Example AG",
                ["Anna Berg", "Example AG", "", "+49 30 123456"],
            ),
            (
                "anna.berg@example.com",
                ["Anna Berg", "", "anna.berg@example.com", ""],
            ),
            ("+49 30 123456", ["+49 30 123456", "", "", ""]),
            (" , ;", ["", "", "", ""]),
        ] {
            assert_eq!(line(text), want.map(String::from), "{text}");
        }
        let l = read_line("Anna Berg, Head of Sales, Example GmbH, met at the fair");
        assert_eq!(
            (l.name.as_str(), l.company.as_str()),
            ("Anna Berg", "Example GmbH")
        );
        assert_eq!(
            l.rest,
            ["Head of Sales", "met at the fair"],
            "nothing gets lost"
        );
    }

    #[test]
    fn what_is_not_clear_goes_into_the_note() {
        for (text, rest) in [
            ("Anna, Example", "Example"),
            ("Anna, Head of Sales", "Head of Sales"),
            ("Anna, one@example.com, two@example.org", "two@example.org"),
            ("Anna, +49 30 123456, +49 170 1234567", "+49 170 1234567"),
            ("Anna, 2026-12-27", "2026-12-27"),
            ("Anna, 27.12.2026", "27.12.2026"),
            ("Anna, 101150", "101150"),
            ("Anna, Order 1234-5678", "Order 1234-5678"),
            ("Anna, Fax +49 30 123456", "Fax +49 30 123456"),
            ("Anna, name@localhost", "name@localhost"),
            ("Anna, sat se down", "sat se down"),
        ] {
            let l = read_line(text);
            assert_eq!((&*l.name, &*l.company), ("Anna", ""), "{text}");
            assert_eq!(l.rest, [rest], "{text}");
        }
    }

    #[test]
    fn every_line_is_a_contact() {
        let l = read_lines("Anna\ta@example.com\r\n\n  \nBen Ray\tb@example.com\n");
        let all: Vec<_> = l.iter().map(|l| (&*l.name, &*l.email)).collect();
        assert_eq!(
            all,
            [("Anna", "a@example.com"), ("Ben Ray", "b@example.com")]
        );
    }

    #[test]
    fn a_step_ends_with_its_day() {
        // A Sunday.
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
        for (text, what, day) in [
            ("Send the offer", "Send the offer", None),
            (
                "Send the offer on Friday",
                "Send the offer",
                Some("2027-01-01"),
            ),
            (
                "Send the offer tomorrow",
                "Send the offer",
                Some("2026-12-28"),
            ),
            ("Call back in 3 days", "Call back", Some("2026-12-30")),
            ("Call back in 2 weeks", "Call back", Some("2027-01-10")),
            ("Call back next week", "Call back", Some("2026-12-28")),
            ("Call back by Jan 8", "Call back", Some("2027-01-08")),
            ("Call back 8 January", "Call back", Some("2027-01-08")),
            (
                "Angebot schicken bis 8.1.",
                "Angebot schicken",
                Some("2027-01-08"),
            ),
            ("Anrufen am Montag", "Anrufen", Some("2026-12-28")),
            ("Demo, 2027-02-01", "Demo", Some("2027-02-01")),
            ("Call Sunday", "Call", Some("2027-01-03")),
            // Not days.
            ("Friday", "Friday", None),
            ("Ship version 2.1", "Ship version 2.1", None),
            ("Meet in room 12", "Meet in room 12", None),
            ("Call back Feb 31", "Call back Feb 31", None),
        ] {
            let (w, d) = read_step(text, today);
            assert_eq!(
                (w.as_str(), d.map(|d| d.to_string()).as_deref()),
                (what, day),
                "{text}"
            );
        }
    }
}
