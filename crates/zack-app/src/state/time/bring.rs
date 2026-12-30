//! Hours from another program: the table that Clockify exports, or the one `zack time clockify` writes.
//! Nothing is written before somebody saw what would come of it, and nothing that the file does not
//! say is guessed: a person says it once for the whole file.
use super::*;
use zack_proto::csv;

/// What a file holds, and what somebody said about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Brought {
    lines: Vec<Raw>,
    /// Without a readable time.
    broken: usize,
    /// Everybody the file names, and who that is here.
    pub names: Vec<Name>,
    /// The day comes before the month. Unknown until somebody says it.
    pub day_first: Option<bool>,
    /// A date of the file that could be two days. Then the order is a question.
    pub unclear: Option<String>,
    /// The file does not say where the clock hung.
    pub asks_zone: bool,
    /// What is in it, and what is not.
    pub text: String,
    pub more: String,
    /// The first line as it is read now.
    pub first: String,
    /// What the server gets, in parts of its size. Empty as long as a question is open.
    parts: Vec<Value>,
    pub tried: Tried,
}
/// One name of the file.
#[derive(Clone, Debug, PartialEq)]
pub struct Name {
    /// By what the file tells people apart: the address, or the name where it has none.
    key: String,
    pub name: String,
    pub entries: usize,
    pub whose: Whose,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Whose {
    /// Nobody said it yet.
    #[default]
    Open,
    Out,
    Is(String),
}
/// What the server says would come of it: new, changed, there already, in closed days, unclear.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Tried {
    #[default]
    Not,
    Asked(String),
    Is([u32; 5]),
    Failed(String),
}
impl Brought {
    /// Whether there is something to import.
    pub fn ready(&self) -> bool {
        matches!(self.tried, Tried::Is([new, changed, ..]) if new + changed > 0)
    }
}
/// An import on its way: the writes that have no answer yet, and what the others did.
#[derive(Clone, Debug, Default)]
pub struct Under {
    keys: Vec<String>,
    all: Vec<String>,
    sum: [u32; 5],
}

/// One line as the file has it.
#[derive(Clone, Debug, PartialEq)]
struct Raw {
    id: String,
    /// The key of its [`Name`].
    who: String,
    project: String,
    words: String,
    billable: bool,
    rate: Option<(u32, String)>,
    zone: String,
    at: At,
    seconds: Option<u32>,
}
#[derive(Clone, Debug, PartialEq)]
enum At {
    Exact(DateTime<Utc>, DateTime<Utc>),
    /// What a clock on the wall showed.
    Wall([String; 2], [NaiveTime; 2]),
}
/// The server takes this many at once.
const BATCH: usize = 250;

