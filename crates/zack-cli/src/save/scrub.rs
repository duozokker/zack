//! Filter credentials on whole fields, before shortening titles or splitting uploads.
//! ECMAScript regexes keep the original lookarounds, backreferences and word boundaries.
use regress::{Match, Regex};
use std::{collections::HashMap, sync::LazyLock};
use zeroize::Zeroizing;

const MARK: &str = "[secret removed]";

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap()
}
fn insensitive(pattern: &str) -> Regex {
    Regex::with_flags(pattern, "i").unwrap()
}

struct Rules {
    shapes: Vec<Regex>,
    structured: Vec<Regex>,
    sentence: Regex,
    suspicious: Regex,
    password: Regex,
    short: Regex,
    placeholder: Regex,
    labelled: Vec<Regex>,
    random: Regex,
    path: Regex,
    env: Regex,
}

static RULES: LazyLock<Rules> = LazyLock::new(|| {
    let password =
        r"(?:(?<!1)password|passwd|passphrase|passcode|passwort|pwd|access[_ -]?code|парол[а-я]*)";
    let short = r"(?<![a-z])(?:pass|pw)";
    let key = r"(?:secret(?!s\b)|token(?!s)|credential|(?:api|access|private|signing|encryption|account|auth|session)[_ -]?key|токен(?!ы|ов|ам|ах)|ключ(?!и|ей|ев|ам|ах)|секрет(?!ы|ов|н))";
    let quotes = r#"["'`*_\\]*"#;
    let sign = r"(?:=>|->|\u2192|[:=|]|(?<=\s)[-\u2013\u2014](?=\s))";
    let separator = format!(r"[^\S\n]*{sign}[^\S\n]*{quotes}[^\S\n]*(?:\n[^\S\n]*)?{quotes}");
    let words = r"[^\n:=|\[]{0,40}?";
    let value = r"(?!\[|<|\{|/|\||~|\$[\w{(]|op://|\*{3}|\.{3}|(?:null|none|nil|true|false|undefined|string|str|bool|required|optional|1password)\b)";
    let word = r#"[^\s"'`,;|]"#;
    let plain = r#"[^\s"'`,;]"#;
    let mixed = format!(r"(?={plain}*\d)(?={plain}*[a-z])");
    // A quote followed by punctuation can still be part of the password.
    let token = r#"(\[secret removed\]|([`'"])(?:\\[^\n]|(?!\3)[^\n\\]){1,300}\3(?=[\s,;.)\]}]|$)(?:[,;.)\]}](?!["']|\w+=)\S+)?|([`'"])(?:\\[^\n]|(?!\4)[^\n\\]){1,300}\4\S*|\S+)"#;
    Rules {
        shapes: vec![
            re(
                r"-----BEGIN [^-\n]{0,40}PRIVATE KEY(?: BLOCK)?-----(?:[\s\S]{0,20000}?-----END [^-\n]{0,40}PRIVATE KEY(?: BLOCK)?-----|(?:\s|\\n|[A-Za-z0-9+/=:,-])*)",
            ),
            re(r"AGE-SECRET-KEY-1[0-9A-Z]{20,}"),
            re(r"\beyJ[\w-]{8,}\.[\w-]{8,}(?:\.[\w-]*){0,3}"),
            re(
                r"\b(?:sk|rk|pk)[-_](?:ant|proj|live|test|or|svcacct|admin|lf)[-_][\w-]{12,}|\bsk-[\w-]{20,}",
            ),
            re(
                r"\b(?:gh[pousr]_|github_pat_|glpat-|gldt-|zk_|npm_|pypi-|hf_|gsk_|figd_|dop_v1_|shp(?:at|ss|ca)_|tskey-|xai-|r8_|lin_api_|ntn_|secret_|sntrys_|dckr_pat_|cfut_|cfat_|ops_|whsec_|perm-|GOCSPX-|AIza|ya29\.|1//0)[\w.=-]{16,}",
            ),
            re(r"\b(?:xox[a-z]|xapp)-[\w-]{10,}|\b[MNO][\w-]{23,27}\.[\w-]{6}\.[\w-]{27,}"),
            re(
                r"\b(?:key-|SK)[0-9a-f]{32}\b|\b(?:AKIA|ASIA)[0-9A-Z]{16}\b|\bSG\.[\w-]{16,}\.[\w-]{16,}",
            ),
            re(
                r"\b\d{8,10}:[\w-]{35}(?![\w-])|\bA3-[A-Z0-9]{6}-[A-Z0-9]{5,6}(?:-[A-Z0-9]{5}){2,5}\b",
            ),
        ],
        structured: vec![
            insensitive(
                r"((?:hooks\.slack\.com/(?:services|workflows|triggers)/|discord(?:app)?\.com/api/webhooks/))[\w/-]{12,}",
            ),
            insensitive(
                r#"(\bauthorization["'`*_\\]*\s*[:=]\s*["'`*_\\]*(?:(?:bearer|basic|token|digest)\s+)?)(?!\[|op://|\$)[^\s"'`,;]{8,}"#,
            ),
            insensitive(r"(\b(?:bearer|basic)\s+)(?=[a-z._~+/=-]*\d)[a-z0-9._~+/=-]{12,}"),
            insensitive(r#"(\bcookie["'`*_\\]*\s*:[ \t]*)[^\s=;]+=[^\n"'`]{6,}"#),
            re(r#"(://[^\s/:@"'`]{0,200}:)[^\s/"'`[]+(?=@)"#),
            insensitive(
                r#"([?&#](?:x-(?:amz|goog)-(?:signature|credential|security-token)|signature|sig|hmac|token|[a-z]{1,12}_token|auth|authkey|key|api_?key|secret|client_secret|password|pwd|pass|code|ticket|session|sid|jwt|st|resourcekey|policy)=)[^&\s"'`<>)[\]]{6,}"#,
            ),
            insensitive(r"(/(?:reset|verify|confirm|invite|magic)[\w-]*/)(?=[\w-]*\d)[\w-]{16,}"),
            re(r#"((?:\s-u|--user)[ =]?["']?(?!\d+:\d+\b)[^\s:"'/]+:)(?!//|\[)[^\s"']{3,}"#),
            re(
                r#"(\b(?:sshpass|mysql\w*|mariadb[\w-]*|7z)\b[^\n|;]*?\s-p\s?["']?)(?!\[|\$|op://)[^\s"'-][^\s"']{2,}"#,
            ),
            insensitive(&format!(
                r#"(--?(?:{password}|{short}|{key})[\w-]{{0,20}}\s+{quotes}){value}(?:{mixed}|(?=\S{{12}}))[^\s"'`]{{6,}}"#
            )),
            insensitive(&format!(
                r#"((?:passphrase|seed phrase|recovery (?:codes?|phrase)){quotes}{separator}){value}[^\s"'`*_\\][^\n"`]{{3,300}}"#
            )),
        ],
        sentence: insensitive(&format!(
            r#"({password}\s+(?:is|was|это)\s+)(["'`*]*)((?!\*){value}{plain}{{4,}})"#
        )),
        suspicious: re(r"\d|[a-z][A-Z]|[!@#$%^&+=]"),
        password: insensitive(&format!(
            r#"((?:{password}{words}|{short}{quotes}[^\S\n]*){sign}(?:[*_]+(?=\s))?\s*)(?!\{{\s*["'][^"'\n]{{1,100}}["']\s*:){token}"#
        )),
        short: insensitive(&format!(r"^{short}{quotes}[^\S\n]*{sign}")),
        placeholder: re(r"^(?:\$(?:[A-Z_][A-Z_0-9]*|\{\w+\})|<[\w-]+>|op://\S+)$"),
        labelled: vec![
            insensitive(r"(\bsecret key\s+)[a-f0-9]{64}\b"),
            insensitive(&format!(
                r#"((?:{password}|{short}|{key})[\w-]{{0,40}}["'*`]*\s*[:=]\s*(["'`])){value}[^\s"'`][^\n"'`]{{3,200}}(?=\2)"#
            )),
            insensitive(&format!(
                r#"({password}[^\n]{{0,40}}?[\s"'`*(]){value}{mixed}{word}{{6,}}"#
            )),
            insensitive(&format!(
                r"((?:{key}|\bkey){words}{separator}){value}(?:{mixed}(?={word}{{8}})|(?=[\w+/=.~-]{{20}})){word}+"
            )),
            insensitive(&format!(
                r"((?:secret(?!s\b)|секрет(?!ы|ов|н)){quotes}{separator}){value}{word}{{4,}}"
            )),
            re(&format!(
                r#"(\b[A-Z0-9_]*(?:SECRET|TOKEN|KEY|PASS|PW|CREDENTIAL)[A-Z0-9_]*=["']?){value}{word}{{4,}}"#
            )),
            insensitive(&format!(
                r"({password}[^\n`]{{0,60}}`){value}(?=[^\s`]*\d)[^\s`]{{4,}}(?=`)"
            )),
            insensitive(&format!(
                r"({key}[\w-]{{0,40}}{quotes}[^\S\n]*(?:=>|[:=]|\bis\b)[^\S\n]*{quotes}){value}(?:{mixed}(?={plain}{{8}})|(?=[\w+/=.~-]{{20}})){plain}+"
            )),
        ],
        random: re(r"(?<![\w+=-])[a-zA-Z0-9_+=-]{32,}(?![\w+=-])"),
        path: re(r#"(?:^|[\s"'`(<@])(?:https?://|~?/)\S*$"#),
        env: insensitive("token|secret|passw|api_?key|credential|private"),
    }
});

fn random_looking(word: &str) -> bool {
    let mixed = |s: &str, n, upper, lower| {
        s.bytes().filter(u8::is_ascii_digit).count() >= n
            && s.bytes().filter(u8::is_ascii_uppercase).count() >= upper
            && s.bytes().filter(u8::is_ascii_lowercase).count() >= lower
    };
    if !mixed(word, 3, 4, 4)
        || !word
            .split(['-', '_'])
            .any(|s| s.len() >= 14 && mixed(s, 1, 1, 1))
    {
        return false;
    }
    let mut counts = HashMap::new();
    for byte in word.bytes() {
        *counts.entry(byte).or_insert(0usize) += 1;
    }
    counts
        .values()
        .map(|&n| {
            let p = n as f64 / word.len() as f64;
            -p * p.log2()
        })
        .sum::<f64>()
        >= 4.2
}

pub(super) struct Scrub {
    known: Zeroizing<Vec<String>>,
    pub removed: usize,
}

impl Scrub {
    pub fn new() -> Self {
        let mut known = Zeroizing::new(Vec::new());
        for (name, value) in std::env::vars_os() {
            if RULES.env.find(&name.to_string_lossy()).is_some()
                && let Ok(value) = value.into_string()
                && value.encode_utf16().count() >= 12
                && !value.starts_with('/')
                && !value.starts_with("op://")
            {
                known.push(value);
            }
        }
        known.sort_by_key(|s| std::cmp::Reverse(s.encode_utf16().count()));
        Self { known, removed: 0 }
    }

    // Keep the label up to the given UTF-16 offset. An exception keeps the entire match.
    fn apply(
        &mut self,
        text: &mut Vec<u16>,
        rule: &Regex,
        start: impl Fn(&[u16], &Match) -> Option<usize>,
    ) {
        let mut out = Vec::new();
        let mut last = 0;
        for m in rule.find_from_ucs2(text, 0) {
            if let Some(at) = start(text, &m) {
                out.extend_from_slice(&text[last..at]);
                out.extend(MARK.encode_utf16());
                self.removed += 1;
                last = m.range.end;
            }
        }
        if last != 0 {
            out.extend_from_slice(&text[last..]);
            *text = out;
        }
    }

    pub fn clean(&mut self, raw: &str) -> String {
        let r = &*RULES;
        // Like the JS rules without the Unicode flag, bounds count UTF-16 units.
        let mut text: Vec<_> = raw.encode_utf16().collect();
        text.retain(|&c| c >= 32 || matches!(c, 9 | 10 | 13));
        for rule in &r.shapes {
            self.apply(&mut text, rule, |_, m| Some(m.range.start));
        }
        if !self.known.is_empty() {
            let mut decoded = String::from_utf16_lossy(&text);
            for secret in self.known.iter() {
                let count = decoded.matches(secret).count();
                if count > 0 {
                    self.removed += count;
                    decoded = decoded.replace(secret, MARK);
                }
            }
            text = decoded.encode_utf16().collect();
        }
        let labelled = |_: &[u16], m: &Match| Some(m.group(1).unwrap().end);
        for rule in &r.structured {
            self.apply(&mut text, rule, labelled);
        }
        self.apply(&mut text, &r.sentence, |t, m| {
            let token = m.group(3).unwrap();
            (!m.group(2).unwrap().is_empty()
                || r.suspicious
                    .find_from_ucs2(&t[token.clone()], 0)
                    .next()
                    .is_some())
            .then_some(token.start)
        });
        self.apply(&mut text, &r.password, |t, m| {
            let label = String::from_utf16_lossy(&t[m.group(1).unwrap()]);
            let token = &t[m.group(2).unwrap()];
            if token.iter().copied().eq(MARK.encode_utf16())
                || (token.len() < 4 && r.short.find(&label).is_some())
                || r.placeholder.find_from_ucs2(token, 0).next().is_some()
                || (label == "PWD=" && token.first() == Some(&47))
            {
                None
            } else {
                labelled(t, m)
            }
        });
        for rule in &r.labelled {
            self.apply(&mut text, rule, labelled);
        }
        self.apply(&mut text, &r.random, |t, m| {
            let at = m.range.start;
            let before = String::from_utf16_lossy(&t[at.saturating_sub(300)..at]);
            if before.ends_with("SHA256:")
                || (before.ends_with('/') && r.path.find(&before).is_some())
            {
                None
            } else {
                random_looking(&String::from_utf16_lossy(&t[m.range.clone()])).then_some(at)
            }
        });
        let (clean, more) = crate::talk::censor(&String::from_utf16_lossy(&text));
        self.removed += more as usize;
        clean
    }
}

#[test]
fn matches_examples_and_is_stable_on_a_second_pass() {
    // Synthetic inputs, expected output and number of replacements, including all printable symbols.
    let cases: Vec<(String, String, String, usize)> =
        serde_json::from_str(include_str!("scrub-cases.json")).unwrap();
    for (category, input, expected, count) in cases {
        let mut scrub = Scrub {
            known: Zeroizing::new(vec!["a made up value".to_owned()]),
            removed: 0,
        };
        let result = scrub.clean(&input);
        assert_eq!(result, expected, "{category}: {input}");
        assert_eq!(scrub.removed, count, "{category}: {input}");
        assert_eq!(scrub.clean(&result), result);
        assert_eq!(scrub.removed, count);
    }
}
