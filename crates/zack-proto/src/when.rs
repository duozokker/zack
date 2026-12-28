//! Reads a day out of a sentence, German and English. The grammar is closed: whatever it does not
//! know stays text, and a phrase it only half understands is left alone. A missing date is typed
//! in a second, a wrong one is found too late.
//!
//! Words such as "tomorrow" or "next week" count anywhere. A weekday or a calendar date counts at
//! the start or the end of the text, and in the middle only after a word such as "by" or "am".
//! Digits with a point and no full year, as in "1.2.", always need such a word.

use crate::Date;
use chrono::{Datelike, Days, Weekday};
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub day: Date,
    /// The bytes of the input that say the day, with the space that goes with them.
    pub range: Range<usize>,
    /// The input without `range`.
    pub rest: String,
}

/// The last day a text names, never one before `today`.
pub fn find(text: &str, today: Date) -> Option<Found> {
    let words = words(text);
    let mut found: Vec<Match> = vec![];
    let mut i = 0;
    while i < words.len() {
        let Some(mut m) = core(&words, i, today) else {
            i += 1;
            continue;
        };
        i = m.last + 1;
        m.first = lead(&words, m.first, m.last);
        m.led = led(&words, m.at);
        // Two dates side by side are one only if they agree, as in "Friday, 8 Jan".
        let beside = |p: &Match| {
            // The dot that ends "9.1." belongs to the date, not to a sentence.
            let punct = words[p.last].punct.as_str();
            let joined = matches!(punct, "" | ",") || punct == "." && p.end > words[p.last].end;
            let next_to = p.last + 1 >= m.first
                || p.last + 2 == m.first && among(&words[p.last + 1].text, "to - –");
            // In "Release 1.2 bis Freitag" the first is a version, not another day.
            let a_number = p.kind == Kind::Point && !p.led && m.first < m.at;
            next_to && joined && !a_number && !doubtful(&words, p, true)
        };
        if found.last().is_some_and(beside)
            && let Some(p) = found.pop()
        {
            let agree = p.day == m.day
                || m.exact && p.weekday.is_some() && m.day.map(|d| d.weekday()) == p.weekday;
            if !agree {
                continue;
            }
            m.first = p.first;
            m.led |= p.led;
            // A weekday that agrees says as much as "am" does.
            if m.kind == Kind::Point && p.weekday.is_some() {
                m.kind = Kind::Named;
            }
        }
        found.push(m);
    }
    let stands = |m: &Match| match m.kind {
        Kind::Soon | Kind::Period => true,
        Kind::Named => {
            m.led || m.first == 0 || words[m.last + 1..].iter().all(|w| w.text.is_empty())
        }
        Kind::Point => m.led,
    };
    let m = found
        .into_iter()
        .rev()
        .find(|m| m.day.is_some_and(|d| d >= today) && stands(m) && !doubtful(&words, m, false))?;
    let range = cut(text, words[m.first].start, m.end);
    Some(Found {
        day: m.day?,
        rest: [&text[..range.start], &text[range.end..]].concat(),
        range,
    })
}

struct Word {
    start: usize,
    /// Without the punctuation that follows.
    end: usize,
    text: String,
    punct: String,
}

struct Match {
    /// Where the date itself starts, and where the phrase does: "am" before "3. Mai".
    at: usize,
    first: usize,
    last: usize,
    end: usize,
    /// None for a date that cannot be meant, such as one that just passed.
    day: Option<Date>,
    weekday: Option<Weekday>,
    /// Written with its day of the month.
    exact: bool,
    /// A word such as "by" or "am" stands in front.
    led: bool,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// "today", "next week", "in 3 days".
    Soon,
    /// "end of the month".
    Period,
    /// A weekday, or a date that says its month or its full year.
    Named,
    /// Digits with a point and no full year: a version or a price looks the same.
    Point,
}

