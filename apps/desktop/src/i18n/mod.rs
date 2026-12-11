//! The desktop app's two languages.
//!
//! Every word a person reads is a function in [`messages`], generated from the
//! same `packages/i18n/messages/*.json` the web app and the server read
//! (`bun run i18n:generate`). `messages::login_title()` answers in the
//! current language; `messages::login_title_in(lang)` in a given one. A
//! missing or misspelt key is a compile error.
//!
//! Which language is current: `ZACK_LANG` (en or de, for screenshots and
//! tests), else what the signed-in server says (the person's own choice,
//! then the workspace default), else the system's language, else English.
use std::sync::atomic::{AtomicU8, Ordering};

#[rustfmt::skip]
#[allow(dead_code, non_snake_case, unused_imports, clippy::all)]
pub mod messages;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    De,
}

impl Lang {
    /// `en` or `de`.
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::De => "de",
        }
    }

    /// `en`, `de`, or a locale such as `de_DE.UTF-8` or `en-GB`.
    pub fn parse(value: &str) -> Option<Lang> {
        let primary = value
            .trim()
            .split(['-', '_', '.', '@'])
            .next()?
            .to_ascii_lowercase();
        match primary.as_str() {
            "en" => Some(Lang::En),
            "de" => Some(Lang::De),
            _ => None,
        }
    }
}

// 0 = not decided yet, 1 = English, 2 = German.
static CURRENT: AtomicU8 = AtomicU8::new(0);
/// Set by `ZACK_LANG`: wins over the server and the system.
static FORCED: AtomicU8 = AtomicU8::new(0);

fn code(lang: Lang) -> u8 {
    match lang {
        Lang::En => 1,
        Lang::De => 2,
    }
}

/// The language in use now.
pub fn lang() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        2 => Lang::De,
        1 => Lang::En,
        _ => {
            let chosen = initial();
            CURRENT.store(code(chosen), Ordering::Relaxed);
            chosen
        }
    }
}

pub fn forced_language() -> Option<Lang> {
    let language = lang();
    (FORCED.load(Ordering::Relaxed) != 0).then_some(language)
}

pub fn set_lang(lang: Lang) {
    // Decide first, so `ZACK_LANG` is read before anything can overwrite it.
    let _ = self::lang();
    if FORCED.load(Ordering::Relaxed) == 0 {
        CURRENT.store(code(lang), Ordering::Relaxed);
    }
}

/// What the server says about the signed-in person: their own choice, else
/// the workspace default; `auto`, or nothing, leaves the system's language
/// (else English). Called on every account change, so a language never
/// outlives the person it belonged to.
pub fn apply_server(own: Option<&str>, workspace: Option<&str>) {
    set_lang(server_language(own, workspace));
}

pub fn server_language(own: Option<&str>, workspace: Option<&str>) -> Lang {
    let current = lang();
    if FORCED.load(Ordering::Relaxed) == 0 { decide(own, workspace, fallback()) } else { current }
}

/// Nobody is signed in: the system's language, else English.
pub fn reset() {
    set_lang(fallback());
}

/// The person's language for this moment: their choice, else the workspace's,
/// else what the system says. Nothing is kept from the person before.
fn decide(own: Option<&str>, workspace: Option<&str>, fallback: Lang) -> Lang {
    chosen(own, workspace).unwrap_or(fallback)
}

fn chosen(own: Option<&str>, workspace: Option<&str>) -> Option<Lang> {
    own.and_then(Lang::parse)
        .or_else(|| workspace.filter(|w| *w != "auto").and_then(Lang::parse))
}

fn fallback() -> Lang {
    // The tests keep asserting the German the app has always shown.
    if cfg!(test) {
        return Lang::De;
    }
    system().unwrap_or(Lang::En)
}

fn initial() -> Lang {
    if let Some(lang) = std::env::var("ZACK_LANG").ok().as_deref().and_then(Lang::parse) {
        FORCED.store(code(lang), Ordering::Relaxed);
        return lang;
    }
    fallback()
}

/// The language the system is set to, where it can be read without a crate.
/// Asked once: on Windows it starts a process.
pub fn system() -> Option<Lang> {
    static SYSTEM: std::sync::OnceLock<Option<Lang>> = std::sync::OnceLock::new();
    *SYSTEM.get_or_init(read_system)
}

fn read_system() -> Option<Lang> {
    // i18n-ignore: environment variable names
    for name in ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"] {
        if let Some(lang) = std::env::var(name)
            .ok()
            .and_then(|value| value.split(':').find_map(Lang::parse))
        {
            return Some(lang);
        }
    }
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("defaults")
            .args(["read", "-g", "AppleLanguages"])
            .output()
            .ok()?;
        return String::from_utf8_lossy(&output.stdout)
            .split(['"', ',', '(', ')', '\n', ' '])
            .find_map(Lang::parse);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // The user's display language, e.g. "de-DE". No console window.
        let output = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", "(Get-UICulture).Name"])
            .creation_flags(0x0800_0000)
            .output()
            .ok()?;
        return String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .find_map(Lang::parse);
    }
    #[allow(unreachable_code)]
    None
}

