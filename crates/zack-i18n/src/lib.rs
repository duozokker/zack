//! Every word a person reads, in English and German, from `locales/all/<id>.json`.
//!
//! The desktop app speaks one language at a time: [`follow`] sets it and [`t!`] reads it. A server
//! answers many people at once: it takes the index from [`for_accept_language`] and reads with
//! [`t_in!`], never changing the global choice.
pub use rune_i18n::{self, Key, PluralCategory, PluralKey};

include!(concat!(env!("OUT_DIR"), "/i18n.rs"));

pub static I18N: rune_i18n::I18n = rune_i18n::I18n::new(&CATALOG);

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
            Self::System => "system",
            Self::English => "en",
            Self::German => "de",
        }
    }
    pub fn parse(id: &str) -> Option<Self> {
        [Self::System, Self::English, Self::German]
            .into_iter()
            .find(|c| c.id() == id)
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

/// The message for a key in the app's language; a key the catalog lacks does not compile.
/// With `name = value` pairs it fills the `{{name}}` places and returns a `String`.
#[macro_export]
macro_rules! t {
    ($key:literal) => {{
        const K: $crate::Key = $crate::Key::named($crate::KEYS, $key);
        $crate::I18N.text(K)
    }};
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {{
        const K: $crate::Key = $crate::Key::named($crate::KEYS, $key);
        $crate::I18N.format(K, &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+])
    }};
}

/// As [`t!`] for a given locale index, for servers.
#[macro_export]
macro_rules! t_in {
    ($locale:expr, $key:literal) => {{
        const K: $crate::Key = $crate::Key::named($crate::KEYS, $key);
        $crate::I18N.text_in($locale, K)
    }};
}

/// The plural form for a count: `base.one` or `base.other`. `{{count}}` is filled in.
#[macro_export]
macro_rules! tn {
    ($key:literal, $count:expr $(, $name:ident = $value:expr)* $(,)?) => {{
        const K: $crate::PluralKey = $crate::PluralKey::named($crate::PLURALS, $key);
        $crate::I18N.plural_format(
            K,
            $count as u64,
            &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),*],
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