fn words(text: &str) -> Vec<Word> {
    text.split_whitespace()
        .map(|chunk| {
            // `split_whitespace` hands out parts of `text`, so this is the position in it.
            let start = chunk.as_ptr() as usize - text.as_ptr() as usize;
            let core = chunk.trim_end_matches(['.', ',', ';', ':', '!', '?']);
            Word {
                start,
                end: start + core.len(),
                text: core.to_lowercase(),
                punct: chunk[core.len()..].into(),
            }
        })
        .collect()
}

#[derive(Clone, Copy)]
enum Rule {
    In(u64),
    NextWeek,
    EndOfWeek,
    EndOfNextWeek,
    EndOfMonth,
}

/// Whether `list`, words parted by spaces, holds `word`.
fn among(word: &str, list: &str) -> bool {
    list.split_whitespace().any(|w| w == word)
}

/// Longer phrases stand before the shorter ones they contain.
const PHRASES: [(&str, Rule); 8] = [
    (
        "the day after tomorrow|day after tomorrow|übermorgen|uebermorgen",
        Rule::In(2),
    ),
    (
        "end of the next week|end of next week|ende der nächsten woche|ende der naechsten woche|\
         ende nächster woche|ende naechster woche|ende kommender woche",
        Rule::EndOfNextWeek,
    ),
    (
        "end of the week|end of week|ende der woche",
        Rule::EndOfWeek,
    ),
    (
        "end of the month|end of month|ende des monats|monatsende",
        Rule::EndOfMonth,
    ),
    (
        "next week|nächste woche|naechste woche|nächsten woche|nächster woche|naechster woche|\
         kommende woche|kommender woche",
        Rule::NextWeek,
    ),
    ("today|heute", Rule::In(0)),
    ("tomorrow", Rule::In(1)),
    ("morgen", Rule::In(1)),
];

/// Words that make "friday" one of them: "next friday", "nächsten Freitag".
const NEXT: &str =
    "next nächsten naechsten nächster naechster nächste kommenden kommender this diesen";

fn weekday(word: &str) -> Option<Weekday> {
    use Weekday::*;
    [
        (Mon, "monday montag"),
        (Tue, "tuesday dienstag"),
        (Wed, "wednesday mittwoch"),
        (Thu, "thursday donnerstag"),
        (Fri, "friday freitag"),
        (Sat, "saturday samstag sonnabend"),
        (Sun, "sunday sonntag"),
    ]
    .into_iter()
    .find_map(|(day, names)| among(word, names).then_some(day))
}

/// "Friday after next" is left alone, "übernächsten Freitag" is read.
const AFTER_NEXT: &str = "übernächsten übernächste übernächster übernächstes uebernaechsten \
    uebernaechste uebernaechster uebernaechstes";

/// What may follow a weekday and put it in the week after this one.
const NEXT_WEEKS: [&str; 8] = [
    "of next week",
    "next week",
    "nächster woche",
    "nächste woche",
    "naechster woche",
    "naechste woche",
    "kommender woche",
    "kommende woche",
];

/// "sat" and "sun" are words, so a short weekday needs a word before it that asks for a day.
fn short_weekday(word: &str) -> Option<Weekday> {
    use Weekday::*;
    [
        (Mon, "mon"),
        (Tue, "tue"),
        (Wed, "wed"),
        (Thu, "thu"),
        (Fri, "fri"),
        (Sat, "sat"),
        (Sun, "sun"),
    ]
    .into_iter()
    .find_map(|(day, name)| (word == name).then_some(day))
}

const MONTHS: [&str; 12] = [
    "jan january januar jänner",
    "feb february februar",
    "mar march märz maerz mär mrz",
    "apr april",
    "may mai",
    "jun june juni",
    "jul july juli",
    "aug august",
    "sep sept september",
    "oct october okt oktober",
    "nov november",
    "dec december dez dezember",
];

fn month(word: &str) -> Option<u32> {
    (1..)
        .zip(MONTHS)
        .find_map(|(n, names)| among(word, names).then_some(n))
}

fn count(word: &str) -> Option<u64> {
    Some(match word {
        "a" | "an" | "one" | "ein" | "eine" | "einem" | "einer" => 1,
        "two" | "zwei" => 2,
        "three" | "drei" => 3,
        "four" | "vier" => 4,
        "five" | "fünf" => 5,
        "six" | "sechs" => 6,
        n => number(n, 3)?.into(),
    })
}

