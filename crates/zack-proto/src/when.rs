//! Reads a day out of a sentence, German and English, in two levels.
//!
//! **Taken** ([`Found::taken`]) without asking, only where the sentence asks for that day:
//!
//! - a deadline word stands next to it: "by", "due", "until", "bis", "fällig", "Frist",
//! - or it says how far off it is: "in 3 days", "in 4 Tagen",
//! - or the bare day starts or ends a line that tells nothing: "Call Bob tomorrow".
//!
//! Never where the line is about what already happened.
//!
//! **Offered** is everything else that reads as a date, also in a question or next to a "not". The
//! words stay, and one key takes it.
//!
//! **Neither**: ranges, two days that contradict each other or stand side by side, amounts and
//! versions. A missing date is typed in a second, a wrong one is found too late.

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
    /// The line asks for this day. If not, it is only offered.
    pub taken: bool,
}

/// The day a text is due, never one before `today`.
pub fn find(text: &str, today: Date) -> Option<Found> {
    let words = words(text);
    if spans(&words) {
        return None;
    }
    let phrases = phrases(&words, today);
    if phrases.iter().any(|p| p.clash) || ranged(&words, &phrases) {
        return None;
    }
    let written = words.iter().rposition(|w| !w.text.is_empty())?;
    let ends = |p: &Phrase| {
        let one_more = p.last + 1 == written;
        p.last >= written
            || one_more && german(&words[p.first..=p.last]) && verb(text, &words[written])
    };
    let opens = |p: &Phrase| p.first == 0 && words[p.last].punct.starts_with(':');
    // Two days side by side, "Freitag in einer Woche", are half understood.
    let beside = |a: &Phrase, b: &Phrase| a.last + 1 == b.at && words[a.last].punct.is_empty();
    let whole = |p: &&Phrase| !phrases.iter().any(|q| beside(p, q) || beside(q, p));
    // The day at the end is the likeliest, then one that starts the line with a colon.
    let mut ordered: Vec<&Phrase> = phrases.iter().filter(whole).collect();
    ordered.sort_by_key(|p| (!ends(p), !opens(p)));
    let meant: Vec<&Phrase> = ordered
        .into_iter()
        .filter(|p| p.day.is_some_and(|d| d >= today) && meant(text, &words, p))
        .collect();
    let sure = meant.iter().find(|p| asks_for(text, &words, p, ends(p)));
    let p = sure.or_else(|| meant.first())?;
    let range = cut(text, words[p.first].start, p.end);
    Some(Found {
        day: p.day?,
        rest: [&text[..range.start], &text[range.end..]].concat(),
        range,
        taken: sure.is_some(),
    })
}

/// Every day the words name, with the words that lead up to it. A shorter part of a longer one
/// never counts.
fn phrases(words: &[Word], today: Date) -> Vec<Phrase> {
    let mut all = vec![];
    let mut at = 0;
    while at < words.len() {
        let Some(p) = phrase(words, at, today) else {
            at += 1;
            continue;
        };
        at = p.last + 1;
        if !otherwise(words, &p) {
            all.push(Phrase {
                first: lead(words, p.at),
                ..p
            });
        }
    }
    all
}

/// What stands next to it makes it something else: an amount, a version, a time of day.
fn otherwise(words: &[Word], p: &Phrase) -> bool {
    let next = words
        .get(p.last + 1)
        .filter(|_| words[p.last].punct.is_empty())
        .map_or("", |w| w.text.as_str());
    // "Friday morning" and "friday week" are more than the day.
    if among(next, TIMES_OF_DAY) || among(next, "week woche") {
        return true;
    }
    if p.kind != Kind::Date {
        return false;
    }
    let number = |w: &Word| {
        w.text
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == '-')
    };
    let amount = number(&words[p.last]) && among(next, UNITS);
    let mut front = p.at.checked_sub(1);
    while front.is_some_and(|k| among(&words[k].text, ARTICLES)) {
        front = front.and_then(|k| k.checked_sub(1));
    }
    let version = number(&words[p.at])
        && front
            .is_some_and(|k| among(&words[k].text, VERSIONS) || words[k].text.ends_with("version"));
    amount || version
}

