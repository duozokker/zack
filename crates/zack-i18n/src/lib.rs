//! Every word a person reads, in English and German, from `locales/all/<id>.json`.
//!
//! [`t!`] and [`tn!`] read the language of [`now`]. In the desktop app that is the one [`follow`]
//! set. A server answers many people at once: it says with [`ASKED`] who is being answered.
//! What agents read never comes from here.
pub mod github;

use chrono::{Datelike, NaiveDate};
use rune_i18n::{DateSkeleton, LocaleFormats, NameWidth, TimeZone};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{LazyLock, OnceLock};

pub use rune_i18n::{self, Key};

include!(concat!(env!("OUT_DIR"), "/i18n.rs"));

pub static I18N: rune_i18n::I18n = rune_i18n::I18n::new(&CATALOG);
/// The language of the request at hand, on a server.
pub static ASKED: OnceLock<fn() -> Option<usize>> = OnceLock::new();
static FORMATS: LazyLock<Vec<LocaleFormats>> = LazyLock::new(|| {
    let all = I18N.locales().iter();
    all.map(|l| LocaleFormats::new(l.tag())).collect()
});

/// The index of the language to speak right now. English is 0.
pub fn now() -> usize {
    let asked = ASKED.get().and_then(|asked| asked());
    asked.unwrap_or_else(|| I18N.locale())
}
/// The language as a page or a system names it.
pub fn tag() -> &'static str {
    I18N.locales()[now()].tag()
}

/// "4,012", in German "4.012".
pub fn number(n: impl TryInto<i64>) -> String {
    let n = n.try_into().unwrap_or(i64::MAX);
    let digits = n.unsigned_abs().to_string();
    let mut text = String::from(if n < 0 { "-" } else { "" });
    for (at, c) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(if now() == 0 { ',' } else { '.' });
        }
        text.push(c);
    }
    text
}

