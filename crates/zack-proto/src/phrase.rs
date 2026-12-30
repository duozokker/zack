//! Worked time in words: "1:30 yesterday Z-12 call with the customer", "9 bis 11 Daily". English and
//! German at once. The app and the command line read and write the same phrases.
use crate::{Date, Time};
use chrono::{DateTime, Datelike, Days, Duration, NaiveDate, NaiveTime, TimeZone, Timelike, Utc};

/// What a phrase says about time, and the words that are left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    pub day: Option<Date>,
    pub start: Option<NaiveTime>,
    pub end: Option<NaiveTime>,
    pub minutes: Option<u32>,
    /// "since 9": it still goes on.
    pub since: bool,
    pub billable: Option<bool>,
    /// A workspace or project issue key.
    pub issue: Option<String>,
    /// The short name of a project.
    pub project: Option<String>,
    pub note: String,
}
/// Why no entry can be made of a phrase.
#[derive(Clone, Debug, PartialEq)]
pub enum Unclear {
    /// This word looks like a day or a time, and there is none like it.
    Word(String),
    /// A start without an end.
    HowLong,
    Ahead,
}
impl Unclear {
    /// The same sentence in the app and on the command line.
    pub fn text(&self) -> String {
        match self {
            Self::Word(word) => format!("There is no “{word}”."),
            Self::HowLong => "Say how long, like 1:30 or 9-11.".into(),
            Self::Ahead => "This time is still to come.".into(),
        }
    }
}

const WEEKDAYS: [[&str; 4]; 7] = [
    ["monday", "montag", "mon", "mo"],
    ["tuesday", "dienstag", "tue", "di"],
    ["wednesday", "mittwoch", "wed", "mi"],
    ["thursday", "donnerstag", "thu", "do"],
    ["friday", "freitag", "fri", "fr"],
    ["saturday", "samstag", "sat", "sa"],
    ["sunday", "sonntag", "sun", "so"],
];
const MONTHS: [[&str; 3]; 12] = [
    ["january", "januar", "jan"],
    ["february", "februar", "feb"],
    ["march", "märz", "mar"],
    ["april", "april", "apr"],
    ["may", "mai", "mai"],
    ["june", "juni", "jun"],
    ["july", "juli", "jul"],
    ["august", "august", "aug"],
    ["september", "september", "sep"],
    ["october", "oktober", "oct"],
    ["november", "november", "nov"],
    ["december", "dezember", "dec"],
];
const HOUR: [&str; 9] = [
    "h", "hr", "hrs", "hour", "hours", "std", "stunde", "stunden", "std.",
];
const MINUTE: [&str; 9] = [
    "m", "min", "mins", "minute", "minutes", "minuten", "min.", "mins.", "minuten.",
];
const PARTS: [(&str, u32); 10] = [
    ("half an hour", 30),
    ("a quarter of an hour", 15),
    ("quarter of an hour", 15),
    ("three quarters of an hour", 45),
    ("an hour and a half", 90),
    ("eine halbe stunde", 30),
    ("halbe stunde", 30),
    ("viertelstunde", 15),
    ("dreiviertelstunde", 45),
    ("anderthalb stunden", 90),
];
const COUNTS: [(&str, u32); 14] = [
    ("a", 1),
    ("an", 1),
    ("one", 1),
    ("two", 2),
    ("three", 3),
    ("four", 4),
    ("five", 5),
    ("ein", 1),
    ("eine", 1),
    ("einer", 1),
    ("zwei", 2),
    ("drei", 3),
    ("vier", 4),
    ("fünf", 5),
];
/// Words that only tied the time to the rest.
const LOOSE: [&str; 13] = [
    "for", "on", "at", "with", "in", "für", "an", "am", "auf", "bei", "im", "zu", "mit",
];

