//! Cmd K, the entries of a right-click and the shortcuts sheet: three readers of the same rows.
//!
//! What stands on screen is kept in [`Local`] and changes only when a letter is typed. News from
//! the workspace never touch it, and an answer of the server joins below. So no row moves under the
//! pointer, and Enter always runs the row the person saw.
use super::*;
use crate::actions::{self, On, Row};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// A row that runs something, or a line that only says something.
pub type PalRow = Result<PalItem, Line>;
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// Above a group.
    Title(String),
    /// Gray, below everything.
    Note(&'static str),
}
#[derive(Clone, Debug)]
pub struct PalItem {
    /// `id` of the row, or `issue:<id>`. What "used last" remembers. Empty: not worth it.
    pub id: String,
    pub glyph: Glyph,
    pub text: String,
    pub number: String,
    pub draft: bool,
    /// Rune spelling.
    pub keys: &'static str,
    pub act: Act,
    /// Not empty: opens in the same window instead of running `act`.
    pub more: Vec<Row>,
    /// Where it stands, for a fact its page. Gray, at the right edge.
    pub place: String,
    /// The sentence the server found, what matched between `**`.
    pub excerpt: String,
}

/// Every action of this part. `Act::Palette` carries it.
#[derive(Clone, Debug)]
pub enum Do {
    /// Out of a submenu.
    Back,
    /// A page with its facts open.
    Facts(String),
    /// Text for the clipboard, and what the toast says. `State::run` copies it.
    Copy(String, &'static str),
}

/// What this part remembers while the window is open.
#[derive(Clone, Debug, Default)]
pub struct Local {
    /// The rows of what Cmd K was opened on, under its name. On a project page the project follows.
    own: Vec<(String, Vec<Row>)>,
    /// Places, settings and commands.
    all: Vec<Row>,
    /// Open submenus, outermost first.
    path: Vec<Crumb>,
    /// What is on screen, and the text it belongs to.
    shown: Option<(String, Vec<PalRow>)>,
    /// Number and title of every issue ready to compare, and the state of the data they are from.
    hay: Vec<Hay>,
    hay_of: Option<u64>,
    /// Nothing here matches the text.
    none: bool,
    /// What the server found that is not above already.
    found: Vec<PalItem>,
    /// When to ask, and the question that is on its way.
    due: Option<f64>,
    token: Option<Token>,
    /// The server did not answer, so this device is all there is.
    alone: bool,
    /// Used last, newest first, and the workspace it belongs to.
    used: Vec<String>,
    used_in: Option<String>,
}
/// Number, a space and the title, folded. The title begins at `.1`.
type Hay = (String, usize);
fn hay(i: &Issue) -> Hay {
    let mut text = String::with_capacity(i.title.len() + 8);
    fold_into(&mut text, i.number());
    text.push(' ');
    let title = text.len();
    fold_into(&mut text, &i.title);
    (text, title)
}
#[derive(Clone, Debug)]
struct Crumb {
    name: String,
    rows: Vec<Row>,
    /// Where Backspace goes back to.
    text: String,
    sel: usize,
}

/// The server is asked this long after the last letter.
const PAUSE: f64 = 0.15;
const REMEMBER: usize = 20;
/// Every row needs an id of its own. More agents than this never hold one key at a time.
const HOLDERS: [&str; 6] = [
    "key.revoke.1",
    "key.revoke.2",
    "key.revoke.3",
    "key.revoke.4",
    "key.revoke.5",
    "key.revoke.6",
];
/// Rows per group while typing.
const MOST: usize = 6;

/// The rows for right-click, Cmd K and keys.
pub fn rows(s: &State, on: &On) -> Vec<Row> {
    let row = |id, group, name: &str, act| Row {
        id,
        name: name.into(),
        words: &[],
        keys: None,
        group,
        danger: false,
        act,
        more: vec![],
    };
    match on {
        On::Nothing => everywhere(s, &row),
        On::Page(id) => {
            let shown = s.screen == Screen::Wiki && s.page == *id;
            let some = s.db.page(id).is_some_and(|p| !p.facts.is_empty());
            let act = if shown {
                Act::Jump("facts")
            } else {
                Act::Palette(Do::Facts(id.clone()))
            };
            some.then(|| row("page.facts", 0, "Timeline and facts", act))
                .into_iter()
                .collect()
        }
        On::View(id) => {
            let view = s.db.views.iter().find(|v| v.id == *id);
            view.map(|v| row("view.open", 0, "Open", Act::View(v.name.clone())))
                .into_iter()
                .collect()
        }
        On::Agent(id) => {
            let mut v = vec![];
            if let Some(i) = s.db.agent(id).and_then(|a| s.db.issue(&a.on)) {
                let name = format!("Open {}", i.number());
                v.push(row("agent.issue", 0, &name, Act::Open(i.id.clone())));
            }
            // Asks once more on the row itself: access taken away does not come back with Undo.
            v.push(Row {
                words: &["disconnect", "remove", "entfernen", "zugriff"],
                danger: true,
                ..row(
                    "agent.revoke",
                    9,
                    "Revoke access",
                    Act::Sure(Some(format!("a:{id}"))),
                )
            });
            v
        }
        On::Key(id) => {
            let name = id.rsplit('/').next().unwrap_or(id);
            let copy = Act::Palette(Do::Copy(name.into(), "Name copied"));
            let mut v = vec![row("key.name", 3, "Copy name", copy)];
            let held: Vec<&Lease> = s.db.leases.iter().filter(|l| l.key == name).collect();
            let sure = |l: &Lease| Act::Sure(Some(format!("l:{}", l.id)));
            match &held[..] {
                [] => {}
                [l] => v.push(Row {
                    danger: true,
                    ..row(
                        "key.revoke",
                        9,
                        &format!("Revoke for {}", s.db.name(&l.who)),
                        sure(l),
                    )
                }),
                many => v.push(Row {
                    more: HOLDERS
                        .into_iter()
                        .zip(many)
                        .map(|(id, l)| Row {
                            danger: true,
                            ..row(id, 9, s.db.name(&l.who), sure(l))
                        })
                        .collect(),
                    ..row("key.revoke", 9, "Revoke for", sure(many[0]))
                }),
            }
            v
        }
        _ => vec![],
    }
}

/// Places, settings and what can be started from any screen.
fn everywhere(s: &State, row: &dyn Fn(&'static str, u8, &str, Act) -> Row) -> Vec<Row> {
    let key = |keys, words, r: Row| Row {
        keys: Some(keys),
        words,
        ..r
    };
    let word = |words, r: Row| Row { words, ..r };
    let go = |id, name: &str, to| row(id, 0, name, Act::Go(to));
    let mut v = vec![
        key(
            "g i",
            &["questions", "eingang"],
            go("go.inbox", "Go to Inbox", Screen::Inbox),
        ),
        key(
            "g m",
            &["meine aufgaben"],
            go("go.my", "Go to My Issues", Screen::My),
        ),
        key(
            "g a",
            &["alle aufgaben", "backlog"],
            go("go.issues", "Go to All Issues", Screen::Issues),
        ),
        key(
            "g p",
            &["projekte"],
            go("go.projects", "Go to Projects", Screen::Projects),
        ),
        key(
            "g v",
            &["ansichten", "filter"],
            go("go.views", "Go to Views", Screen::Views),
        ),
        key(
            "g w",
            &["pages", "facts", "wissen"],
            go("go.wiki", "Go to Wiki & Memory", Screen::Wiki),
        ),
        key(
            "g k",
            &["schlüssel", "agenten"],
            go("go.agents", "Go to Agents & Vault", Screen::Agents),
        ),
        word(
            &["keys", "secrets", "schlüssel", "tresor"],
            row("go.vault", 0, "Go to Vault", Act::OpenVault),
        ),
    ];
    if s.screen != Screen::Projects || s.proj.is_some() || s.ptab != PTab::Roadmap {
        v.push(word(
            &["timeline", "zeitplan"],
            row(
                "go.roadmap",
                0,
                "Go to Roadmap",
                Act::ProjectTab(PTab::Roadmap),
            ),
        ));
    }
    if s.can_undo() {
        v.push(key(
            "z",
            &["rückgängig", "back"],
            row("undo", 1, "Undo", Act::Undo { sure: false }),
        ));
    }
    v.push(key(
        "shift+v",
        &["settings", "dark", "light", "farbe", "einstellungen"],
        row("look", 1, "Theme and accent", Act::ThemePicker),
    ));
    let ids = ["look.light", "look.dark", "look.black", "look.glass"];
    let themes = ids.into_iter().zip(Theme::ALL);
    let themes = themes.map(|(id, t)| row(id, 1, t.name(), Act::Theme(t)));
    v.push(Row {
        more: themes.collect(),
        ..row("look.theme", 1, "Theme", Act::ThemePicker)
    });
    let ids = [
        "look.steel",
        "look.ember",
        "look.cobalt",
        "look.emerald",
        "look.indigo",
    ];
    let accents = ids.into_iter().zip(Accent::ALL);
    let accents = accents.map(|(id, a)| row(id, 1, a.name(), Act::Accent(a)));
    v.push(Row {
        more: accents.collect(),
        ..row("look.accent", 1, "Accent", Act::ThemePicker)
    });
    let sounds = if s.sounds {
        "Turn sounds off"
    } else {
        "Turn sounds on"
    };
    v.push(word(
        &["quiet", "mute", "töne", "stumm"],
        row("look.sounds", 1, sounds, Act::Sounds),
    ));
    let side = if s.mini {
        "Show sidebar"
    } else {
        "Hide sidebar"
    };
    v.push(key(
        "[",
        &["seitenleiste"],
        row("look.sidebar", 1, side, Act::Mini),
    ));
    v.push(key(
        "?",
        &["help", "hilfe", "tasten"],
        row("help.keys", 1, "Keyboard shortcuts", Act::Shortcuts),
    ));
    v.push(key(
        "c",
        &["create", "add", "task", "neue aufgabe", "ticket"],
        row("issue.new", 2, "New issue", Act::New(String::new())),
    ));
    v.push(word(
        &["create", "add", "neues projekt"],
        row("project.new", 2, "New project", Act::NewProject),
    ));
    if s.proj.is_some() {
        let r = row(
            "contact.new",
            2,
            "Add contact",
            Act::Contact(ContactAct::Start),
        );
        let words = &["person", "customer", "kunde", "kontakt"];
        v.push(if s.on_contacts() {
            key("n", words, r)
        } else {
            word(words, r)
        });
    }
    v.push(word(
        &["agent", "mcp", "verbinden"],
        row("agent.prompt", 3, "Copy connect prompt", Act::CopyPrompt),
    ));
    if s.live.is_some() {
        let act = Act::Palette(Do::Copy(EXPORT.into(), "Command copied"));
        v.push(word(
            &["backup", "download", "sicherung", "exportieren"],
            row("export", 3, "Export workspace…", act),
        ));
        return v;
    }
    if s.demo {
        v.push(word(
            &["connect", "server", "workspace", "anmelden"],
            row("connect", 2, "Sign in", Act::SignIn),
        ));
    }
    v.extend([
        row(
            "demo.offline",
            8,
            "Demo: toggle offline state",
            Act::ToggleOffline,
        ),
        row(
            "demo.reset",
            8,
            "Demo: reset the sample data",
            Act::ResetDemo,
        ),
    ]);
    v
}
/// What `Export workspace…` copies. Runs in the person's own terminal, as the person.
pub const EXPORT: &str = "zack export ~/zack-backup";

// ── Right-click ────────────────────────────────────────────────────────────

/// One line of a right-click menu. `actions::menu` turns it into an entry of the system's menu.
#[derive(Clone, Debug)]
pub enum Entry {
    /// Says what the menu is about. Cannot be picked.
    Head(String),
    Line,
    Act {
        name: String,
        keys: Option<&'static str>,
        danger: bool,
        act: Act,
    },
    More(String, Vec<Entry>),
}
/// The rows of `on` as a menu: groups become lines, `more` a submenu.
pub fn entries(s: &State, on: &On) -> Vec<Entry> {
    fn list(rows: Vec<Row>, out: &mut Vec<Entry>) {
        let mut group = None;
        for r in rows {
            if group.is_some_and(|g| g != r.group) {
                out.push(Entry::Line);
            }
            group = Some(r.group);
            out.push(if r.more.is_empty() {
                Entry::Act {
                    name: r.name,
                    keys: r.keys,
                    danger: r.danger,
                    act: r.act,
                }
            } else {
                let mut inner = vec![];
                list(r.more, &mut inner);
                Entry::More(r.name, inner)
            });
        }
    }
    let rows = actions::rows(s, on);
    let mut out = vec![];
    if let On::Issues(ids) = on
        && ids.len() > 1
        && !rows.is_empty()
    {
        out.push(Entry::Head(s.heading(on)));
        out.push(Entry::Line);
    }
    list(rows, &mut out);
    out
}

// ── Matching ───────────────────────────────────────────────────────────────

/// Lower case without accents, so "loschen" finds "Löschen".
fn fold_into(out: &mut String, s: &str) {
    if s.is_ascii() {
        let at = out.len();
        out.push_str(s);
        out[at..].make_ascii_lowercase();
        return;
    }
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'ß' => out.push_str("ss"),
            _ => out.push(match c {
                'ä' | 'à' | 'á' | 'â' | 'å' | 'ã' => 'a',
                'ö' | 'ò' | 'ó' | 'ô' | 'õ' | 'ø' => 'o',
                'ü' | 'ù' | 'ú' | 'û' => 'u',
                'é' | 'è' | 'ê' | 'ë' => 'e',
                'í' | 'ì' | 'î' | 'ï' => 'i',
                'ç' => 'c',
                'ñ' => 'n',
                c => c,
            }),
        }
    }
}
fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    fold_into(&mut out, s);
    out
}