/// Words an English text that the code keeps as data: a `const`, a name from `zack-proto`, an age
/// ("4m") or a date ("Dec 27"). Called where it is drawn. Any other text comes back as it is, so never
/// give it what a person wrote. Where one English word has two German ones, use its key.
pub fn worded(en: &str) -> Cow<'_, str> {
    static ENGLISH: LazyLock<HashMap<&str, Key>> = LazyLock::new(|| {
        // "Open" is a state on a card and something to press elsewhere. Only cards come as data.
        // The names of fields are always looked up by their key: "Lead" is a person as well.
        let named = |k: &str| k.starts_with("crm_rules.");
        let known = KEYS
            .iter()
            .filter(|k| !is_own(k) && !k.starts_with(TOLD) && !named(k));
        let (card, rest): (Vec<_>, Vec<_>) = known.partition(|k| k.starts_with("card."));
        let mut all = HashMap::new();
        for name in card.into_iter().chain(rest) {
            let k = Key::named(KEYS, name);
            all.entry(I18N.text_in(0, k)).or_insert(k);
        }
        all
    });
    match now() {
        0 => en.into(),
        other => match ENGLISH.get(en) {
            Some(key) => I18N.text_in(other, *key).into(),
            None => age(en)
                .or_else(|| date(en))
                .or_else(|| day_name(en, NameWidth::Wide))
                .or_else(|| filled(en))
                .map_or(en.into(), Cow::from),
        },
    }
}
/// The sentences that come with their places filled: from the server, a card and `zack connect`.
fn filled(en: &str) -> Option<String> {
    // What an agent does right now can also be what it did last.
    if let Some(did) = en.strip_prefix("Last: ") {
        return Some(t!("now.last", what = worded(did)));
    }
    const SENTENCES: &[Key] = &[
        Key::named(KEYS, "card.can_call"),
        Key::named(KEYS, "card.receives_the_key"),
        Key::named(KEYS, "card.this_card_cannot_show_all"),
        Key::named(KEYS, "welcome.old_entries_removed"),
        Key::named(KEYS, "now.editing"),
        Key::named(KEYS, "now.running"),
        Key::named(KEYS, "model.quiet_for"),
        // The one with an end first: without it, it would be read as part of the name.
        Key::named(KEYS, "rights.ask_until"),
        Key::named(KEYS, "rights.ask"),
        Key::named(KEYS, "rights.look_until"),
        Key::named(KEYS, "rights.look_days"),
        Key::named(KEYS, "rights.look"),
        Key::named(KEYS, "rights.work_until"),
        Key::named(KEYS, "rights.work_days"),
        Key::named(KEYS, "rights.work"),
        Key::named(KEYS, "rights.folder"),
        Key::named(KEYS, "rights.and_their_agents"),
        Key::named(KEYS, "access.agent_of"),
        Key::named(KEYS, "access.as_administrator"),
        Key::named(KEYS, "feedback.day_full"),
        Key::named(KEYS, "feedback.goes_elsewhere"),
        Key::named(KEYS, "feedback.has_a_name"),
        // The last one fits what is said by the three before it.
        Key::named(KEYS, "card.pick_at_least"),
        Key::named(KEYS, "card.pick_up_to"),
        Key::named(KEYS, "card.pick_from_to"),
        Key::named(KEYS, "card.pick_exactly"),
    ];
    SENTENCES.iter().find_map(|&k| {
        // "Kim and their agents" inside "{{who}} may ask for …" is a sentence of its own.
        let inside = |(name, what)| {
            let who = (name == "who").then(|| filled(what)).flatten();
            (name, who.map_or(Cow::from(what), Cow::from))
        };
        let found = places(I18N.text_in(0, k), en)?;
        Some(fill(k, &found.into_iter().map(inside).collect::<Vec<_>>()))
    })
}
fn fill(k: Key, found: &[(&str, Cow<'_, str>)]) -> String {
    let places: Vec<(&str, &dyn std::fmt::Display)> = found
        .iter()
        .map(|(name, what)| (*name, what as _))
        .collect();
    rune_i18n::render(I18N.text_in(now(), k), &places)
}
/// What an English text has in the `{{places}}` of a sentence, if it is that sentence.
fn places<'a>(sentence: &'a str, en: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
    let mut parts = sentence.split("{{");
    let mut rest = en.strip_prefix(parts.next()?)?;
    let mut parts = parts.peekable();
    let mut found: Vec<(&str, &str)> = vec![];
    while let Some(part) = parts.next() {
        let (name, after) = part.split_once("}}")?;
        if let Some((_, again)) = found.iter().find(|(known, _)| *known == name) {
            rest = rest.strip_prefix(again)?.strip_prefix(after)?;
            continue;
        }
        let (what, left) = match parts.peek() {
            Some(_) => rest.split_once(after)?,
            None => (rest.strip_suffix(after)?, ""),
        };
        let count = matches!(name, "n" | "from" | "to");
        if count && !what.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        found.push((name, what));
        rest = left;
    }
    rest.is_empty().then_some(found)
}

/// What a proof rests on, as `zack_core::rights::cited` names it. The text itself stays as it is.
pub fn cited(en: &str) -> Cow<'_, str> {
    const SOURCES: &[Key] = &[
        // The longer one first: without it, the issue would be read as part of the name.
        Key::named(KEYS, "cite.comment_on"),
        Key::named(KEYS, "cite.comment"),
        Key::named(KEYS, "cite.question"),
        Key::named(KEYS, "cite.fact"),
        Key::named(KEYS, "cite.note"),
        Key::named(KEYS, "cite.page"),
        Key::named(KEYS, "cite.contact"),
    ];
    let found = SOURCES.iter().find_map(|&k| {
        let found = places(I18N.text_in(0, k), en)?;
        // A name ends where its text begins.
        let named = |(place, what): &(&str, &str)| *place != "who" || !what.contains(": ");
        let found = found.iter().all(named).then_some(found)?;
        let found: Vec<_> = found
            .into_iter()
            .map(|(p, what)| (p, what.into()))
            .collect();
        Some(fill(k, &found))
    });
    match now() {
        0 => en.into(),
        _ => found.map_or(en.into(), Cow::from),
    }
}