/// "4.5" without a year and without the dot that ends a German date: a date or a number.
fn digits(words: &[Word], p: &Phrase) -> bool {
    p.kind == Kind::Date && p.last == p.at && words[p.at].text.split('.').count() == 2
}

/// Whether the word before the day is one of `list`, articles and "spätestens" aside.
fn asked_with(words: &[Word], p: &Phrase, list: &str) -> bool {
    let mut k = p.at.checked_sub(1);
    loop {
        let Some(at) = k else { return false };
        let word = &words[at];
        // "Frist: 9.1." asks across its colon.
        let joined = word.punct.is_empty() || word.punct == ":" && among(&word.text, NAMED);
        if joined && among(&word.text, list) {
            return true;
        }
        if !joined || !(among(&word.text, ARTICLES) || among(&word.text, BETWEEN)) {
            return false;
        }
        k = at.checked_sub(1);
    }
}

/// "2.1. bis 5.1.", "Monday - Friday", "today or tomorrow": neither day is the deadline.
fn ranged(words: &[Word], phrases: &[Phrase]) -> bool {
    let joins = |w: &Word| among(&w.text, "bis to till until und and or oder - – —");
    let dated = |p: &Phrase| {
        !digits(words, p) || words[p.at].punct.starts_with('.') || asked_with(words, p, GERMAN_ASKS)
    };
    let pair = phrases.windows(2).any(|pair| {
        let (from, to) = (&pair[0], &pair[1]);
        let between = &words[from.last + 1..to.at];
        dated(from)
            && matches!(words[from.last].punct.as_str(), "" | ".")
            && between.iter().any(joins)
            && between.iter().all(|w| {
                joins(w)
                    || among(&w.text, ARTICLES)
                    || among(&w.text, LEADS)
                    || among(&w.text, BETWEEN)
            })
    });
    // "2. bis 8. März": the first end is only a number.
    let short = phrases.iter().any(|p| {
        let joint = (p.first..p.at)
            .find(|k| joins(&words[*k]))
            .unwrap_or(p.first);
        p.kind == Kind::Date
            && joint < p.at
            && joins(&words[joint])
            && joint.checked_sub(1).is_some_and(|k| {
                words[k].punct.starts_with('.') && day_of_month(&words[k].text).is_some()
            })
    });
    pair || short
}

/// Whether the line asks for this day, so that it is taken without a question.
fn asks_for(text: &str, words: &[Word], p: &Phrase, ends: bool) -> bool {
    // A question, a "not" or a "maybe" asks for nothing yet.
    let open = text.contains(['?', '？'])
        || negated(words)
        || words
            .iter()
            .any(|w| among(&w.text, "maybe perhaps probably vielleicht eventuell wohl"));
    if open || told(text, words) {
        return false;
    }
    // "Bis Freitag!", "Till next week, Tom!" say goodbye.
    let after: Vec<&Word> = words[p.last + 1..]
        .iter()
        .filter(|w| !w.text.is_empty())
        .collect();
    // A lone "Morgen" says good morning.
    let alone = after.is_empty() && (p.first < p.at || words[p.at].text == "morgen");
    let name = words[p.last].punct.starts_with(',') && matches!(after[..], [w] if !small(text, w));
    if p.first == 0 && (alone || name) {
        return false;
    }
    let led = |list: &str| words[p.first..p.at].iter().any(|w| among(&w.text, list));
    // "Away until Monday" and "gültig bis Freitag" say how long, not by when.
    if led("until till bis") && words.iter().any(|w| among(&w.text, LASTING)) {
        return false;
    }
    if led(DEADLINE) || p.kind == Kind::Ahead {
        // "bis 3.5 deckeln" may be a price.
        return !digits(words, p) || words[p.at].punct.starts_with('.');
    }
    // "Montag GmbH": a weekday that starts the line needs its colon.
    let leads = p.first == 0 && (p.kind == Kind::Soon || words[p.last].punct.starts_with(':'));
    let bare = p.kind != Kind::Date && p.first == p.at && (ends || leads);
    bare && !finite(words)
}

