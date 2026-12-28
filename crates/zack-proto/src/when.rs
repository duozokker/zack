//! Reads a day out of a sentence, German and English. The grammar is closed: whatever it does not
//! know stays text. A missing date is typed in a second, a wrong one is found too late.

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

/// The last day a line names, never one before `today`.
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
        // Two dates side by side are one only if they agree, as in "Friday, 8 Jan".
        let beside = |p: &Match| {
            // The dot that ends "9.1." belongs to the date, not to a sentence.
            let punct = words[p.last].punct.as_str();
            let joined = matches!(punct, "" | ",") || punct == "." && p.end > words[p.last].end;
            p.last + 1 >= m.first && joined && !doubtful(&words, p)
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
        }
        found.push(m);
    }
    let m = found
        .into_iter()
        .rev()
        .find(|m| m.day.is_some_and(|d| d >= today) && !doubtful(&words, m))?;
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

/// Longer phrases stand before the shorter ones they contain.
const PHRASES: [(&str, Rule); 29] = [
    ("day after tomorrow", Rule::In(2)),
    ("end of the next week", Rule::EndOfNextWeek),
    ("end of next week", Rule::EndOfNextWeek),
    ("ende der nächsten woche", Rule::EndOfNextWeek),
    ("ende der naechsten woche", Rule::EndOfNextWeek),
    ("ende nächster woche", Rule::EndOfNextWeek),
    ("ende naechster woche", Rule::EndOfNextWeek),
    ("ende kommender woche", Rule::EndOfNextWeek),
    ("end of the week", Rule::EndOfWeek),
    ("end of week", Rule::EndOfWeek),
    ("ende der woche", Rule::EndOfWeek),
    ("end of the month", Rule::EndOfMonth),
    ("end of month", Rule::EndOfMonth),
    ("ende des monats", Rule::EndOfMonth),
    ("monatsende", Rule::EndOfMonth),
    ("next week", Rule::NextWeek),
    ("nächste woche", Rule::NextWeek),
    ("naechste woche", Rule::NextWeek),
    ("nächsten woche", Rule::NextWeek),
    ("nächster woche", Rule::NextWeek),
    ("naechster woche", Rule::NextWeek),
    ("kommende woche", Rule::NextWeek),
    ("kommender woche", Rule::NextWeek),
    ("today", Rule::In(0)),
    ("heute", Rule::In(0)),
    ("tomorrow", Rule::In(1)),
    ("morgen", Rule::In(1)),
    ("übermorgen", Rule::In(2)),
    ("uebermorgen", Rule::In(2)),
];

/// Words that make "friday" one of them: "next friday", "nächsten Freitag".
const NEXT: [&str; 10] = [
    "next",
    "nächsten",
    "naechsten",
    "nächster",
    "naechster",
    "nächste",
    "kommenden",
    "kommender",
    "this",
    "diesen",
];

fn weekday(word: &str) -> Option<Weekday> {
    use Weekday::*;
    Some(match word {
        "monday" | "montag" => Mon,
        "tuesday" | "dienstag" => Tue,
        "wednesday" | "mittwoch" => Wed,
        "thursday" | "donnerstag" => Thu,
        "friday" | "freitag" => Fri,
        "saturday" | "samstag" | "sonnabend" => Sat,
        "sunday" | "sonntag" => Sun,
        _ => return None,
    })
}

/// "sat" and "sun" are words, so a short weekday needs a word before it that asks for a day.
fn short_weekday(word: &str) -> Option<Weekday> {
    use Weekday::*;
    Some(match word {
        "mon" => Mon,
        "tue" => Tue,
        "wed" => Wed,
        "thu" => Thu,
        "fri" => Fri,
        "sat" => Sat,
        "sun" => Sun,
        _ => return None,
    })
}