/// What was typed, ready to compare.
struct Query {
    text: String,
    /// The digits of `12`, `z-12` or `Z-12`.
    number: Option<String>,
}
impl Query {
    fn new(raw: &str) -> Self {
        let text = fold(raw.trim());
        let digits = text.strip_prefix("z-").unwrap_or(&text);
        let number = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
        Self {
            number: number.then(|| digits.to_string()),
            text,
        }
    }
    fn words(&self) -> impl Iterator<Item = &str> {
        self.text.split_whitespace()
    }
    /// 1 begins like this, 2 every word begins a word, 3 every word is somewhere inside.
    fn class(&self, hay: &str) -> Option<u8> {
        let mut begins = true;
        for w in self.words() {
            let mut at = hay.match_indices(w).peekable();
            at.peek()?;
            begins &= at.any(|(i, _)| {
                let before = hay[..i].chars().next_back();
                before.is_none_or(|c| !c.is_alphanumeric())
            });
        }
        Some(match begins {
            true if hay.starts_with(&self.text) => 1,
            true => 2,
            false => 3,
        })
    }
    fn score(&self, hay: &str) -> i32 {
        rune_headless::score_combobox_match(&self.text, hay).unwrap_or(0)
    }
}
/// Order inside a group: how it matches, what was used recently, open before done, Rune's score.
type Rank = (u8, usize, bool, std::cmp::Reverse<i32>);
struct Best<T>(Vec<((Rank, usize), T)>);
impl<T> Best<T> {
    fn new() -> Self {
        Self(vec![])
    }
    fn add(&mut self, rank: Rank, x: T) {
        self.0.push(((rank, self.0.len()), x));
    }
    /// The best class in here and the first `n`, finished with `f`.
    fn take(mut self, n: usize, f: impl Fn(T) -> PalItem) -> (u8, Vec<PalItem>) {
        // One letter finds thousands. Only the first few are put in order.
        if self.0.len() > n {
            self.0.select_nth_unstable_by_key(n, |x| x.0);
            self.0.truncate(n);
        }
        self.0.sort_unstable_by_key(|x| x.0);
        let class = self.0.first().map_or(u8::MAX, |x| x.0.0.0);
        (class, self.0.into_iter().map(|x| f(x.1)).collect())
    }
}