/// The line tells what happened. A day next to that is rarely a new deadline.
fn told(text: &str, words: &[Word]) -> bool {
    let strong = words.iter().any(|w| among(&w.text, PAST));
    // "The book must be returned by Friday" asks.
    let asked = words.iter().enumerate().any(|(k, w)| {
        among(
            &w.text,
            "must should shall need needs muss müssen soll sollen bitte please",
        ) || w.text == "to" && k > 0 && among(&words[k - 1].text, "has have")
    });
    let participle = |w: &Word| {
        let t = w.text.as_str();
        let long = t.chars().count() > 4;
        // "shipped", but not "need" or "proceed".
        let english = long && t.ends_with("ed") && !t.ends_with("eed");
        let german = long
            && small(text, w)
            && t.ends_with('t')
            && [
                "ge", "be", "ver", "er", "abge", "ange", "aufge", "ausge", "einge", "zuge",
            ]
            .iter()
            .any(|start| t.starts_with(start))
            && !among(t, "bereit gesamt erst bericht");
        english || german
    };
    strong || !asked && words.iter().any(participle)
}

/// Whether the line has a verb that tells something, and is not only a thing to do.
fn finite(words: &[Word]) -> bool {
    words.iter().any(|w| {
        among(&w.text, SUBJECTS)
            || among(&w.text, AUXILIARIES)
            || w.text.ends_with("'s")
            || w.text.ends_with("’s")
    })
}

/// "Friday", or the next one from the weekend on.
pub fn end_of_week(today: Date) -> Option<Date> {
    let weekdays = u64::from(today.weekday().num_days_from_monday());
    after(today, (11 - weekdays) % 7)
}

struct Word {
    start: usize,
    /// Without the punctuation that follows.
    end: usize,
    text: String,
    punct: String,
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

/// The words of a day.
struct Phrase {
    /// Where the day itself starts, and where the phrase does: "am" before "3. Mai".
    at: usize,
    first: usize,
    last: usize,
    end: usize,
    /// None for a day that cannot be meant, such as one that just passed.
    day: Option<Date>,
    kind: Kind,
    /// The weekday and the date next to it are different days.
    clash: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// "today", "next week".
    Soon,
    /// "in 3 days".
    Ahead,
    /// "friday" with nothing that makes it a day: it may be a name.
    Bare,
    /// "next friday", "diesen Freitag".
    Weekday,
    /// A day of a month.
    Date,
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

/// `short` also takes "fri". "sat" and "sun" are words, so that needs a word asking for a day.
fn weekday(word: &str, short: bool) -> Option<Weekday> {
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
    .find_map(|(day, names)| {
        let shortened = short && word.len() == 3 && names.starts_with(word);
        (shortened || among(word, names)).then_some(day)
    })
}

/// "Friday after next" is left alone, "übernächsten Freitag" is read.
const AFTER_NEXT: &str = "übernächsten übernächste übernächster übernächstes uebernaechsten \
    uebernaechste uebernaechster uebernaechstes";

/// What may follow a weekday and put it in the week after this one.
const NEXT_WEEKS: &str = "of next week|next week|nächster woche|nächste woche|naechster woche|\
    naechste woche|kommender woche|kommende woche";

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

/// The words of a day that start at word `i`.
fn phrase(words: &[Word], i: usize, today: Date) -> Option<Phrase> {
    // Word `i + k`, if no punctuation parts it from word `i`.
    let word = |k: usize| {
        let joined = words.get(i..i + k)?.iter().all(|w| w.punct.is_empty());
        words.get(i + k).filter(|_| joined).map(|w| w.text.as_str())
    };
    let found = |k: usize, kind, day| {
        Some(Phrase {
            at: i,
            first: i,
            last: i + k,
            end: words[i + k].end,
            day,
            kind,
            clash: false,
        })
    };
    let w = &words[i];
    let weekdays = u64::from(today.weekday().num_days_from_monday());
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
            Rule::EndOfWeek => end_of_week(today),
            Rule::EndOfNextWeek => after(today, next_monday + 4),
            Rule::EndOfMonth => today
                .with_day(1)?
                .checked_add_months(chrono::Months::new(1))?
                .pred_opt(),
        };
        return found(phrase.split(' ').count() - 1, Kind::Soon, day);
    }

