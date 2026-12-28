//! The date reader: the sentences it must read, those it must leave alone, and what it never does.
use tear_pbt::prelude::*;
use zack_proto::Date;
use zack_proto::when::find;

fn date(y: i32, m: u32, d: u32) -> Date {
    Date::from_ymd_opt(y, m, d).unwrap()
}

/// A Monday.
fn today() -> Date {
    date(2026, 12, 28)
}

#[track_caller]
fn reads(today: Date, text: &str, day: Date, rest: &str) {
    let found = find(text, today).unwrap_or_else(|| panic!("no date in {text:?}"));
    assert_eq!((found.day, found.rest.as_str()), (day, rest), "{text:?}");
}

#[track_caller]
fn leaves(today: Date, text: &str) {
    assert_eq!(find(text, today), None, "{text:?}");
}

#[test]
fn german_sentences() {
    for (text, (m, d), rest) in [
        ("Rechnung morgen schicken", (12, 29), "Rechnung schicken"),
        ("Angebot nächsten Freitag", (1, 1), "Angebot"),
        ("bis Freitag fertig", (1, 1), "fertig"),
        ("in 2 Wochen nachfassen", (1, 11), "nachfassen"),
        ("am 3. Januar Termin", (1, 3), "Termin"),
        ("bis 15.1. abgeben", (1, 15), "abgeben"),
        ("bis 15.01.2027 abgeben", (1, 15), "abgeben"),
        ("übermorgen Demo", (12, 30), "Demo"),
        ("Übermorgen Demo", (12, 30), "Demo"),
        ("Ende der Woche", (1, 1), ""),
        ("Ende des Monats", (12, 31), ""),
        ("nächste Woche", (1, 4), ""),
        ("Freitag: Angebot schicken", (1, 1), "Angebot schicken"),
        ("Angebot bis Freitag schicken", (1, 1), "Angebot schicken"),
        ("Abgabe bis Ende nächster Woche", (1, 8), "Abgabe"),
        ("Abnahme am Ende der Woche", (1, 1), "Abnahme"),
        ("Demo in der nächsten Woche", (1, 4), "Demo"),
        ("Slides für Freitag", (1, 1), "Slides"),
        ("Angebot Morgen schicken", (12, 29), "Angebot schicken"),
        ("Bericht bis zum 9. Januar", (1, 9), "Bericht"),
        ("9.1. Angebot", (1, 9), "Angebot"),
        ("Angebot bis 15.1", (1, 15), "Angebot"),
        ("Treffen Freitag den 15.1.", (1, 15), "Treffen"),
        ("Abgabe bis einschließlich Freitag", (1, 1), "Abgabe"),
        ("Frist spätestens Mittwoch", (12, 30), "Frist"),
        ("Freitag, 1.1. Abnahme", (1, 1), "Abnahme"),
        ("in einer Woche anrufen", (1, 4), "anrufen"),
        ("Sonnabend Markt", (1, 2), "Markt"),
        (
            "Release 1.2 bis Freitag fertig",
            (1, 1),
            "Release 1.2 fertig",
        ),
        ("Treffen Freitag, den 15.1.", (1, 15), "Treffen"),
        ("Call Freitag. Week planen", (1, 1), "Call. Week planen"),
        (
            "Rechnung vom 3.1. morgen prüfen",
            (12, 29),
            "Rechnung vom 3.1. prüfen",
        ),
    ] {
        let year = if m == 12 { 2026 } else { 2027 };
        reads(today(), text, date(year, m, d), rest);
    }
}

#[test]
fn english_sentences() {
    for (text, (m, d), rest) in [
        ("send invoice tomorrow", (12, 29), "send invoice"),
        ("offer next friday", (1, 1), "offer"),
        ("follow up in 2 weeks", (1, 11), "follow up"),
        ("end of month", (12, 31), ""),
        ("Call the printer friday", (1, 1), "Call the printer"),
        ("Ship it friday.", (1, 1), "Ship it."),
        ("standup today", (12, 28), "standup"),
        ("Report by end of friday", (1, 1), "Report"),
        ("Report by the end of next week", (1, 8), "Report"),
        ("Review due on Thursday", (12, 31), "Review"),
        ("finish next sat", (1, 2), "finish"),
        ("Call in three days", (12, 31), "Call"),
        ("Call in a week", (1, 4), "Call"),
        ("day after tomorrow: retro", (12, 30), "retro"),
        ("Book the room 9 jan", (1, 9), "Book the room"),
        ("9th of January 2027 launch", (1, 9), "launch"),
        ("Launch January 9, 2027", (1, 9), "Launch"),
        ("Launch Jan. 9", (1, 9), "Launch"),
        ("2027-01-09 release", (1, 9), "release"),
        ("Kickoff Friday 15 Jan", (1, 15), "Kickoff"),
        ("Party on 3 may", (5, 3), "Party"),
        (
            "Call, friday, about the printer",
            (1, 1),
            "Call, about the printer",
        ),
    ] {
        let year = if m == 12 { 2026 } else { 2027 };
        reads(today(), text, date(year, m, d), rest);
    }
}