/// Digits only, at most `width` of them.
fn number(word: &str, width: usize) -> Option<u32> {
    let digits =
        !word.is_empty() && word.len() <= width && word.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| word.parse().ok())?
}

fn year(word: &str) -> Option<i32> {
    (word.len() == 4)
        .then(|| number(word, 4))?
        .map(|y| y as i32)
}

/// "9" or "9th".
fn day_of_month(word: &str) -> Option<u32> {
    let n = ["st", "nd", "rd", "th"]
        .iter()
        .find_map(|s| word.strip_suffix(s))
        .unwrap_or(word);
    number(n, 2).filter(|d| (1..=31).contains(d))
}

/// A year written apart from its day, as in "1.2. 2028". "1.2. 2500" is a number.
fn year_apart(word: &str, today: Date) -> Option<i32> {
    year(word).filter(|y| (1900..=today.year() + 10).contains(y))
}

fn after(today: Date, days: u64) -> Option<Date> {
    today.checked_add_days(Days::new(days))
}

/// Without a year: the next such day. One that passed within three months was meant as the past,
/// so it is no date at all.
fn yearless(today: Date, month: u32, day: u32) -> Option<Date> {
    let this = Date::from_ymd_opt(today.year(), month, day);
    match this {
        Some(d) if d >= today => Some(d),
        Some(d) if (today - d).num_days() <= 90 => None,
        _ => Date::from_ymd_opt(today.year().checked_add(1)?, month, day),
    }
}