fn numbers(date: &str) -> Option<[u32; 3]> {
    let mut n = date.trim().split(['/', '-', '.']).map(str::parse::<u32>);
    Some([n.next()?.ok()?, n.next()?.ok()?, n.next()?.ok()?])
}
/// Whether the day comes before the month. Clockify writes dates the way each account wants them.
/// If it could be both, this names a date that says so.
fn day_first(dates: &[&str]) -> Result<bool, String> {
    if dates.iter().any(|d| d.contains('.')) {
        return Ok(true);
    }
    let all: Vec<(&str, [u32; 3])> = dates
        .iter()
        .filter_map(|d| Some((*d, numbers(d)?)))
        .collect();
    if all.iter().any(|(_, [a, ..])| *a > 31) {
        return Ok(false);
    }
    if all.iter().any(|(_, [a, ..])| *a > 12) {
        return Ok(true);
    }
    let two = all.iter().find(|(_, [a, b, _])| a != b);
    match two {
        Some((date, _)) if all.iter().all(|(_, [_, b, _])| *b <= 12) => Err((*date).into()),
        _ => Ok(false),
    }
}
pub fn date(text: &str, day_first: bool) -> Option<NaiveDate> {
    let [a, b, c] = numbers(text)?;
    let (y, m, d) = match (a > 31, day_first) {
        (true, _) => (a, b, c),
        (_, true) => (c, b, a),
        (_, false) => (c, a, b),
    };
    NaiveDate::from_ymd_opt(i32::try_from(y).ok()?, m, d)
}
fn hour(text: &str) -> Option<NaiveTime> {
    let text = text.trim();
    let all = ["%H:%M:%S", "%H:%M", "%I:%M:%S %p", "%I:%M %p"];
    all.iter()
        .find_map(|f| NaiveTime::parse_from_str(text, f).ok())
}
/// "01:30:00", or the hours as a number.
fn length(text: &str) -> Option<u32> {
    let text = text.trim();
    if !text.contains(':') {
        let hours: f64 = text.replace(',', ".").parse().ok()?;
        let fits = (0.0..100_000.0).contains(&hours);
        return fits.then_some((hours * 3600.0).round() as u32);
    }
    let mut all = text.split(':').map(|n| n.parse::<u32>().ok());
    let (h, m, s) = (all.next()??, all.next()??, all.next().unwrap_or(Some(0))?);
    (all.next().is_none() && m < 60 && s < 60)
        .then(|| h.checked_mul(3600)?.checked_add(m * 60 + s))?
}
/// "a, b and 3 more".
fn few(names: &std::collections::BTreeSet<String>) -> String {
    let some: Vec<&str> = names.iter().take(3).map(String::as_str).collect();
    match names.len().saturating_sub(3) {
        0 => some.join(", "),
        more => t!("time.and_more", names = some.join(", "), more = more),
    }
}
/// Whether this can be the name of a time zone. Only the server knows whether there is one.
fn zone_like(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_+-/".contains(&c))
}
/// Lines of the same hours answer to each other, so they go together.
fn parts(mut rows: Vec<Value>, zone: &str, clock: bool) -> Vec<Value> {
    let hours = |r: &Value| ["person", "start", "end"].map(|k| r[k].to_string());
    rows.sort_by_cached_key(hours);
    let mut out = vec![];
    while !rows.is_empty() {
        let mut n = rows.len().min(BATCH);
        while n > 1 && n < rows.len() && hours(&rows[n - 1]) == hours(&rows[n]) {
            n -= 1;
        }
        if n == 1 {
            n = rows.len().min(BATCH);
        }
        let rest = rows.split_off(n);
        let part = std::mem::replace(&mut rows, rest);
        out.push(json!({"dry_run": false, "zone": zone, "clock": clock, "rows": part}));
    }
    out
}

