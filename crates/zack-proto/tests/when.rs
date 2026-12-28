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

/// Neither taken nor offered.
#[track_caller]
fn leaves(today: Date, text: &str) {
    assert_eq!(find(text, today), None, "{text:?}");
}

/// The day is offered or nothing is found, so the words stay until a key takes it.
#[track_caller]
fn keeps(today: Date, text: &str) {
    let found = find(text, today);
    assert!(
        !found.as_ref().is_some_and(|f| f.taken),
        "{text:?}: {found:?}"
    );
}

/// Year, month and day, or nothing.
type Day = Option<(i32, u32, u32)>;

/// Written before the rule was built: thirty deadlines and thirty lines without one. A deadline
/// may be taken or offered, a line without one is never taken.
const OWN: [(&str, Day); 60] = [
    (
        "Angebot an Huber bis Freitag rausschicken",
        Some((2027, 1, 1)),
    ),
    ("Steuerunterlagen am 8. Januar abgeben", Some((2027, 1, 8))),
    ("Zahnarzt anrufen morgen", Some((2026, 12, 29))),
    ("Heute: Blumen gießen", Some((2026, 12, 28))),
    ("Vertrag bis zum 15.1. unterschreiben", Some((2027, 1, 15))),
    (
        "Nebenkostenabrechnung in 10 Tagen prüfen",
        Some((2027, 1, 7)),
    ),
    ("Reifen wechseln bis Ende des Monats", Some((2026, 12, 31))),
    ("Den Raum buchen nächste Woche", Some((2027, 1, 4))),
    ("Folien fertigstellen bis übermorgen", Some((2026, 12, 30))),
    ("Müll rausbringen am Montag", Some((2027, 1, 4))),
    ("Bericht bis 2027-01-12 liefern", Some((2027, 1, 12))),
    ("Geschenke einpacken bis Donnerstag", Some((2026, 12, 31))),
    ("Inventur am Samstag, 2. Januar", Some((2027, 1, 2))),
    (
        "Rücksendung spätestens am 6.1. abschicken",
        Some((2027, 1, 6)),
    ),
    ("Angebot nachfassen in zwei Wochen", Some((2027, 1, 11))),
    ("Send the minutes by Thursday", Some((2026, 12, 31))),
    ("Renew the domain on January 20", Some((2027, 1, 20))),
    ("Water the plants tomorrow.", Some((2026, 12, 29))),
    ("Tomorrow: call the landlord", Some((2026, 12, 29))),
    ("Pay the invoice until 14 January", Some((2027, 1, 14))),
    ("Book flights next week", Some((2027, 1, 4))),
    ("Clean the desk today!", Some((2026, 12, 28))),
    ("Draft the proposal in 3 days", Some((2026, 12, 31))),
    ("Order supplies by end of week", Some((2027, 1, 1))),
    ("Submit the form due 2027-01-29", Some((2027, 1, 29))),
    ("Review the budget next friday", Some((2027, 1, 1))),
    ("Ship the parcel on Wednesday", Some((2026, 12, 30))),
    ("Check the backups friday", Some((2027, 1, 1))),
    ("File taxes by the end of the month", Some((2026, 12, 31))),
    ("Call the bank on 5th of January", Some((2027, 1, 5))),
    ("Freitag hat das Büro geschlossen", None),
    ("Den Freitag Newsletter überarbeiten", None),
    ("Rückfrage zum Angebot von Montag", None),
    ("Schaffst du das bis Freitag?", None),
    ("Die Rechnung vom 5.1. ist doppelt", None),
    ("Urlaub zwischen 4. und 8. Januar", None),
    ("Am Freitag nicht anrufen", None),
    ("Herr Sonntag braucht ein neues Passwort", None),
    ("Notizen zum Treffen mit Frau Montag", None),
    ("Grenze auf 2.5 setzen", None),
    ("Update auf Version 10.1", None),
    ("Die Mail von heute morgen beantworten", None),
    ("Kein Meeting am Dienstag", None),
    ("Daten der letzten Woche sichern", None),
    ("Präsentation für den Freitag", None),
    ("Monday standup notes are messy", None),
    ("Ask Sam about tomorrow", None),
    ("Is the office open on Friday?", None),
    ("Move the Friday deploy checklist into the wiki", None),
    ("Upgrade the parser to 2.5", None),
    ("Never deploy on Friday", None),
    ("Summarize what happened last Thursday", None),
    ("Prepare slides for next Monday", None),
    ("Open from Monday to Thursday", None),
    ("Reply to Mr. Tuesday", None),
    ("Investigate the outage since Sunday", None),
    ("Timeout raised by 1.5 seconds", None),
    ("Standup every Monday", None),
    ("Compare prices with yesterday", None),
    ("Don't email the client today", None),
];