/// The date that starts at word `i`.
fn core(words: &[Word], i: usize, today: Date) -> Option<Match> {
    // Word `i + k`, if no punctuation parts it from word `i`.
    let at = |k: usize| {
        let joined = words.get(i..i + k)?.iter().all(|w| w.punct.is_empty());
        words.get(i + k).filter(|_| joined)
    };
    let word = |k| at(k).map(|w: &Word| w.text.as_str());
    let found = |k: usize, kind, day| {
        Some(Match {
            at: i,
            first: i,
            last: i + k,
            end: words[i + k].end,
            day,
            weekday: None,
            exact: false,
            led: false,
            kind,
        })
    };
    let exact = |k, day| found(k, Kind::Named, day).map(|m| Match { exact: true, ..m });
    let w = &words[i];
    let weekdays = today.weekday().num_days_from_monday() as u64;
    let next_monday = 7 - weekdays;

    let phrases = PHRASES
        .into_iter()
        .flat_map(|(all, rule)| all.split('|').map(move |phrase| (phrase, rule)));
    for (phrase, rule) in phrases {
        let mut parts = phrase.split(' ').enumerate();
        if !parts.all(|(k, p)| word(k) == Some(p)) {
            continue;
        }
        let day = match rule {
            Rule::In(n) => after(today, n),
            Rule::NextWeek => after(today, next_monday),
            Rule::EndOfWeek => after(today, (11 - weekdays) % 7),
            Rule::EndOfNextWeek => after(today, next_monday + 4),
            Rule::EndOfMonth => {
                let first = today
                    .with_day(1)?
                    .checked_add_months(chrono::Months::new(1))?;
                first.pred_opt()
            }
        };
        let kind = match rule {
            Rule::In(_) | Rule::NextWeek => Kind::Soon,
            Rule::EndOfWeek | Rule::EndOfNextWeek | Rule::EndOfMonth => Kind::Period,
        };
        return found(phrase.split(' ').count() - 1, kind, day);
    }

    // "friday", "next fri", "diesen Freitag", "übernächsten Mittwoch"
    let next = among(&w.text, NEXT);
    let after_next = among(&w.text, AFTER_NEXT);
    let k = usize::from(next || after_next);
    let asked = k == 1
        || i.checked_sub(1)
            .is_some_and(|p| among(&words[p].text, "by due until till bis"));
    if let Some(on) =
        word(k).and_then(|t| weekday(t).or_else(|| asked.then(|| short_weekday(t)).flatten()))
    {
        let gap = (on.num_days_from_monday() as u64 + 7 - weekdays) % 7;
        // A weekday means the next one. Only "this" may mean today.
        let this = matches!(w.text.as_str(), "this" | "diesen");
        let gap = if gap == 0 && !this { 7 } else { gap };
        let mut last = k;
        let mut day = after(today, gap + if after_next { 7 } else { 0 });
        // "Tuesday of next week", "Freitag nächster Woche"
        let tail = NEXT_WEEKS.iter().find(|tail| {
            tail.split(' ')
                .enumerate()
                .all(|(n, p)| word(k + 1 + n) == Some(p))
        });
        if let Some(tail) = tail {
            last += tail.split(' ').count();
            day = after(today, next_monday + u64::from(on.num_days_from_monday()))
                .filter(|_| !after_next);
        }
        return found(last, Kind::Named, day).map(|m| Match {
            weekday: Some(on),
            ..m
        });
    }

    // "in 3 days", "in einer Woche"
    if w.text == "in"
        && let Some(n) = word(1).and_then(count)
    {
        let unit = match word(2)? {
            "day" | "days" | "tag" | "tage" | "tagen" => 1,
            "week" | "weeks" | "woche" | "wochen" => 7,
            _ => return None,
        };
        return found(2, Kind::Soon, after(today, n * unit));
    }

    // "2027-01-09"
    let iso: Vec<&str> = w.text.split('-').collect();
    if let [y, m, d] = iso[..]
        && let (Some(y), Some(m), Some(d)) = (year(y), number(m, 2), number(d, 2))
    {
        return exact(0, Date::from_ymd_opt(y, m, d));
    }

    // "9.1.", "9.1", "9.1. 2027", "15.01.2027", "5.1.27"
    let dotted: Vec<&str> = w.text.split('.').collect();
    if let [d, m, rest @ ..] = &dotted[..]
        && let (Some(d), Some(m)) = (number(d, 2), number(m, 2))
    {
        let point = |k, day| {
            exact(k, day).map(|x| Match {
                kind: Kind::Point,
                ..x
            })
        };
        return match rest {
            [] => {
                let apart = words
                    .get(i + 1)
                    .filter(|_| matches!(w.punct.as_str(), "" | "."))
                    .and_then(|next| year_apart(&next.text, today));
                match apart {
                    Some(y) => exact(1, Date::from_ymd_opt(y, m, d)),
                    None => point(0, yearless(today, m, d)).map(|x| Match {
                        end: w.end + usize::from(w.punct.starts_with('.')),
                        ..x
                    }),
                }
            }
            [y] if y.len() == 2 => point(0, Date::from_ymd_opt(2000 + number(y, 2)? as i32, m, d)),
            [y] => exact(0, Date::from_ymd_opt(year(y)?, m, d)),
            _ => None,
        };
    }

    // "3. Januar", "9th of January 2027", "jan 9, 2027"
    let dated = |k: usize, m: u32, d: u32| {
        // The year may follow a comma or the dot of a short month name.
        let tail = words.get(i + k + 1).filter(|_| {
            words
                .get(i + k)
                .is_some_and(|w| matches!(w.punct.as_str(), "" | "," | "."))
        });
        match tail.and_then(|t| year_apart(&t.text, today)) {
            Some(y) => exact(k + 1, Date::from_ymd_opt(y, m, d)),
            None => exact(k, yearless(today, m, d)),
        }
    };
    if let Some(d) = day_of_month(&w.text) {
        let next = words
            .get(i + 1)
            .filter(|_| matches!(w.punct.as_str(), "" | "."))?;
        if next.text == "of" && next.punct.is_empty() {
            return dated(2, month(&words.get(i + 2)?.text)?, d);
        }
        return dated(1, month(&next.text)?, d);
    }
    let m = month(&w.text)?;
    let next = words
        .get(i + 1)
        .filter(|_| matches!(w.punct.as_str(), "" | "."))?;
    dated(1, m, day_of_month(&next.text)?)
}

const LEADS: &str = "on by until till due bis am zum vor before fällig faellig spätestens \
    spaetestens einschließlich";