    // "friday", "next fri", "diesen Freitag", "übernächsten Mittwoch"
    let next = among(&w.text, NEXT);
    let after_next = among(&w.text, AFTER_NEXT);
    let k = usize::from(next || after_next);
    let asked = k == 1
        || i.checked_sub(1)
            .is_some_and(|p| among(&words[p].text, "by due until till bis"));
    if let Some(on) = word(k).and_then(|t| weekday(t, asked)) {
        let gap = (u64::from(on.num_days_from_monday()) + 7 - weekdays) % 7;
        // A weekday means the next one. Only "this" may mean today.
        let this = matches!(w.text.as_str(), "this" | "diesen");
        let gap = if gap == 0 && !this { 7 } else { gap };
        let mut last = i + k;
        let mut day = after(today, gap + if after_next { 7 } else { 0 });
        // "Tuesday of next week", "Freitag nächster Woche"
        let tail = NEXT_WEEKS.split('|').find(|tail| {
            tail.split(' ')
                .enumerate()
                .all(|(n, p)| word(k + 1 + n) == Some(p))
        });
        if let Some(tail) = tail {
            last += tail.split(' ').count();
            day = after(today, next_monday + u64::from(on.num_days_from_monday()))
                .filter(|_| !after_next);
        }
        // "Freitag, 8. Januar", "Freitag den 15.1.": one day said twice has to be one day.
        if matches!(words[last].punct.as_str(), "" | ",") {
            let article = words
                .get(last + 1)
                .is_some_and(|w| among(&w.text, "den the") && w.punct.is_empty());
            let date = last + 1 + usize::from(article);
            if let Some(date) = words.get(date).and_then(|_| calendar(words, date, today)) {
                // "this", "übernächsten" and "next week" say which Friday, a weekday alone
                // does not.
                let exactly = this || after_next || tail.is_some();
                let agrees =
                    |d: &Date| d.weekday() == on && (!exactly || day.is_some_and(|x| x == *d));
                return Some(Phrase {
                    at: i,
                    first: i,
                    day: date.day.filter(agrees),
                    clash: date.day.is_some_and(|d| !agrees(&d)),
                    ..date
                });
            }
        }
        let kind = if k == 0 { Kind::Bare } else { Kind::Weekday };
        return found(last - i, kind, day);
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
        return found(2, Kind::Ahead, after(today, n * unit));
    }

    calendar(words, i, today)
}

/// A day of a month that starts at word `i`.
fn calendar(words: &[Word], i: usize, today: Date) -> Option<Phrase> {
    let w = &words[i];
    let found = |k: usize, day| {
        Some(Phrase {
            at: i,
            first: i,
            last: i + k,
            end: words[i + k].end,
            day,
            kind: Kind::Date,
            clash: false,
        })
    };

    // "2027-01-09"
    let iso: Vec<&str> = w.text.split('-').collect();
    if let [y, m, d] = iso[..]
        && let (Some(y), Some(m), Some(d)) = (year(y), number(m, 2), number(d, 2))
    {
        return found(0, Date::from_ymd_opt(y, m, d));
    }

    // "9.1.", "9.1", "9.1. 2027", "15.01.2027", "5.1.27"
    let dotted: Vec<&str> = w.text.split('.').collect();
    if let [d, m, rest @ ..] = &dotted[..]
        && let (Some(d), Some(m)) = (number(d, 2), number(m, 2))
    {
        return match rest {
            [] => {
                let apart = words
                    .get(i + 1)
                    .filter(|_| matches!(w.punct.as_str(), "" | "."))
                    .and_then(|next| year_apart(&next.text, today));
                match apart {
                    Some(y) => found(1, Date::from_ymd_opt(y, m, d)),
                    // The dot that ends "9.1." belongs to the date.
                    None => found(0, yearless(today, m, d)).map(|x| Phrase {
                        end: w.end + usize::from(w.punct.starts_with('.')),
                        ..x
                    }),
                }
            }
            [y] if y.len() == 2 => found(0, Date::from_ymd_opt(2000 + number(y, 2)? as i32, m, d)),
            [y] => found(0, Date::from_ymd_opt(year(y)?, m, d)),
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
            Some(y) => found(k + 1, Date::from_ymd_opt(y, m, d)),
            None => found(k, yearless(today, m, d)),
        }
    };
    let next = words
        .get(i + 1)
        .filter(|_| matches!(w.punct.as_str(), "" | "."));
    if let Some(d) = day_of_month(&w.text) {
        let next = next?;
        if next.text == "of" && next.punct.is_empty() {
            return dated(2, month(&words.get(i + 2)?.text)?, d);
        }
        return dated(1, month(&next.text)?, d);
    }
    dated(1, month(&w.text)?, day_of_month(&next?.text)?)
}