/// The sentences of the first review. A deadline that no longer counts is named in `MISSED`.
const FIRST: [(&str, Day); 80] = [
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
    ("Morgen: Vertrag unterschreiben", Some((2026, 12, 29))),
    ("Lieferanten übermorgen erinnern", Some((2026, 12, 30))),
    ("Rechnungen in 3 Tagen versenden", Some((2026, 12, 31))),
    ("Auswertung bis Ende des Monats", Some((2026, 12, 31))),
    ("Karte am Freitag versenden", Some((2027, 1, 1))),
    ("Neue Runde nächste Woche", Some((2027, 1, 4))),
    ("Plan bis Ende nächster Woche", Some((2027, 1, 8))),
    ("Gehalt am 15.1. überweisen", Some((2027, 1, 15))),
    (
        "Ausflug bis zum 17. Januar vorbereiten",
        Some((2027, 1, 17)),
    ),
    ("Zahlen bis 1.2 abgeben", Some((2027, 2, 1))),
    ("Protokoll am 02.02.2027 schicken", Some((2027, 2, 2))),
    ("Abnahme in zwei Wochen", Some((2027, 1, 11))),
    ("Bericht heute fertig machen", Some((2026, 12, 28))),
    ("Samstag Blumen holen", Some((2027, 1, 2))),
    ("Foto am Sonntag machen", Some((2027, 1, 3))),
    (
        "Bitte zum Jahreswechsel am 1. Januar posten",
        Some((2027, 1, 1)),
    ),
    ("Paket am 5.1.27 abholen", Some((2027, 1, 5))),
    ("Neuen Stand am 10.01 melden", Some((2027, 1, 10))),
    ("Wiedervorlage übernächsten Mittwoch", Some((2027, 1, 6))),
    ("Besprechung am Freitag nächster Woche", Some((2027, 1, 8))),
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
    ("Today, fix the printer", Some((2026, 12, 28))),
    ("Get milk tomorrow", Some((2026, 12, 29))),
    ("Ship the day after tomorrow", Some((2026, 12, 30))),
    ("Pay rent by the end of the month", Some((2026, 12, 31))),
    ("Final review on Friday", Some((2027, 1, 1))),
    ("Return rental Saturday", Some((2027, 1, 2))),
    ("Meet Jo next Sunday", Some((2027, 1, 3))),
    ("Add tests next week", Some((2027, 1, 4))),
    ("Follow up by end of next week", Some((2027, 1, 8))),
    ("Remind team on January 12", Some((2027, 1, 12))),
    ("Tax report due 2027-02-28", Some((2027, 2, 28))),
    ("Call by March 1", Some((2027, 3, 1))),
    ("Sign lease on May 4th", Some((2027, 5, 4))),
    ("Order cake by 14th of February", Some((2027, 2, 14))),
    ("Check logs in 10 days", Some((2027, 1, 7))),
    ("Update dashboard in two weeks", Some((2027, 1, 11))),
    ("Submit by Tue", Some((2026, 12, 29))),
    ("Report due 01/09/2027", None),
    ("Check in on Friday next week", Some((2027, 1, 8))),
    ("Schedule migration for Tuesday of next week", None),
];