/// Where the phrase starts once the words that belong to the date are counted in: "bis", "due on".
fn lead(words: &[Word], mut first: usize, last: usize) -> usize {
    let at_end = last + 1 == words.len();
    loop {
        let back = |n: usize| {
            let w = words.get(first.checked_sub(n)?)?;
            w.punct.is_empty().then_some(w.text.as_str())
        };
        let leads = |w: &str| among(w, LEADS) || at_end && among(w, "for für fuer");
        first -= match (back(1), back(2)) {
            (Some(w), _) if leads(w) => 1,
            (Some("the" | "dem" | "den"), Some(w)) if leads(w) => 2,
            (Some("der"), Some("in")) => 2,
            // "Freitag den 15.1." says one day twice.
            (Some("the" | "den"), _) if first >= 2 && weekday(&words[first - 2].text).is_some() => {
                1
            }
            (Some("of"), Some("end")) => 2,
            _ => return first,
        };
    }
}

/// Whether the word right in front of the date at `at` is one that asks for a day. "at", "to" or
/// "version" are not.
fn led(words: &[Word], at: usize) -> bool {
    let mut back = words[..at]
        .iter()
        .rev()
        .map(|w| {
            if w.punct.is_empty() {
                w.text.as_str()
            } else {
                ""
            }
        })
        .skip_while(|w| among(w, "the den dem of end"));
    match back.next() {
        Some("zum") => back.next() == Some("bis"),
        Some(w) => among(w, "am bis vor on by due until till before"),
        None => false,
    }
}

// What may stand before a date and turn it into something else: the past, a habit, a question,
// a name.
const NOT_THAT_DAY: &str = "since last past previous every each other after not no black good \
    from of mid middle late was were within yesterday mr mrs ms dr prof if whether des ob falls \
    wenn seit letzte letzten letzter letztes letztem vergangene vergangenen vergangener vorige \
    vorigen voriger jeden jede jedes jedem jeder zweiten alle immer nach ab von vom nicht kein \
    keine keinen innerhalb herr herrn hr frau familie mitte anfang war waren gestern vorgestern \
    wie as discussed agreed said or oder about über ueber wegen zu re regarding version v build nr never \
    nie week woche";
/// After a date these make it another one, or add a time of day, which is not read.
const GOES_ON: &str = "früh morgen mittag vormittag nachmittag abend nacht morning noon afternoon \
    evening night week ago war waren was were besprochen vereinbart gesagt discussed agreed";
/// After a weekday or a calendar date these say it was something else: a time, an amount, a
/// street, another week.
const NOT_A_DAY_BEFORE: &str = "uhr euro eur € $ mio mrd tsd million millionen prozent percent \
    stück pm h hours stunden days tage tagen mal times copies street straße strasse road avenue \
    of next nächster nächsten nächste naechster naechsten naechste kommender kommende after before \
    vor nach";
/// "two days before friday" is not friday.
const SPANS: &str = "day days week weeks month months hour hours tag tage tagen woche wochen \
    monat monate monaten stunde stunden";
/// "am Morgen" is the morning.
const MORNING: &str = "am guten schönen der den dem ein einen einem diesen heute";