#[test]
fn the_last_date_of_a_line_counts() {
    reads(
        today(),
        "friday prep, ship monday",
        date(2027, 1, 4),
        "friday prep, ship",
    );
    reads(
        today(),
        "Freitag planen. Nächste Woche Bericht",
        date(2027, 1, 4),
        "Freitag planen. Bericht",
    );
}

#[test]
fn sentences_without_a_date() {
    for text in [
        // The sentence table: habits, weeks, the past, words that only look like days.
        "jeden Montag Bericht",
        "KW 3 planen",
        "mach das so wie gestern",
        "Mach das bitte so",
        "Fix the to do list",
        "to do list",
        "Die Mail an Mi und Sa",
        "Version 1.2 ausrollen",
        "Version 1.2",
        "Server di prod",
        "every monday report",
        "so we ship v1.2",
        "the sun sat on it",
        "we may wed",
        // The past.
        "last friday",
        "letzten Freitag",
        "Demo war Freitag",
        "Freitag war stressig",
        "seit Montag kaputt",
        "the minutes from friday",
        "Protokoll von Freitag",
        "Rechnung vom 3.1.",
        "27.12. nachbereiten",
        "2020-01-01 archive",
        "3.1.2020 Rechnung",
        // Not that day, but one near it.
        "not friday",
        "nicht bis Freitag",
        "vor dem Freitag",
        "before friday",
        "after friday",
        "the week after next week",
        "Freitag in einer Woche",
        "9.1. Freitag",
        "Friday 9 Jan",
        "friday week",
        "mid next week",
        "Anfang nächster Woche",
        "in the next week",
        "innerhalb der nächsten Woche",
        // Names and habits.
        "Black Friday Aktion",
        "Mr Friday anrufen",
        "Frau Sonntag anrufen",
        "Freitags Bericht",
        "friday's deploy",
        "Review (friday)",
        "every other friday",
        "jeden zweiten Freitag",
        // The morning, and times of day.
        "Guten Morgen",
        "Call am Morgen",
        "heute Morgen",
        "Demo morgen früh",
        "tomorrow morning",
        "Montag Abend Essen",
        // Still not done.
        "bis heute nicht erledigt",
        // More than one day, or a day already behind.
        "Freitag oder Montag",
        "today or tomorrow",
        "in a day or two",
        "Urlaub von Montag bis Freitag",
        "open monday to friday",
        "Montag - Freitag",
        "Messe 10.1. bis 15.1.",
        "Freitag, oder Montag",
        "nächste Woche Freitag",
        "wie am Montag besprochen",
        "as discussed on monday",
        // Numbers that count something else.
        "Rabatt bis 1.5 Mio",
        "Termin am 9.1 um zehn",
        "Ask Jan 3 questions",
        "Upgrade to 15.1.",
        "Siehe Abschnitt 3.4.",
        "Roll out version 1.2.",
        "bump 9.1",
        "9.1.27",
        "31.2. Test",
        "10.-12.1. Messe",
        "may 3 people join",
        "these 3 march steps",
        "",
        "   ",
        "...",
    ] {
        leaves(today(), text);
    }
}

#[test]
fn a_weekday_means_the_next_one() {
    let friday = date(2027, 1, 1);
    reads(friday, "Freitag", date(2027, 1, 8), "");
    reads(friday, "next friday", date(2027, 1, 8), "");
    reads(friday, "this friday", friday, "");
    reads(friday, "diesen Freitag", friday, "");
    reads(friday, "end of week", friday, "");
    reads(date(2027, 1, 2), "end of week", date(2027, 1, 8), "");
    reads(date(2027, 1, 3), "next week", date(2027, 1, 4), "");
}