/// The sentences of the second review and its extra probe.
const SECOND: [(&str, Day); 61] = [
    ("Abgabe bis Freitag, 8. Januar", Some((2027, 1, 8))),
    ("Bitte bis Freitag, 1.1. abschicken", Some((2027, 1, 1))),
    ("Zahlungsziel am übernächsten Mittwoch", Some((2027, 1, 6))),
    ("Probe am Donnerstag nächster Woche", Some((2027, 1, 7))),
    ("Bitte bis 29.2. 2028 senden", Some((2028, 2, 29))),
    ("Übermorgen: -3 °C bestätigen", Some((2026, 12, 30))),
    ("Hold shipment till Friday", Some((2027, 1, 1))),
    ("Delay shipment until Friday, 8 January", Some((2027, 1, 8))),
    ("Post by Friday, 8.1.", Some((2027, 1, 8))),
    ("Deliver on Thursday of next week", Some((2027, 1, 7))),
    ("Send samples the day after tomorrow", Some((2026, 12, 30))),
    ("Review next Monday", Some((2027, 1, 4))),
    ("Geht es auch am Freitag?", None),
    ("Schaffen wir das bis morgen?", None),
    ("Passt es Ihnen am 8. Januar?", None),
    ("Morgen schon Zeit für ein Gespräch?", None),
    ("Frage nach dem Termin am Dienstag?", None),
    ("Präsentation über Freitag", None),
    ("Notizen über den nächsten Montag", None),
    ("Bericht über das nächste Wochenende", None),
    ("Mail an Herrn Dr. Montag", None),
    ("Rückruf bei Frau Dr. Sonntag", None),
    ("Kontakt für Firma Freitag", None),
    ("Montag GmbH ein Angebot schicken", None),
    ("Vertrag von März AG verlängern", None),
    ("Produktversion 3.2.2028", None),
    ("Teste Version 2.4.2028", None),
    ("Installiere Build 7.3.2027", None),
    ("Messbereich bis 2.5 kg erweitern", None),
    ("Abstand bis 3.5 cm erlauben", None),
    ("Preise bis 4.5 Euro vergleichen", None),
    ("Werte von 1.2 bis 3.4 exportieren", None),
    ("Schichten vom 4. bis 9. Februar prüfen", None),
    ("Öffnungszeiten von heute bis morgen", None),
    ("Update nicht mehr am Donnerstag", None),
    ("Ausfälle zwischen Mittwoch und Freitag zählen", None),
    ("Can we meet on Friday?", None),
    ("Will it be ready by Monday?", None),
    ("Is tomorrow still open?", None),
    ("Any availability till Thursday?", None),
    ("Shall we move it to next week?", None),
    ("Ask about next Friday", None),
    ("Write about the day after tomorrow", None),
    ("Discuss version 2.3.2028", None),
    ("Install version 2027-01-10", None),
    ("Bill Dr. Friday", None),
    ("Call Mrs Monday", None),
    ("Friday Labs needs feedback", None),
    ("Contact the team at Monday", None),
    ("Collect prices from 1.5 till 2.5", None),
    ("Limit downloads to 4.5 GB", None),
    ("Increase latency by 2.5 ms", None),
    ("Adjust voltage by 3.3 V", None),
    ("Keep the total below 1.9", None),
    ("Cover shifts from Friday till Sunday", None),
    ("Archive mail from today till tomorrow", None),
    ("Avoid deployments on Friday", None),
    ("Read notes about Friday, 8 January", None),
    ("Check version Friday, 1 Jan", None),
    ("Discuss issue on Friday, 2 January", None),
    ("Übernächsten Freitag, 1. Januar abgeben", None),
];

/// The sixty sentences of the third review.
const THIRD: [(&str, Day); 60] = [
    ("Maximalpreis bis 3.8 reduzieren", None),
    ("Budget auf 2.5 reduzieren", None),
    ("Rabatt bis 7.5 Prozent anbieten", None),
    ("Erhöhe den Betrag um 5.3", None),
    ("Kosten bis 3.5 deckeln", None),
    ("Wir liefern Pakete bis 2.5 kg", None),
    ("Toleranz bis 1.2 mm prüfen", None),
    ("Freigabe ab Version 3.4", None),
    ("Rückkehr zu Build 1.2.2028", None),
    ("Update auf Version 5.6.27", None),
    ("Kompatibel bis Version 3.4", None),
    ("Fehler in Release 1.2.2027", None),
    ("Wir lieferten am Freitag", None),
    ("Rechnung wurde am Montag bezahlt", None),
    ("Rechnung am Freitag verschickt", None),
    ("Kunde kam am 2. Januar", None),
    ("Das Team traf sich am Dienstag", None),
    ("Ich war bis Donnerstag krank", None),
    ("Die Lieferung kam heute", None),
    ("Der Test lief am Montag", None),
    ("Ich sprach mit Frau Freitag", None),
    ("Text über den 4. Mai", None),
    ("Die Messe läuft vom 2. bis zum 8. März", None),
    ("Kein Rollout vor Freitag", None),
    ("Bitte Angebot bis Freitag mailen", Some((2027, 1, 1))),
    ("Paket am 5. Januar abholen", Some((2027, 1, 5))),
    ("Morgen: Budget auf 2.5 senken", Some((2026, 12, 29))),
    ("Rechnung bis zum 3. Januar", Some((2027, 1, 3))),
    ("Testbericht in 4 Tagen", Some((2027, 1, 1))),
    ("Reise bis Freitag, 8. Januar buchen", Some((2027, 1, 8))),
    ("Shipped the order friday", None),
    ("We sent invoices on Monday", None),
    ("Released the patch last Friday", None),
    ("It was due Tuesday", None),
    ("I signed it on 2 January", None),
    ("Fixed the issue on Thursday", None),
    ("Delivery arrived today", None),
    ("We met on Friday", None),
    ("She replied by Wednesday", None),
    ("Closed on Monday", None),
    ("Lower the price by 2.5", None),
    ("Increase the margin by 3.2 percent", None),
    ("Cap the fee at 5.4", None),
    ("Reduce weight by 2.5 kg", None),
    ("Round to the nearest 1.5", None),
    ("Multiply by 2.3", None),
    ("Discount by 4.5%", None),
    ("Runs on 1.2.2028", None),
    ("Roll back to version 3.4.27", None),
    ("Reproduce on build 3.5", None),
    ("Verify support through release 1.2", None),
    ("Not available until Monday", None),
    ("This is about Tuesday, 5 January", None),
    ("Book rooms from Wednesday to Friday", None),
    ("Send invoices by Friday", Some((2027, 1, 1))),
    ("Check delivery on January 5", Some((2027, 1, 5))),
    ("Pay the deposit by 2027-01-03", Some((2027, 1, 3))),
    ("File the report in two days", Some((2026, 12, 30))),
    ("Deploy on Friday, 1 January", Some((2027, 1, 1))),
    ("Arrange cover next week", Some((2027, 1, 4))),
];