/// Reads a table. What it does not say stays open.
fn read(text: &str, me: &str) -> Result<Brought, String> {
    let mut table = csv::read(text).into_iter();
    let head: Vec<String> = table.next().unwrap_or_default();
    let head: Vec<String> = head.iter().map(|h| h.trim().to_lowercase()).collect();
    let at = |name: &str| head.iter().position(|h| h == name);
    let whole = at("start").zip(at("end"));
    let split = at("start date")
        .zip(at("start time"))
        .zip(at("end date").zip(at("end time")));
    if whole.is_none() && split.is_none() {
        return Err(t!("time.not_a_table").into());
    }
    // "Billable Rate (EUR)" says the currency in its name.
    let rated = head.iter().position(|h| h.starts_with("billable rate"));
    let named = rated.and_then(|n| head[n].split_once('(')?.1.strip_suffix(')'));
    let named = named.unwrap_or_default().trim().to_uppercase();
    let rate_at = at("hourly rate").or(rated);
    let lasts = at("duration (h)").or(at("duration (decimal)"));
    let mut found = Brought::default();
    // Two people can have one name, so the address tells them apart where the file has it.
    let mut names: BTreeMap<String, (String, String, usize)> = BTreeMap::new();
    for r in table {
        let cell = |at: Option<usize>| -> String {
            let text = at.and_then(|n| r.get(n)).map(|c| c.trim());
            let text = text.unwrap_or_default();
            // The sign that keeps a spreadsheet from running it.
            let plain = text
                .strip_prefix('\'')
                .filter(|t| t.starts_with(['=', '+', '-', '@']));
            plain.unwrap_or(text).to_owned()
        };
        let time = match (whole, split) {
            (Some((a, b)), _) => {
                let at = |n| cell(Some(n)).parse::<DateTime<Utc>>().ok();
                at(a)
                    .zip(at(b))
                    .filter(|(a, b)| a <= b)
                    .map(|(a, b)| At::Exact(a, b))
            }
            (_, Some(((ad, at), (bd, bt)))) => {
                let times = hour(&cell(Some(at))).zip(hour(&cell(Some(bt))));
                let days = [cell(Some(ad)), cell(Some(bd))];
                let good = days.iter().all(|d| numbers(d).is_some());
                times.filter(|_| good).map(|(a, b)| At::Wall(days, [a, b]))
            }
            _ => None,
        };
        let Some(time) = time else {
            found.broken += 1;
            continue;
        };
        let (name, mail) = (cell(at("user")), cell(at("email")));
        let who = if mail.is_empty() { &name } else { &mail };
        let who = who.to_lowercase();
        let known = names.entry(who.clone()).or_insert((name, mail, 0));
        known.2 += 1;
        let currency = Some(cell(at("currency")).to_uppercase()).filter(|c| !c.is_empty());
        let currency = currency.unwrap_or_else(|| named.clone());
        let good = currency.len() == 3 && currency.bytes().all(|b| b.is_ascii_uppercase());
        let rate = cents(&cell(rate_at)).flatten();
        found.lines.push(Raw {
            id: cell(at("id")),
            who,
            project: cell(at("project")),
            words: cell(at("description")),
            billable: matches!(&*cell(at("billable")).to_lowercase(), "yes" | "true" | "ja"),
            rate: rate.filter(|_| good).map(|r| (r, currency)),
            zone: Some(cell(at("time zone")))
                .filter(|z| zone_like(z))
                .unwrap_or_default(),
            at: time,
            seconds: length(&cell(lasts)),
        });
    }
    if found.lines.is_empty() {
        return Err(t!("time.no_finished_entry").into());
    }
    let all: Vec<String> = names.values().map(|n| n.0.to_lowercase()).collect();
    found.names = names
        .into_iter()
        .map(|(key, (name, mail, entries))| Name {
            // Lines that name nobody are of whoever has the file.
            whose: match key.is_empty() {
                true => Whose::Is(me.into()),
                false => Whose::Open,
            },
            name: match all.iter().filter(|n| **n == name.to_lowercase()).count() {
                _ if name.is_empty() => mail,
                1 => name,
                _ if mail.is_empty() => name,
                _ => format!("{name} ({mail})"),
            },
            key,
            entries,
        })
        .collect();
    let days: Vec<&str> = found
        .lines
        .iter()
        .filter_map(|l| match &l.at {
            At::Wall(days, _) => Some(days),
            At::Exact(..) => None,
        })
        .flatten()
        .map(String::as_str)
        .collect();
    match day_first(&days) {
        Ok(known) => found.day_first = Some(known),
        Err(date) => found.unclear = Some(date),
    }
    found.asks_zone = found.lines.iter().any(|l| l.zone.is_empty());
    Ok(found)
}