/// How long, and nothing else: "1:30", "90m", "1,5", "2". A bare number is hours as long as a day has
/// that many, then minutes.
pub fn minutes(text: &str) -> Option<u32> {
    let text = text.trim().to_lowercase();
    let words: Vec<&str> = text.split_whitespace().collect();
    if let Some((n, used)) = length(&words)
        && used == words.len()
    {
        return Some(n);
    }
    let n: f64 = text.replace(',', ".").parse().ok()?;
    let n = if n <= 24.0 { n * 60.0 } else { n };
    (0.0..=1440.0).contains(&n).then(|| n.round() as u32)
}
/// "1:30".
pub fn hours(minutes: i64) -> String {
    format!("{}:{:02}", minutes / 60, minutes % 60)
}
/// Whole minutes between two points in time, counted so that what follows each other adds up.
pub fn between(start: Time, end: Time) -> i64 {
    let at = |t: Time| t.timestamp().div_euclid(60);
    (at(end) - at(start)).max(0)
}
/// What these minutes cost, in cents. Half a cent counts as one.
pub fn worth(minutes: i64, rate: u32) -> i64 {
    (minutes * i64::from(rate) + 30) / 60
}
/// The time zone of this computer, by its name in the time zone database.
pub fn zone() -> String {
    iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into())
}
/// The Monday of this day's week.
pub fn monday(day: Date) -> Date {
    day - Days::new(day.weekday().num_days_from_monday().into())
}

