//! A bug report or an idea for whoever looks after the server. The app shows what goes along before
//! it goes, and the server writes the same lines, so both are made here.
use crate::{ErrorCode, FeedbackAbout, FeedbackServer, FeedbackStep, Surface, callable, secrets};
use unicode_normalization::UnicodeNormalization;

/// The route that says who gets a report and what the server would add to it.
pub const PATH: &str = "/api/v1/feedback";
/// The longest text of a report, in characters.
pub const LONGEST: usize = 2_000;
/// How many operations go along.
pub const STEPS: usize = 5;
/// What one person and their agents can send in a day.
pub const EACH_DAY: i64 = 20;
/// What everybody says about a text that does not fit. `worded` knows it.
pub const TOO_LONG: &str = "The text is too long. 2,000 characters fit.";
/// And to an agent.
pub const SHORTER: &str = "Write what happened in fewer words and send that.";

const REMOVED: &str = "[removed]";
const MAIL: &str = "[address]";
const LINK: &str = "[link]";
const PLACE: &str = "[path]";
const FILE: &str = "[file]";
const NUMBER: &str = "[number]";
const ID: &str = "[id]";

// ---- What goes along ----

/// The clients whose names go along. Any other name could be anything.
const CLIENTS: &[(&str, &str)] = &[
    ("claude-code", "Claude Code"),
    ("claude-ai", "Claude"),
    ("claude", "Claude"),
    ("codex", "Codex"),
    ("opencode", "OpenCode"),
    ("cursor", "Cursor"),
    ("windsurf", "Windsurf"),
    ("vscode", "VS Code"),
    ("visual studio code", "VS Code"),
    ("gemini", "Gemini"),
    ("chatgpt", "ChatGPT"),
    ("openai", "ChatGPT"),
    ("zed", "Zed"),
    ("cline", "Cline"),
    ("goose", "Goose"),
];
/// The name that goes along for the one that a client gives itself. It leaves its own answer as it is.
pub fn client(name: &str) -> Option<&'static str> {
    let low = name.to_lowercase();
    let same = CLIENTS.iter().find(|(_, shown)| *shown == name);
    let known = same.or_else(|| CLIENTS.iter().find(|(start, _)| low.starts_with(start)));
    known.map(|(_, shown)| *shown)
}
const SYSTEMS: &[(&str, &str)] = &[
    ("linux", "Linux"),
    ("macos", "macOS"),
    ("windows", "Windows"),
];
const MACHINES: &[&str] = &["x86_64", "aarch64"];

/// `1.2.3`, and `1.2.3-rc.1`.
fn is_version(text: &str) -> bool {
    let (numbers, stage) = text.split_once('-').unwrap_or((text, "dev"));
    let parts: Vec<&str> = numbers.split('.').collect();
    let number = |p: &&str| (1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
    let word = stage.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    parts.len() == 3
        && parts.iter().all(number)
        && stage.len() <= 12
        && ["alpha", "beta", "rc", "dev"].contains(&word)
}
fn is_commit(text: &str) -> bool {
    (7..=40).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit())
}
/// The start of it, as Git shows one.
fn short(commit: &str) -> &str {
    commit.get(..9).unwrap_or(commit)
}
fn is_outcome(text: &str) -> bool {
    text == "ok" || serde_json::from_value::<ErrorCode>(text.into()).is_ok()
}

/// Only what is on a list of ours stays. A program can write anything into these fields.
pub fn clean(mut about: FeedbackAbout) -> FeedbackAbout {
    about.version = about.version.filter(|v| is_version(v));
    about.commit = about.commit.filter(|c| is_commit(c));
    about.os = about.os.filter(|os| SYSTEMS.iter().any(|(id, _)| id == os));
    about.arch = about.arch.filter(|a| MACHINES.contains(&a.as_str()));
    about.client = about.client.and_then(|c| client(&c)).map(Into::into);
    about.recent = about.recent.map(steps);
    about
}
/// Even the fact that a chat was saved belongs only to its owner.
pub fn reportable(op: &str) -> bool {
    !op.starts_with("saved.") && callable(op).is_some()
}

/// The newest first, and only names and codes that Zack has.
pub fn steps(mut all: Vec<FeedbackStep>) -> Vec<FeedbackStep> {
    all.retain(|s| reportable(&s.op) && is_outcome(&s.outcome));
    all.sort_by_key(|s| std::cmp::Reverse(s.at));
    all.truncate(STEPS);
    all
}
/// The lines below a report. They hold names, numbers and times, so nobody has to translate them.
/// `recent` counts where the program that sends it does not say what it did.
pub fn details(
    about: Option<&FeedbackAbout>,
    server: &FeedbackServer,
    recent: Vec<FeedbackStep>,
) -> String {
    let about = about.cloned().map(clean);
    let built = |version: Option<&str>, commit: Option<&str>| {
        let version = version.filter(|v| is_version(v));
        let commit = commit.filter(|c| is_commit(c)).map(short);
        match (version, commit) {
            (Some(version), Some(commit)) => format!(" {version} ({commit})"),
            (Some(version), None) => format!(" {version}"),
            (None, Some(commit)) => format!(" ({commit})"),
            (None, None) => String::new(),
        }
    };
    let mut lines = vec![];
    if let Some(about) = &about {
        let surface = match about.surface {
            Surface::App => "App",
            Surface::Cli => "CLI",
            Surface::Mcp => "MCP",
        };
        let mut first = vec![format!(
            "{surface}{}",
            built(about.version.as_deref(), about.commit.as_deref())
        )];
        first.extend(about.client.clone());
        let os = about.os.as_deref();
        if let Some((_, os)) = os.and_then(|os| SYSTEMS.iter().find(|(id, _)| *id == os)) {
            let arch = about.arch.as_deref().unwrap_or_default();
            first.push(format!("{os} {arch}").trim_end().to_owned());
        }
        lines.push(first.join(", "));
    }
    let version = Some(&*server.version);
    lines.push(format!(
        "Server{}",
        built(version, server.commit.as_deref())
    ));
    let recent = match about.and_then(|a| a.recent) {
        Some(recent) => recent,
        None => steps(recent),
    };
    for step in recent {
        let at = step.at.format("%Y-%m-%d %H:%M:%S UTC");
        lines.push(format!("{at}  {}  {}", step.op, step.outcome));
    }
    lines.join("\n")
}