impl State {
    /// Reads a table and what is open about it.
    pub(crate) fn read_table(&mut self, text: &str) -> Result<(), String> {
        let found = read(text, &self.db.me)?;
        self.time.zone = TextEdit::new(phrase::zone());
        self.time.brought = Some(found);
        self.weigh_table();
        Ok(())
    }
    /// Says in words what the file holds as it is understood now, and asks the server what would come
    /// of it, once nothing is open any more.
    fn weigh_table(&mut self) {
        let Some(mut found) = self.time.brought.take() else {
            return;
        };
        self.understand(&mut found);
        found.tried = Tried::Not;
        if !found.parts.is_empty() {
            let id = uuid::Uuid::new_v4().to_string();
            match &mut self.live {
                Some(live) => {
                    live.try_import(id.clone(), found.parts.clone());
                    found.tried = Tried::Asked(id);
                }
                None => {
                    let rows = found.parts.iter().filter_map(|p| p["rows"].as_array());
                    let all = rows.map(Vec::len).sum::<usize>();
                    found.tried = Tried::Is([all.try_into().unwrap_or(u32::MAX), 0, 0, 0, 0]);
                }
            }
        }
        self.time.brought = Some(found);
    }
    fn understand(&self, found: &mut Brought) {
        let admin = self.db.is_admin();
        let zone = self.time.zone.text.trim().to_owned();
        let mut rows = vec![];
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut nowhere = std::collections::BTreeSet::new();
        let mut span: Option<(NaiveDate, NaiveDate)> = None;
        let (mut out, mut broken, mut clock) = (0, found.broken, false);
        found.first.clear();
        for line in &found.lines {
            let time = match (&line.at, found.day_first) {
                (At::Exact(a, b), _) => Some((a.naive_utc(), b.naive_utc())),
                (At::Wall(days, times), Some(first)) => {
                    clock = true;
                    let one = |n: usize| Some(date(&days[n], first)?.and_time(times[n]));
                    // Where the clocks go back it may end before it began, and the length says so.
                    let fits = |a, b| {
                        a <= b || line.seconds.is_some() && a - b < chrono::Duration::hours(1)
                    };
                    one(0).zip(one(1)).filter(|(a, b)| fits(*a, *b))
                }
                _ => continue,
            };
            let Some((start, end)) = time else {
                broken += 1;
                continue;
            };
            let there = if line.zone.is_empty() {
                &zone
            } else {
                &line.zone
            };
            if found.first.is_empty() {
                let day = |t: chrono::NaiveDateTime| {
                    let day = t.format("%b %-d, %Y").to_string();
                    format!("{}, {}", worded(&day), t.format("%H:%M"))
                };
                let place = if clock { &**there } else { "UTC" };
                let mut words = [&*line.project, &*line.words]
                    .into_iter()
                    .filter(|w| !w.is_empty())
                    .collect::<Vec<_>>()
                    .join(": ");
                if words.is_empty() {
                    words = t!("time.the_first_line").into();
                }
                found.first = t!(
                    "time.first_line_in",
                    words = words,
                    start = day(start),
                    end = end.format("%H:%M"),
                    place = place
                );
            }
            let days = (start.date(), end.date());
            let (a, b) = span.unwrap_or((days.0, days.0));
            span = Some((a.min(days.0), b.max(days.0)));
            let name = found.names.iter().find(|n| n.key == line.who);
            let who = match name.map(|n| &n.whose) {
                Some(Whose::Is(who)) => who,
                Some(Whose::Out) => {
                    out += 1;
                    continue;
                }
                _ => continue,
            };
            let mut note = line.words.clone();
            let mut row =
                json!({"start": start.and_utc(), "end": end.and_utc(), "billable": line.billable});
            let named = note.split(|c: char| !c.is_ascii_alphanumeric() && c != '-');
            let issue = named
                .filter(|w| zack_proto::Ref::is_issue_key(w))
                .find_map(|w| self.db.issue(w));
            let same = |p: &&Project| p.name.to_lowercase() == line.project.to_lowercase();
            let mut here = self.db.projects.iter().filter(same);
            // Two projects of one name: nobody said which.
            let here = here.next().filter(|_| here.next().is_none());
            if let Some(i) = issue.filter(|i| !i.draft) {
                row["issue"] = json!(self.db.lasting_issue(&i.id));
            } else if let Some(p) = here {
                row["project"] = json!(self.db.lasting_project(&p.id));
            } else if !line.project.is_empty() {
                note = [&*line.project, &*line.words]
                    .into_iter()
                    .filter(|w| !w.is_empty())
                    .collect::<Vec<_>>()
                    .join(": ");
                nowhere.insert(line.project.clone());
            }
            if !note.is_empty() {
                row["note"] = json!(note.chars().take(4000).collect::<String>());
            }
            if let Some((cents, currency)) = line.rate.as_ref().filter(|_| admin && line.billable) {
                (row["rate_cents"], row["currency"]) = (json!(cents), json!(currency));
            }
            if let Some(seconds) = line.seconds.filter(|_| clock) {
                row["seconds"] = json!(seconds);
            }
            if !line.zone.is_empty() {
                row["zone"] = json!(line.zone);
            }
            row["person"] = json!(self.person_id(who));
            row["external_ref"] = json!(if line.id.is_empty() {
                // Clockify leaves its name out here. The same line is the same entry, on whatever
                // computer somebody reads it.
                let same = format!("{start} {end} {}", line.who);
                let n = seen.entry(same.clone()).or_default();
                *n += 1;
                format!("clockify-csv:{}", crate::store::hex(format!("{same} {n}")))
            } else {
                format!("clockify:{}", line.id)
            });
            rows.push(row);
        }
        found.text = tn!("time.entries", found.lines.len());
        if let Some((a, b)) = span {
            let day = |d: NaiveDate| worded(&d.format("%b %-d, %Y").to_string()).into_owned();
            found.text = t!(
                "time.entries_from_to",
                entries = found.text,
                from = day(a),
                to = day(b)
            );
        }
        let mut more = vec![];
        if !nowhere.is_empty() {
            more.push(match nowhere.len() {
                1 => t!("time.name_not_in_zack", names = few(&nowhere)),
                _ => t!("time.names_not_in_zack", names = few(&nowhere)),
            });
        }
        if out > 0 {
            more.push(tn!("time.entries_left_out", out));
        }
        if broken > 0 {
            more.push(tn!("time.lines_left_out", broken));
        }
        found.more = more.join(" ");
        let open = found.day_first.is_none()
            || found.asks_zone && !zone_like(&zone)
            || found.names.iter().any(|n| n.whose == Whose::Open);
        // Where every line says it, nobody was asked, and the server still wants one for the whole.
        let zone = if zone_like(&zone) { &*zone } else { "UTC" };
        found.parts = match open {
            true => vec![],
            false => parts(rows, zone, clock),
        };
    }
    /// Reads a file that somebody chose.
    pub fn take_table(&mut self, path: &std::path::Path) {
        let big = std::fs::metadata(path).is_ok_and(|m| m.len() > 64 * 1024 * 1024);
        let text = if big { None } else { std::fs::read(path).ok() };
        let text = text.map(|b| String::from_utf8_lossy(&b).into_owned());
        let read = text.ok_or(t!("time.this_file_cannot_be_read").to_owned());
        if let Err(why) = read.and_then(|t| self.read_table(&t)) {
            self.warn(why, ToastAct::None);
        }
    }
    /// Who somebody of the file can be.
    pub(super) fn whose_menu(&mut self, at: usize) {
        let Some(name) = self.time.brought.as_ref().and_then(|b| b.names.get(at)) else {
            return;
        };
        let (title, now) = (name.name.clone(), name.whose.clone());
        let row = |glyph, text: &str, whose: Whose| MenuItem {
            glyph,
            text: text.into(),
            on: now == whose,
            act: Act::Time(TimeAct::Assign(at, whose)),
        };
        let admin = self.db.is_admin();
        let people = self.db.who.iter();
        let people = people.filter(|w| w.human && !w.gone && (admin || w.id == self.db.me));
        let mut items: Vec<MenuItem> = people
            .map(|w| row(Glyph::Badge(w.id.clone()), &w.name, Whose::Is(w.id.clone())))
            .collect();
        items.push(row(
            Glyph::Icon(&icons::X),
            t!("time.leave_out"),
            Whose::Out,
        ));
        self.menu(About::Nothing, &title, &format!("time-whose-{at}"), items);
    }
    pub(super) fn assign(&mut self, at: usize, whose: Whose) {
        let name = self.time.brought.as_mut().and_then(|b| b.names.get_mut(at));
        if let Some(name) = name {
            name.whose = whose;
        }
        self.weigh_table();
    }
    pub(super) fn day_comes_first(&mut self, first: bool) {
        if let Some(found) = &mut self.time.brought {
            found.day_first = Some(first);
        }
        self.weigh_table();
    }
    /// Somebody typed another time zone.
    pub(super) fn place_table(&mut self) {
        self.weigh_table();
    }
    /// Sends what was read, all of it as one step.
    pub(super) fn bring(&mut self) {
        let Some(found) = self.time.brought.take_if(|b| b.ready()) else {
            return;
        };
        self.change("", |_| {});
        for part in found.parts {
            self.send("time.import", None, part);
        }
        let keys = self.undo.last().map(|step| step.2.clone());
        let keys = keys.unwrap_or_default();
        self.time.under = Under {
            all: keys.clone(),
            keys,
            sum: [0; 5],
        };
        self.say(t!("time.importing", what = found.text), ToastAct::None);
    }
    /// The server says what an import did, or what one would do.
    pub(crate) fn imported(&mut self, of: &str, done: Result<[u32; 5], String>) {
        if let Some(found) = &mut self.time.brought
            && found.tried == Tried::Asked(of.into())
        {
            found.tried = match done {
                Ok(counts) => Tried::Is(counts),
                Err(why) => Tried::Failed(why),
            };
            return;
        }
        let under = &mut self.time.under;
        let (Ok(counts), Some(at)) = (done, under.keys.iter().position(|k| k == of)) else {
            return;
        };
        under.keys.remove(at);
        for (n, m) in under.sum.iter_mut().zip(counts) {
            *n += m;
        }
        if !under.keys.is_empty() {
            return;
        }
        let (text, all) = (outcome(under.sum, false), std::mem::take(&mut under.all));
        // The step may be gone, or another one lies on top of it.
        let last = self.undo.last().is_some_and(|step| step.2 == all);
        let act = if last { ToastAct::Undo } else { ToastAct::None };
        self.say(text, act);
    }
}
/// "12 new, 1 changed, 3 there already, 2 in closed days".
pub fn outcome([new, changed, there, closed, unclear]: [u32; 5], ahead: bool) -> String {
    let mut words = vec![];
    if new > 0 {
        words.push(t!("time.count_new", count = new));
    }
    if changed > 0 {
        words.push(t!("time.count_changed", count = changed));
    }
    if there > 0 {
        words.push(t!("time.count_there", count = there));
    }
    if closed > 0 {
        words.push(t!("time.count_closed", count = closed));
    }
    if unclear > 0 {
        words.push(t!("time.count_unclear", count = unclear));
    }
    let words = if words.is_empty() {
        t!("time.nothing").into()
    } else {
        words.join(", ")
    };
    match ahead {
        true => t!("time.this_would_be", what = words),
        false => t!("time.imported", what = words),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = "\"Project\",\"Client\",\"Description\",\"User\",\"Email\",\"Billable\",\"Start Date\",\"Start Time\",\"End Date\",\"End Time\",\"Billable Rate (USD)\"
\"Checkout\",\"Acme\",\"Call, Z-42\",\"Leo Example\",\"leo@example.test\",\"Yes\",\"14/12/2026\",\"09:00:00 AM\",\"14/12/2026\",\"10:30:00 AM\",\"90.00\"
\"Old shop\",\"\",\"Review\",\"Mara\",\"mara@example.test\",\"No\",\"03/12/2026\",\"11:00:00 PM\",\"04/12/2026\",\"01:00:00 AM\",\"\"
\"Checkout\",\"\",\"\",\"Tom\",\"tom@example.test\",\"No\",\"03/12/2026\",\"11:00:00 AM\",\"03/12/2026\",\"12:00:00 PM\",\"\"
";
    fn found(s: &State) -> &Brought {
        s.time.brought.as_ref().unwrap()
    }
    fn rows(s: &State) -> Vec<Value> {
        let parts = found(s).parts.iter();
        parts
            .flat_map(|p| p["rows"].as_array().unwrap().clone())
            .collect()
    }

    /// A name is a question, also where somebody here has nearly the same one.
    #[test]
    fn a_report_of_clockify_becomes_entries() {
        let mut s = State::mock();
        s.read_table(REPORT).unwrap();
        let names: Vec<_> = found(&s)
            .names
            .iter()
            .map(|n| (&*n.name, &n.whose))
            .collect();
        assert_eq!(
            names,
            [
                ("Leo Example", &Whose::Open),
                ("Mara", &Whose::Open),
                ("Tom", &Whose::Open)
            ]
        );
        assert!(!found(&s).ready() && rows(&s).is_empty());
        s.assign(0, Whose::Is("leo".into()));
        s.assign(1, Whose::Is("mara".into()));
        assert!(!found(&s).ready());
        s.assign(2, Whose::Out);
        assert!(found(&s).ready());
        assert_eq!(found(&s).text, "3 entries from Dec 3, 2026 to Dec 14, 2026");
        let more = &found(&s).more;
        assert!(more.contains("Old shop is not in Zack") && more.contains("1 entry left out"));
        let all = rows(&s);
        let of = |note: &str| all.iter().find(|r| r["note"] == note).unwrap();
        let (call, review) = (of("Call, Z-42"), of("Old shop: Review"));
        assert_eq!(all.len(), 2);
        assert_eq!(
            (&call["issue"], &call["rate_cents"], &call["currency"]),
            (&json!("Z-42"), &json!(9000), &json!("USD"))
        );
        // What the clock showed, for the server to read in the zone of the file.
        assert_eq!(
            (
                &review["start"],
                &review["end"],
                &found(&s).parts[0]["clock"]
            ),
            (
                &json!("2026-12-03T23:00:00Z"),
                &json!("2026-12-04T01:00:00Z"),
                &json!(true)
            )
        );
        // The same file says the same, so nothing comes twice.
        let refs = |s: &State| -> Vec<Value> {
            rows(s).iter().map(|r| r["external_ref"].clone()).collect()
        };
        let before = refs(&s);
        s.read_table(REPORT).unwrap();
        s.assign(0, Whose::Is("leo".into()));
        s.assign(1, Whose::Is("mara".into()));
        s.assign(2, Whose::Out);
        assert_eq!(refs(&s), before);
        assert!(s.read_table("a,b\n1,2\n").is_err());
    }
    /// The third of December or the twelfth of March: the file does not say it, so somebody does.
    #[test]
    fn months_and_days_are_told_apart_or_asked() {
        assert_eq!(day_first(&["03/12/2026", "14/12/2026"]), Ok(true));
        assert_eq!(day_first(&["3.4.2026"]), Ok(true));
        assert_eq!(day_first(&["12/14/2026", "03/12/2026"]), Ok(false));
        assert_eq!(day_first(&["2026-12-03"]), Ok(false));
        assert_eq!(day_first(&["04/04/2026"]), Ok(false));
        assert_eq!(
            day_first(&["04/04/2026", "03/12/2026"]),
            Err("03/12/2026".into())
        );
        let on = NaiveDate::from_ymd_opt(2026, 12, 14);
        assert_eq!(
            (
                date("14/12/2026", true),
                date("12/14/2026", false),
                date("2026-12-14", false)
            ),
            (on, on, on)
        );
        let mut s = State::mock();
        let text = "Description,Start Date,Start Time,End Date,End Time\nCall,03/12/2026,09:00,03/12/2026,10:00\n";
        s.read_table(text).unwrap();
        assert_eq!(found(&s).unclear.as_deref(), Some("03/12/2026"));
        assert!(found(&s).asks_zone && !found(&s).ready());
        let start = |s: &State| rows(s)[0]["start"].clone();
        s.day_comes_first(true);
        assert_eq!(start(&s), "2026-12-03T09:00:00Z");
        assert!(found(&s).first.contains("Dec 3, 2026, 09:00 to 10:00"));
        s.day_comes_first(false);
        assert_eq!(start(&s), "2026-03-12T09:00:00Z");
        s.time.zone = TextEdit::new("not a zone");
        s.place_table();
        assert!(!found(&s).ready());
    }
    /// The same file read in Berlin and in London has the same names, or an entry would come twice.
    #[test]
    fn a_line_has_the_same_name_on_every_computer() {
        let of = |zone: &str| {
            let mut s = State::mock();
            s.read_table(REPORT).unwrap();
            s.time.zone = TextEdit::new(zone);
            for n in 0..3 {
                s.assign(n, Whose::Is("leo".into()));
            }
            rows(&s)
        };
        assert_eq!(of("Europe/Berlin"), of("UTC"));
    }
    /// Two people of one name, and one who has only an address.
    #[test]
    fn an_address_tells_two_of_one_name_apart() {
        let mut s = State::mock();
        // The sample knows no server, so nobody has an ID there.
        for id in ["leo", "mara"] {
            s.db.who.row(|w| w.id == id).unwrap().remote = Some(Remote {
                id: id.into(),
                rev: "1".into(),
            });
        }
        let text = "User,Email,Description,Start Date,Start Time,End Date,End Time,Duration (h)
Sam West,sam@one.test,A,14/12/2026,09:00,14/12/2026,10:00,01:00:00
Sam West,sam@two.test,B,14/12/2026,09:00,14/12/2026,10:00,01:00:00
,kim@one.test,C,14/12/2026,09:00,14/12/2026,10:00,01:00:00
";
        s.read_table(text).unwrap();
        let names: Vec<_> = found(&s)
            .names
            .iter()
            .map(|n| (&*n.name, &n.whose))
            .collect();
        assert_eq!(
            names,
            [
                ("kim@one.test", &Whose::Open),
                ("Sam West (sam@one.test)", &Whose::Open),
                ("Sam West (sam@two.test)", &Whose::Open)
            ]
        );
        s.assign(0, Whose::Out);
        s.assign(1, Whose::Is("mara".into()));
        assert!(rows(&s).is_empty());
        s.assign(2, Whose::Is("leo".into()));
        let mine = s.person_id("leo");
        let all = rows(&s);
        let notes: Vec<_> = all.iter().filter(|r| r["person"] == json!(mine)).collect();
        assert_eq!((all.len(), notes.len()), (2, 1));
        assert_eq!(
            (&notes[0]["note"], &notes[0]["seconds"]),
            (&json!("B"), &json!(3600))
        );
    }
    #[test]
    fn a_length_is_a_clock_or_a_number() {
        let all = ["01:30:00", "1:30", "1,5", "0.25", "", "1:75", "x"].map(length);
        assert_eq!(
            all,
            [
                Some(5400),
                Some(5400),
                Some(5400),
                Some(900),
                None,
                None,
                None
            ]
        );
    }
    #[test]
    fn equal_lines_go_together() {
        let row = |n: usize| json!({"person": "a", "start": n / 3, "end": n / 3, "n": n});
        let all = parts((0..700).map(row).collect(), "UTC", false);
        let hours = |p: &Value, last: bool| {
            let rows = p["rows"].as_array().unwrap();
            let row = if last { rows.last() } else { rows.first() };
            row.unwrap()["start"].clone()
        };
        assert!(
            all.len() == 3
                && all
                    .windows(2)
                    .all(|w| hours(&w[0], true) != hours(&w[1], false))
        );
        let sum: usize = all
            .iter()
            .map(|p| p["rows"].as_array().unwrap().len())
            .sum();
        assert_eq!(sum, 700);
    }
}