/// A day where the line gives somebody something to do by it, or names the day something starts,
/// where taking it is not wrong.
const OUTSIDE: [(&str, Day); 60] = [
    ("Bis Freitag!", None),
    ("Ich arbeite montags bis freitags.", None),
    ("Lies bis Freitag Kapitel vier.", Some((2027, 1, 1))),
    ("Lies bis Freitag Kapitel 4.", Some((2027, 1, 1))),
    ("Die Anmeldung bleibt bis Freitag geöffnet.", None),
    ("Lies bis Freitag das vierte Kapitel!", Some((2027, 1, 1))),
    ("Lest bis Freitag das vierte Kapitel!", Some((2027, 1, 1))),
    ("Ich arbeite von Montag bis Freitag.", None),
    ("Kommt am Montag.", Some((2027, 1, 4))),
    ("Komm am Montag.", Some((2027, 1, 4))),
    ("Auf Wiedersehen am Montag!", None),
    ("Fangt am Montag an!", Some((2027, 1, 4))),
    ("Fang am Montag an!", Some((2027, 1, 4))),
    ("Am Montag arbeite ich.", None),
    ("Kommen Sie am Montag.", Some((2027, 1, 4))),
    ("Ich arbeite am Montag.", None),
    ("Bis nächste Woche!", None),
    ("Kommt nächste Woche vorbei!", Some((2027, 1, 4))),
    ("Komm nächste Woche vorbei!", Some((2027, 1, 4))),
    ("Ich heirate nächste Woche.", None),
    ("Nächste Woche ist Ausverkauf.", None),
    ("Kommst du nächste Woche?", None),
    ("Bis nächste Woche, Tom!", None),
    ("Morgen!", None),
    ("Morgen.", None),
    ("Morgen?", None),
    ("Gestern Morgen.", None),
    ("\"Morgen.\" \"Kaffee.\"", None),
    ("Komm morgen.", Some((2026, 12, 29))),
    ("Komm morgen!", Some((2026, 12, 29))),
    ("Read chapter four by Friday.", Some((2027, 1, 1))),
    ("Read the fourth chapter by Friday.", Some((2027, 1, 1))),
    ("The book must be returned by Friday.", Some((2027, 1, 1))),
    ("We can't do this by Friday.", None),
    ("Be sure to telephone by Friday, OK?", Some((2027, 1, 1))),
    ("The book has to be returned by Friday.", Some((2027, 1, 1))),
    (
        "We have to animate this scene by Friday!",
        Some((2027, 1, 1)),
    ),
    ("Have your paper on my desk by Friday.", Some((2027, 1, 1))),
    ("Come on Monday.", Some((2027, 1, 4))),
    ("Begin on Monday.", Some((2027, 1, 4))),
    ("She worked on Mondays.", None),
    ("Everything else on Monday.", Some((2027, 1, 4))),
    ("Tom works on Mondays.", None),
    ("See you on Monday!", None),
    ("I cook on Mondays.", None),
    ("I quit on Monday.", None),
    ("Till next week!", None),
    ("Until next week!", None),
    ("Until next week.", None),
    ("Halloween is next week.", None),
    ("Halloween's next week.", None),
    ("Classes start next week.", Some((2027, 1, 4))),
    ("Drop by next week.", Some((2027, 1, 4))),
    ("Tomorrow?", None),
    ("Maybe tomorrow.", None),
    ("Until tomorrow.", None),
    ("Come tomorrow.", Some((2026, 12, 29))),
    ("Leave tomorrow.", Some((2026, 12, 29))),
    ("Is tomorrow Thursday?", None),
    ("Not tomorrow, today!", None),
];