// ---- What is taken out of the text ----

/// The text of a report exactly as it goes out. Every way out of a program and the way into the server
/// lead through here. Nothing is cut: a text that does not fit is refused with [`TOO_LONG`], whether it
/// is too long as it was written or as it goes out.
pub fn outgoing(text: &str) -> Result<String, ErrorCode> {
    let fits = |text: &str| text.char_indices().nth(LONGEST).is_none();
    let clean = fits(text).then(|| scrub(text));
    clean.filter(|c| fits(c)).ok_or(ErrorCode::InvalidInput)
}
/// A text in the one form in which names are compared: composed, in small letters, with one space
/// between words and one kind of dash and apostrophe.
pub fn comparable(text: &str) -> String {
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    // Most names. The way below changes nothing else of them and takes many times as long.
    if text.bytes().all(|b| matches!(b, b' '..=b'~')) {
        return words(&text.to_ascii_lowercase());
    }
    let same = |c: char| match c {
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        '\u{2018}' | '\u{2019}' | '\u{2bc}' => '\'',
        // The large one is no capital of the small one.
        'ẞ' => 'ß',
        c => c,
    };
    // Up and down again, so that a sharp s and a last sigma are the letters that they stand for.
    let small = plain(text)
        .nfkc()
        .map(same)
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .nfkc()
        .collect::<String>();
    words(&small)
}
/// The text without what looks like a secret, an address or a place. It takes out too much rather than
/// too little, and what it returns stays as it is the next time. It does not know names.
fn scrub(text: &str) -> String {
    let mut out = scrub_once(text);
    // What is taken out can bring two words together that look like a secret.
    for _ in 0..8 {
        let next = scrub_once(&out);
        if next == out {
            break;
        }
        out = next;
    }
    out
}
fn scrub_once(text: &str) -> String {
    let text = addresses(&plain(text));
    let (text, _) = secrets::censor(&text, REMOVED);
    let lines: Vec<String> = text.lines().map(|l| numbers(&words(l))).collect();
    let mut out = String::new();
    let mut empty = 0;
    for line in lines {
        let line = line.trim_end();
        empty = if line.is_empty() { empty + 1 } else { 0 };
        if empty < 2 {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.trim().to_owned()
}
/// One kind of space, one `@`, and nothing that a person does not see.
fn plain(text: &str) -> String {
    let shown = |c: char| match c {
        '\n' => Some('\n'),
        '\r' => None,
        '\u{ad}'
        | '\u{34f}'
        | '\u{61c}'
        | '\u{115f}'
        | '\u{1160}'
        | '\u{17b4}'
        | '\u{17b5}'
        | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200f}'
        | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}'
        | '\u{3164}'
        | '\u{feff}'
        | '\u{ffa0}'
        | '\u{fff9}'..='\u{fffb}'
        | '\u{e0000}'..='\u{e0fff}' => None,
        c if c.is_control() || c.is_whitespace() => Some(' '),
        // The wide twins of ASCII.
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0),
        '\u{fe6b}' => Some('@'),
        '\u{2024}' | '\u{3002}' | '\u{ff61}' => Some('.'),
        '\u{2215}' | '\u{2044}' => Some('/'),
        c => Some(c),
    };
    text.replace("\r\n", "\n")
        .chars()
        .filter_map(shown)
        .collect()
}
/// `mia (at) example [dot] com` is an address too.
fn addresses(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find(['(', '[', '{', '<']) {
        let (before, tail) = rest.split_at(open);
        if let Some((sign, after)) = sign(&tail[1..]) {
            out.push_str(before.trim_end_matches(' '));
            out.push(sign);
            rest = after;
        } else {
            out.push_str(before);
            out.push_str(&tail[..1]);
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}
/// The sign that a word in brackets stands for, and what comes behind them. Only the first letters are
/// looked at, so a text of nothing but brackets takes no longer than any other.
fn sign(inner: &str) -> Option<(char, &str)> {
    const LETTERS: usize = "punkt".len();
    const CLOSE: [char; 4] = [')', ']', '}', '>'];
    let inner = inner.trim_start_matches(' ');
    let mut near = inner.char_indices().take(LETTERS + 1);
    let (end, _) = near.find(|(_, c)| *c == ' ' || CLOSE.contains(c))?;
    let sign = match &*inner[..end].to_lowercase() {
        "at" | "ät" | "@" => '@',
        "dot" | "punkt" | "." => '.',
        _ => return None,
    };
    let after = inner[end..].trim_start_matches(' ').strip_prefix(CLOSE)?;
    Some((sign, after.trim_start_matches(' ')))
}

/// Names of fields that hold a secret, as the end of the name.
const SECRET: &[&str] = &[
    "password",
    "passwords",
    "passwort",
    "passwörter",
    "passphrase",
    "passcode",
    "passwd",
    "kennwort",
    "pwd",
    "pass",
    "pw",
    "pin",
    "tan",
    "otp",
    "secret",
    "geheimnis",
    "token",
    "apikey",
    "key",
    "schlüssel",
    "credential",
    "credentials",
    "zugangsdaten",
    "authorization",
    "auth",
    "cookie",
    "session",
    "signature",
    "seed",
];
/// These are words of a sentence as well, so only a sign behind them counts.
const PLAIN: &[&str] = &["pass", "key", "auth", "session", "signature", "seed", "tan"];
fn names_secret(name: &str) -> bool {
    let name = name.trim_matches(|c: char| !c.is_alphanumeric());
    let name = name.to_lowercase();
    SECRET.iter().any(|s| {
        name.strip_suffix(s).is_some_and(|before| {
            // `apikey` and `db_password`, but `monkey` and `japan` are words.
            before.is_empty()
                || before.ends_with(|c: char| !c.is_alphanumeric())
                || s.len() >= 5
                || ["api", "access", "secret", "private", "ssh", "user", "db"].contains(&before)
        })
    })
}
const QUOTES: [char; 9] = ['"', '\'', '`', '„', '“', '”', '‚', '‘', '«'];
const EDGES: &[char] = &[
    '"', '\'', '`', '„', '“', '”', '‚', '‘', '’', '«', '»', '(', ')', '[', ']', '{', '}', '<', '>',
    ',', ';', ':', '!', '?', '.', '*', '_', '|',
];
/// A value that nobody says in a sentence.
fn odd(word: &str) -> bool {
    let word = word.trim_matches(EDGES);
    let inside = || word.chars().skip(1);
    word.chars().any(|c| c.is_numeric())
        || inside().any(|c| !c.is_alphanumeric() && c != '-' && c != '\'' && c != '’')
        || inside().any(char::is_uppercase) && word.chars().any(char::is_lowercase)
}

/// One line, word by word.
fn words(line: &str) -> String {
    let all: Vec<&str> = line.split(' ').collect();
    let mut out: Vec<String> = Vec::with_capacity(all.len());
    let mut n = 0;
    // A value in quotes ends at the next one, also behind spaces.
    let closes = |from: usize, first: &str| -> usize {
        let Some(open) = first.chars().next().filter(|c| QUOTES.contains(c)) else {
            return from;
        };
        let ends = |w: &str| {
            w.trim_end_matches([',', ';', '.', ')', '}'])
                .ends_with(|c: char| c == open || QUOTES.contains(&c) || c == '»' || c == '’')
        };
        if first.chars().count() > 1 && ends(first) {
            return from;
        }
        let next = (from + 1..all.len()).find(|i| ends(all[*i]));
        next.unwrap_or(all.len() - 1)
    };
    // The next word that is one.
    let after = |from: usize| (from + 1..all.len()).find(|i| !all[*i].is_empty());
    while n < all.len() {
        let word = all[n];
        if word.is_empty() || is_marker(word) {
            out.push(word.into());
            n += 1;
            continue;
        }
        // `password=x`, `"token": "x"`, `Kennwort : x`.
        if let Some((name, value)) = field(word) {
            let mut last = n;
            let mut value = value.to_owned();
            if value.trim_matches(['"', '\'', '`']).is_empty()
                && let Some(next) = after(n)
            {
                last = next;
                value = all[next].to_owned();
            }
            // The kind of an authorization is no secret, and what stands behind it is.
            if ["bearer", "basic", "digest"].contains(&&*bare(&value).to_lowercase())
                && let Some(next) = after(last)
            {
                last = next;
                value = all[next].to_owned();
            }
            if !value.is_empty() {
                last = closes(last, &value);
                out.push(format!("{name} {REMOVED}"));
                n = last + 1;
                continue;
            }
        }
        let next = after(n);
        // `password : x` and `--password x`, and `the password is hunter2`.
        if names_secret(word)
            && let Some(at) = next
        {
            let sign = matches!(all[at], ":" | "=" | ":=" | "=>" | "->");
            let says = ["is", "ist", "was", "war", "lautet", "are", "sind"].contains(&all[at]);
            let spoken = !PLAIN.contains(&&*bare(word).to_lowercase());
            let value = match sign || says {
                true => after(at),
                false => Some(at),
            };
            if let Some(value) = value
                && !is_marker(all[value])
                && (sign || word.starts_with('-') || spoken && odd(all[value]))
            {
                out.extend(all[n..value].iter().map(|w| (*w).to_owned()));
                out.push(REMOVED.into());
                n = closes(value, all[value]) + 1;
                continue;
            }
        }
        if ["bearer", "basic"].contains(&&*bare(word).to_lowercase())
            && let Some(at) = next
            && all[at].len() >= 8
            && odd(all[at])
        {
            out.push(word.into());
            out.push(REMOVED.into());
            n = at + 1;
            continue;
        }
        let Some(mark) = judge(word) else {
            out.push(word.into());
            n += 1;
            continue;
        };
        let mut last = n;
        if mark == PLACE {
            let core = word.trim_start_matches(['(', '[', '{', '<', '=']);
            last = closes(n, core);
            // A folder can have a name of several words: `/home/mia/Dr Mia Moe/letter`.
            if last == n && !word.ends_with([',', ';', ':', '!', '?', ')', '"', '\'', '`']) {
                let near = (n + 1..all.len().min(n + 5)).take_while(|i| {
                    let before = all[*i - 1];
                    *i == n + 1 || !before.ends_with([',', ';', ':', '!', '?'])
                });
                let more = near.filter(|i| all[*i].contains(['/', '\\']) || is_file(bare(all[*i])));
                last = more.last().unwrap_or(n);
            }
        }
        out.push(kept_edges(word, all[last], mark));
        n = last + 1;
    }
    out.join(" ")
}
fn is_marker(word: &str) -> bool {
    let word = word.trim_matches(|c: char| EDGES.contains(&c) && !matches!(c, '[' | ']'));
    [REMOVED, MAIL, LINK, PLACE, FILE, NUMBER, ID].contains(&word)
}
fn bare(word: &str) -> &str {
    word.trim_matches(EDGES)
}
/// The marker in the marks that stood around the word.
fn kept_edges(first: &str, last: &str, mark: &str) -> String {
    let start = first.len()
        - first
            .trim_start_matches(['(', '"', '„', '“', '\'', '`'])
            .len();
    let end = last.trim_end_matches([')', '"', '“', '”', '\'', '`', ',', ';', ':', '!', '?', '.']);
    let end = &last[end.len()..];
    format!("{}{mark}{end}", &first[..start])
}
/// The name of a secret and what stands behind the sign in the same word.
fn field(word: &str) -> Option<(&str, &str)> {
    let signs = word.char_indices().filter(|(_, c)| matches!(c, '=' | ':'));
    let mut found = None;
    for (at, _) in signs {
        let name = &word[..at];
        let last = name.rsplit(['&', '?', ',', '{', ';', '=', ':']).next()?;
        if names_secret(last) {
            found = Some((
                &word[..=at],
                word[at + 1..].trim_start_matches(['=', ':', '>']),
            ));
            break;
        }
    }
    // What stands before the name may be a place or an address itself.
    found.map(|(name, value)| {
        let start = name.rfind(['&', '?', ',', '{', ';']).map_or(0, |n| n + 1);
        (name[start..].trim_start_matches(['"', '\'', '`']), value)
    })
}

/// What stands for this word, if it cannot stay.
fn judge(word: &str) -> Option<&'static str> {
    let core = bare(word);
    if core.is_empty() {
        return None;
    }
    // A sign at the start or the end is no address, and neither is `@mia`.
    if let Some((name, host)) = core.split_once('@')
        && !name.is_empty()
        && !host.is_empty()
    {
        return Some(MAIL);
    }
    if core.contains("://") || is_host(core) {
        return Some(LINK);
    }
    if is_id(core) {
        return Some(ID);
    }
    if is_path(word) {
        return Some(PLACE);
    }
    if is_file(core) {
        return Some(FILE);
    }
    // Inside of a longer word too, as in `id=…` and `a,b,c`.
    let parts = core.split([
        '=', ',', ';', ':', '(', ')', '"', '\'', '`', '<', '>', '|', '&', '?',
    ]);
    for part in parts.filter(|part| part.len() < core.len()) {
        if let Some(mark) = judge(part) {
            return Some(mark);
        }
    }
    is_secret(core).then_some(REMOVED)
}
fn is_id(word: &str) -> bool {
    let groups: Vec<&str> = word.split('-').collect();
    let hex = |g: &&str| g.bytes().all(|b| b.is_ascii_hexdigit());
    groups.iter().map(|g| g.len()).eq([8, 4, 4, 4, 12]) && groups.iter().all(hex)
}
/// Long, and no word of a language.
fn is_secret(word: &str) -> bool {
    let part = |c: char| c.is_ascii_alphanumeric() || "_-+/=.~%$!*".contains(c);
    let digits = word.chars().filter(char::is_ascii_digit).count();
    let letters = word.chars().filter(char::is_ascii_alphabetic).count();
    let small = word.chars().any(|c| c.is_ascii_lowercase());
    let upper = word.chars().skip(1).any(|c| c.is_ascii_uppercase());
    let length = word.chars().count();
    // An operation, a function or an error has a long name, and only words in it.
    let named = word.split(['_', '-', '.', ':']).all(|p| {
        p.len() <= 24
            && p.chars().all(|c| c.is_alphabetic())
            && !p.chars().skip(1).any(char::is_uppercase)
    });
    word.chars().all(part)
        && !named
        && (length >= 32
            || length >= 16 && digits > 0 && letters > 0
            || length >= 12 && digits > 1 && small && upper)
        && (digits > 0 || upper)
}
const ENDS: &[&str] = &[
    "com",
    "de",
    "org",
    "net",
    "io",
    "ai",
    "dev",
    "app",
    "eu",
    "at",
    "ch",
    "uk",
    "fr",
    "nl",
    "es",
    "it",
    "pl",
    "us",
    "info",
    "biz",
    "tech",
    "cloud",
    "xyz",
    "local",
    "internal",
    "intranet",
    "lan",
    "home",
    "corp",
    "co",
    "gov",
    "edu",
    "test",
    "example",
    "localhost",
    "online",
    "shop",
    "site",
    "health",
    "care",
    "praxis",
    "berlin",
    "hamburg",
    "ts",
    "onion",
    "arpa",
    "invalid",
];
/// The address of a computer: a name with an end of the web, or numbers.
fn is_host(word: &str) -> bool {
    // An operation has a dot too.
    if callable(word).is_some() {
        return false;
    }
    let host = word.split(['/', '?', '#']).next().unwrap_or(word);
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) if !name.contains(':') => (name, Some(port)),
        _ => (host, None),
    };
    if port.is_some_and(|p| p.is_empty() || p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit())) {
        return false;
    }
    let labels: Vec<&str> = name.split('.').collect();
    let four = labels.len() == 4 && labels.iter().all(|l| l.parse::<u8>().is_ok());
    let hex = |c: char| c.is_ascii_hexdigit() || matches!(c, ':' | '.' | '%');
    let colons = host.matches(':').count();
    let six = host.chars().all(hex) && (colons >= 4 || host.contains("::") && host.len() > 2);
    let label = |l: &&str| {
        !l.is_empty()
            && l.chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    };
    let end = labels.last().copied().unwrap_or_default().to_lowercase();
    let known = ENDS.contains(&&*end)
        // `server.ts` is a file, and `mia.ts.net` was found by its own end.
        && (end != "ts" || labels.len() > 2);
    let long = labels.len() >= 3
        && end.len() >= 2
        && end.chars().all(char::is_alphabetic)
        && !is_file(name);
    let named = labels.len() >= 2 && labels.iter().all(label) && (known || long);
    let bare_port =
        port.is_some_and(|p| p.len() >= 2) && label(&name) && name.parse::<u32>().is_err();
    four || six || named || bare_port || name == "localhost"
}
/// `/a`, `~/a`, `./a`, `C:\a`, `\\host\a`, `a/b/c` and `a/b.txt`, but not `and/or`.
fn is_path(word: &str) -> bool {
    let word = word.trim_matches(|c: char| EDGES.contains(&c) && c != '.' && c != ':');
    let word = word.trim_end_matches(['.', ':']);
    let inner = word.trim_matches('/');
    if inner.is_empty() {
        return false;
    }
    let drive = {
        let mut c = word.chars();
        c.next().is_some_and(|c| c.is_ascii_alphabetic())
            && c.next() == Some(':')
            && matches!(c.next(), Some('/' | '\\'))
    };
    let slashes = inner.matches('/').count();
    drive
        || word.contains('\\')
        || ["/", "~/", "./", "../", "$HOME", "%"]
            .iter()
            .any(|s| word.starts_with(s))
            && word.len() > 1
        || slashes >= 2
        || slashes == 1
            && inner
                .rsplit('/')
                .next()
                .is_some_and(|f| f.chars().skip(1).any(|c| c == '.'))
        || slashes == 1 && word.ends_with('/')
        || word.split(['=', '"', '\'']).skip(1).any(is_path)
}
const FILES: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "csv", "tsv", "txt", "rtf",
    "png", "jpg", "jpeg", "gif", "webp", "heic", "svg", "tiff", "bmp", "zip", "gz", "tar", "7z",
    "rar", "mp3", "mp4", "mov", "wav", "m4a", "eml", "msg", "vcf", "ics", "pem", "key", "p12",
    "pfx", "env", "db", "sqlite", "sql", "log", "bak", "json", "yaml", "yml", "toml", "xml",
    "html", "pages", "numbers", "psd", "dcm",
];
/// The name of a document can say whose it is.
fn is_file(word: &str) -> bool {
    let end = word.rsplit_once('.');
    end.is_some_and(|(name, end)| !name.is_empty() && FILES.contains(&&*end.to_lowercase()))
}
/// Where the ten digits of the other scripts begin.
const ZEROS: &[char] = &[
    '\u{660}', '\u{6f0}', '\u{7c0}', '\u{966}', '\u{9e6}', '\u{a66}', '\u{ae6}', '\u{b66}',
    '\u{be6}', '\u{c66}', '\u{ce6}', '\u{d66}', '\u{de6}', '\u{e50}', '\u{ed0}', '\u{f20}',
    '\u{1040}', '\u{1090}', '\u{17e0}', '\u{1810}', '\u{1946}', '\u{19d0}', '\u{1a80}', '\u{1a90}',
    '\u{1b50}', '\u{1bb0}', '\u{1c40}', '\u{1c50}', '\u{a620}', '\u{a8d0}', '\u{a900}', '\u{a9d0}',
    '\u{a9f0}', '\u{aa50}', '\u{abf0}', '\u{ff10}',
];
/// A digit of another script as ours: `٣` is `3`. Any other sign for a number is some digit.
fn digit(c: char) -> char {
    if c.is_ascii() || !c.is_numeric() {
        return c;
    }
    let value = |zero: &char| (c as u32).checked_sub(*zero as u32).filter(|v| *v < 10);
    let value = ZEROS.iter().find_map(value).unwrap_or(1);
    char::from_digit(value, 10).unwrap_or(c)
}
/// Numbers of phones, accounts and cards. Days, times, versions and sizes stay.
fn numbers(line: &str) -> String {
    let raw: Vec<char> = line.chars().collect();
    let all: Vec<char> = raw.iter().map(|c| digit(*c)).collect();
    let mut out = String::with_capacity(line.len());
    let mut n = 0;
    while n < all.len() {
        let c = all[n];
        let before = n.checked_sub(1).map(|n| all[n]);
        let inside = before.is_some_and(char::is_alphanumeric);
        // `#205`, `Z-12` and `v1.2.0` go on up to the next space, and what stands behind it is another number.
        let behind = match before {
            Some('.') => true,
            Some('-' | '#') => !matches!(c, '+' | '(' | '0'),
            _ => false,
        };
        let starts = c.is_ascii_digit()
            || matches!(c, '+' | '(') && {
                let mut near = all[n + 1..].iter().take(8);
                let next = near.find(|c| !matches!(c, ' ' | '('));
                next.is_some_and(|c| c.is_ascii_digit() || *c == '+')
            };
        // `A123456789B` is the number of a patient. A shorter one next to a letter is a version or an ID.
        if c.is_ascii_digit() && !before.is_some_and(|c| c.is_ascii_digit()) {
            let run = all[n..].iter().take_while(|c| c.is_ascii_digit()).count();
            let goes_on = all.get(n + run).is_some_and(|c| c.is_alphanumeric());
            if run >= 9 && (inside || goes_on) {
                out.push_str(NUMBER);
                n += run;
                continue;
            }
        }
        if inside || !starts {
            out.push(raw[n]);
            n += 1;
            continue;
        }
        if let Some(end) = day(&all[n..]) {
            out.extend(&raw[n..n + end]);
            n += end;
            continue;
        }
        let part = |c: char| c.is_ascii_digit() || "+-./()".contains(c) || c == ' ' && !behind;
        let mut end = n;
        while end < all.len()
            && part(all[end])
            && !(end > n && all[end - 1] == ' ' && day(&all[end..]).is_some())
        {
            end += 1;
        }
        while end > n && !all[end - 1].is_ascii_digit() {
            end -= 1;
        }
        // The last group belongs to the word that goes on: `12 34 5th`.
        while end > n && all.get(end).is_some_and(|c| c.is_alphanumeric()) {
            end -= 1;
            while end > n && all[end - 1].is_ascii_digit() {
                end -= 1;
            }
            while end > n && !all[end - 1].is_ascii_digit() {
                end -= 1;
            }
        }
        let run = &all[n..end.max(n)];
        let digits = run.iter().filter(|c| c.is_ascii_digit()).count();
        let whole = run.iter().all(char::is_ascii_digit);
        let calls = matches!(run.first(), Some('+' | '(' | '0'));
        let private = digits >= 7 && (!whole || calls) || digits >= 9;
        if private {
            out.push_str(NUMBER);
            n = end;
            continue;
        }
        // Up to the end of this group, so that the next one is looked at on its own.
        out.push(raw[n]);
        n += 1;
        while n < all.len() && all[n].is_ascii_digit() && c.is_ascii_digit() {
            out.push(raw[n]);
            n += 1;
        }
    }
    out
}
/// How long the day or the time at the start is: `2026-12-30`, `30.12.2026`, `12:03:11`.
fn day(all: &[char]) -> Option<usize> {
    let fits = |form: &str| {
        let same = |(f, c): (char, &char)| {
            if f == '0' {
                c.is_ascii_digit()
            } else {
                f == *c
            }
        };
        let length = form.len();
        (all.len() >= length
            && form.chars().zip(all).all(same)
            && !all.get(length).is_some_and(char::is_ascii_digit))
        .then_some(length)
    };
    let year = |at: usize| matches!(all.get(at..at + 2), Some(['1', '9'] | ['2', '0']));
    fits("0000-00-00").filter(|_| year(0)).or_else(|| {
        let german = fits("00.00.0000").filter(|_| year(6));
        german
            .or_else(|| fits("00:00:00"))
            .or_else(|| fits("00:00"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use tear_pbt::prelude::*;

    /// Put together here, so that nobody takes this file for one that has a key.
    fn key() -> String {
        ["sk", "live", "A1b2C3d4E5f6G7h8I9j0"].join("_")
    }
    #[test]
    fn a_client_keeps_the_name_that_goes_along() {
        for (_, shown) in CLIENTS {
            assert_eq!(client(shown), Some(*shown));
        }
        assert_eq!(client("claude-code"), Some("Claude Code"));
        assert_eq!(client("Codex of Mia Moe"), Some("Codex"));
        assert_eq!(client("Mia Moe"), None);
    }
    /// The app shows the text that goes out, and the server goes over it once more.
    #[tear_pbt::test]
    fn a_second_look_changes_nothing() {
        const PIECES: [&str; 40] = [
            "The board",
            "password",
            "=",
            ":",
            "\"",
            "hunter2",
            "mia",
            "@",
            "example.com",
            "/",
            "\\",
            "C:",
            "home",
            "+49 170 1234567",
            "https://",
            "ä",
            "\u{200b}",
            "Bearer",
            "a.pdf",
            "[removed]",
            "x9f8a7b6c5d4e3f2",
            "\n",
            ".",
            "-",
            "1",
            "(",
            "at",
            ")",
            "İ",
            "€",
            "„",
            "“",
            "：",
            "＝",
            "😀",
            "ist",
            "#",
            "123456789",
            "0170",
            "2026-12-30",
        ];
        property(
            gens::vec(
                gens::tuple((gens::usize_range(0..=PIECES.len() - 1), gens::bool())),
                0..=12,
            ),
            |_, words| {
                let gap = |on: &bool| if *on { " " } else { "" };
                let text: String = words
                    .iter()
                    .flat_map(|(w, s)| [PIECES[*w], gap(s)])
                    .collect();
                let once = scrub(&text);
                assert_eq!(scrub(&once), once, "{text:?}");
            },
        )
        .runs(20_000)
        .check();
    }
    #[test]
    fn what_is_private_does_not_go_out() {
        let key = key();
        for (text, private) in [
            ("write to mia@example.com now", "mia"),
            ("write to mia (at) example (dot) com now", "example"),
            ("mia [at] example.com", "example"),
            ("mia＠example。com", "mia"),
            ("m\u{200b}ia@exa\u{ad}mple.com", "example"),
            ("ssh root@buero-server died", "buero"),
            ("<Mia.Moe+x@example.co.uk>", "Moe"),
            ("see https://crm.example.com/c/mia-moe?x=1", "mia"),
            ("see crm.example.com/c/mia-moe", "mia"),
            ("example.com is down", "example"),
            ("buero-server:8080 is down", "buero"),
            ("db.prod.mueller.systems is down", "mueller"),
            ("192.168.17.4 is down", "168"),
            ("fe80::1ff:fe23:4567:890a is down", "fe23"),
            ("password=hunter2", "hunter2"),
            ("password: hunter", "hunter"),
            ("Passwort : Sommer", "Sommer"),
            ("Kennwort lautet Sommer2026!", "Sommer"),
            ("my password is hunter2.", "hunter2"),
            ("{\"password\": \"two words\"}", "words"),
            ("{\"password\":\"two words\",\"x\":1}", "words"),
            ("mysql --password hunter -h x", "hunter"),
            ("DB_PASSWORD=\"a b c\"", "b c"),
            ("api-key = abc", "abc"),
            ("Authorization: Bearer abcdefgh", "abcdefgh"),
            ("Authorization: Basic bWlhOm1vZQ==", "bWlh"),
            ("sent bearer abcd1234efgh", "abcd1234"),
            ("PIN: 4711", "4711"),
            ("token x9f8a7", "x9f8a7"),
            ("it has 7f3c9a1be2d44c0f8a55 inside", "7f3c9a"),
            ("aB3dE6gH9kL2", "aB3"),
            ("/home/mia/Dr Mia Moe/letter.pdf broke", "Moe"),
            ("~/clients/moe", "moe"),
            ("C:\\Users\\Mia Moe\\Desktop\\x.txt broke", "Moe"),
            ("\"C:\\Users\\Mia\\A B C D E F\" broke", "D E"),
            ("\\\\server\\share\\moe", "moe"),
            ("clients/moe/notes", "moe"),
            ("clients/moe.md", "moe"),
            ("file=/home/moe", "moe"),
            ("Rechnung_Moe.PDF fails", "Moe"),
            ("call +49 170 1234567", "170"),
            ("call (030) 123 45 67", "123"),
            ("call 0170/1234567", "123"),
            ("patient #123456789 is gone", "2345"),
            ("patient Z-123456789 is gone", "2345"),
            ("patient no.123456789 is gone", "2345"),
            ("patient *123456789* is gone", "2345"),
            ("patient A123456789 is gone", "2345"),
            ("patient A123456789B is gone", "2345"),
            ("patient 123456789B is gone", "2345"),
            ("patient A١٢٣٤٥٦٧٨٩B is gone", "٢٣"),
            ("patient A12345678٩B is gone", "2345"),
            ("call +٤٩ ١٧٠ ١٢٣٤٥٦٧", "١٢٣"),
            ("call ०१७० १२३४५६७", "१२३"),
            ("call #٠١٧٠ ١٢٣٤٥٦٧", "١٢٣"),
            ("call ٠٣٠١٢٣٤٥", "١٢٣"),
            ("patient +49 123456789B is gone", "2345"),
            ("call #0170 1234567", "123"),
            ("call #49 170 1234567", "123"),
            ("call tel-0170 1234567", "123"),
            ("call #170-1234567", "123"),
            ("card 4111 1111 1111 1111", "4111"),
            ("DE89 3704 0044 0532 0130 00", "3704"),
            ("DE89370400440532013000", "3704"),
            ("record 0190a1b2-0000-7000-8000-00000000beef", "beef"),
            ("postgres://zack:hunter2@db/x", "hunter2"),
            (&format!("it says {key}"), "A1b2"),
            (
                &format!("it\u{200d} says {}\u{200b}{}", &key[..10], &key[10..]),
                "C3d4",
            ),
            (
                "-----BEGIN RSA PRIVATE KEY-----\nabc\ndef\n-----END RSA PRIVATE KEY-----",
                "def",
            ),
        ] {
            let out = scrub(text);
            assert!(!out.contains(private), "{text:?} -> {out:?}");
            assert_eq!(scrub(&out), out, "{text:?}");
        }
    }
    #[test]
    fn what_helps_stays() {
        for text in [
            "The board flickers after issue.update, and stale_revision comes back.",
            "Since 1.1.0 the window is 1920x1080 and/or smaller. It took 12:03:11.",
            "On 2026-12-30 12:03 and on 30.12.2026 it showed 1234 issues.",
            "Z-12 2026-12-30 12:03, #205 2026-12-30, and #1234 with 1.2.0 on v1.100.1-rc.2 (4567).",
            "Z-123 cannot be opened. Cmd+Enter does nothing, neither does E.",
            "Das Passwort-Feld ist leer. Mein Passwort ist falsch, sagt Zack.",
            "The key is gone. The password is not accepted.",
            "Error: `invalid_transition` (409) at 100 % zoom, see @mia",
            "It is a Donaudampfschifffahrtsgesellschaftskapitän.",
            "First line.\n\n- one\n- two",
            "Emoji 👍🏽 and “quotes” stay, 50 000 rows too.",
            "It shows ١٢ of ٣٤ rows, 20 m² and 1½ hours.",
            "On ٢٠٢٦-١٢-٣٠ at ١٢:٠٣ it showed ١٢٣٤ issues.",
        ] {
            assert_eq!(scrub(text), text);
        }
        assert_eq!(scrub("a\r\n\r\n\r\n\r\nb  \n"), "a\n\nb");
        assert_eq!(
            scrub("Mail (mia@example.com), then /tmp/a.b."),
            "Mail ([address]), then [path]."
        );
    }
    #[test]
    fn one_name_written_in_two_ways_compares_as_one() {
        for (one, other) in [
            ("Olga Moe-Ünal", "olga  MOE-U\u{308}NAL"),
            ("Ana\u{a0}Jose\u{301}", "ana josé"),
            ("Kim O\u{2019}Moe", "Kim O'Moe"),
            ("Mia Moe\u{2011}Groß", "MIA MOE-GROSS"),
            ("Mia Groß", "MIA GROẞ"),
            ("Ｍｉａ\tMo\u{ad}e", "mia moe"),
            (
                "Mia\u{200b} O'Moe-Li & Co. (X)",
                " mia  o'moe-LI & CO. (x) ",
            ),
        ] {
            assert_eq!(comparable(one), comparable(other), "{one}");
        }
        assert_ne!(comparable("Mia Moe"), comparable("Mia Möe"));
    }
    /// What is taken out can make a text shorter and longer.
    #[test]
    fn a_text_that_does_not_fit_is_refused_and_never_cut() {
        let fits = "ä".repeat(LONGEST);
        assert_eq!(outgoing(&fits), Ok(fits.clone()));
        let long = [
            format!("{fits}ä"),
            "a@b ".repeat(400),
            "a".repeat(5_000_000),
        ];
        for text in long {
            assert_eq!(outgoing(&text), Err(ErrorCode::InvalidInput));
        }
        // As it was written it counts too, on every way into the server.
        let link = |length: usize| format!("https://{}", "a".repeat(length - 8));
        assert_eq!(outgoing(&link(LONGEST)).as_deref(), Ok(LINK));
        for text in [link(LONGEST + 1), format!("{fits}\n")] {
            assert_eq!(outgoing(&text), Err(ErrorCode::InvalidInput));
        }
    }
    /// A text can be made to be slow. Twice as long may take about twice as long, and not four times.
    #[test]
    fn a_hostile_text_takes_no_longer() {
        let pieces = [
            "(", "[", "( ", "(a", "(at", "(at ", "<(", "1(", "+", "\"", "\"a ", "/", "=", ":",
            "a=", "@", ".", "-", "1 ", "pw ", "[removed",
        ];
        for piece in pieces {
            let text = |length: usize| piece.repeat(length / piece.len());
            let _ = outgoing(&text(LONGEST));
            let start = std::time::Instant::now();
            // Far more than a server lets in.
            let _ = outgoing(&text(8 * 1024 * 1024));
            let _ = addresses(&text(1024 * 1024));
            let took = start.elapsed();
            assert!(took.as_secs() < 5, "{piece:?} took {took:?}");
        }
    }
    #[test]
    fn nothing_of_a_program_goes_along_that_is_not_on_a_list() {
        let at = chrono::Utc
            .with_ymd_and_hms(2026, 12, 30, 12, 3, 11)
            .unwrap();
        let step = |op: &str, outcome: &str| FeedbackStep {
            op: op.into(),
            outcome: outcome.into(),
            at,
        };
        let server = FeedbackServer {
            version: "1.1.0".into(),
            commit: Some("cc91b863b0123456789012345678901234567890".into()),
        };
        let about = FeedbackAbout {
            surface: Surface::Mcp,
            version: Some("1.1.0".into()),
            commit: None,
            os: Some("macos".into()),
            arch: Some("aarch64".into()),
            client: Some("claude-code/2 mia".into()),
            recent: Some(vec![
                step("issue.update", "stale_revision"),
                step("mia.moe", "ok"),
                step("saved.add", "ok"),
                step("issue.get", "Mia"),
            ]),
        };
        let shown = "MCP 1.1.0, Claude Code, macOS aarch64\nServer 1.1.0 (cc91b863b)\n2026-12-30 12:03:11 UTC  issue.update  stale_revision";
        assert_eq!(details(Some(&about), &server, vec![]), shown);
        let wrong = FeedbackAbout {
            version: Some("mia@example.com".into()),
            commit: Some("/home/mia".into()),
            os: Some("mias-laptop".into()),
            arch: Some("mia".into()),
            client: Some("Mias tool".into()),
            recent: None,
            ..about
        };
        let shown = "MCP\nServer 1.1.0 (cc91b863b)\n2026-12-30 12:03:11 UTC  issue.get  ok";
        assert_eq!(
            details(
                Some(&wrong),
                &server,
                vec![step("issue.get", "ok"), step("x", "ok")]
            ),
            shown
        );
        for (version, good) in [
            ("1.2.3-rc.1", true),
            ("1.2.3-dev", true),
            ("1.2", false),
            ("1.2.3-mia", false),
            ("1.2.3 x", false),
        ] {
            assert_eq!(is_version(version), good, "{version}");
        }
    }
}
