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
        ("am 9.1. Angebot", (1, 9), "Angebot"),
        ("Termin am 9.1 um zehn", (1, 9), "Termin um zehn"),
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
        ("Call bis Freitag. Week planen", (1, 1), "Call. Week planen"),
        ("vor dem Freitag", (1, 1), ""),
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
        ("Send it before friday", (1, 1), "Send it"),
        (
            "Call, on friday, about the printer",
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
        "not before friday",
        "two days before friday",
        "zwei Tage vor Freitag",
        "vor nächster Woche",
        "before tomorrow",
        "Call Freitag. Week planen",
        "Call, friday, about the printer",
        "9.1. Angebot",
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

/// A street, a version, a surname, a question, a span: words that only look like a day to come.
#[test]
fn a_wrong_day_is_worse_than_no_day() {
    for text in [
        "Paket an Straße des 17. Juni 42 senden",
        "Weg zum Platz des 18. März",
        "Cap the price at 4.5.",
        "Ship build 1.2.",
        "Call Dr Friday about the quote",
        "Find out if Monday works",
        "check if friday",
        "Rotate backup every Friday",
        "Urlaub vom 2. bis 6. Januar eintragen",
        "Urlaub vom 2. bis 6. Januar",
        "zwischen 2. und 6. Januar",
        "am 3. Januar 2500 Euro zahlen",
        "Treffen am Freitag 14 Uhr",
        "Deliver by 20 May Street",
        "last week on Friday",
        "letzte Woche Freitag",
        "Freitag vor 2 Wochen",
        "heute vor einem Jahr",
        "Montag nach Ostern",
        "Text Mom about Sunday",
        "Frag Frau Dr. Freitag",
        "never on friday",
        "Passt Freitag?",
    ] {
        leaves(today(), text);
    }
}

#[test]
fn it_understands_the_whole_phrase() {
    for (text, day, rest) in [
        (
            "Wiedervorlage übernächsten Mittwoch",
            date(2027, 1, 6),
            "Wiedervorlage",
        ),
        (
            "Schedule migration for Tuesday of next week",
            date(2027, 1, 5),
            "Schedule migration",
        ),
        (
            "Besprechung am Freitag nächster Woche",
            date(2027, 1, 8),
            "Besprechung",
        ),
        ("Check in on Friday next week", date(2027, 1, 8), "Check in"),
        ("Ship the day after tomorrow", date(2026, 12, 30), "Ship"),
        (
            "Rechnung bis 1.2. 2028 zahlen",
            date(2028, 2, 1),
            "Rechnung zahlen",
        ),
        ("Paket am 5.1.27 abholen", date(2027, 1, 5), "Paket abholen"),
        ("Stand am 10.01 melden", date(2027, 1, 10), "Stand melden"),
    ] {
        reads(today(), text, day, rest);
    }
}

/// The words of the day leave with their preposition and comma, and nothing else does.
#[test]
fn nothing_else_changes() {
    let friday = date(2027, 1, 1);
    for (text, day, rest) in [
        (
            "Morgen: -12,50 € übernehmen",
            date(2026, 12, 29),
            "-12,50 € übernehmen",
        ),
        ("Freitag - Angebot", friday, "Angebot"),
        ("Call the printer, friday.", friday, "Call the printer."),
        ("Titel\nbis Freitag liefern", friday, "Titel\nliefern"),
        ("Plan  \"A\"  bis Freitag", friday, "Plan  \"A\""),
    ] {
        reads(today(), text, day, rest);
    }
}

/// The 80 sentences of the review. Month and day; December is 2026, the rest 2027.
const REVIEW: [(&str, Option<(u32, u32)>); 80] = [
    ("Preis auf 1.2 Euro korrigieren", None),
    ("Bitte die Rechnung drucken", None),
    ("Vertrag mit März AG prüfen", None),
    ("Rufe Jan 3 Mal an", None),
    ("Notizen von Frau Freitag lesen", None),
    ("Teste die Version 1.2.", None),
    ("Release 1.2 ausrollen", None),
    ("So geht das nicht", None),
    ("mi und do im Kalender abkürzen", None),
    ("Musterstraße 12 ins Navi eingeben", None),
    ("Weg zum Platz des 18. März prüfen", None),
    ("Warten bis 10.30 Uhr", None),
    ("Beginn um 9.30 Uhr bestätigen", None),
    ("Kosten begrenzen auf 4.5 Mio", None),
    ("Die Zeit auf 8.05. korrigieren", None),
    ("Angebot von gestern prüfen", None),
    ("Paket an Straße des 17. Juni 42 senden", None),
    ("Jeden Dienstag Kunden anrufen", None),
    ("Daten vom letzten Mittwoch prüfen", None),
    ("Prüfen ob Freitag oder Montag passt", None),
    ("Morgen: Vertrag unterschreiben", Some((12, 29))),
    ("Lieferanten übermorgen erinnern", Some((12, 30))),
    ("Rechnungen in 3 Tagen versenden", Some((12, 31))),
    ("Auswertung bis Ende des Monats", Some((12, 31))),
    ("Karte am Freitag versenden", Some((1, 1))),
    ("Neue Runde nächste Woche", Some((1, 4))),
    ("Plan bis Ende nächster Woche", Some((1, 8))),
    ("Gehalt am 15.1. überweisen", Some((1, 15))),
    ("Ausflug bis zum 17. Januar vorbereiten", Some((1, 17))),
    ("Zahlen bis 1.2 abgeben", Some((2, 1))),
    ("Protokoll am 02.02.2027 schicken", Some((2, 2))),
    ("Abnahme in zwei Wochen", Some((1, 11))),
    ("Bericht heute fertig machen", Some((12, 28))),
    ("Samstag Blumen holen", Some((1, 2))),
    ("Foto am Sonntag machen", Some((1, 3))),
    ("Bitte zum Jahreswechsel am 1. Januar posten", Some((1, 1))),
    ("Paket am 5.1.27 abholen", Some((1, 5))),
    ("Neuen Stand am 10.01 melden", Some((1, 10))),
    ("Wiedervorlage übernächsten Mittwoch", Some((1, 6))),
    ("Besprechung am Freitag nächster Woche", Some((1, 8))),
    ("Tell May about the release", None),
    ("Mon ami needs a reply", None),
    ("Mail May 3 copies", None),
    ("Offer to help Jan 2 hours a week", None),
    ("Reproduce in version 1.2.", None),
    ("Upgrade Node to 1.2", None),
    ("Ship build 1.2.", None),
    ("Review order 1.2", None),
    ("Book a table at 8.30.", None),
    ("Send $1.20 to May", None),
    ("Cap the price at 4.5.", None),
    ("Deliver to 20 May Street", None),
    ("Call Dr Friday about the quote", None),
    ("Buy a copy of Friday Night Lights", None),
    ("Compare Black Friday deals", None),
    ("Check 12:30 train", None),
    ("Get last Thursday's notes", None),
    ("Rotate backup every Friday", None),
    ("Find out if Monday works", None),
    ("Flag invoices from last Tuesday", None),
    ("Today, fix the printer", Some((12, 28))),
    ("Get milk tomorrow", Some((12, 29))),
    ("Ship the day after tomorrow", Some((12, 30))),
    ("Pay rent by the end of the month", Some((12, 31))),
    ("Final review on Friday", Some((1, 1))),
    ("Return rental Saturday", Some((1, 2))),
    ("Meet Jo next Sunday", Some((1, 3))),
    ("Add tests next week", Some((1, 4))),
    ("Follow up by end of next week", Some((1, 8))),
    ("Remind team on January 12", Some((1, 12))),
    ("Tax report due 2027-02-28", Some((2, 28))),
    ("Call by March 1", Some((3, 1))),
    ("Sign lease on May 4th", Some((5, 4))),
    ("Order cake by 14th of February", Some((2, 14))),
    ("Check logs in 10 days", Some((1, 7))),
    ("Update dashboard in two weeks", Some((1, 11))),
    ("Submit by Tue", Some((12, 29))),
    // A miss on purpose: September in Europe, January in America.
    ("Report due 01/09/2027", None),
    ("Check in on Friday next week", Some((1, 8))),
    ("Schedule migration for Tuesday of next week", Some((1, 5))),
];

#[test]
fn the_sentences_of_the_review() {
    let wrong: Vec<String> = REVIEW
        .iter()
        .filter_map(|&(text, want)| {
            let want = want.map(|(m, d)| date(if m == 12 { 2026 } else { 2027 }, m, d));
            let got = find(text, today()).map(|f| f.day);
            (got != want).then(|| format!("{text:?}: {got:?}, not {want:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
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
    reads(eve, "am 1.1.", date(2027, 1, 1), "");
    reads(eve, "am 31.12.", eve, "");
    reads(eve, "end of month", eve, "");
    // A day that passed within three months was meant as the past.
    reads(date(2027, 6, 1), "am 1.3.", date(2028, 3, 1), "");
    leaves(date(2027, 6, 1), "am 15.5.");
}

#[test]
fn the_29th_of_february() {
    reads(date(2027, 6, 1), "am 29.2.", date(2028, 2, 29), "");
    reads(date(2028, 2, 1), "29 Feb", date(2028, 2, 29), "");
    leaves(today(), "am 29.2.");
    leaves(date(2028, 3, 5), "am 29.2.");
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

const PIECES: [&str; 52] = [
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
    "vor",
    "übernächsten",
    "2028",
    "12,50",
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