#[track_caller]
fn all(table: &[(&str, Day)]) {
    let wrong: Vec<String> = table
        .iter()
        .filter_map(|&(text, want)| {
            let got = find(text, today()).map(|f| (f.day, f.taken));
            let right = match want {
                Some((y, m, d)) => got.is_some_and(|(day, _)| day == date(y, m, d)),
                None => !got.is_some_and(|(_, taken)| taken),
            };
            (!right).then(|| format!("{text:?}: {got:?}, not {want:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn sentences_of_our_own() {
    all(&OWN);
}

#[test]
fn the_sentences_of_the_first_review() {
    all(&FIRST);
}

#[test]
fn the_sentences_of_the_second_review() {
    all(&SECOND);
}

#[test]
fn the_sentences_of_the_third_review() {
    all(&THIRD);
}

/// Sentences nobody here wrote: the first matches for eight searches of the Tatoeba corpus
/// (tatoeba.org, CC BY 2.0 FR), labelled before the two levels were built.
#[test]
fn sentences_from_outside() {
    all(&OUTSIDE);
}

/// Without being asked for, only these forms take a day.
#[test]
fn what_is_taken_at_once() {
    for text in [
        "Angebot bis Freitag schicken",
        "Vertrag bis zum 15.1. unterschreiben",
        "Rechnung bis spätestens 15.1. zahlen",
        "Frist: 9.1. Antrag einreichen",
        "Steuer fällig am 3.2.",
        "Send it by Friday",
        "The book must be returned by Friday.",
        "Deadline friday for the report",
        "Tax report due 2027-02-28",
        "Check logs in 10 days",
        "Bericht in 4 Tagen",
        "Call Bob tomorrow",
        "Call the printer friday",
        "Rechnung morgen schicken",
        "Morgen: Vertrag unterschreiben",
        "Add tests next week",
        "Drop by next week",
    ] {
        let found = find(text, today());
        assert!(
            found.as_ref().is_some_and(|f| f.taken),
            "{text:?}: {found:?}"
        );
    }
    reads(today(), "Drop by next week", date(2027, 1, 4), "Drop by");
    reads(today(), "Frist: 9.1. Antrag", date(2027, 1, 9), "Antrag");
    reads(today(), "bis 9.1. um zehn", date(2027, 1, 9), "um zehn");
}

/// Everything else that reads as a day is offered.
#[test]
fn what_is_only_offered() {
    for text in [
        "Shipped it friday",
        "Runs on 1.2.2028",
        "Wir lieferten am Freitag",
        "Die Lieferung kam heute",
        "She replied by Wednesday",
        "Ich war krank bis Freitag",
        "Is it due friday?",
        "Out of office until Monday",
        "Angebot gültig bis Freitag",
        "Do not send it friday",
        "Paket am 5. Januar abholen",
        "Call the bank on 5th of January",
        "Zahlen bis 1.2 abgeben",
        "Kosten bis 3.5 deckeln",
        "Bis nächste Woche, Tom!",
        "Bis Freitag!",
        "Maybe tomorrow",
        "I heard it friday",
        "Friday drinks",
    ] {
        let found = find(text, today());
        assert!(
            found.as_ref().is_some_and(|f| !f.taken),
            "{text:?}: {found:?}"
        );
    }
}

/// Ranges, two days that do not agree, amounts and versions are not even offered.
#[test]
fn what_is_never_read() {
    for text in [
        "Wartung 2.1.2027 bis 5.1.2027",
        "Open 2027-01-02 until 2027-01-05",
        "Messe 2.1. - 5.1.",
        "Urlaub 2. bis 8. März",
        "Monday to Friday",
        "today or tomorrow",
        "Termin bis diesen Freitag, 8. Januar",
        "Send it on this Friday, 8 January",
        "Abgabe am Freitag, 9. Januar",
        "Gebote bis 2.5 millionen",
        "Toleranz bis 1.2 mm prüfen",
        "Rabatt bis 7.5 Prozent anbieten",
        "Reproduce on build 3.5",
        "Freigabe ab Version 3.4",
        "Fehler in Release 1.2.2027",
        "Rückruf am Freitag morgen",
    ] {
        leaves(today(), text);
    }
}

/// The words of the day leave with their preposition and comma, and nothing else does.
#[test]
fn nothing_else_changes() {
    let friday = date(2027, 1, 1);
    for (text, day, rest) in [
        ("Angebot bis Freitag schicken", friday, "Angebot schicken"),
        (
            "Rechnung morgen schicken",
            date(2026, 12, 29),
            "Rechnung schicken",
        ),
        (
            "Rechnung vom 3.1. morgen prüfen",
            date(2026, 12, 29),
            "Rechnung vom 3.1. prüfen",
        ),
        (
            "Rechnung bis 1.2. 2028 zahlen",
            date(2028, 2, 1),
            "Rechnung zahlen",
        ),
        (
            "Release 1.2 bis Freitag fertig",
            friday,
            "Release 1.2 fertig",
        ),
        ("Demo in der nächsten Woche", date(2027, 1, 4), "Demo"),
        (
            "Rechnung bis spätestens 15.1. zahlen",
            date(2027, 1, 15),
            "Rechnung zahlen",
        ),
        ("Treffen am Freitag den 15.1.", date(2027, 1, 15), "Treffen"),
        ("Ship it friday.", friday, "Ship it."),
        ("Call the printer, friday.", friday, "Call the printer."),
        (
            "friday prep, ship monday",
            date(2027, 1, 4),
            "friday prep, ship",
        ),
        ("Report by the end of next week", date(2027, 1, 8), "Report"),
        (
            "Morgen: -12,50 € übernehmen",
            date(2026, 12, 29),
            "-12,50 € übernehmen",
        ),
        ("Freitag: - Angebot", friday, "Angebot"),
        ("day after tomorrow: retro", date(2026, 12, 30), "retro"),
        ("Titel\nliefern bis Freitag", friday, "Titel\nliefern"),
        ("Plan  \"A\"  bis Freitag", friday, "Plan  \"A\""),
    ] {
        reads(today(), text, day, rest);
    }
}

#[test]
fn what_else_it_leaves_alone() {
    for text in [
        "jeden Montag Bericht",
        "KW 3 planen",
        "mach das so wie gestern",
        "Version 1.2",
        "so we ship v1.2",
        "we may wed",
        "last friday",
        "letzten Freitag",
        "Demo war Freitag",
        "the minutes from friday",
        "Protokoll von Freitag",
        "seit Montag",
        "not friday",
        "nicht bis Freitag",
        "after friday",
        "the week after next week",
        "Freitag in einer Woche",
        "nächste Woche Freitag",
        "next week friday",
        "9.1. Freitag",
        "Friday 9 Jan",
        "friday week",
        "mid next week",
        "Anfang nächster Woche",
        "innerhalb der nächsten Woche",
        "Black Friday Aktion",
        "Aktion Black Friday",
        "Mr Friday anrufen",
        "every other friday",
        "jeden zweiten Freitag",
        "Guten Morgen",
        "Call am Morgen",
        "heute Morgen",
        "Demo morgen früh",
        "tomorrow morning",
        "bis heute nicht erledigt",
        "Montag bis Freitag",
        "open monday to friday",
        "Montag - Freitag",
        "Messe 10.1. bis 15.1.",
        "wie am Montag besprochen",
        "as discussed on monday",
        "vor nächster Woche",
        "before tomorrow",
        "two days before friday",
        "zwei Tage vor Freitag",
        "check if friday",
        "31.2. Test",
        // Found while the rule was built.
        "Preisliste gültig ab heute",
        "Frag Peter wegen Montag",
        "Mail an Montag",
        "Rückruf bei Montag",
        "Enjoy the friday",
        "No deploys on Friday",
        "Raise the timeout by 1.5",
        "Cut latency by 2.5.",
        "Prices as of today",
        "Freitag oder Montag",
        "",
        "   ",
        "...",
    ] {
        keeps(today(), text);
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
    // The menu's "End of the week" is the same day.
    assert_eq!(zack_proto::when::end_of_week(friday), Some(friday));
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
    reads(date(2028, 2, 1), "on 29 Feb", date(2028, 2, 29), "");
    leaves(today(), "am 29.2.");
    leaves(date(2028, 3, 5), "am 29.2.");
    leaves(today(), "by 2027-02-29");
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