/// The mark in front of an action.
fn mark(r: &Row) -> Glyph {
    match &r.act {
        Act::Status(_, s) if r.more.is_empty() => Glyph::Ring(*s),
        Act::Priority(_, p) if r.more.is_empty() => Glyph::Prio(*p),
        Act::Assign(_, w) if r.more.is_empty() => Glyph::Badge(w.clone()),
        Act::Go(to) => Glyph::Icon(match to {
            Screen::Inbox => &icons::INBOX,
            Screen::My => &icons::USER,
            Screen::Issues => &icons::ISSUES,
            Screen::Projects => &icons::PROJECT,
            Screen::Views => &icons::VIEWS,
            Screen::Wiki => &icons::WIKI,
            Screen::Agents => &icons::PLUG,
        }),
        Act::OpenVault => Glyph::Icon(&icons::KEY),
        Act::ProjectTab(_) => Glyph::Icon(&icons::CAL2),
        Act::Undo { .. } => Glyph::Icon(&icons::UNDO),
        Act::ThemePicker | Act::Theme(_) | Act::Accent(_) | Act::Sounds => {
            Glyph::Icon(&icons::PALETTE)
        }
        Act::Mini => Glyph::Icon(&icons::PANEL),
        Act::Shortcuts => Glyph::Icon(&icons::CMD),
        Act::Contact(_) => Glyph::Icon(&icons::USERS),
        Act::CopyPrompt | Act::CopyLink(_) | Act::Palette(Do::Copy(..)) => {
            Glyph::Icon(&icons::COPY)
        }
        Act::SignIn => Glyph::Icon(&icons::PLUG),
        _ => Glyph::Icon(match r.id.rsplit('.').next().unwrap_or_default() {
            "open" | "issue" => &icons::RIGHT,
            "status" => return Glyph::Ring(St::Todo),
            "priority" => &icons::SIGNAL,
            "assign" => &icons::USER,
            "move" => &icons::PROJECT,
            "labels" => &icons::TAG,
            "due" | "day" | "days" => &icons::CALENDAR,
            "milestone" => &icons::MILESTONE,
            "cycle" => &icons::CYCLE,
            "parent" | "unparent" | "sub" => &icons::SUB,
            "blocks" | "blocked_by" => &icons::BLOCK,
            "private" => &icons::LOCK,
            "approve" => &icons::CHECK,
            "archive" | "discard" | "revoke" => &icons::X,
            "facts" => &icons::WIKI,
            _ => match r.group {
                2 => &icons::PLUS,
                3 => &icons::COPY,
                _ => return Glyph::None,
            },
        }),
    }
}
fn plain(glyph: Glyph, text: &str, act: Act) -> PalItem {
    PalItem {
        id: String::new(),
        glyph,
        text: text.into(),
        number: String::new(),
        draft: false,
        keys: "",
        act,
        more: vec![],
        place: String::new(),
        excerpt: String::new(),
    }
}
fn action(r: &Row) -> PalItem {
    PalItem {
        id: r.id.into(),
        keys: r.keys.unwrap_or_default(),
        more: r.more.clone(),
        ..plain(mark(r), &r.name, r.act.clone())
    }
}
fn issue(i: &Issue) -> PalItem {
    let id = i.remote.as_ref().map_or(&i.id, |r| &r.id);
    PalItem {
        id: format!("issue:{id}"),
        number: i.number().into(),
        draft: i.draft,
        ..plain(Glyph::Ring(i.st), &i.title, Act::Open(i.id.clone()))
    }
}
/// The excerpt as it is read, without the marks around what matched.
fn read(excerpt: &str) -> String {
    excerpt.replace("**", "")
}