/// The sentences and words of `zack_proto::history`, with its `{slots}`.
const TOLD: &str = "history.";
pub fn told(english: &'static str) -> &'static str {
    static HISTORY: LazyLock<HashMap<&str, Key>> = LazyLock::new(|| {
        let told = KEYS.iter().filter(|name| name.starts_with(TOLD));
        let keys = told.map(|name| Key::named(KEYS, name));
        keys.map(|k| (I18N.text_in(0, k), k)).collect()
    });
    match now() {
        0 => english,
        other => HISTORY
            .get(english)
            .map_or(english, |k| I18N.text_in(other, *k)),
    }
}

/// The words of a card or a comment that Zack writes itself, for a person. They are kept and sent in
/// English, which is what agents read, and the keys `own.*` know them again. Any other text, also
/// each name and reason inside that is not known, comes back as it is.
pub fn own(en: &str) -> Cow<'_, str> {
    said("own.", en).map_or(en.into(), Cow::from)
}
/// One answer that such a card offers, as it reads on its button. What is sent stays `en`. The
/// "Stop" of an agent's own question is a word of that agent.
pub fn own_answer<'a>(question: &str, en: &'a str) -> Cow<'a, str> {
    let ours = said("own.", question);
    ours.and_then(|_| said("own-answer.", en))
        .map_or(en.into(), Cow::from)
}
fn is_own(name: &str) -> bool {
    name.starts_with("own.") || name.starts_with("own-")
}
fn said(kind: &str, en: &str) -> Option<String> {
    // The one with the most words of its own first: the others may fit it too.
    static OWN: LazyLock<Vec<(&str, Key)>> = LazyLock::new(|| {
        let own = KEYS.iter().filter(|name| is_own(name));
        let mut all: Vec<_> = own.map(|name| (*name, Key::named(KEYS, name))).collect();
        let fixed = |k| {
            let text = I18N.text_in(0, k).split("{{");
            let parts = text.map(|part| part.split_once("}}").map_or(part, |part| part.1).len());
            parts.sum::<usize>()
        };
        all.sort_by_key(|(_, k)| std::cmp::Reverse(fixed(*k)));
        all
    });
    if now() == 0 {
        return None;
    }
    let part = |en| said("own-part.", en).map(Cow::from);
    let mut ours = OWN.iter().filter(|(name, _)| name.starts_with(kind));
    ours.find_map(|&(_, k)| {
        let found = places(I18N.text_in(0, k), en)?;
        let found = found.into_iter().map(|(name, what)| {
            let what = match name {
                // Without these it is a sentence of somebody else.
                "what" | "words" => part(what)?,
                "tool" if what.contains(' ') => return None,
                "why" => part(what).unwrap_or(what.into()),
                "list" | "names" => {
                    let each = what.split(", ").map(|one| part(one).unwrap_or(one.into()));
                    each.collect::<Vec<_>>().join(", ").into()
                }
                "at" => at(what),
                _ => what.into(),
            };
            Some((name, what))
        });
        Some(fill(k, &found.collect::<Option<Vec<_>>>()?))
    })
}
/// A name inside a sentence: small in English, as it is in German, where it is mostly a noun.
pub fn lower(name: &str) -> String {
    match now() {
        0 => name.to_lowercase(),
        _ => name.into(),
    }
}
fn age(en: &str) -> Option<String> {
    let (n, unit) = en.split_at_checked(en.len().checked_sub(1)?)?;
    let n: u32 = n.parse().ok()?;
    match unit {
        "m" => Some(t!("age.minutes", n = n)),
        "h" => Some(t!("age.hours", n = n)),
        "d" => Some(t!("age.days", n = n)),
        _ => None,
    }
}
/// "Dec 27", "Dec 27 2026", "Dec 27, 2026" and "Sun, Dec 27", as chrono writes them.
fn date(en: &str) -> Option<String> {
    let (weekday, day) = match en.split_once(", ") {
        Some((name, day)) if name.len() == 3 => (true, day),
        _ => (false, en),
    };
    let day = day.replace(',', "");
    let year = day.split(' ').count() > 2;
    // A year with a February 29. No weekday is ever said with a year.
    let whole = if year { day } else { day + " 2024" };
    let d = NaiveDate::parse_from_str(&whole, "%b %d %Y").ok()?;
    let days = (d - NaiveDate::default()).num_days();
    let shape = if year {
        DateSkeleton::YMMMd
    } else {
        DateSkeleton::MMMd
    };
    let said = FORMATS[now()].date(days * 86_400_000, shape, TimeZone::Utc);
    if !weekday {
        return Some(said);
    }
    let name = day_name(en, NameWidth::Abbreviated)?;
    Some(format!("{name}, {said}"))
}
/// "14:20", "Fri 14:20" and "Dec 27 14:20 UTC", as the database writes them.
pub fn at(en: &str) -> Cow<'_, str> {
    let colon = en.find(':').filter(|_| now() != 0);
    let Some((day, time)) = colon.and_then(|n| Some(en.split_at(en[..n].rfind(' ')?))) else {
        return en.into();
    };
    let name = (day.len() == 3).then(|| day_name(day, NameWidth::Abbreviated));
    let day = name.flatten().or_else(|| date(day));
    day.map_or(en.into(), |day| format!("{day}{time}").into())
}
/// "Friday", or the "Fri" in front of a day.
fn day_name(en: &str, width: NameWidth) -> Option<String> {
    let short = width == NameWidth::Abbreviated;
    let at = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ]
    .iter()
    .position(|n| en == *n || short && en.starts_with(&n[..3]))?;
    Some(FORMATS[now()].weekday_names(width)[at].to_string())
}