/// Words around a date that say it is not meant as a day to come. `dated`: another date follows,
/// so what comes after is its business.
fn doubtful(words: &[Word], m: &Match, dated: bool) -> bool {
    let spoken = |k: usize| words.get(k).map_or("", |w| w.text.as_str());
    let back = |from: usize, n: usize| from.checked_sub(n).map_or("", spoken);
    // "nicht bis zum Freitag" is as doubtful as "nicht Freitag".
    let article = among(back(m.first, 1), "the dem den der");
    let prior = back(m.first, 1 + usize::from(article));
    let (near, next, then) = (back(m.at, 1), spoken(m.last + 1), spoken(m.last + 2));
    // What follows a full stop or a comma does not belong to the date. Its own dot is no stop.
    let runs_on = words[m.last].punct.is_empty() || m.end > words[m.last].end;
    let follows = if runs_on { next } else { "" };
    let number = |w: &str| w.starts_with(|c: char| c.is_ascii_digit());
    let named = matches!(m.kind, Kind::Named | Kind::Point);
    // "Montag bis Freitag" and "vom 2. bis 6. Januar" span days. "Release 1.2 bis Freitag" does
    // not.
    let month_named = (m.at..=m.last).any(|k| month(spoken(k)).is_some());
    let is_day = |k: Option<usize>| {
        k.and_then(|k| words.get(k)).is_some_and(|w| {
            let counted = w.text.matches('.').count() == 2
                || w.punct.starts_with('.')
                || month_named
                || day_of_month(&w.text).is_some() && !w.text.bytes().all(|b| b.is_ascii_digit());
            weekday(&w.text).is_some() || month(&w.text).is_some() || number(&w.text) && counted
        })
    };
    let span = among(spoken(m.first), "bis till until") && is_day(m.first.checked_sub(1))
        || among(prior, "to - – und and &")
            && is_day(m.first.checked_sub(2 + usize::from(article)));
    // "vor dem Freitag" is a deadline, "vor morgen" and "two days before Friday" are not.
    let before = words[m.first..m.at]
        .iter()
        .any(|w| among(&w.text, "vor before"));
    let too_early = before && (m.kind == Kind::Soon || among(prior, SPANS));
    // "the today view": an article makes a thing of the word.
    let a_thing = m.kind == Kind::Soon
        && m.first == m.last
        && among(
            back(m.first, 1),
            "the der die das dem den ein eine einen einem",
        );
    // "bis heute nicht" means "still not".
    let so_far = among(near, "bis until till")
        && among(spoken(m.last), "heute today")
        && among(next, "nicht kein keine noch nie not no");
    // "may 3 people join", "ask Jan 3 questions": a month that is also a word or a name needs a
    // lead, a year or the end of the line.
    let other_word = (m.at..=m.last).any(|k| among(spoken(k), "may march"))
        || spoken(m.at) == "jan" && words[m.at].punct.is_empty();
    let unclear = other_word
        && year(spoken(m.last)).is_none()
        && m.first == m.at
        && m.last + 1 != words.len();
    among(prior, NOT_THAT_DAY)
        || among(prior, AFTER_NEXT)
        || article && prior == "in"
        || among(follows, GOES_ON)
        || named && !dated && (number(follows) || among(follows, NOT_A_DAY_BEFORE))
        || among(next, "or oder")
        || follows == "after" && then == "next"
        // "heute vor einem Jahr" is a year ago.
        || follows == "vor" && count(then).is_some()
        // "Passt Freitag?" asks, it does not set a day.
        || named && !m.led && words[m.last].punct.contains('?')
        || spoken(m.last) == "morgen" && among(near, MORNING)
        || too_early
        || a_thing
        || so_far
        || span
        || unclear
}

/// The bytes to take out: the words of the day with the space and the comma that went with them.
/// Nothing else of the text changes.
fn cut(text: &str, start: usize, mut end: usize) -> Range<usize> {
    let blank = |c: char| c != '\n' && c != '\r' && c.is_whitespace();
    let before = text[..start].trim_end_matches(blank);
    let tail = &text[end..];
    if before.is_empty() || before.ends_with('\n') {
        // The date starts its line, so what joins it to the rest goes too.
        let mut rest = tail
            .trim_start_matches([',', ':', ';', '.', '!', '?'])
            .trim_start_matches(blank);
        // A dash that stands alone separates, a minus sign belongs to its number.
        if let Some(after) = rest.strip_prefix(['-', '–', '—'])
            && after.starts_with(blank)
        {
            rest = after.trim_start_matches(blank);
        }
        return before.len()..text.len() - rest.len();
    }
    if before.ends_with(',') {
        if tail.starts_with(',') {
            end += 1;
        } else if tail
            .trim_end()
            .chars()
            .all(|c| matches!(c, '.' | '!' | '?'))
        {
            // "Call the printer, friday." keeps its full stop and loses the comma.
            return before.len() - 1..end;
        }
    }
    before.len()..end
}