/// "1h30", "1.5h", "90min", "1:30h", "1:30", without the spaces.
fn joined(s: &str) -> Option<u32> {
    let end = |s: &str, at: fn(char) -> bool| s.find(at).unwrap_or(s.len());
    let (n, rest) = s.split_at(end(s, |c| !(c.is_ascii_digit() || ".,:".contains(c))));
    if let Some((h, m)) = n.split_once(':') {
        let fits =
            (1..=2).contains(&h.len()) && m.len() == 2 && (rest.is_empty() || HOUR.contains(&rest));
        let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
        return (fits && m < 60 && h <= 24).then_some(h * 60 + m);
    }
    let (unit, rest) = rest.split_at(end(rest, |c| c.is_ascii_digit()));
    let n: f64 = n.replace(',', ".").parse().ok()?;
    let more = match rest {
        "" => 0,
        rest => {
            let (m, unit) = rest.split_at(end(rest, |c| !c.is_ascii_digit()));
            let fits = unit.is_empty() || MINUTE.contains(&unit);
            m.parse().ok().filter(|m| fits && *m < 60)?
        }
    };
    let whole = match unit {
        u if HOUR.contains(&u) => n * 60.0,
        u if MINUTE.contains(&u) && rest.is_empty() => n,
        _ => return None,
    };
    let all = whole.round() as u32 + more;
    (all <= 1440).then_some(all)
}
/// A length at the start of these words, and how many of them it takes.
fn length(words: &[&str]) -> Option<(u32, usize)> {
    for (part, n) in PARTS {
        let used = part.split(' ').count();
        if words.len() >= used && words[..used].join(" ") == part {
            return Some((n, used));
        }
    }
    let unit = |w: &&&str| HOUR.contains(w) || MINUTE.contains(w);
    if let Some((_, n)) = COUNTS.iter().find(|c| Some(&c.0) == words.first())
        && let Some(u) = words.get(1).filter(unit)
    {
        return joined(&format!("{n}{u}")).map(|n| (n, 2));
    }
    (1..=words.len().min(4)).rev().find_map(|n| {
        // "2h 30 people" are two hours.
        let last = words[n - 1];
        let whole = n == 1 || last.ends_with(|c: char| c.is_alphabetic() || c == '.');
        let head = words[..n - 1].iter();
        let numbers = head
            .clone()
            .all(|w| w.starts_with(|c: char| c.is_ascii_digit()) || unit(&w));
        let all = words[..n].concat();
        (whole && numbers)
            .then(|| joined(&all))
            .flatten()
            .map(|m| (m, n))
    })
}
/// "9", "9:30", "9.30". The outer `None` is no time at all, the inner one a wrong one.
fn clock(w: &str) -> Option<Option<NaiveTime>> {
    let (h, m) = w.split_once([':', '.']).unwrap_or((w, "00"));
    let digits =
        |s: &str, n| s.len() <= n && !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(h, 2) || !digits(m, 2) || m.len() != 2 {
        return None;
    }
    let h = h.parse().ok()?;
    let h = if h == 24 { 0 } else { h };
    Some(NaiveTime::from_hms_opt(h, m.parse().ok()?, 0))
}
/// A day that is over, or today. The inner `None` is a day that no calendar has.
fn day(words: &[&str], today: Date) -> Option<(Option<Date>, usize)> {
    let back = |n: u64| today.checked_sub_days(Days::new(n));
    let past = |m: u32, d: u32| {
        let of = |year| NaiveDate::from_ymd_opt(year, m, d);
        of(today.year())
            .filter(|d| *d <= today)
            .or_else(|| of(today.year() - 1))
    };
    let first = *words.first()?;
    match first {
        "today" | "heute" => return Some((Some(today), 1)),
        "yesterday" | "gestern" => return Some((back(1), 1)),
        "vorgestern" => return Some((back(2), 1)),
        "tomorrow" => return Some((today.checked_add_days(Days::new(1)), 1)),
        "day" if words.starts_with(&["day", "before", "yesterday"]) => return Some((back(2), 3)),
        _ => {}
    }
    // "on Monday", "am 3.12.", "last Friday".
    let last = matches!(first, "last" | "letzten" | "letzte" | "letzter");
    if last || matches!(first, "on" | "am") {
        let rest = &words[1..];
        let short = |w: &&&str| WEEKDAYS.iter().any(|d| d.contains(w));
        if let Some(w) = rest.first().filter(short) {
            return Some((weekday(w, today, last), 2));
        }
        return if last {
            None
        } else {
            day(rest, today).map(|(d, n)| (d, n + 1))
        };
    }
    let long = WEEKDAYS.iter().any(|d| d[..2].contains(&first));
    let dotted = first
        .strip_suffix('.')
        .filter(|w| WEEKDAYS.iter().any(|d| d[2..].contains(w)));
    if long || dotted.is_some() {
        return Some((weekday(dotted.unwrap_or(first), today, false), 1));
    }
    let number = |w: &str| {
        w.trim_end_matches('.')
            .parse::<u32>()
            .ok()
            .filter(|n| *n <= 31)
    };
    let month = |w: &str| {
        let w = w.trim_end_matches('.');
        MONTHS
            .iter()
            .position(|m| m.contains(&w))
            .map(|m| m as u32 + 1)
    };
    if let Some(second) = words.get(1) {
        let named = month(first).zip(number(second));
        let named = named.or_else(|| month(second).zip(number(first)));
        if let Some((m, d)) = named {
            return Some((past(m, d), 2));
        }
    }
    if first.len() == 10 && first.as_bytes()[4] == b'-' {
        return Some((first.parse().ok(), 1));
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let p: Vec<&str> = first.split('.').collect();
    let [d, m, y] = p[..] else { return None };
    if !digits(d) || !digits(m) || !(y.is_empty() || digits(y)) {
        return None;
    }
    let (d, m) = (d.parse().ok()?, m.parse().ok()?);
    let found = match y.len() {
        0 => past(m, d),
        2 | 4 => {
            let y: i32 = y.parse().ok()?;
            NaiveDate::from_ymd_opt(if y < 100 { 2000 + y } else { y }, m, d)
        }
        _ => None,
    };
    Some((found, 1))
}
/// The last day with this name. Today counts, unless somebody says "last".
fn weekday(w: &str, today: Date, last: bool) -> Option<Date> {
    let n = WEEKDAYS.iter().position(|d| d.contains(&w))? as u64;
    let back = (7 + u64::from(today.weekday().num_days_from_monday()) - n) % 7;
    let back = if back == 0 && last { 7 } else { back };
    today.checked_sub_days(Days::new(back))
}

/// Reads a phrase. Every word that says nothing about time is part of the note.
pub fn read(text: &str, today: Date) -> Result<Said, Unclear> {
    reread(text, today, "")
}
/// The same for an entry that is there and was written out with [`write`]. The words of its note are
/// words, also where one of them is a day or a number: only what stands before them was a time.
pub fn reread(text: &str, today: Date, note: &str) -> Result<Said, Unclear> {
    read_with(text, today, note, |_| true)
}
/// Only a known project number is an issue. Words like "ISO-9001" can also be part of a note.
pub fn read_with(
    text: &str,
    today: Date,
    note: &str,
    known_key: impl Fn(&str) -> bool,
) -> Result<Said, Unclear> {
    let known: Vec<&str> = note.split_whitespace().collect();
    let typed: Vec<&str> = text.split_whitespace().collect();
    let low: Vec<String> = typed
        .iter()
        .map(|w| w.trim_end_matches([',', ';']).to_lowercase())
        .collect();
    let low: Vec<&str> = low.iter().map(String::as_str).collect();
    let mut said = Said::default();
    let mut note: Vec<&str> = vec![];
    let mut at = 0;
    while at < low.len() {
        if at > 0 && known.contains(&typed[at]) {
            note.push(typed[at]);
            at += 1;
            continue;
        }
        let rest = &low[at..];
        let used = take(&mut said, rest, today, &known_key)?;
        if used == 0 {
            note.push(typed[at]);
        }
        // What tied the time to the rest has nothing to tie now.
        if used > 0
            && note
                .last()
                .is_some_and(|w| LOOSE.contains(&&*w.to_lowercase()) && !known.contains(w))
        {
            note.pop();
        }
        at += used.max(1);
    }
    while note.len() > 1 && LOOSE.contains(&&*note[0].to_lowercase()) && !known.contains(&note[0]) {
        note.remove(0);
    }
    let note = note.join(" ");
    said.note = note.trim_matches([',', ';', ':', '-', '–', ' ']).to_owned();
    Ok(said)
}
/// Takes the words at the start that mean something here, and says how many.
fn take(
    said: &mut Said,
    words: &[&str],
    today: Date,
    known_key: &impl Fn(&str) -> bool,
) -> Result<usize, Unclear> {
    let first = words[0];
    let wrong = |n: usize| Unclear::Word(words[..n].join(" "));
    if said.issue.is_none()
        && let Some(n) = crate::Ref::typed_key(first)
        && !matches!(&n, crate::Ref::IssueKey(key) if !known_key(key))
    {
        said.issue = Some(n.to_string());
        return Ok(1);
    }
    if said.project.is_none()
        && let Some(name) = first.strip_prefix('#').filter(|n| !n.is_empty())
    {
        said.project = Some(name.into());
        return Ok(1);
    }
    if said.billable.is_none() {
        let (word, n) = match first {
            "not" | "nicht" => (words.get(1).copied(), 2),
            word => (Some(word), 1),
        };
        if matches!(word, Some("billable" | "abrechenbar")) {
            said.billable = Some(n == 1);
            return Ok(n);
        }
        if first == "non-billable" {
            said.billable = Some(false);
            return Ok(1);
        }
    }
    if said.day.is_none()
        && let Some((found, n)) = day(words, today)
    {
        said.day = Some(found.ok_or_else(|| wrong(n))?);
        return Ok(n);
    }
    if said.start.is_none()
        && let Some((start, end, n)) = range(words)
    {
        (said.start, said.end) = (
            Some(start.ok_or_else(|| wrong(n))?),
            Some(end.ok_or_else(|| wrong(n))?),
        );
        return Ok(n);
    }
    let since = matches!(first, "since" | "seit" | "ab");
    if said.start.is_none()
        && (since || matches!(first, "at" | "um"))
        && let Some(start) = words.get(1).and_then(|w| clock(w))
    {
        said.start = Some(start.ok_or_else(|| wrong(2))?);
        said.since = since;
        return Ok(2 + usize::from(words.get(2) == Some(&"uhr")));
    }
    if said.minutes.is_none()
        && let Some((n, used)) = length(words)
    {
        said.minutes = Some(n);
        return Ok(used);
    }
    Ok(0)
}
type Range = (Option<NaiveTime>, Option<NaiveTime>, usize);
/// "9-11", "9:30 bis 11 Uhr", "from 9 to 11".
fn range(words: &[&str]) -> Option<Range> {
    let named = usize::from(matches!(words[0], "from" | "von"));
    let words = &words[named..];
    let first = words.first()?;
    if let Some((a, b)) = first.split_once(['-', '–'])
        && let (Some(a), Some(b)) = (clock(a), clock(b))
    {
        let uhr = usize::from(words.get(1) == Some(&"uhr"));
        return Some((a, b, named + 1 + uhr));
    }
    let start = clock(first)?;
    let uhr = usize::from(words.get(1) == Some(&"uhr"));
    let to = words.get(1 + uhr)?;
    if !matches!(*to, "to" | "until" | "till" | "bis" | "-" | "–") {
        return None;
    }
    let end = clock(words.get(2 + uhr)?)?;
    let more = usize::from(words.get(3 + uhr) == Some(&"uhr"));
    Some((start, end, named + 3 + uhr + more))
}

/// This time on that day. Where the clocks skip it, it is the first one there is after.
pub fn local<Z: TimeZone>(zone: &Z, day: Date, time: NaiveTime) -> Time {
    let there = day.and_time(time);
    let found = zone.from_local_datetime(&there).earliest();
    let later = || {
        zone.from_local_datetime(&(there + Duration::hours(1)))
            .earliest()
    };
    let found = found.or_else(later).map(|t| t.with_timezone(&Utc));
    found.unwrap_or_else(|| there.and_utc())
}
/// How many minutes this day has there. It is 23 or 25 hours long when the clocks change.
pub fn minutes_of<Z: TimeZone>(zone: &Z, day: Date) -> i64 {
    let begins = |day| local(zone, day, NaiveTime::MIN);
    (begins(day + Days::new(1)) - begins(day)).num_minutes()
}
/// The next time after `start` at which a clock there shows this: "22-1" ends on the next day, and an
/// hour that comes twice counts the second time, if it began in the first.
pub fn until<Z: TimeZone>(zone: &Z, start: Time, end: NaiveTime) -> Time {
    let there = start.with_timezone(zone);
    let day = there.date_naive();
    let again = zone.from_local_datetime(&day.and_time(end)).latest();
    let today = [Some(local(zone, day, end)), again.map(|t| t.to_utc())];
    let found = today.into_iter().flatten().find(|t| *t > start);
    // The clocks skip the hour of the end. Then there is no such time that day.
    found.unwrap_or_else(|| local(zone, day + Days::new(1), end))
}
impl Said {
    /// Whether it names a time at all. Without one it is what somebody begins with now.
    pub fn timed(&self) -> bool {
        self.start.is_some() || self.minutes.is_some() || self.day.is_some()
    }
    /// When that was. `after` is the end of the last entry on a day, where one without a clock time
    /// goes. Today it ends now. An entry without an end runs.
    pub fn span<Z: TimeZone>(
        &self,
        now: &DateTime<Z>,
        after: impl Fn(Date) -> Option<Time>,
    ) -> Result<(Time, Option<Time>), Unclear> {
        let (zone, today) = (now.timezone(), now.date_naive());
        let now = now.with_timezone(&Utc);
        if !self.timed() {
            return Ok((now, None));
        }
        let day = self.day.unwrap_or(today);
        let long = |m: u32| Duration::minutes(m.into());
        let (start, end) = match (self.start, self.end, self.minutes) {
            (Some(start), Some(end), _) => {
                let from = local(&zone, day, start);
                let to = until(&zone, from, end);
                // The clocks skipped what was named.
                if end > start && to.with_timezone(&zone).date_naive() != day {
                    return Err(Unclear::HowLong);
                }
                (from, Some(to))
            }
            (Some(start), None, Some(m)) => {
                let start = local(&zone, day, start);
                (start, Some(start + long(m)))
            }
            (Some(start), None, None) if self.since => (local(&zone, day, start), None),
            (None, _, Some(m)) if day == today => (now - long(m), Some(now)),
            (None, _, Some(m)) => {
                let nine = NaiveTime::from_hms_opt(9, 0, 0).unwrap_or_default();
                let start = after(day).unwrap_or_else(|| local(&zone, day, nine));
                (start, Some(start + long(m)))
            }
            _ => return Err(Unclear::HowLong),
        };
        if day > today || end.is_none() && start > now {
            return Err(Unclear::Ahead);
        }
        Ok((start, end))
    }
}
/// The phrase for an entry that is there already, so that a person can change its words. The day is
/// not in it, because it stands above.
pub fn write<Z: TimeZone>(
    zone: &Z,
    (start, end): (Time, Option<Time>),
    issue: Option<&str>,
    project: Option<&str>,
    note: &str,
) -> String {
    let at = |t: Time| {
        let t = t.with_timezone(zone);
        format!("{:02}:{:02}", t.hour(), t.minute())
    };
    let time = match end {
        Some(end) => format!("{}-{}", at(start), at(end)),
        None => format!("since {}", at(start)),
    };
    let issue_name = issue.map(str::to_owned);
    // An issue brings its project along.
    let project = project.filter(|_| issue.is_none()).map(|p| format!("#{p}"));
    let words = [
        Some(time),
        issue_name,
        project,
        Some(note.trim().to_owned()),
    ];
    let words = words.into_iter().flatten().filter(|w| !w.is_empty());
    words.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn today() -> Date {
        // A Sunday.
        NaiveDate::from_ymd_opt(2026, 12, 27).unwrap()
    }
    fn at(h: u32, m: u32) -> Option<NaiveTime> {
        NaiveTime::from_hms_opt(h, m, 0)
    }
    fn on(m: u32, d: u32) -> Option<Date> {
        NaiveDate::from_ymd_opt(2026, m, d)
    }

    #[test]
    fn a_phrase_says_how_long_when_and_on_what() {
        let said = |text: &str| read(text, today()).unwrap();
        let one = said("1:30 yesterday Z-12 call with the customer");
        let note = read_with("1h ISO-9001 MAR-1 review", today(), "", |key| {
            key == "MAR-1"
        })
        .unwrap();
        assert_eq!(note.note, "ISO-9001 review");
        assert_eq!(note.issue.as_deref(), Some("MAR-1"));
        assert_eq!(said("1h MAR-1 call").issue.as_deref(), Some("MAR-1"));
        assert_eq!(
            (one.minutes, one.day, one.issue, &*one.note),
            (
                Some(90),
                on(12, 26),
                Some("Z-12".into()),
                "call with the customer"
            )
        );
        for (text, minutes) in [
            ("2h Angebot", 120),
            ("1,5 Std Angebot", 90),
            ("1.5h Angebot", 90),
            ("90 min Angebot", 90),
            ("1h30 Angebot", 90),
            ("1h 30m Angebot", 90),
            ("1 h 30 min Angebot", 90),
            ("eine halbe Stunde Angebot", 30),
            ("half an hour for Angebot", 30),
            ("zwei Stunden Angebot", 120),
            ("an hour Angebot", 60),
            ("Angebot 0:45", 45),
        ] {
            let s = said(text);
            assert_eq!((s.minutes, &*s.note), (Some(minutes), "Angebot"), "{text}");
        }
        for (text, day) in [
            ("1h gestern x", on(12, 26)),
            ("1h vorgestern x", on(12, 25)),
            ("1h day before yesterday x", on(12, 25)),
            ("1h on Monday x", on(12, 21)),
            ("1h am Mo x", on(12, 21)),
            ("1h Fr. x", on(12, 25)),
            ("1h sunday x", on(12, 27)),
            ("1h last sunday x", on(12, 20)),
            ("1h 3.12. x", on(12, 3)),
            ("1h am 3.12.2026 x", on(12, 3)),
            ("1h dec 3 x", on(12, 3)),
            ("1h 3. Dezember x", on(12, 3)),
            ("1h 2026-11-30 x", on(11, 30)),
            // It is over, so it is the one of last year.
            ("1h 28.12. x", NaiveDate::from_ymd_opt(2025, 12, 28)),
        ] {
            let s = said(text);
            assert_eq!((s.day, &*s.note), (day, "x"), "{text}");
        }
        for (text, start, end) in [
            ("9-11 Daily", at(9, 0), at(11, 0)),
            ("9 bis 11 Uhr Daily", at(9, 0), at(11, 0)),
            ("von 9:30 bis 11 Daily", at(9, 30), at(11, 0)),
            ("from 9.15 to 10.45 Daily", at(9, 15), at(10, 45)),
            ("9:15–10:45 Daily", at(9, 15), at(10, 45)),
            ("9:15 - 10:45 Daily", at(9, 15), at(10, 45)),
            ("Daily seit 9:30", at(9, 30), None),
            ("Daily at 9 Uhr", at(9, 0), None),
        ] {
            let s = said(text);
            assert_eq!((s.start, s.end, &*s.note), (start, end, "Daily"), "{text}");
        }
        let all = said("2h #checkout nicht abrechenbar");
        assert_eq!(
            (all.project.as_deref(), all.billable, &*all.note),
            (Some("checkout"), Some(false), "")
        );
        // Words that only look like time stay words.
        for text in [
            "Check 2 invoices",
            "Plan v1.2 with 30 people",
            "Mon ami",
            "Read a page",
        ] {
            assert_eq!(
                said(text),
                Said {
                    note: text.into(),
                    ..Said::default()
                }
            );
        }
        for (text, word) in [
            ("1h 31.2. x", "31.2."),
            ("9-25 x", "9-25"),
            ("since 9:75 x", "since 9:75"),
        ] {
            assert_eq!(read(text, today()), Err(Unclear::Word(word.into())));
        }
    }

    #[test]
    fn a_number_in_a_cell_is_hours_until_no_day_has_that_many() {
        for (text, n) in [
            ("2", 120),
            ("1.5", 90),
            ("1,5", 90),
            ("0:45", 45),
            ("90", 90),
            ("90m", 90),
            ("2h", 120),
            ("0", 0),
            ("24", 1440),
            (" 1:05 ", 65),
        ] {
            assert_eq!(minutes(text), Some(n), "{text}");
        }
        for text in ["", "x", "-1", "1:75", "25:00", "2000", "1:30 x"] {
            assert_eq!(minutes(text), None, "{text}");
        }
        assert_eq!(
            (&*hours(65), &*hours(0), &*hours(6000)),
            ("1:05", "0:00", "100:00")
        );
    }

    #[test]
    fn a_phrase_becomes_a_span_in_the_zone_of_the_person() {
        let zone = FixedOffset::east_opt(3600).unwrap();
        let now = zone.with_ymd_and_hms(2026, 12, 27, 15, 0, 0).unwrap();
        let utc = |d, h, m| Utc.with_ymd_and_hms(2026, 12, d, h, m, 0).unwrap();
        let span = |text: &str| {
            read(text, today())
                .unwrap()
                .span(&now, |d| (d.day() == 26).then(|| utc(26, 10, 0)))
        };
        assert_eq!(span("1h x"), Ok((utc(27, 13, 0), Some(utc(27, 14, 0)))));
        assert_eq!(
            span("1h yesterday"),
            Ok((utc(26, 10, 0), Some(utc(26, 11, 0))))
        );
        assert_eq!(span("1h friday"), Ok((utc(25, 8, 0), Some(utc(25, 9, 0)))));
        assert_eq!(span("at 9 1h"), Ok((utc(27, 8, 0), Some(utc(27, 9, 0)))));
        assert_eq!(
            span("22-1 friday"),
            Ok((utc(25, 21, 0), Some(utc(26, 0, 0))))
        );
        assert_eq!(span("since 14:30"), Ok((utc(27, 13, 30), None)));
        assert_eq!(span("Just words"), Ok((utc(27, 14, 0), None)));
        assert_eq!(span("at 9 x"), Err(Unclear::HowLong));
        assert_eq!(span("yesterday x"), Err(Unclear::HowLong));
        assert_eq!(span("since 16"), Err(Unclear::Ahead));
        assert_eq!(span("1h tomorrow"), Err(Unclear::Ahead));
        // What is written for an entry reads as that entry.
        let text = write(
            &zone,
            (utc(25, 8, 0), Some(utc(25, 9, 30))),
            Some("Z-12"),
            Some("checkout"),
            "Call",
        );
        assert_eq!(text, "09:00-10:30 Z-12 Call");
        let mut again = read(&text, today()).unwrap();
        again.day = on(12, 25);
        assert_eq!(
            again.span(&now, |_| None),
            Ok((utc(25, 8, 0), Some(utc(25, 9, 30))))
        );
        assert_eq!(
            write(&zone, (utc(25, 8, 0), None), None, Some("checkout"), ""),
            "since 09:00 #checkout"
        );
    }

    /// A place that goes from one hour ahead to two on March 29, 2026, at two o'clock.
    #[derive(Clone, Debug)]
    struct Spring;
    impl TimeZone for Spring {
        type Offset = FixedOffset;
        fn from_offset(_: &FixedOffset) -> Self {
            Self
        }
        fn offset_from_local_date(&self, d: &Date) -> chrono::MappedLocalTime<FixedOffset> {
            self.offset_from_local_datetime(&d.and_time(NaiveTime::MIN))
        }
        fn offset_from_local_datetime(
            &self,
            t: &chrono::NaiveDateTime,
        ) -> chrono::MappedLocalTime<FixedOffset> {
            let change = on(3, 29).unwrap().and_hms_opt(2, 0, 0).unwrap();
            let hours = if *t < change { 1 } else { 2 };
            chrono::MappedLocalTime::Single(FixedOffset::east_opt(hours * 3600).unwrap())
        }
        fn offset_from_utc_date(&self, d: &Date) -> FixedOffset {
            self.offset_from_utc_datetime(&d.and_time(NaiveTime::MIN))
        }
        fn offset_from_utc_datetime(&self, t: &chrono::NaiveDateTime) -> FixedOffset {
            let change = on(3, 29).unwrap().and_hms_opt(1, 0, 0).unwrap();
            let hours = if *t < change { 1 } else { 2 };
            FixedOffset::east_opt(hours * 3600).unwrap()
        }
    }
    #[test]
    fn a_day_has_the_minutes_that_its_clocks_give_it() {
        let days = [28, 29, 30].map(|d| minutes_of(&Spring, on(3, d).unwrap()));
        assert_eq!(days, [24 * 60, 23 * 60, 24 * 60]);
    }

    /// A note keeps its words when somebody changes the rest, whatever they would say in a phrase.
    #[test]
    fn the_words_of_a_note_stay_words() {
        let note = "for Friday: 2h billable, see Z-12";
        let text = format!("09:00-10:30 {note}");
        let said = reread(&text, today(), note).unwrap();
        assert_eq!(
            said,
            Said {
                start: at(9, 0),
                end: at(10, 30),
                note: note.into(),
                ..Said::default()
            }
        );
        let said = reread(&text.replace("10:30", "11 yesterday"), today(), note).unwrap();
        assert_eq!((said.end, said.day), (at(11, 0), on(12, 26)));
        assert_eq!(said.note, note);
    }

    #[test]
    fn minutes_that_follow_each_other_add_up() {
        let at = |m, s| Utc.with_ymd_and_hms(2026, 12, 27, 9, m, s).unwrap();
        let parts = between(at(0, 10), at(20, 50)) + between(at(20, 50), at(41, 5));
        assert_eq!(parts, between(at(0, 10), at(41, 5)));
        assert_eq!(monday(today()), on(12, 21).unwrap());
    }
}