/// Words that lead up to a day and leave with it.
const LEADS: &str = "bis am zum by on until till due fällig faellig spätestens spaetestens \
    einschließlich deadline frist";
/// Of those, the ones that make it a deadline.
const DEADLINE: &str = "bis by until till due fällig faellig spätestens spaetestens \
    einschließlich deadline frist";
/// Those that may stand before a colon.
const NAMED: &str = "due fällig faellig deadline frist";
/// Digits without a year are a date only after one of these.
const GERMAN_ASKS: &str = "bis am zum fällig faellig spätestens spaetestens frist deadline";
/// After a number these make it an amount.
const UNITS: &str = "% prozent percent euro eur € dollar usd $ chf k mio mrd million millions \
    millionen milliarden thousand tausend kg g mg t m cm mm km ml l liter litre litres meter \
    meters mb gb tb kb ms s sec seconds sekunden h std stunden hour hours minuten minutes min \
    mal times x punkte points stück pcs v volt w kw kwh °c °";
/// Before digits with a dot these make them a version or a part of a text.
const VERSIONS: &str = "v ver release build rev revision update firmware patch tag kapitel \
    chapter abschnitt section § nr no punkt ziffer";
const TIMES_OF_DAY: &str = "morning evening night afternoon noon früh frueh abend nachmittag \
    vormittag mittag nacht morgen";
/// Words that only stand in a line about the past.
const PAST: &str = "was were been had did got went came met sent paid made left said saw took \
    gave found told bought brought sold held kept ran wrote spoke began built spent lost won \
    drove chose broke fell felt flew grew knew threw wore ate drank rang sang stood understood \
    heard led lent meant slept sought taught caught fought thought war waren warst wart hatte \
    hatten wurde wurden kam kamen ging gingen lief liefen gab gaben traf trafen sah sahen nahm \
    nahmen fuhr fuhren rief riefen schrieb schrieben sprach sprachen blieb blieben stand \
    standen fand fanden hielt hielten ließ ließen brachte brachten dachte dachten konnte \
    konnten musste mussten lieferte lieferten schickte schickten zahlte zahlten machte machten";
/// With "until" or "bis", these describe how long something is so.
const LASTING: &str = "open closed away out off sick unavailable available offline online valid \
    frozen krank urlaub abwesend geschlossen geöffnet offen weg gültig";
/// Who does something: then the line tells about it. "it" is mostly what gets done.
const SUBJECTS: &str = "i we he she they ich wir er sie es";
const AUXILIARIES: &str = "is are am was were has have had will would can could should may might \
    must does did do ist sind war waren hat haben hatte wird werden kann können muss soll";
const ARTICLES: &str = "the der die das den dem";
const BETWEEN: &str = "spätestens spaetestens einschließlich";

/// Where the phrase starts once the words that belong to the day are counted in: "bis", "due on".
fn lead(words: &[Word], mut first: usize) -> usize {
    loop {
        let back = |n: usize| {
            let w = first.checked_sub(n).map(|p| &words[p]);
            w.filter(|w| w.punct.is_empty())
                .map_or("", |w| w.text.as_str())
        };
        // "stop by tomorrow" is a visit, its "by" stays.
        let visit = back(1) == "by" && among(back(2), "drop stop come swing pop");
        let named = first
            .checked_sub(1)
            .is_some_and(|p| words[p].punct == ":" && among(&words[p].text, NAMED));
        first -= if named || among(back(1), LEADS) && !visit {
            1
        } else if among(back(1), ARTICLES) && among(back(2), LEADS)
            || back(1) == "der" && back(2) == "in"
        {
            2
        } else {
            return first;
        };
    }
}