impl State {
    pub(super) fn palette(&mut self, act: Do) {
        match act {
            Do::Back => {
                let Some(c) = self.palette.path.pop() else {
                    return;
                };
                self.query = TextEdit::new(c.text);
                self.palette_fill();
                self.ov = Some(Overlay::Palette { sel: c.sel });
            }
            Do::Facts(page) => {
                self.apply(Act::OpenPage(page));
                self.facts = true;
                self.scene_scroll = Some("facts");
            }
            Do::Copy(_, said) => self.say(said, ToastAct::None),
        }
    }

    pub(super) fn open_palette(&mut self) {
        self.palette_remembered();
        let here = actions::current(self);
        let project = self
            .proj
            .clone()
            .filter(|_| self.screen == Screen::Projects);
        let project = project.map(On::Project).filter(|p| *p != here);
        let own = [Some(here), project]
            .into_iter()
            .flatten()
            .filter(|on| *on != On::Nothing)
            .map(|on| (self.heading(&on), actions::rows(self, &on)))
            .collect();
        let used = std::mem::take(&mut self.palette.used);
        self.palette = Local {
            own,
            all: actions::rows(self, &On::Nothing),
            used,
            used_in: self.palette.used_in.take(),
            ..Local::default()
        };
        self.query.clear();
        self.team = false;
        self.ov = Some(Overlay::Palette { sel: 0 });
        self.palette_fill();
    }

    /// What an action is about, as a person says it.
    pub fn heading(&self, on: &On) -> String {
        let d = &self.db;
        let find = |x: Option<&str>, id: &str| x.unwrap_or(id).to_string();
        match on {
            On::Issues(ids) => match &ids[..] {
                [id] => d.issue(id).map_or(id.clone(), |i| {
                    if i.draft {
                        i.title.clone()
                    } else {
                        format!("{} {}", i.id, i.title)
                    }
                }),
                many => format!("{} issues", many.len()),
            },
            On::Project(id) => find(d.project(id).map(|p| &*p.name), id),
            On::Milestone(id) => {
                let mut all = d
                    .projects
                    .iter()
                    .flat_map(|p| p.ms.iter().chain(&p.undated));
                find(all.find(|m| m.id == *id).map(|m| &*m.name), id)
            }
            On::Cycle(id) => find(d.cycles.iter().find(|c| c.id == *id).map(|c| &*c.name), id),
            On::View(id) => find(d.views.iter().find(|v| v.id == *id).map(|v| &*v.name), id),
            On::Page(id) => find(d.page(id).map(|p| &*p.name), id),
            On::Agent(id) => d.name(id).to_string(),
            On::Key(id) => id.rsplit('/').next().unwrap_or(id).to_string(),
            On::Line { issue, .. } => self.heading(&On::Issues(vec![issue.clone()])),
            On::Nothing => String::new(),
        }
    }