/// "Mon", as the language shortens it.
pub fn short_weekday(d: NaiveDate) -> String {
    let at = d.weekday().num_days_from_sunday() as usize;
    FORMATS[now()].weekday_names(NameWidth::Abbreviated)[at].to_string()
}
/// "December", without a day.
pub fn month(d: NaiveDate) -> String {
    FORMATS[now()].month_names(NameWidth::Wide)[d.month0() as usize].to_string()
}

/// What the person picked. `System` follows the machine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    #[default]
    System,
    English,
    German,
}

impl Choice {
    pub fn id(self) -> &'static str {
        match self {
            Self::System => "",
            Self::English => "en",
            Self::German => "de",
        }
    }
    pub fn parse(id: &str) -> Self {
        let own = [Self::English, Self::German];
        own.into_iter().find(|c| c.id() == id).unwrap_or_default()
    }
}

/// The catalog index for a choice. English wherever neither language is asked for.
pub fn locale_of(choice: Choice, system: &[String]) -> usize {
    match choice {
        Choice::System => I18N.negotiate(system.iter().map(String::as_str)),
        c => I18N.find_locale(c.id()).unwrap_or(0),
    }
}

/// Switch the desktop app.
pub fn follow(choice: Choice) {
    I18N.set_locale(locale_of(choice, &rune_i18n::system_languages()));
}

/// The catalog index a browser asks for, by the order and weights of `Accept-Language`.
pub fn for_accept_language(header: &str) -> usize {
    let mut wanted: Vec<(f32, &str)> = header
        .split(',')
        .filter_map(|part| {
            let mut bits = part.split(';');
            let tag = bits.next()?.trim();
            let q = bits
                .find_map(|b| b.trim().strip_prefix("q="))
                .map_or(Some(1.0), |v| v.parse::<f32>().ok())?;
            (!tag.is_empty() && q > 0.0).then_some((q, tag))
        })
        .collect();
    // Stable, so equal weights keep the browser's order.
    wanted.sort_by(|a, b| b.0.total_cmp(&a.0));
    I18N.negotiate(wanted.into_iter().map(|w| w.1))
}