/// In front of the words of a day, these make it the past, a habit, a thing or a part of
/// something longer.
const NOT_A_DEADLINE: &str = "about über ueber version for für fuer at with mit \
    of from von vom since seit after nach before vor last previous letzte letzten letzter \
    letztes letztem vergangene vergangenen vergangener vorige vorigen voriger war waren was \
    were yesterday gestern vorgestern every each other jeden jede jedes jedem jeder zweiten \
    alle immer wie as like than als discussed agreed said if whether ob falls wenn to or oder \
    and und mid late anfang mitte innerhalb week woche ab starting beginning an auf bei um zu \
    wegen re regarding";
/// "enjoy the friday" and "our Sunday" are about the day, not due on it.
const OF_A_THING: &str = "the der die das den dem a an my your his her our their ein eine einen";

/// Whether a phrase in a deadline's place is meant as one.
fn meant(text: &str, words: &[Word], p: &Phrase) -> bool {
    let spoken = |k: Option<usize>| k.map_or("", |k| words[k].text.as_str());
    let before = |k: usize| k.checked_sub(1);
    // The word that the phrase hangs on: "über den nächsten Montag" hangs on "über".
    let mut front = before(p.first);
    while among(spoken(front), ARTICLES) {
        front = front.and_then(before);
    }
    let word = spoken(front);
    let hangs = front.is_some_and(|k| words[k].punct.is_empty()) && among(word, NOT_A_DEADLINE);
    // "Montag bis Freitag", "9.1. Freitag", "heute morgen": half of what was said.
    let number_date = front.is_some_and(|k| {
        words[k].punct.starts_with('.') && word.starts_with(|c: char| c.is_ascii_digit())
    });
    let half = weekday(word, false).is_some()
        || month(word).is_some()
        || among(word, "today heute tomorrow")
        || number_date
            && (matches!(p.kind, Kind::Bare | Kind::Weekday)
                || among(&words[p.first].text, "bis till until"));
    // "am Morgen" is the morning.
    let morning = words[p.at].text == "morgen"
        && among(
            spoken(before(p.at)),
            "am guten schönen der den dem ein einen einem diesen heute",
        );
    // "Call Mrs Friday" is a name.
    let named = p.kind == Kind::Bare
        && p.first == p.at
        && before(p.at)
            .is_some_and(|k| !small(text, &words[k]) || among(spoken(Some(k)), OF_A_THING));
    // "raise it by 2.5" is an amount: digits without a year need a German word.
    let dated = !digits(words, p) || asked_with(words, p, GERMAN_ASKS);
    !(hangs || half || morning || named) && dated
}

fn small(text: &str, word: &Word) -> bool {
    text[word.start..].starts_with(char::is_lowercase)
}

/// The one word that may follow a German deadline. An infinitive, so no unit and no noun.
fn verb(text: &str, word: &Word) -> bool {
    small(text, word)
        && !among(&word.text, UNITS)
        && !among(&word.text, TIMES_OF_DAY)
        && (word.text == "fertig" || word.text.ends_with('n') && word.text.chars().count() > 3)
}

fn german(phrase: &[Word]) -> bool {
    const GERMAN: &str = "bis am zum heute morgen übermorgen uebermorgen montag dienstag \
        mittwoch donnerstag freitag samstag sonnabend sonntag woche wochen tag tage tagen ende \
        monats monatsende januar jänner februar märz maerz mai juni juli oktober dezember";
    phrase.iter().any(|w| among(&w.text, GERMAN))
}

fn negated(words: &[Word]) -> bool {
    words.iter().any(|w| {
        w.text.ends_with("n't")
            || w.text.ends_with("n’t")
            || among(
                &w.text,
                "nicht kein keine keinen keinem keiner keines nie ohne außer ausser no not never \
                 dont avoid without except",
            )
    })
}

/// "vom 2. bis 6. Januar", "from monday to friday": the end of a range is not a deadline.
fn spans(words: &[Word]) -> bool {
    words
        .iter()
        .skip_while(|w| !among(&w.text, "von vom from between zwischen"))
        .any(|w| among(&w.text, "bis to till until und and - –"))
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