    // ── What is on screen ──────────────────────────────────────────────────

    /// The rows on screen. Reading them never changes them.
    pub fn results(&self) -> Vec<PalRow> {
        let l = &self.palette;
        let text = self.query.text.trim();
        let (mut out, none) = match &l.shown {
            Some((q, rows)) if q == text => (rows.clone(), l.none),
            // A scene sets the text without typing it.
            _ => self.palette_rows(text),
        };
        let waiting = self.palette_waits();
        if none && let Some(Err(Line::Title(t))) = out.first_mut() {
            *t = if !l.found.is_empty() {
                "Create".into()
            } else if waiting {
                "Searching…".into()
            } else {
                format!("Nothing found for “{text}”")
            };
        }
        if !l.found.is_empty() {
            out.push(Err(Line::Title("In the text".into())));
            out.extend(l.found.iter().cloned().map(Ok));
        }
        if l.alone && !text.is_empty() {
            out.push(Err(Line::Note("Only what is on this device")));
        }
        out
    }
    /// The server was asked, or will be in a moment.
    pub fn palette_waits(&self) -> bool {
        self.palette.due.is_some() || self.palette.token.is_some()
    }
    pub fn result_count(&self) -> usize {
        self.results().iter().filter(|r| r.is_ok()).count()
    }
    /// Names of the open submenus.
    pub fn palette_path(&self) -> impl Iterator<Item = &str> {
        self.palette.path.iter().map(|c| &*c.name)
    }