fn month(word: &str) -> Option<u32> {
    Some(match word {
        "jan" | "january" | "januar" | "jänner" => 1,
        "feb" | "february" | "februar" => 2,
        "mar" | "march" | "märz" | "maerz" | "mär" | "mrz" => 3,
        "apr" | "april" => 4,
        "may" | "mai" => 5,
        "jun" | "june" | "juni" => 6,
        "jul" | "july" | "juli" => 7,
        "aug" | "august" => 8,
        "sep" | "sept" | "september" => 9,
        "oct" | "october" | "okt" | "oktober" => 10,
        "nov" | "november" => 11,
        "dec" | "december" | "dez" | "dezember" => 12,
        _ => return None,
    })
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
    let found = |k: usize, day| {
        Some(Match {
            at: i,
            first: i,
            last: i + k,
            end: words[i + k].end,
            day,
            weekday: None,
            exact: false,
        })
    };
    let exact = |k, day| found(k, day).map(|m| Match { exact: true, ..m });
    let w = &words[i];
    let weekdays = today.weekday().num_days_from_monday() as u64;

    for (phrase, rule) in PHRASES {
        let mut parts = phrase.split(' ').enumerate();
        if !parts.all(|(k, p)| word(k) == Some(p)) {
            continue;
        }
        let next_monday = 7 - weekdays;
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
        return found(phrase.split(' ').count() - 1, day);
    }

    // "friday", "next fri", "diesen Freitag"
    let next = NEXT.contains(&w.text.as_str());
    let k = usize::from(next);
    let asked = next
        || i.checked_sub(1).is_some_and(|p| {
            ["by", "due", "until", "till", "bis"].contains(&words[p].text.as_str())
        });
    if let Some(on) =
        word(k).and_then(|t| weekday(t).or_else(|| asked.then(|| short_weekday(t)).flatten()))
    {
        let gap = (on.num_days_from_monday() as u64 + 7 - weekdays) % 7;
        // A weekday means the next one. Only "this" may mean today.
        let this = matches!(w.text.as_str(), "this" | "diesen");
        let gap = if gap == 0 && !this { 7 } else { gap };
        return found(k, after(today, gap)).map(|m| Match {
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
        return found(2, after(today, n * unit));
    }

    // "2027-01-09"
    let iso: Vec<&str> = w.text.split('-').collect();
    if let [y, m, d] = iso[..]
        && let (Some(y), Some(m), Some(d)) = (year(y), number(m, 2), number(d, 2))
    {
        return exact(0, Date::from_ymd_opt(y, m, d));
    }

    // "9.1.", "15.01.2027", and "bis 9.1" without the last dot
    let dotted: Vec<&str> = w.text.split('.').collect();
    if let [d, m, rest @ ..] = &dotted[..]
        && let (Some(d), Some(m)) = (number(d, 2), number(m, 2))
    {
        let dot = w.punct.starts_with('.');
        let asked = i
            .checked_sub(1)
            .is_some_and(|p| ["am", "bis", "zum"].contains(&words[p].text.as_str()));
        return match rest {
            [] if dot || asked => exact(0, yearless(today, m, d)).map(|x| Match {
                end: w.end + usize::from(dot),
                ..x
            }),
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
        match tail.and_then(|t| year(&t.text)) {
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

/// Where the phrase starts once the words that belong to the date are counted in: "bis", "due on".
fn lead(words: &[Word], mut first: usize, last: usize) -> usize {
    let at_end = last + 1 == words.len();
    loop {
        let back = |n: usize| {
            let w = words.get(first.checked_sub(n)?)?;
            w.punct.is_empty().then_some(w.text.as_str())
        };
        let leads = |w: &str| {
            matches!(
                w,
                "on" | "by"
                    | "until"
                    | "till"
                    | "due"
                    | "bis"
                    | "am"
                    | "zum"
                    | "fällig"
                    | "faellig"
                    | "spätestens"
                    | "spaetestens"
            ) || at_end && matches!(w, "for" | "für" | "fuer")
        };
        first -= match (back(1), back(2)) {
            (Some(w), _) if leads(w) => 1,
            (Some("the" | "dem" | "den"), Some(w)) if leads(w) => 2,
            (Some("der"), Some("in")) => 2,
            (Some("of"), Some("end")) => 2,
            _ => return first,
        };
    }
}

/// Words around a date that turn it into something else: the past, a habit, a name, a version.
fn doubtful(words: &[Word], m: &Match) -> bool {
    let spoken = |k: usize| words.get(k).map_or("", |w| w.text.as_str());
    let back = |from: usize, n: usize| from.checked_sub(n).map_or("", spoken);
    // "vor dem Freitag" is as doubtful as "vor Freitag".
    let article = matches!(back(m.first, 1), "the" | "dem" | "den" | "der");
    let prior = back(m.first, 1 + usize::from(article));
    let numbers = spoken(m.first).starts_with(|c: char| c.is_ascii_digit());
    let (near, next, then) = (back(m.at, 1), spoken(m.last + 1), spoken(m.last + 2));
    let english = matches!(
        prior,
        "since"
            | "last"
            | "past"
            | "previous"
            | "every"
            | "each"
            | "other"
            | "after"
            | "before"
            | "not"
            | "no"
            | "black"
            | "good"
            | "from"
            | "of"
            | "mid"
            | "middle"
            | "late"
            | "was"
            | "were"
            | "within"
            | "yesterday"
            | "mr"
            | "mrs"
            | "ms"
    );
    let german = matches!(
        prior,
        "seit"
            | "letzte"
            | "letzten"
            | "letzter"
            | "letztes"
            | "letztem"
            | "vergangene"
            | "vergangenen"
            | "vergangener"
            | "vorige"
            | "vorigen"
            | "voriger"
            | "jeden"
            | "jede"
            | "jedes"
            | "jedem"
            | "jeder"
            | "zweiten"
            | "alle"
            | "immer"
            | "nach"
            | "vor"
            | "ab"
            | "von"
            | "vom"
            | "nicht"
            | "kein"
            | "keine"
            | "keinen"
            | "innerhalb"
            | "herr"
            | "herrn"
            | "frau"
            | "familie"
            | "mitte"
            | "anfang"
            | "war"
            | "waren"
            | "gestern"
            | "vorgestern"
    );
    // "1.2." after these counts something.
    let numbering = numbers
        && matches!(
            prior,
            "version"
                | "v"
                | "release"
                | "kapitel"
                | "chapter"
                | "section"
                | "abschnitt"
                | "punkt"
                | "item"
                | "nr"
                | "step"
                | "schritt"
                | "§"
                | "seite"
                | "page"
                | "ip"
                | "port"
                | "to"
                | "auf"
        );
    // A time of day is not read, so the whole phrase stays text.
    let goes_on = matches!(
        next,
        "früh"
            | "morgen"
            | "mittag"
            | "vormittag"
            | "nachmittag"
            | "abend"
            | "nacht"
            | "morning"
            | "noon"
            | "afternoon"
            | "evening"
            | "night"
            | "week"
            | "ago"
            | "war"
            | "waren"
            | "was"
            | "were"
    ) || next == "after" && then == "next";
    // "am Morgen" is the morning.
    let morning = spoken(m.last) == "morgen"
        && matches!(
            near,
            "am" | "guten"
                | "schönen"
                | "der"
                | "den"
                | "dem"
                | "ein"
                | "einen"
                | "einem"
                | "diesen"
                | "heute"
        );
    // "bis heute nicht" means "still not".
    let so_far = matches!(near, "bis" | "until" | "till")
        && matches!(spoken(m.last), "heute" | "today")
        && matches!(
            next,
            "nicht" | "kein" | "keine" | "noch" | "nie" | "not" | "no"
        );
    // "may 3 people join": a month that is also a verb needs a lead, a year or the end of the line.
    let verb = (m.at..=m.last).any(|k| matches!(spoken(k), "may" | "march"))
        && year(spoken(m.last)).is_none()
        && m.first == m.at
        && m.last + 1 != words.len();
    english
        || german
        || article && prior == "in"
        || numbering
        || goes_on
        || morning
        || so_far
        || verb
}

/// The bytes to take out, so that what is left still reads well.
fn cut(text: &str, start: usize, mut end: usize) -> Range<usize> {
    let before = text[..start].trim_end();
    let tail = &text[end..];
    let mark = |c: char| matches!(c, '.' | ',' | ':' | ';' | '!' | '?' | '-' | '–' | '—');
    if before.is_empty() {
        // The line starts with the date, so what joins it to the rest goes too.
        end = text.len()
            - tail
                .trim_start_matches(|c| mark(c) || c.is_whitespace())
                .len();
        return 0..end;
    }
    if before.ends_with([',', ':']) && tail.starts_with(',') {
        end += 1;
    }
    before.len()..end
}