/// A whole number written for the language: 1,200 in English, 1.200 in German.
pub fn int(lang: Lang, value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let separator = match lang {
        Lang::En => ',',
        Lang::De => '.',
    };
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(separator);
        }
        out.push(ch);
    }
    if value < 0 {
        out.insert(0, '-');
    }
    out
}

pub fn short_month(month: u32) -> &'static str {
    match month {
        1 => messages::desktop_dates_jan_short(),
        2 => messages::desktop_dates_feb_short(),
        3 => messages::desktop_dates_mar_short(),
        4 => messages::desktop_dates_apr_short(),
        5 => messages::desktop_dates_may_short(),
        6 => messages::desktop_dates_jun_short(),
        7 => messages::desktop_dates_jul_short(),
        8 => messages::desktop_dates_aug_short(),
        9 => messages::desktop_dates_sep_short(),
        10 => messages::desktop_dates_oct_short(),
        11 => messages::desktop_dates_nov_short(),
        _ => messages::desktop_dates_dec_short(),
    }
}

pub fn month_name(month: u32) -> &'static str {
    match month {
        1 => messages::desktop_dates_january(),
        2 => messages::desktop_dates_february(),
        3 => messages::desktop_dates_march(),
        4 => messages::desktop_dates_april(),
        5 => messages::desktop_dates_may(),
        6 => messages::desktop_dates_june(),
        7 => messages::desktop_dates_july(),
        8 => messages::desktop_dates_august(),
        9 => messages::desktop_dates_september(),
        10 => messages::desktop_dates_october(),
        11 => messages::desktop_dates_november(),
        _ => messages::desktop_dates_december(),
    }
}

pub fn short_weekday(index: usize) -> &'static str {
    match index {
        0 => messages::desktop_dates_mon_short(),
        1 => messages::desktop_dates_tue_short(),
        2 => messages::desktop_dates_wed_short(),
        3 => messages::desktop_dates_thu_short(),
        4 => messages::desktop_dates_fri_short(),
        5 => messages::desktop_dates_sat_short(),
        _ => messages::desktop_dates_sun_short(),
    }
}

pub fn full_weekday(day: chrono::Weekday) -> &'static str {
    match day {
        chrono::Weekday::Mon => messages::desktop_dates_monday(),
        chrono::Weekday::Tue => messages::desktop_dates_tuesday(),
        chrono::Weekday::Wed => messages::desktop_dates_wednesday(),
        chrono::Weekday::Thu => messages::desktop_dates_thursday(),
        chrono::Weekday::Fri => messages::desktop_dates_friday(),
        chrono::Weekday::Sat => messages::desktop_dates_saturday(),
        chrono::Weekday::Sun => messages::desktop_dates_sunday(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_locales() {
        assert_eq!(Lang::parse("de_DE.UTF-8"), Some(Lang::De));
        assert_eq!(Lang::parse("en-GB"), Some(Lang::En));
        assert_eq!(Lang::parse("fr"), None);
    }

    #[test]
    fn writes_numbers_for_the_language() {
        assert_eq!(int(Lang::En, 1_234_567), "1,234,567");
        assert_eq!(int(Lang::De, 1_234_567), "1.234.567");
        assert_eq!(int(Lang::De, -12), "-12");
    }

    #[test]
    fn answers_in_both_languages() {
        assert_eq!(messages::login_title_in(Lang::En), "Sign in to Zack");
        assert_eq!(messages::login_title_in(Lang::De), "Bei Zack anmelden");
        assert_eq!(
            messages::login_code_sent_long_in(Lang::En, "a@b.test"),
            "We sent a code to a@b.test. It is valid for five minutes."
        );
    }

    #[test]
    fn the_server_decides_unless_forced() {
        assert_eq!(chosen(Some("de"), Some("en")), Some(Lang::De));
        assert_eq!(chosen(None, Some("en")), Some(Lang::En));
        assert_eq!(chosen(None, Some("auto")), None);
        assert_eq!(chosen(Some("fr"), None), None);
    }

    #[test]
    fn a_language_does_not_outlive_its_person() {
        // An English system. The first person chose German; the next has no
        // choice in an auto workspace and must not inherit it.
        assert_eq!(decide(Some("de"), Some("auto"), Lang::En), Lang::De);
        assert_eq!(decide(None, Some("auto"), Lang::En), Lang::En);
        assert_eq!(decide(None, None, Lang::En), Lang::En);
    }
}