/// The message for a key; a key the catalog lacks does not compile. With `name = value` pairs it fills
/// the `{{name}}` places and returns a `String`.
#[macro_export]
macro_rules! t {
    ($key:literal) => {{
        const K: $crate::Key = $crate::Key::named($crate::KEYS, $key);
        $crate::I18N.text_in($crate::now(), K)
    }};
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::rune_i18n::render(
            $crate::t!($key),
            &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+],
        )
    };
}
/// The message for a count: `key.one` or `key.other`, which is all that English and German need.
/// `{{count}}` and the named places are filled.
#[macro_export]
macro_rules! tn {
    ($key:literal, $count:expr $(, $name:ident = $value:expr)* $(,)?) => {{
        const ONE: $crate::Key = $crate::Key::named($crate::KEYS, concat!($key, ".one"));
        const OTHER: $crate::Key = $crate::Key::named($crate::KEYS, concat!($key, ".other"));
        let count = $count;
        $crate::rune_i18n::render(
            $crate::I18N.text_in($crate::now(), if count == 1 { ONE } else { OTHER }),
            &[("count", &$crate::number(count) as &dyn ::std::fmt::Display) $(, (stringify!($name), &$value as &dyn ::std::fmt::Display))*],
        )
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browser_gets_its_language_by_weight() {
        let (en, de) = (0, I18N.find_locale("de").expect("German catalog"));
        assert_eq!(for_accept_language("de-AT,de;q=0.9,en;q=0.8"), de);
        assert_eq!(for_accept_language("en;q=0.5,de;q=0.9"), de);
        assert_eq!(for_accept_language("fr-FR,fr;q=0.9"), en);
        assert_eq!(for_accept_language("de;q=0,en"), en);
        assert_eq!(for_accept_language(""), en);
    }

    #[test]
    fn a_choice_beats_the_system() {
        let german = [String::from("de-DE")];
        assert_eq!(locale_of(Choice::System, &german), 1);
        assert_eq!(locale_of(Choice::English, &german), 0);
        assert_eq!(locale_of(Choice::German, &[]), 1);
    }

    thread_local!(static SPOKEN: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) });
    /// Only for the test that calls it.
    fn speak(language: usize) {
        ASKED.get_or_init(|| || SPOKEN.get());
        SPOKEN.set(Some(language));
    }

    #[test]
    fn data_is_worded_where_it_is_drawn() {
        speak(0);
        for same in ["Done", "4m", "Dec 27", "A title"] {
            assert_eq!(worded(same), same);
        }
        speak(1);
        for (en, de) in [
            ("Done", "Fertig"),
            ("Open", "Offen"),
            ("now", "jetzt"),
            ("4m", "4 min"),
            ("2d", "2 T."),
            ("Dec 27", "27. Dez."),
            ("Feb 29", "29. Feb."),
            ("Dec 27 2026", "27. Dez. 2026"),
            ("Dec 7, 2026", "7. Dez. 2026"),
            ("Sun, Dec 27", "So., 27. Dez."),
            ("A title, Dec 27", "A title, Dec 27"),
            ("Möhre", "Möhre"),
            ("May", "Mai"),
            ("13 old entries removed", "13 alte Einträge entfernt"),
            ("Wednesday", "Mittwoch"),
            ("Editing auth.rs", "Bearbeitet auth.rs"),
            ("Last: Running cargo test", "Zuletzt: Führt cargo test aus"),
            ("Quiet for 6 min", "Still seit 6 min"),
            ("Someday", "Someday"),
            ("Sunny day", "Sunny day"),
            (
                "Codex can call api.example.com without seeing the key.",
                "Codex kann api.example.com aufrufen, ohne den Key zu sehen.",
            ),
            ("Codex receives the key.", "Codex bekommt den Key."),
            ("Pick 2", "Wähle 2"),
            ("Pick at least 2", "Wähle mindestens 2"),
            ("Pick up to 3", "Wähle höchstens 3"),
            ("Pick 1 to 3", "Wähle 1 bis 3"),
            ("Pick a color", "Pick a color"),
            ("Kim and their agents", "Kim mit eigenen Agents"),
            ("Codex, agent of Kim", "Codex, Agent von Kim"),
            ("Linux, as administrator", "Linux, als Administrator"),
            ("", ""),
        ] {
            assert_eq!(worded(en), de);
        }
    }

    #[test]
    fn the_page_tree_has_controls_in_both_languages() {
        let labels = || {
            [
                t!("wiki.show_open"),
                t!("wiki.fold_all"),
                t!("wiki.unfold_all"),
                t!("wiki.fold_others"),
            ]
        };
        speak(0);
        assert_eq!(t!("wiki.fold_branch", name = "Team"), "Fold Team");
        assert_eq!(t!("wiki.unfold_branch", name = "Team"), "Unfold Team");
        assert_eq!(
            labels(),
            [
                "Show the open page",
                "Fold all",
                "Unfold all",
                "Fold other branches when a page opens"
            ]
        );
        speak(1);
        assert_eq!(t!("wiki.fold_branch", name = "Team"), "Team einklappen");
        assert_eq!(t!("wiki.unfold_branch", name = "Team"), "Team ausklappen");
        assert_eq!(
            labels(),
            [
                "Geöffnete Seite anzeigen",
                "Alle einklappen",
                "Alle ausklappen",
                "Beim Öffnen einer Seite andere Zweige einklappen"
            ]
        );
    }

    #[test]
    fn the_lock_explains_who_can_read_a_private_page() {
        speak(0);
        assert!(t!("wiki.private_page").contains("your agents with private access"));
        speak(1);
        assert!(t!("wiki.private_page").contains("deine Agenten mit privatem Zugriff"));
    }

    #[test]
    fn a_card_of_zack_reads_german() {
        let cards = [
            (
                "Z-5: It did not start: the client ended at once. Move it to Todo to start again.",
                "Z-5: Der Agent ist nicht gestartet: Das Programm hat sich sofort beendet. Setze das Issue auf Todo, dann beginnt er neu.",
            ),
            (
                "Z-5: It ended: No such model. Move it to Todo to start again.",
                "Z-5: Der Agent hat aufgehört: No such model. Setze das Issue auf Todo, dann beginnt er neu.",
            ),
            (
                "Z-7 went on without .env and 3 more, because that looks like a key, and without what git cannot carry: the empty folder run/, changes in a.txt, which git is told to skip. It is still in /home/kim/z-7.",
                "Z-7 ist weitergegeben, aber ohne .env und 3 weitere, weil das wie ein Key aussieht, und ohne das, was Git nicht mitnehmen kann: der leere Ordner run/, Änderungen in a.txt, die Git auslassen soll. Es liegt noch in /home/kim/z-7.",
            ),
            (
                "Claude Code on Mac mini reached its usage limit until Fri 14:20.",
                "Claude Code auf Mac mini ist bis Fr. 14:20 am Nutzungslimit.",
            ),
            (
                "May it use “create_issue” of github?",
                "Darf er „create_issue“ von github nutzen?",
            ),
            (
                "May it run this command?",
                "Darf er diesen Befehl ausführen?",
            ),
        ];
        speak(0);
        for (en, _) in cards {
            assert_eq!(own(en), en);
        }
        speak(1);
        for (en, de) in cards {
            assert_eq!(own(en), de);
        }
        for other in [
            "May it use the old logo?",
            "Z-5 went on a trip",
            "Stop",
            "Leave it",
            "",
        ] {
            assert_eq!(own(other), other);
        }
        let limit = "Codex on Mac mini reached its usage limit until 14:20.";
        assert_eq!(own_answer(limit, "Go on at 14:20"), "Ab 14:20 weitermachen");
        assert_eq!(
            own_answer(limit, "Give it to Claude"),
            "An Claude übergeben"
        );
        assert_eq!(own_answer(limit, "Something else"), "Something else");
        assert_eq!(own_answer("Which button?", "Stop"), "Stop");
    }

    /// Whoever changes a sentence that Zack writes itself has to change its key too, or it reads
    /// English again.
    #[test]
    fn what_a_proof_rests_on_reads_german() {
        speak(1);
        for (en, de) in [
            (
                "a comment by Kim: All on Z-4: done",
                "Kommentar von Kim: All on Z-4: done",
            ),
            (
                "a comment by Kim on Z-4: Done",
                "Kommentar von Kim zu Z-4: Done",
            ),
            ("the page Payments", "Seite „Payments“"),
            ("Z-12 Pick the regions", "Z-12 Pick the regions"),
        ] {
            assert_eq!(cited(en), de);
        }
        // Each refusal of the server that has no words of its own.
        let server = include_str!("../../zack-server/src/lib.rs");
        let all = server.split("let default = match code {").nth(1).unwrap();
        let all = all
            .split("};")
            .next()
            .unwrap()
            .split('"')
            .skip(1)
            .step_by(2);
        for en in all {
            assert_ne!(worded(en), en);
        }
    }
    #[test]
    fn every_own_sentence_is_still_written_somewhere() {
        fn read(dir: &std::path::Path, all: &mut String) {
            for entry in std::fs::read_dir(dir).expect("sources") {
                let path = entry.expect("sources").path();
                match path.extension() {
                    _ if path.is_dir() => read(&path, all),
                    Some(kind) if kind == "rs" => {
                        *all += &std::fs::read_to_string(&path).expect("source");
                    }
                    _ => {}
                }
            }
        }
        let mut all = String::new();
        for name in ["zack-cli", "zack-core", "zack-server"] {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
            read(&dir.with_file_name(name).join("src"), &mut all);
        }
        let kept =
            |name: &&&str| is_own(name) || name.starts_with("cite.") || name.starts_with("fault.");
        for name in KEYS.iter().filter(kept) {
            let text = I18N.text_in(0, Key::named(KEYS, name));
            for part in text.split("{{") {
                let part = part.split_once("}}").map_or(part, |part| part.1);
                for words in part.split(", and ").flat_map(|x| x.split(". ")) {
                    assert!(all.contains(words), "{name}: nobody writes “{words}”");
                }
            }
        }
    }

    /// Both catalogs hold the same keys, each with the same `{{places}}`.
    #[test]
    fn no_message_is_missing_or_loses_a_place() {
        let places = |s: &str| {
            let mut p: Vec<&str> = s
                .split("{{")
                .skip(1)
                .filter_map(|x| x.split_once("}}").map(|x| x.0))
                .collect();
            p.sort_unstable();
            p.dedup();
            p.join(",")
        };
        let read = |text: &str| {
            text.lines()
                .filter_map(|l| {
                    let (k, v) = l.trim().trim_end_matches(',').split_once("\": \"")?;
                    Some((
                        k.trim_start_matches('"').to_owned(),
                        v.trim_end_matches('"').to_owned(),
                    ))
                })
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let en = read(include_str!("../locales/all/en.json"));
        let de = read(include_str!("../locales/all/de.json"));
        assert_eq!(en.len(), KEYS.len(), "one message per line in en.json");
        for key in en.keys().chain(de.keys()) {
            let (Some(a), Some(b)) = (en.get(key), de.get(key)) else {
                panic!("{key} is missing in one language");
            };
            assert!(!a.is_empty() && !b.is_empty(), "{key} is empty");
            assert_eq!(places(a), places(b), "{key}");
        }
    }
}