#[test]
fn across_the_year() {
    let eve = date(2026, 12, 31);
    reads(eve, "tomorrow", date(2027, 1, 1), "");
    reads(eve, "1.1.", date(2027, 1, 1), "");
    reads(eve, "31.12.", eve, "");
    reads(eve, "end of month", eve, "");
    // A day that passed within three months was meant as the past.
    reads(date(2027, 6, 1), "1.3.", date(2028, 3, 1), "");
    leaves(date(2027, 6, 1), "15.5.");
}

#[test]
fn the_29th_of_february() {
    reads(date(2027, 6, 1), "29.2.", date(2028, 2, 29), "");
    reads(date(2028, 2, 1), "29 Feb", date(2028, 2, 29), "");
    leaves(today(), "29.2.");
    leaves(date(2028, 3, 5), "29.2.");
    leaves(today(), "2027-02-29");
}

/// Days are calendar days, so the night the clocks move is like any other.
#[test]
fn across_summer_time() {
    reads(date(2027, 3, 27), "tomorrow", date(2027, 3, 28), "");
    reads(date(2027, 3, 26), "in 3 days", date(2027, 3, 29), "");
    reads(date(2027, 10, 30), "in 2 days", date(2027, 11, 1), "");
}

#[test]
fn the_range_holds_the_words_and_the_space_before_them() {
    let text = "Call the printer by friday";
    let found = find(text, today()).unwrap();
    assert_eq!(&text[found.range], " by friday");
    let text = "morgen: Anruf";
    let found = find(text, today()).unwrap();
    assert_eq!(&text[found.range], "morgen: ");
}

#[test]
fn the_ends_of_the_calendar_do_not_panic() {
    for day in [Date::MIN, Date::MAX] {
        for text in [
            "today",
            "tomorrow",
            "next week",
            "end of week",
            "end of next week",
            "end of month",
            "friday",
            "in 999 weeks",
            "1.1.",
            "29.2.",
        ] {
            if let Some(found) = find(text, day) {
                assert!(found.day >= day);
            }
        }
    }
}

const PIECES: [&str; 48] = [
    "call",
    "Call",
    "today",
    "morgen",
    "Übermorgen",
    "friday",
    "Freitag",
    "next",
    "nächsten",
    "week",
    "Woche",
    "end",
    "of",
    "the",
    "Ende",
    "der",
    "month",
    "bis",
    "am",
    "on",
    "by",
    "in",
    "3",
    "3.",
    "weeks",
    "Tagen",
    "9.1.",
    "15.01.2027",
    "2027-01-09",
    "9",
    "9th",
    "Januar",
    "may",
    "jan",
    "2027",
    "sat",
    "from",
    "not",
    "früh",
    "1.2",
    "İ",
    "é",
    "日",
    "🙂",
    "-",
    "–",
    "(",
    "\"",
];
const JOINTS: [&str; 10] = [" ", " ", " ", "", ", ", ". ", ": ", "\n", "\u{a0}", "!? "];

/// Whatever it finds, the rest plus the found part is the input, and the day has not passed.
#[tear_pbt::test]
fn what_it_finds_is_in_the_line_and_not_in_the_past() {
    property(
        gens::tuple((
            gens::vec(
                gens::tuple((
                    gens::usize_range(0..=PIECES.len() - 1),
                    gens::usize_range(0..=JOINTS.len() - 1),
                )),
                0..=12,
            ),
            gens::u32_range(0..=40_000),
        )),
        |_, (words, offset)| {
            let text: String = words
                .iter()
                .flat_map(|(w, j)| [PIECES[*w], JOINTS[*j]])
                .collect();
            let today = date(1970, 1, 1) + chrono::Days::new(offset.into());
            let Some(found) = find(&text, today) else {
                return;
            };
            assert!(found.day >= today, "{text:?} on {today}: {}", found.day);
            let range = found.range.clone();
            assert!(!range.is_empty(), "{text:?}");
            assert_eq!(
                found.rest,
                [&text[..range.start], &text[range.end..]].concat()
            );
            let mut back = found.rest.clone();
            back.insert_str(range.start, &text[range]);
            assert_eq!(back, text);
        },
    )
    .runs(20_000)
    .check();
}

#[tear_pbt::test]
fn no_text_makes_it_panic() {
    property(gens::string(), |_, text| {
        if let Some(found) = find(&text, today()) {
            assert!(found.day >= today());
            assert_eq!(found.rest.len() + found.range.len(), text.len());
        }
    })
    .runs(5_000)
    .check();
}