    fn palette_ready(&self) -> bool {
        let l = &self.palette;
        l.hay_of == Some(self.db.stamp.0) && l.hay.len() == self.db.issues.len()
    }
    /// Puts the rows for the text on screen. The only place where rows may move.
    fn palette_fill(&mut self) {
        let text = self.query.text.trim().to_string();
        if !self.palette_ready() {
            self.palette.hay = self.db.issues.iter().map(hay).collect();
            self.palette.hay_of = Some(self.db.stamp.0);
        }
        let (rows, none) = self.palette_rows(&text);
        let l = &mut self.palette;
        // What the server found for the letters before stays as long as it still fits, so the list
        // does not jump with every letter.
        let q = Query::new(&text);
        let above: HashSet<&str> = rows.iter().flatten().map(|i| &*i.id).collect();
        l.found.retain(|f| {
            !text.is_empty()
                && !above.contains(&*f.id)
                && q.class(&fold(&format!("{} {}", f.text, read(&f.excerpt))))
                    .is_some()
        });
        l.shown = Some((text, rows));
        l.none = none;
        l.due = None;
        l.token = None;
    }
    /// A letter was typed at `now`. Returns when the server will be asked.
    pub fn palette_typed(&mut self, now: f64) -> Option<f64> {
        self.ov = Some(Overlay::Palette { sel: 0 });
        self.palette_fill();
        let long = self.query.text.trim().chars().count() >= 2;
        let l = &mut self.palette;
        if !l.path.is_empty() || self.live.is_none() {
            l.alone = self.offline && l.path.is_empty();
            return None;
        }
        l.alone = self.offline;
        l.due = (long && !self.offline).then_some(now + PAUSE);
        l.due
    }
    /// Runs with every poll of the state: asks when it is time and takes the answer.
    pub(super) fn palette_poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let l = &mut self.palette;
        if !matches!(self.ov, Some(Overlay::Palette { .. })) {
            (l.due, l.token) = (None, None);
            return false;
        }
        // Back online with the same text on screen.
        let long = self.query.text.trim().chars().count() >= 2;
        if l.alone && !self.offline && l.due.is_none() && l.token.is_none() {
            l.alone = false;
            l.due = (long && self.live.is_some()).then_some(now + PAUSE);
        }
        if let Some(due) = l.due {
            if now < due {
                tx.wake_at(due);
                return false;
            }
            l.due = None;
            let query = self.query.text.trim().to_string();
            let kinds = ["issue", "project", "page", "fact", "comment", "contact"];
            let token = self.ask(
                "search",
                json!({"query": query, "kinds": kinds, "limit": 20}),
            );
            self.palette.token = Some(token);
        }
        let Some(token) = self.palette.token else {
            return false;
        };
        let Some(answer) = self.answer(token).cloned() else {
            return false;
        };
        self.palette_answer(answer);
        true
    }
    /// Joins what the server found below what is on screen.
    pub fn palette_answer(&mut self, answer: Result<Value, String>) {
        self.palette.token = None;
        let Ok(answer) = answer else {
            self.palette.alone = true;
            return;
        };
        let mut seen: HashSet<String> =
            self.results().into_iter().flatten().map(|i| i.id).collect();
        for hit in answer["items"].as_array().into_iter().flatten() {
            if self.palette.found.len() >= 8 {
                break;
            }
            if let Some(i) = self.palette_hit(hit)
                && seen.insert(i.id.clone())
            {
                self.palette.found.push(i);
            }
        }
    }
    /// A hit as a row. None if this device cannot open it, for there is no dead entry.
    fn palette_hit(&self, hit: &Value) -> Option<PalItem> {
        let (kind, id) = hit["source"]["ref"].as_str()?.split_once(':')?;
        let title = hit["title"].as_str()?;
        let excerpt = hit["excerpt"].as_str().unwrap_or_default();
        let is = |r: &Option<Remote>| r.as_ref().is_some_and(|r| r.id == id);
        let d = &self.db;
        /// The only one called like this. Two of them could be mixed up.
        fn only<T>(mut all: impl Iterator<Item = T>) -> Option<T> {
            let first = all.next()?;
            all.next().is_none().then_some(first)
        }
        let item = match kind {
            "issue" => issue(d.issues.iter().find(|i| is(&i.remote))?),
            // A comment carries the title of its issue, a fact the title of its page.
            "comment" => issue(only(d.issues.iter().filter(|i| i.title == title))?),
            "project" => project(d.projects.iter().find(|p| is(&p.remote))?),
            "page" => page(d.pages.iter().find(|p| is(&p.remote))?),
            "fact" => {
                let p = only(d.pages.iter().filter(|p| p.name == title))?;
                let text = read(excerpt);
                let part = text.split(" … ").next().unwrap_or_default();
                let f = p.facts.iter().find(|f| f.text.contains(part));
                return Some(f.map_or_else(
                    || PalItem {
                        excerpt: excerpt.into(),
                        ..page(p)
                    },
                    |f| fact(p, f),
                ));
            }
            "contact" => contact(d.contacts.iter().find(|c| is(&c.remote))?),
            _ => return None,
        };
        Some(PalItem {
            excerpt: excerpt.into(),
            ..item
        })
    }

    /// The rows for `text`, and whether nothing was found.
    fn palette_rows(&self, text: &str) -> (Vec<PalRow>, bool) {
        let l = &self.palette;
        let mut out: Vec<PalRow> = vec![];
        let title = |t: &str| Err(Line::Title(t.into()));
        // The name of a submenu stands in the field already, so its rows have no title.
        let mut group = |name: &str, items: Vec<PalItem>| {
            if !items.is_empty() {
                if !name.is_empty() {
                    out.push(title(name));
                }
                out.extend(items.into_iter().map(Ok));
            }
        };
        let q = Query::new(text);
        let sub = l.path.last();
        if text.is_empty() {
            if let Some(c) = sub {
                group("", c.rows.iter().map(action).collect());
                return (out, false);
            }
            for (name, rows) in &l.own {
                group(name, rows.iter().map(action).collect());
            }
            group("Used last", self.palette_used());
            let (go, run): (Vec<&Row>, Vec<&Row>) = l.all.iter().partition(|r| r.group == 0);
            group("Places", go.into_iter().map(action).collect());
            group("Commands", run.into_iter().map(action).collect());
            return (out, false);
        }
        if let Some(c) = sub {
            let (_, items) = self.find_rows(&q, &c.rows, 50);
            group("", items);
        } else {
            for (name, items) in self.find_all(&q) {
                group(&name, items);
            }
        }
        let none = out.is_empty();
        if none {
            // `results` says here how far the search is.
            out.push(title(""));
        }
        if sub.is_none() {
            if !none {
                out.push(title("Create"));
            }
            let new = plain(
                Glyph::Icon(&icons::PLUS),
                &format!("New issue “{text}”"),
                Act::New(text.into()),
            );
            out.push(Ok(new));
        }
        (out, none)
    }

    /// Everything on this device that matches, best group first.
    fn find_all(&self, q: &Query) -> Vec<(String, Vec<PalItem>)> {
        let (d, l) = (&self.db, &self.palette);
        let mut groups: Vec<(String, (u8, Vec<PalItem>))> = vec![];
        let mut add = |name: &str, found| groups.push((name.into(), found));
        for (name, rows) in &l.own {
            add(name, self.find_rows(q, rows, MOST));
        }
        add("Commands", self.find_rows(q, &l.all, MOST));

        let mut buf = String::new();
        // Contacts stand before issues: who types a name means the person, not what mentions them.
        let mut found = Best::new();
        for c in &d.contacts {
            buf.clear();
            for part in [&c.name, " ", &c.company, " ", &c.email] {
                fold_into(&mut buf, part);
            }
            if let Some(class) = q.class(&buf) {
                found.add(rank(class, usize::MAX, false, q.score(&buf)), c);
            }
        }
        add("Contacts", found.take(MOST, contact));
        let mut found = Best::new();
        for p in d.active() {
            let hay = fold(&p.name);
            if let Some(class) = q.class(&hay) {
                found.add(rank(class, usize::MAX, false, q.score(&hay)), p);
            }
        }
        add("Projects", found.take(MOST, project));

        let mut found = Best::new();
        let ready = self.palette_ready();
        for (n, i) in d.issues.iter().enumerate() {
            let fresh = (!ready).then(|| hay(i));
            let (text, title) = fresh.as_ref().unwrap_or_else(|| &l.hay[n]);
            let title = &text[*title..];
            let number = i.id.rsplit('-').next();
            let class = if !i.draft && q.number.is_some() && number == q.number.as_deref() {
                0
            } else if title.starts_with(&q.text) {
                1
            } else if let Some(class) = q.class(text) {
                class.max(2)
            } else {
                continue;
            };
            let used = self.used(|u| {
                let id = i.remote.as_ref().map_or(&i.id, |r| &r.id);
                u.strip_prefix("issue:") == Some(id)
            });
            let score = q.score(title);
            found.add(rank(class, used, i.st == St::Done, score), i);
        }
        add("Issues", found.take(MOST + 2, issue));

        let mut found = Best::new();
        for p in &d.pages {
            let hay = fold(&p.name);
            if let Some(class) = q.class(&hay) {
                found.add(rank(class, usize::MAX, false, q.score(&hay)), p);
            }
        }
        add("Pages", found.take(MOST, page));
        let mut found = Best::new();
        for v in &d.views {
            let hay = fold(&v.name);
            if let Some(class) = q.class(&hay) {
                found.add(rank(class, usize::MAX, false, q.score(&hay)), v);
            }
        }
        let view = |v: &SavedView| {
            let act = Act::View(v.name.clone());
            plain(Glyph::Icon(&icons::VIEWS), &v.name, act)
        };
        add("Views", found.take(MOST, view));
        let mut found = Best::new();
        for p in &d.pages {
            for f in p.facts.iter().filter(|f| f.superseded.is_none()) {
                buf.clear();
                fold_into(&mut buf, &f.text);
                if let Some(class) = q.class(&buf) {
                    // A fact is a sentence. One word of it is less than a name.
                    let class = class.max(2);
                    found.add(rank(class, usize::MAX, false, q.score(&buf)), (p, f));
                }
            }
        }
        add("Facts", found.take(MOST, |(p, f)| fact(p, f)));
        let mut found = Best::new();
        for a in &d.agents {
            let hay = fold(&a.id);
            if let Some(class) = q.class(&hay) {
                found.add(rank(class, usize::MAX, false, q.score(&hay)), a);
            }
        }
        let agent = |a: &Agent| plain(Glyph::Badge(a.id.clone()), &a.id, Act::Go(Screen::Agents));
        add("Agents", found.take(MOST, agent));

        // Stable: groups that match equally well keep the order above. Between groups the beginning
        // of any word counts the same, so a page called like that does not push away the issue.
        groups.sort_by_key(|g| if g.1.0 == 2 { 1 } else { g.1.0 });
        groups.into_iter().map(|(n, (_, i))| (n, i)).collect()
    }
    /// Rows that match by name or by one of their other words. A choice inside a submenu is found
    /// too and says where it stands.
    fn find_rows(&self, q: &Query, rows: &[Row], most: usize) -> (u8, Vec<PalItem>) {
        let mut found = Best::new();
        for r in rows {
            let used = self.used(|u| u == r.id);
            let name = fold(&r.name);
            let other = r.words.iter().filter_map(|w| q.class(&fold(w)));
            if let Some(class) = q.class(&name).into_iter().chain(other).min() {
                found.add(rank(class, used, false, q.score(&name)), action(r));
            }
            for x in r.more.iter().take(200) {
                let hay = format!("{name} {}", fold(&x.name));
                // Only for what stands inside. The submenu itself is there already.
                let Some(class) = q.class(&hay).filter(|_| q.class(&name).is_none()) else {
                    continue;
                };
                let inner = PalItem {
                    id: r.id.into(),
                    text: format!("{} › {}", r.name, x.name),
                    ..action(x)
                };
                let class = class.max(2);
                found.add(rank(class, used, false, q.score(&hay)), inner);
            }
        }
        found.take(most, |x| x)
    }

    // ── Used last ──────────────────────────────────────────────────────────

    fn used(&self, is: impl Fn(&str) -> bool) -> usize {
        let at = self.palette.used.iter().position(|u| is(u));
        at.unwrap_or(usize::MAX)
    }
    /// The five used last that can run now and do not stand above already.
    fn palette_used(&self) -> Vec<PalItem> {
        let l = &self.palette;
        let here = actions::current(self);
        l.used
            .iter()
            .filter_map(|u| {
                if let Some(id) = u.strip_prefix("issue:") {
                    let i = self
                        .db
                        .issues
                        .iter()
                        .find(|i| i.remote.as_ref().map_or(&*i.id, |r| &*r.id) == id)?;
                    let open = here == On::Issues(vec![i.id.clone()]);
                    return (!open).then(|| issue(i));
                }
                l.all.iter().find(|r| r.id == u).map(action)
            })
            .take(5)
            .collect()
    }
    fn palette_remember(&mut self, id: &str) {
        if id.is_empty() {
            return;
        }
        let used = &mut self.palette.used;
        used.retain(|u| u != id);
        used.insert(0, id.into());
        used.truncate(REMEMBER);
        let Some((file, key)) = self.palette_file() else {
            return;
        };
        let mut all = remembered(&file);
        all.insert(key, self.palette.used.clone());
        let dir = file.parent().map_or(Ok(()), std::fs::create_dir_all);
        let text = serde_json::to_string(&all).unwrap_or_default();
        if let Err(e) = dir.and_then(|()| std::fs::write(&file, text)) {
            tracing::warn!("used last not saved: {e}");
        }
    }
    /// Reads what was used last in this workspace, once per workspace.
    fn palette_remembered(&mut self) {
        let Some((file, key)) = self.palette_file() else {
            return;
        };
        if self.palette.used_in.as_ref() != Some(&key) {
            self.palette.used = remembered(&file).remove(&key).unwrap_or_default();
            self.palette.used_in = Some(key);
        }
    }
    /// The file on this device, and the name of this person in this workspace in it. Only ids are in
    /// there, no title.
    fn palette_file(&self) -> Option<(PathBuf, String)> {
        let live = self.live.as_ref()?;
        let me = self.db.person(&self.db.me)?.remote.as_ref()?;
        let key = crate::store::hex(format!("{}\n{}", live.origin, me.id));
        Some((self.prefs.as_ref()?.with_file_name("used"), key))
    }

    /// Enter or a click on the `n`th row: what is to run now. A submenu opens instead.
    pub fn palette_pick(&mut self, n: usize) -> Option<Act> {
        let item = self.results().into_iter().flatten().nth(n)?;
        if item.more.is_empty() {
            self.palette_remember(&item.id);
            self.ov = None;
            return Some(item.act);
        }
        self.palette.path.push(Crumb {
            name: item.text,
            rows: item.more,
            text: std::mem::take(&mut self.query.text),
            sel: n,
        });
        self.query.clear();
        self.palette_fill();
        self.ov = Some(Overlay::Palette { sel: 0 });
        None
    }
}
fn rank(class: u8, used: usize, done: bool, score: i32) -> Rank {
    (class, used, done, std::cmp::Reverse(score))
}
fn remembered(file: &std::path::Path) -> BTreeMap<String, Vec<String>> {
    std::fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
fn contact(c: &Contact) -> PalItem {
    let name = if c.company.is_empty() {
        c.name.clone()
    } else {
        format!("{}, {}", c.name, c.company)
    };
    let act = Act::Contact(ContactAct::Open(c.id.clone()));
    PalItem {
        id: format!("contact:{}", c.id),
        ..plain(Glyph::Icon(&icons::USER), &name, act)
    }
}
fn project(p: &Project) -> PalItem {
    PalItem {
        id: format!("project:{}", p.id),
        ..plain(Glyph::Bead(p.bead), &p.name, Act::OpenProject(p.id.clone()))
    }
}
fn page(p: &Page) -> PalItem {
    PalItem {
        id: format!("page:{}", p.id),
        ..plain(
            Glyph::Icon(&icons::PAGE),
            &p.name,
            Act::OpenPage(p.id.clone()),
        )
    }
}
fn fact(p: &Page, f: &Fact) -> PalItem {
    PalItem {
        id: format!("fact:{}:{}", p.id, f.text),
        place: p.name.clone(),
        ..plain(
            Glyph::Icon(&icons::WIKI),
            &f.text,
            Act::Palette(Do::Facts(p.id.clone())),
        )
    }
}

// ── The shortcuts sheet ────────────────────────────────────────────────────

/// One line of the sheet: what it does, and its key in Rune's spelling.
pub type Key = (String, &'static str);
/// A title with its lines.
pub type Keys = (&'static str, Vec<Key>);

/// Moving around and answering. These keys act on the list or the card, not on a thing, so they are
/// no rows. `tests/doors.rs` presses each of them.
const INBOX: [(&str, &str); 6] = [
    ("Next, previous", "j k"),
    ("Answer", "1 2 3"),
    ("Take the recommended one", "enter"),
    ("Reply", "r"),
    ("Snooze", "h"),
    ("Dismiss", "e"),
];
const LIST: [(&str, &str); 6] = [
    ("Next, previous", "j k"),
    ("Open", "enter"),
    ("Peek", "space"),
    ("Select", "x"),
    ("Filter", "f"),
    ("List or board", "v"),
];
const CONTACTS: [(&str, &str); 5] = [
    ("Next, previous", "j k"),
    ("Open", "enter"),
    ("Stage", "s"),
    ("Owner", "a"),
    ("List or board", "v"),
];

impl State {
    /// The shortcuts of this moment: first what works on this screen, then the rest. Read from the
    /// rows that run, so it cannot be wrong.
    pub fn sheet(&self) -> Vec<Keys> {
        fn keys(rows: &[Row], out: &mut Vec<Key>) {
            for r in rows {
                out.extend(r.keys.map(|k| (r.name.clone(), k)));
                keys(&r.more, out);
            }
        }
        let of = |on: &On| {
            let mut v = vec![];
            keys(&actions::rows(self, on), &mut v);
            v
        };
        /// The moves, a row in place of the move with its key, then the other rows.
        fn join(moves: Vec<(&str, &'static str)>, mut rows: Vec<Key>) -> Vec<Key> {
            let mut out: Vec<Key> = vec![];
            for (name, k) in moves {
                let row = rows.iter().position(|r| r.1 == k);
                out.push(row.map_or_else(|| (name.into(), k), |n| rows.remove(n)));
            }
            out.extend(rows);
            out
        }
        let d = &self.db;
        let inbox = self.screen == Screen::Inbox && self.open.is_none();
        let on = actions::current(self);
        // Keys that need the list itself, not an issue that is open over it.
        let fits = |k: &str| match k {
            "enter" | "space" | "x" => self.open.is_none(),
            "f" => self.can_filter(),
            "v" => self.screen != Screen::Projects,
            _ => true,
        };
        let moves = if inbox && self.item.is_some() {
            INBOX.to_vec()
        } else if self.on_contacts() && self.open.is_none() {
            CONTACTS.to_vec()
        } else if self.is_list() && d.issue(&self.cur).is_some() {
            LIST.into_iter().filter(|m| fits(m.1)).collect()
        } else {
            vec![]
        };
        let rows = if on == On::Nothing { vec![] } else { of(&on) };
        let here = join(moves, rows);

        let (go, mut always): (Vec<Key>, Vec<Key>) = of(&On::Nothing)
            .into_iter()
            .partition(|k| k.1.starts_with("g "));
        // The filter is a row of the list, and it stands among the keys of this screen.
        always.retain(|k| here.iter().all(|h| h.1 != k.1));
        always.insert(0, ("Search or run".into(), "mod+k"));
        always.push(("Close, go back".into(), "escape"));

        let mut out = vec![
            ("On this screen", here),
            ("Everywhere", always),
            ("Places", go),
        ];
        if !inbox {
            out.push(("In the Inbox", join(INBOX.to_vec(), vec![])));
        }
        if !self.is_list() {
            let one = d.issues.iter().find(|i| !i.draft).map(|i| i.id.clone());
            let rows = one.map(|id| of(&On::Issues(vec![id]))).unwrap_or_default();
            out.push(("On an issue", join(LIST.to_vec(), rows)));
        }
        if !self.on_contacts() && !d.contacts.is_empty() {
            out.push(("On a contact", join(CONTACTS.to_vec(), vec![])));
        }
        out.retain(|g| !g.1.is_empty());
        out
    }
}
