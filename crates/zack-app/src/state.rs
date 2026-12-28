//! App state and every action. Views only send [`Act`]s, keys do the same, so pointer and keyboard
//! can never drift apart.
use crate::model::*;
use crate::signin::{self, Step};
use crate::store::{Legacy, Pending};
use crate::theme::{Accent, Bead, Theme, Tokens};
use crate::{demo, icons, sync};
use rune::{Icon, TextEdit, Tx};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

pub(crate) mod caret;
pub mod contacts;
mod drafts;
mod shown;
mod target;
pub mod wiki;
use contacts::{ContactAct, Contacts};
pub(crate) use drafts::Unsent;
use target::About;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Inbox,
    My,
    Issues,
    Projects,
    Views,
    Wiki,
    Agents,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PTab {
    Overview,
    Roadmap,
    Cycles,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prop {
    Status,
    Priority,
    Who,
    Project,
    Lead,
    Target,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Snooze {
    Hour,
    Tomorrow,
    Monday,
}

/// Leading mark of a menu or palette row.
#[derive(Clone, Debug)]
pub enum Glyph {
    None,
    Icon(&'static Icon),
    Ring(St),
    Stage(Stage),
    Prio(u8),
    Badge(String),
    Bead(Bead),
}

#[derive(Clone, Debug)]
pub struct MenuItem {
    pub glyph: Glyph,
    pub text: String,
    pub on: bool,
    pub act: Act,
}
#[derive(Clone, Debug)]
pub struct Menu {
    pub title: String,
    pub items: Vec<MenuItem>,
    pub sel: usize,
    /// Key of the element the menu hangs on.
    pub anchor: String,
    pub about: About,
    /// What that was when the menu opened.
    was: Option<u64>,
    /// The dialog that opened the menu and comes back after it.
    pub back: Option<Box<Overlay>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeliveryQuestion {
    Resend,
    CheckUndo,
}

#[derive(Clone, Debug)]
pub struct Conflict {
    restored: bool,
    pub(crate) decision: Option<String>,
    pub(crate) delivery: Option<DeliveryQuestion>,
    write: Pending,
    pub(crate) before: Option<Value>,
}

impl std::ops::Deref for Conflict {
    type Target = Pending;
    fn deref(&self) -> &Pending {
        &self.write
    }
}

impl From<Pending> for Conflict {
    /// Without the version it was written for.
    fn from(write: Pending) -> Self {
        let before = None;
        Self {
            write,
            before,
            restored: false,
            decision: None,
            delivery: None,
        }
    }
}

impl Conflict {
    pub(crate) fn create_again(&self, s: &State) -> bool {
        self.restored
            && self.restored_creation()
            && s.live
                .as_ref()
                .is_some_and(|live| live.current(self).is_none())
    }
    pub(crate) fn archived(&self, s: &State) -> bool {
        self.is_save()
            && s.live
                .as_ref()
                .and_then(|live| live.current(self))
                .is_some_and(|row| row["archived"] == true)
    }

    pub(crate) fn remaining(&self, s: &State) -> Option<serde_json::Map<String, Value>> {
        let current = s.live.as_ref()?.current(self)?;
        if let Some(before) = &self.before {
            return self.changes(before, current);
        }
        // Older versions saved the request without its starting row. Each
        // difference needs explicit consent, even for an optional field.
        if !self.is_save() {
            return None;
        }
        let mut fields = self.patch()?;
        fields.retain(|key, mine| current[key] != *mine);
        if self.is_merged() {
            // Its words are asked about in the page. What comes here only moved or went away.
            fields.retain(|key, _| !matches!(key.as_str(), "title" | "markdown"));
        }
        Some(fields)
    }

    /// The assignee can still answer after a fallback. A snooze also
    /// leaves the request open. Neither is a final decision.
    pub(crate) fn settled<'a>(&self, s: &'a State) -> Option<&'a str> {
        let kind = self.decision_kind()?;
        let live = s.live.as_ref()?;
        let row = live.current(self)?;
        let state = row["state"].as_str()?;
        match (kind, state) {
            ("proposal", "pending")
                if self.input["decision"] == "approve" && live.changed_target(row) =>
            {
                Some("changed_target")
            }
            ("proposal", "accepted" | "rejected" | "expired")
            | ("request", "answered" | "rejected" | "expired" | "withdrawn" | "revoked") => {
                Some(state)
            }
            ("request", "approved" | "delivered" | "released")
                if self.op == "request.answer" && self.input["reply"]["type"] != "progress" =>
            {
                Some(state)
            }
            _ => None,
        }
    }

    /// Keep the set of fields the person actually reviewed. Even if a second
    /// window edits an unlisted field before SQLite answers, it stays theirs.
    pub(crate) fn reviewed(&self, s: &State) -> Option<Value> {
        let row = s.live.as_ref()?.current(self)?;
        if self.decision_kind().is_some() {
            return Some(row["rev"].clone());
        }
        let mut fields = self.remaining(s)?;
        for (key, value) in &mut fields {
            *value = row[key].clone();
        }
        Some(Value::Object(fields))
    }

    pub(crate) fn copy_text(&self, s: &State) -> Option<String> {
        if let Some(fields) = self.remaining(s) {
            let mut draft = self.write.clone();
            draft.input = Value::Object(fields);
            return draft.draft_text();
        }
        self.draft_text()
    }
}

#[derive(Clone, Debug)]
pub enum Overlay {
    /// `pick`: the marked result, by its name. News may move it, never replace it.
    Palette {
        pick: String,
    },
    Peek {
        id: String,
    },
    Menu(Menu),
    Theme,
    Conflict(Box<Conflict>),
    Evidence,
    NewIssue,
    NewProject,
    Keys,
    /// How to get from the sample data to a real workspace.
    Connect,
    /// A card was dropped on Needs you: which question?
    Question {
        issue: String,
    },
}

#[derive(Clone, Debug)]
pub enum Act {
    Go(Screen),
    OpenProject(String),
    OpenPage(String),
    Item(String),
    Answer(String),
    Choose(String, usize),
    Reply(String),
    Tick(String, usize),
    TickKey(String, usize),
    Access(String, u16),
    SnoozeMenu(String),
    Snooze(String, Snooze),
    Dismiss(String),
    Open(String),
    Close,
    Pick(String),
    PickTo(String),
    Unselect,
    BulkMenu(Prop),
    PropMenu(Prop, String),
    Status(Vec<String>, St),
    Priority(Vec<String>, u8),
    Assign(Vec<String>, String),
    Move(Vec<String>, String),
    Block(String, String),
    Ask(String),
    Approve(String),
    Discard(String),
    UndoActivity(String, usize),
    EditComment(String),
    Comment,
    Fold(St),
    Listing,
    FoldQuiet,
    Board(bool),
    View(String),
    FilterMenu,
    FilterBy(u8),
    SetFilter(Filter),
    ClearFilter,
    SaveView,
    ProjectTab(PTab),
    Side(Side),
    Health(Health),
    Facts,
    Jump(&'static str),
    Wiki(wiki::Do),
    VaultTab(bool),
    Collection(String),
    CopyPrompt,
    Sure(Option<String>),
    RevokeAgent(String),
    Revoke(String),
    AddKey,
    OpenVault,
    Palette,
    /// Runs the result with this name, see `PalItem::id`.
    PaletteRun(String),
    MenuRun(usize),
    SubmitEvidence,
    CloseOverlay,
    ThemePicker,
    CheckUpdates,
    Theme(Theme),
    Accent(Accent),
    Team,
    Mini,
    Undo {
        sure: bool,
    },
    New(String),
    DraftMenu(Prop),
    DraftSet(Prop, String),
    Create,
    NewProject,
    CreateProject,
    CopyLink(String),
    CopyDraft,
    /// The line for the session that has not read this answer.
    CopyLine(String),
    Shortcuts,
    ToggleOffline,
    /// Hide the notice about an older cache until the next start. The file stays.
    HideLegacy(usize),
    ResetDemo,
    /// Ask for another server.
    Connect,
    /// Start the sign-in in the browser, or start it again.
    SignIn,
    SignInCancel,
    /// Look around in the sample workspace.
    Sample,
    Retry(String),
    OpenUrl(String),
    Contact(ContactAct),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ToastAct {
    None,
    Undo,
    Vault,
    Comment(String),
    Retry(String),
    /// Show own words whose wiki page is gone, by the key of that page.
    Lost(String),
    /// Open this wiki page.
    Page(String),
}
/// The first screen and the sign-in behind it.
pub struct Welcome {
    pub step: Step,
    /// Why a saved sign-in did not open.
    pub problem: Option<String>,
    /// This person had a workspace here, so nobody offers them a sample.
    pub returning: bool,
    /// The server to ask. `None` as long as nothing named one.
    pub origin: Option<String>,
    /// This installation does not know its server, so the screen has a field for the address.
    pub ask: bool,
    running: Option<signin::Handle>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub id: u64,
    pub text: String,
    pub act: ToastAct,
}

#[derive(Clone, Debug, PartialEq)]
enum Timer {
    Toast(u64),
    LiveEvents,
    AgentConnects,
    Lease,
    SavePage,
    /// Another try to save what is on screen before the workspace closes.
    Close,
}

/// Fields of the New issue and New project dialogs.
#[derive(Clone, Debug)]
pub struct Draft {
    replaces: Option<String>,
    pub title: TextEdit,
    pub desc: TextEdit,
    pub project: String,
    pub prio: u8,
    pub who: String,
    pub lead: String,
    pub target: String,
}

pub const ACCESS: [u16; 5] = [15, 30, 60, 480, 1440];
pub fn access_label(min: u16) -> String {
    if min < 60 {
        format!("{min} m")
    } else {
        format!("{} h", min / 60)
    }
}
/// "2 h 14 min", the countdown of a lease.
pub fn left(min: i64) -> String {
    match (min / 60, min % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}
/// Stands in an empty address field.
pub const SERVER: &str = "https://zack.example.com";

/// The state before, the item, the writes it sent, or what was done to whole wiki pages instead.
type Undo = (Option<Db>, Option<String>, Vec<String>, Vec<wiki::Did>);

pub struct State {
    pub db: Db,
    pub t: Tokens,
    pub screen: Screen,
    /// Selected inbox entry.
    pub item: Option<String>,
    /// Cursor in issue lists.
    /// The row under the cursor. The pointer moves it too, so no change starts from here while
    /// something is open: ask `meant`.
    pub cur: String,
    /// Where a key or a press last put the cursor. A range starts there.
    from: String,
    pub view: String,
    pub filter: Filter,
    pub board: bool,
    pub sel: BTreeSet<String>,
    /// A menu or a dialog closed on its own. The next key was meant for it.
    pub menu_lost: bool,
    /// News took the field away in which somebody was writing: when, or the last key since.
    cut_off: Option<f64>,
    pub fold: HashSet<St>,
    pub fold_quiet: bool,
    /// In a narrow window the inbox shows its list and not the question.
    pub listing: bool,
    pub open: Option<String>,
    pub proj: Option<String>,
    pub ptab: PTab,
    pub side: Side,
    pub page: String,
    pub facts: bool,
    pub wiki: wiki::Wiki,
    pub vault_tab: bool,
    pub vault_unavailable: bool,
    pub cols: HashSet<String>,
    pub ov: Option<Overlay>,
    pub team: bool,
    pub mini: bool,
    pub offline: bool,
    pub queued: usize,
    pub unconfirmed: bool,
    /// 0 nothing copied, 1 prompt copied, 2 agent connected.
    pub conn: u8,
    /// Element a scene scrolls to on its first frame.
    pub scene_scroll: Option<&'static str>,
    /// The accent under the pointer in the theme popover. Its name replaces the selected one.
    pub accent_over: Option<Accent>,
    pub access: HashMap<String, u16>,
    /// Revoke waiting for its second click.
    pub sure: Option<String>,
    pub toast: Option<Toast>,
    /// The last change came from the pointer, so motion is allowed.
    pub pointer: bool,
    pub drop_on: Option<St>,
    pub contacts: Contacts,

    pub reply: HashMap<String, TextEdit>,
    pub comment: TextEdit,
    /// The issue `comment` is about, and unsent comments on others. See [`State::thread`].
    comment_on: String,
    comments: HashMap<String, TextEdit>,
    pub query: TextEdit,
    // The title, body and revision shown when editing began travel together.
    inspector_base: Option<(String, String, Option<Remote>)>,
    inspector_seen: Option<sync::Seen>,
    /// The issue both belong to.
    inspector_of: Option<String>,
    pub title_edit: TextEdit,
    pub desc_edit: TextEdit,
    pub question: TextEdit,
    pub source_ref: TextEdit,
    pub evidence: TextEdit,
    awaiting_proof: Vec<(String, String, Value, Option<sync::Seen>)>,
    refused_proof: Option<String>,
    pub draft: Draft,
    refused_drafts: Vec<Draft>,
    conflicts: VecDeque<Conflict>,
    kept: Option<Box<Conflict>>,
    refused_comments: VecDeque<Pending>,
    /// Changes with evidence that nobody took. Each comes back in its dialog once none is open.
    refused_proofs: VecDeque<Pending>,
    /// Dialogs of the last window, as [`drafts`] wrote them down.
    returning: VecDeque<Value>,
    /// The store said what it had. Only then may something else take its place.
    drafts_known: bool,
    drafts_kept: bool,
    /// The login ended, but not everything typed is on the disk yet.
    closing: Option<String>,
    /// What was typed when it ended. The store may answer with something older.
    typed_last: Option<Value>,
    editing_comment: Option<String>,
    /// Server typed into the connect sheet.
    pub server: TextEdit,

    /// The server answered since the workspace opened, so what is not here does not exist.
    pub(crate) current: bool,
    /// Sample data because nothing is connected yet, which the sidebar says.
    pub demo: bool,
    /// The first screen, until a workspace is open.
    pub welcome: Option<Welcome>,
    /// Why the workspace was closed: the credentials are somebody else's.
    pub locked: Option<String>,
    /// Older caches on this device with edits that never reached a server.
    pub legacy: Vec<Legacy>,
    /// What the disk did not take since somebody last asked to leave.
    pub(crate) refused: Option<String>,
    /// What the last sign-in left open about the agents on this computer.
    pub agents_open: Option<String>,
    pub live: Option<sync::Handle>,
    /// The desktop around the views: window, notifications, updates.
    pub shell: crate::platform::Shell,
    undo: Vec<Undo>,
    /// Handled cards that were put away. Their receipts still arrive.
    dismissed: HashSet<String>,
    /// The newest change was a key change, which has no undo.
    guard: bool,
    seq: u32,
    ids: u64,
    pending: Vec<(f64, Timer)>,
    timers: Vec<(f64, Timer)>,
    sight: shown::Sight,
    chord: Option<f64>,
    prefs: Option<std::path::PathBuf>,
}

type PalRow = Result<PalItem, &'static str>;
#[derive(Clone, Debug)]
pub struct PalItem {
    pub glyph: Glyph,
    pub text: String,
    pub number: String,
    pub draft: bool,
    pub keys: &'static str,
    pub act: Act,
}

impl PalItem {
    /// Tells one result from every other, wherever it stands in the list. All agents lead to the
    /// same screen, so there the text decides.
    pub fn id(&self) -> String {
        match &self.act {
            Act::Go(_) => self.text.clone(),
            act => format!("{act:?}"),
        }
    }
}

fn draft() -> Draft {
    Draft {
        replaces: None,
        title: TextEdit::default(),
        desc: TextEdit::default(),
        project: String::new(),
        prio: 2,
        who: String::new(),
        lead: String::new(),
        target: String::new(),
    }
}

fn typed(t: &TextEdit) -> bool {
    !t.text.trim().is_empty()
}

impl State {
    pub fn new(db: Db, theme: Theme, accent: Accent) -> Self {
        let mut s = Self {
            item: db.inbox.first().map(|a| a.id.clone()),
            page: db.pages.first().map(|p| p.id.clone()).unwrap_or_default(),
            cols: db
                .vault
                .first()
                .map(|c| c.name.clone())
                .into_iter()
                .collect(),
            access: HashMap::new(),
            db,
            t: Tokens::new(theme, accent),
            screen: Screen::Inbox,
            cur: String::new(),
            from: String::new(),
            view: "All".into(),
            filter: Filter::default(),
            board: false,
            sel: BTreeSet::new(),
            menu_lost: false,
            cut_off: None,
            fold: HashSet::from([St::Done]),
            fold_quiet: true,
            listing: false,
            open: None,
            proj: None,
            ptab: PTab::Overview,
            side: Side::Product,
            facts: true,
            wiki: wiki::Wiki::default(),
            vault_tab: false,
            vault_unavailable: false,
            ov: None,
            team: false,
            mini: false,
            offline: false,
            queued: 0,
            unconfirmed: false,
            conn: 0,
            scene_scroll: None,
            accent_over: None,
            sure: None,
            toast: None,
            pointer: false,
            drop_on: None,
            contacts: Contacts::default(),
            reply: HashMap::new(),
            comment: TextEdit::default(),
            comment_on: String::new(),
            comments: HashMap::new(),
            query: TextEdit::default(),
            inspector_base: None,
            inspector_seen: None,
            inspector_of: None,
            title_edit: TextEdit::default(),
            desc_edit: TextEdit::default(),
            question: TextEdit::default(),
            source_ref: TextEdit::default(),
            evidence: TextEdit::default(),
            awaiting_proof: vec![],
            refused_proof: None,
            draft: draft(),
            refused_drafts: vec![],
            conflicts: VecDeque::new(),
            kept: None,
            refused_comments: VecDeque::new(),
            refused_proofs: VecDeque::new(),
            returning: VecDeque::new(),
            drafts_known: false,
            drafts_kept: false,
            closing: None,
            typed_last: None,
            editing_comment: None,
            server: TextEdit::default(),
            current: false,
            demo: false,
            welcome: None,
            locked: None,
            legacy: vec![],
            refused: None,
            agents_open: None,
            live: None,
            shell: Default::default(),
            undo: vec![],
            dismissed: HashSet::new(),
            guard: false,
            seq: demo::LAST_NUMBER,
            ids: 0,
            pending: vec![],
            timers: vec![],
            sight: Default::default(),
            chord: None,
            prefs: None,
        };
        s.cur = s.first();
        s.wiki_sync();
        s
    }
    /// The deterministic demo workspace.
    pub fn mock() -> Self {
        let mut s = Self::new(demo::db(), Theme::Dark, Accent::Steel);
        s.page = "payments".into();
        s.wiki_sync();
        s.pending.push((60.0, Timer::Lease));
        s
    }
    /// The same workspace for looking around before the first sign-in. It says that it is a sample.
    pub fn demo() -> Self {
        let mut s = Self::mock();
        s.demo = true;
        s
    }
    /// Nobody is signed in. `origin` is the server that this installation belongs to. `problem` says why
    /// a saved sign-in did not open.
    pub fn welcome(origin: Option<String>, problem: Option<String>) -> Self {
        let mut s = Self::new(Db::empty(), Theme::Dark, Accent::Steel);
        s.welcome = Some(Welcome {
            step: Step::Ready,
            returning: problem.is_some(),
            problem,
            ask: origin.is_none(),
            origin,
            running: None,
        });
        s
    }
    /// A workspace on a server. Empty until the replica or the server answers.
    pub fn live(mut handle: sync::Handle) -> Self {
        let mut s = Self::new(Db::empty(), Theme::Dark, Accent::Steel);
        s.legacy = std::mem::take(&mut handle.legacy);
        s.agents_open = handle.agents.take();
        s.live = Some(handle);
        s
    }
    /// Remember theme and accent on this device.
    pub fn with_prefs(mut self, path: std::path::PathBuf) -> Self {
        if let Ok(text) = std::fs::read_to_string(&path) {
            let mut w = text.split_whitespace();
            let theme = w.next().and_then(Theme::parse).unwrap_or(self.t.theme);
            let accent = w
                .next()
                .and_then(Accent::parse)
                .unwrap_or(self.t.accent_name);
            self.t = Tokens::new(theme, accent);
        }
        self.prefs = Some(path);
        self
    }

    // ── Reading ────────────────────────────────────────────────────────────

    /// The issues the current screen is about.
    pub fn pool(&self) -> Vec<&Issue> {
        let d = &self.db;
        d.issues
            .iter()
            .filter(|i| match (self.screen, &self.proj) {
                (Screen::My, _) => {
                    !d.me.is_empty() && (i.who == d.me || d.inbox.iter().any(|a| a.issue == i.id))
                }
                (Screen::Projects, Some(p)) => {
                    i.project == *p
                        && (!d.project(p).is_some_and(|p| p.product) || i.side == self.side)
                }
                (Screen::Projects, None) => d.in_cycle.contains(&i.id),
                _ => {
                    d.matches(i, &self.filter)
                        && (self.view != "Active" || !matches!(i.st, St::Done | St::Backlog))
                }
            })
            .collect()
    }
    /// Issue IDs in the order they are drawn, folded groups left out.
    pub fn order(&self) -> Vec<String> {
        let pool = self.pool();
        St::ORDER
            .into_iter()
            .filter(|s| !(self.fold.contains(s) && (!self.is_board() || *s == St::Done)))
            .flat_map(|s| {
                pool.iter()
                    .filter(move |i| i.st == s)
                    .map(|i| i.id.clone())
                    .collect::<Vec<_>>()
            })
            .collect()
    }
    fn first(&self) -> String {
        self.order().into_iter().next().unwrap_or_default()
    }
    pub fn is_board(&self) -> bool {
        self.board && matches!(self.screen, Screen::Issues | Screen::My)
    }
    pub fn is_list(&self) -> bool {
        matches!(self.screen, Screen::Issues | Screen::My)
            || (self.screen == Screen::Projects
                && !self.on_contacts()
                && (self.proj.is_some() || self.ptab == PTab::Cycles))
    }
    pub fn ask(&self, id: &str) -> Option<&Ask> {
        self.db.inbox.iter().find(|a| a.id == id)
    }
    /// Access time picked on a card: 8 h for a handoff, 1 h for a key request.
    pub fn access_of(&self, a: &Ask) -> u16 {
        if a.kind == AskKind::Keys
            && let Some(minutes) = a.minutes
        {
            return minutes;
        }
        self.access
            .get(&a.id)
            .copied()
            .or(a.minutes)
            .unwrap_or(if a.kind == AskKind::Handoff { 480 } else { 60 })
    }
    /// The server lets nobody release a key with the sign-in that this app keeps in a file.
    pub fn in_browser(&self, a: &Ask) -> bool {
        self.live.is_some()
            && (a.kind == AskKind::Keys || a.kind == AskKind::Handoff && !a.key.is_empty())
    }
    /// Where the keys of this card are released.
    pub fn release_page(&self, id: &str) -> Option<String> {
        let ask = self
            .ask(id)
            .filter(|a| !self.offline && self.in_browser(a))?;
        let request = &ask.remote.as_ref()?.id;
        Some(format!("{}/approve/{request}", self.live.as_ref()?.origin))
    }
    pub fn can_undo(&self) -> bool {
        self.kept.is_some() || !self.undo.is_empty()
    }

    // ── Writing ────────────────────────────────────────────────────────────

    fn id(&mut self, prefix: &str) -> String {
        self.ids += 1;
        format!("{prefix}{}", self.ids)
    }
    fn after(&mut self, secs: f64, t: Timer) {
        self.pending.push((secs, t));
    }
    pub fn say(&mut self, text: impl Into<String>, act: ToastAct) {
        self.kept = None;
        self.ids += 1;
        let id = self.ids;
        self.toast = Some(Toast {
            id,
            text: text.into(),
            act,
        });
        self.pending.retain(|(_, t)| !matches!(t, Timer::Toast(_)));
        self.timers.retain(|(_, t)| !matches!(t, Timer::Toast(_)));
        self.after(7.0, Timer::Toast(id));
    }
    /// An ordinary change: one undo step.
    fn change(&mut self, msg: impl Into<String>, f: impl FnOnce(&mut Db)) {
        self.kept = None;
        self.undo
            .push((Some(self.db.clone()), self.item.clone(), vec![], vec![]));
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.guard = false;
        f(&mut self.db);
        self.db.derive();
        let msg = msg.into();
        if !msg.is_empty() {
            self.say(msg, ToastAct::Undo);
        }
    }
    /// Security effects are no undo steps. They are written into every older undo state too, so undoing
    /// something else can never bring a grant back or take a revocation away.
    fn secure(&mut self, f: impl Fn(&mut Db)) {
        for db in self
            .undo
            .iter_mut()
            .filter_map(|u| u.0.as_mut())
            .chain([&mut self.db])
        {
            f(db);
            db.derive();
        }
        self.guard = true;
        self.sure = None;
    }
    /// Queue the matching server operation. Does nothing in the demo.
    fn send(&mut self, op: &str, remote: Option<Remote>, input: Value) {
        self.send_seen(op, remote, input, None);
    }
    fn send_seen(
        &mut self,
        op: &str,
        remote: Option<Remote>,
        mut input: Value,
        seen: Option<sync::Seen>,
    ) {
        let Some(live) = &mut self.live else { return };
        let mut base = "0".to_string();
        if let Some(r) = remote {
            input["id"] = json!(r.id);
            input["expected"] = json!(r.rev);
            base = r.rev;
        }
        let page = op == "page.save";
        if (matches!(op, "issue.create" | "issue.update" | "page.save")
            || (op == "issue.transition" && input["status"] == "done"))
            && self.db.person(&self.db.me).is_some_and(|p| !p.human)
        {
            let seen = seen.or_else(|| input["id"].as_str().map(|id| live.seen(id)));
            // `page_step` makes no step while a page waits for evidence.
            if !page && self.awaiting_proof.is_empty() {
                // A proposal cannot change the underlying object before review.
                self.undo(true);
                self.source_ref.clear();
                self.evidence.clear();
            }
            if op == "issue.create" {
                input["mode"] = json!(zack_proto::Mode::Draft);
                self.refused_proof = self.draft.replaces.take();
            }
            self.awaiting_proof.push((op.into(), base, input, seen));
            self.ov = Some(Overlay::Evidence);
            self.toast = None;
            return;
        }
        let key = if op == "issue.comment" {
            live.send_replacing(op, base, input, self.editing_comment.clone())
        } else if page {
            live.send_replacing(op, base, input, self.wiki.replaces.take())
        } else if op == "issue.create" {
            live.send_replacing(op, base, input, self.draft.replaces.take())
        } else {
            live.send_seen(op, base, input, None, seen)
        };
        // Pages have an undo of their own.
        if !self.guard
            && !page
            && let Some(step) = self.undo.last_mut()
        {
            step.2.push(key);
        }
        self.refresh_drafts();
    }
    fn remote(&self, issue: &str) -> Option<Remote> {
        self.db.issue(issue).and_then(|i| i.remote.clone())
    }
    /// Server ID behind a handle, project or person key.
    fn person_id(&self, id: &str) -> Value {
        self.db
            .person(id)
            .and_then(|w| w.remote.as_ref())
            .map_or(Value::Null, |r| json!(r.id))
    }
    fn project_id(&self, id: &str) -> Value {
        self.db
            .project(id)
            .and_then(|w| w.remote.as_ref())
            .map_or(Value::Null, |r| json!(r.id))
    }

    fn next_item(&self, id: &str) -> Option<String> {
        let at = self.db.inbox.iter().position(|a| a.id == id).unwrap_or(0);
        let rest: Vec<_> = self.db.inbox.iter().filter(|a| a.id != id).collect();
        rest.get(at.min(rest.len().saturating_sub(1)))
            .map(|a| a.id.clone())
    }

    /// Answer an open question. `text` wins over `choice`.
    fn decide(&mut self, id: &str, choice: usize, text: Option<String>) {
        let Some(ask) = self.ask(id).cloned() else {
            return;
        };
        if ask.kind == AskKind::Notice {
            return;
        }
        if self.live.is_some()
            && text.is_some()
            && matches!(ask.kind, AskKind::Handoff | AskKind::Keys)
        {
            return self.say("Choose a decision on this request.", ToastAct::None);
        }
        let min = self.access_of(&ask);
        let ticked = ask.keys.iter().any(|k| k.on);
        let grant = text.is_none()
            && choice == 0
            && ((ask.kind == AskKind::Handoff && !ask.key.is_empty())
                || (ask.kind == AskKind::Keys && ticked));
        if grant && self.offline {
            return self.say(
                "Needs a connection. Keys are never released offline.",
                ToastAct::None,
            );
        }
        if grant && self.live.is_some() {
            // The card goes when the decision arrives.
            return self.say("Release it in your browser", ToastAct::None);
        }
        if ask.kind == AskKind::Multi && text.is_none() && !ask.opts.iter().any(|o| o.on) {
            return self.say("Pick at least one answer first.", ToastAct::None);
        }
        if text.is_none() && ask.kind == AskKind::Keys && choice == 0 && !ticked {
            return self.say("Select a key first.", ToastAct::None);
        }
        if text.is_none() && ask.opts.is_empty() {
            return;
        }
        let next = self.next_item(id);
        let tag = self.id("l");
        let me = self.db.me.clone();
        let effects = |db: &mut Db| answer(db, &ask, choice, text.as_deref(), min, &tag, &me);
        let msg = {
            let mut probe = self.db.clone();
            effects(&mut probe)
        };
        if grant {
            self.secure(|db| {
                effects(db);
            });
            self.say(msg, ToastAct::Vault);
        } else {
            self.change(msg, |db| {
                effects(db);
            });
        }
        self.send_answer(&ask, choice, text.as_deref(), min);
        if grant && ask.kind == AskKind::Handoff {
            self.after(2.6, Timer::LiveEvents);
        }
        self.item = next;
        self.reply.remove(id);
    }

    fn send_answer(&mut self, ask: &Ask, choice: usize, text: Option<&str>, min: u16) {
        let reply = match (text, ask.kind, choice) {
            (Some(t), ..) => json!({"type": "answer", "text": t}),
            (_, AskKind::Handoff, 0) if ask.key.is_empty() => json!({"type":"approve"}),
            // Released in the browser. Only sample data comes here.
            (_, AskKind::Handoff | AskKind::Keys, 0) => return,
            (_, AskKind::Handoff, 1) if !ask.key.is_empty() => {
                json!({"type": "release_without_key"})
            }
            (_, AskKind::Handoff, _) => json!({"type": "reject"}),
            (_, AskKind::Keys, _) => {
                let target = ask.target.clone().unwrap_or(Value::Null);
                let input = json!({"decision": "reject", "target": target, "minutes": min});
                return self.send("key.grant", ask.remote.clone(), input);
            }
            (_, AskKind::Multi, _) => {
                let on: Vec<_> = ask
                    .opts
                    .iter()
                    .filter(|o| o.on)
                    .map(|o| o.label.as_str())
                    .collect();
                json!({"type": "answer", "text": on.join(", ")})
            }
            (_, AskKind::Single, c) => json!({"type": "answer", "text": ask.opts[c].label}),
            (_, AskKind::Notice, _) => return,
        };
        self.send(
            "request.answer",
            ask.remote.clone(),
            json!({"reply": reply}),
        );
    }

    /// One field on one or many issues, as one undo step.
    fn set(
        &mut self,
        ids: &[String],
        verb: String,
        note: impl Fn(&Db, &Issue) -> String,
        f: impl Fn(&mut Issue),
    ) -> Vec<String> {
        let ids: Vec<String> = ids
            .iter()
            .filter(|i| self.db.issue(i).is_some_and(|i| !i.draft))
            .cloned()
            .collect();
        if ids.is_empty() {
            self.say("Approve the draft first", ToastAct::None);
            return ids;
        }
        let what = if ids.len() > 1 {
            format!("{} issues", ids.len())
        } else {
            ids[0].clone()
        };
        let me = self.db.me.clone();
        let list = ids.clone();
        self.change(format!("{what} {verb}"), move |db| {
            for id in &list {
                let text = db.issue(id).map(|i| note(db, i)).unwrap_or_default();
                if let Some(i) = db.issue_mut(id) {
                    f(i);
                    log(i, &me, &text);
                }
            }
        });
        // What was marked for this is done. An edit in the inspector leaves every mark.
        if !matches!(&ids[..], [one] if self.open.as_ref() == Some(one)) {
            self.sel.retain(|id| !ids.contains(id));
        }
        ids
    }

    fn menu(&mut self, about: About, title: &str, anchor: &str, items: Vec<MenuItem>) {
        let back = match self.ov.take() {
            Some(o @ (Overlay::NewIssue | Overlay::NewProject)) => Some(Box::new(o)),
            _ => None,
        };
        let sel = items.iter().position(|i| i.on).unwrap_or(0);
        self.ov = Some(Overlay::Menu(Menu {
            title: title.into(),
            items,
            sel,
            anchor: anchor.into(),
            was: self.stand(&about),
            about,
            back,
        }));
    }

    fn pick_items(
        &self,
        p: Prop,
        now: Option<String>,
        act: impl Fn(String) -> Act,
    ) -> (&'static str, Vec<MenuItem>) {
        let d = &self.db;
        let item = |glyph, text: &str, v: &str| MenuItem {
            glyph,
            text: text.into(),
            on: now.as_deref() == Some(v),
            act: act(v.into()),
        };
        match p {
            Prop::Status => (
                "Status",
                [St::Working, St::Todo, St::Backlog, St::Done]
                    .map(|s| item(Glyph::Ring(s), s.name(), s.name()))
                    .to_vec(),
            ),
            Prop::Priority => (
                "Priority",
                (0..5u8)
                    .rev()
                    .map(|p| item(Glyph::Prio(p), PRIORITY[p as usize], &p.to_string()))
                    .collect(),
            ),
            Prop::Who => (
                "Assign to",
                d.who
                    .iter()
                    .filter(|w| w.human || d.agent(&w.id).is_some())
                    .map(|w| item(Glyph::Badge(w.id.clone()), &w.name, &w.id))
                    .collect(),
            ),
            Prop::Project => (
                "Project",
                d.projects
                    .iter()
                    .map(|p| item(Glyph::Bead(p.bead), &p.name, &p.id))
                    .collect(),
            ),
            Prop::Lead => (
                "Lead",
                d.who
                    .iter()
                    .filter(|w| w.human)
                    .map(|w| item(Glyph::Badge(w.id.clone()), &w.name, &w.id))
                    .collect(),
            ),
            Prop::Target if self.live.is_some() => {
                let today = chrono::Local::now().date_naive();
                let mut options = vec![item(Glyph::Icon(&icons::CALENDAR), "No date", "")];
                for months in 1..=3 {
                    let date = today + chrono::Months::new(months);
                    let label = date.format("%b %-d %Y").to_string();
                    options.push(item(Glyph::Icon(&icons::CALENDAR), &label, &label));
                }
                ("Target date", options)
            }
            Prop::Target => (
                "Target date",
                ["", "Jan 30", "Feb 27", "Mar 27"]
                    .map(|x| {
                        item(
                            Glyph::Icon(&icons::CALENDAR),
                            if x.is_empty() { "No date" } else { x },
                            x,
                        )
                    })
                    .to_vec(),
            ),
        }
    }
    fn issue_menu(&mut self, p: Prop, ids: Vec<String>, anchor: &str) {
        if ids.is_empty() {
            return;
        }
        let now = match &ids[..] {
            [one] => self.db.issue(one).map(|i| match p {
                Prop::Status => i.st.name().into(),
                Prop::Priority => i.prio.to_string(),
                Prop::Who => i.who.clone(),
                _ => i.project.clone(),
            }),
            _ => None,
        };
        let (title, items) = self.pick_items(p, now, |v| match p {
            Prop::Status => Act::Status(
                ids.clone(),
                St::ORDER
                    .into_iter()
                    .find(|s| s.name() == v)
                    .unwrap_or(St::Todo),
            ),
            Prop::Priority => Act::Priority(ids.clone(), v.parse().unwrap_or(0)),
            Prop::Who => Act::Assign(ids.clone(), v),
            _ => Act::Move(ids.clone(), v),
        });
        let what = match &ids[..] {
            [one] => self.db.issue(one).map_or(one.as_str(), |i| i.number()),
            _ => &format!("{} issues", ids.len()),
        };
        let title = format!("{title}, {what}");
        self.menu(About::Issues(p, ids), &title, anchor, items);
    }

    /// Write inspector text back once the person leaves the field.
    pub fn commit_inspector(&mut self) {
        self.commit_contact();
        let Some(id) = self.open.clone() else { return };
        let Some(i) = self.db.issue(&id) else { return };
        let title = self.title_edit.text.trim().to_string();
        let desc = self.desc_edit.text.trim_end().to_string();
        let Some((old_title, old_desc, remote)) = &self.inspector_base else {
            return;
        };
        let mut patch = json!({});
        if !title.is_empty() && title != *old_title {
            patch["title"] = json!(title);
        }
        if desc != *old_desc {
            patch["body"] = json!(desc);
        }
        if patch == json!({}) {
            return;
        }
        let number = i.number().to_string();
        let remote = remote.clone();
        self.change(format!("{number} edited"), |db| {
            if let Some(i) = db.issue_mut(&id) {
                if patch.get("title").is_some() {
                    i.title = title;
                }
                if patch.get("body").is_some() {
                    i.desc = desc;
                }
            }
        });
        let seen = self.inspector_seen.take();
        self.send_seen("issue.update", remote, json!({"patch": patch}), seen);
        self.load_inspector();
    }

    /// The dialog on screen, also while one of its menus is open.
    fn dialog(&self) -> Option<&Overlay> {
        match &self.ov {
            Some(Overlay::Menu(m)) => m.back.as_deref(),
            o => o.as_ref(),
        }
    }
    /// The open dialog holds something typed or undecided, so nothing may take its place.
    pub(crate) fn holding(&self) -> bool {
        match self.dialog() {
            Some(Overlay::NewIssue | Overlay::NewProject) => {
                typed(&self.draft.title) || typed(&self.draft.desc)
            }
            Some(Overlay::Question { .. }) => typed(&self.question),
            Some(Overlay::Connect) => typed(&self.server),
            Some(Overlay::Evidence | Overlay::Conflict(_)) => true,
            _ => false,
        }
    }
    /// What an issue is called for good. Its number changes once the server has it.
    fn thread(&self, id: &str) -> String {
        self.remote(id).map_or_else(|| id.to_string(), |r| r.id)
    }

    pub(crate) fn can_restore_conflict(&self) -> bool {
        self.kept.is_some()
    }
    fn forget_write(&mut self, key: &str) {
        self.undo.retain_mut(|step| {
            let count = step.2.len();
            step.2.retain(|k| k != key);
            count == 0 || !step.2.is_empty()
        });
    }

    /// The store says it again whenever the workspace opens.
    fn keep_conflict(&mut self, write: Conflict) {
        if !matches!(&self.ov, Some(Overlay::Conflict(p)) if p.key == write.key)
            && !self.conflicts.iter().any(|p| p.key == write.key)
        {
            self.conflicts.push_back(write);
        }
    }
    fn offer_conflict(&mut self) {
        let mut read = matches!(self.ov, Some(Overlay::Conflict(_)));
        loop {
            if self.ov.is_none() {
                self.ov = self
                    .conflicts
                    .pop_front()
                    .map(|p| Overlay::Conflict(Box::new(p)));
            }
            // Only a confirmed row can satisfy a draft while the dialog is
            // open. Never dismiss it on the strength of an optimistic edit.
            let Some(Overlay::Conflict(p)) = &self.ov else {
                return;
            };
            if p.delivery.is_some()
                || !self.live.as_ref().is_some_and(sync::Handle::confirmed)
                || p.remaining(self).is_none_or(|fields| !fields.is_empty())
            {
                return;
            }
            if let Some(live) = &mut self.live {
                live.keep(p.key.clone(), true);
            }
            self.ov = None;
            // The next key was meant for the dialog, as with a menu that goes.
            if std::mem::take(&mut read) {
                self.say(target::SETTLED, ToastAct::None);
                self.menu_lost = true;
            }
        }
    }

    /// Evidence the disk or the server refused goes back into its dialog.
    fn offer_proof(&mut self) {
        if self.ov.is_none()
            && let Some(p) = self.refused_proofs.pop_front()
        {
            if p.op == "issue.create" {
                let text =
                    |k: &str| TextEdit::new(p.input["fields"][k].as_str().unwrap_or_default());
                (self.draft.title, self.draft.desc) = (text("title"), text("body"));
            }
            self.refused_proof = Some(p.key).filter(|k| !k.is_empty());
            let text = |k: &str| TextEdit::new(p.input["evidence"][k].as_str().unwrap_or_default());
            (self.source_ref, self.evidence) = (text("source_ref"), text("note"));
            self.awaiting_proof.push((p.op, p.base_rev, p.input, None));
            self.ov = Some(Overlay::Evidence);
        }
    }

    /// Whoever empties the field of a refused comment wants it gone.
    fn drop_emptied(&mut self) {
        if !typed(&self.comment)
            && let Some(key) = self.editing_comment.take()
        {
            self.refused_comments.retain(|p| p.key != key);
            if let Some(live) = &mut self.live {
                live.keep(key, true);
            }
            if let Some(Toast {
                act: ToastAct::Comment(_),
                ..
            }) = &self.toast
            {
                self.toast = None;
            }
        }
    }
    fn offer_comment(&mut self) {
        self.drop_emptied();
        if self.refused_comments.is_empty() {
            return;
        }
        let open = self.open.as_deref().and_then(|id| self.remote(id));
        if self.comment.text.is_empty()
            && let Some(r) = open
            && let Some(p) = self
                .refused_comments
                .iter()
                .find(|p| p.input["issue"] == r.id)
        {
            let words = p.input["body"].as_str().unwrap_or_default();
            caret::put(&mut self.comment, words);
            self.editing_comment = Some(p.key.clone());
        }
        let count = self.refused_comments.len();
        let p = &self.refused_comments[0];
        let Some(i) = self
            .db
            .issues
            .iter()
            .find(|i| i.remote.as_ref().is_some_and(|r| p.input["issue"] == r.id))
        else {
            return;
        };
        let msg = if count == 1 {
            "Comment not saved. Edit and resend.".into()
        } else {
            format!("{count} comments not saved. Edit and resend.")
        };
        self.say(msg, ToastAct::Comment(i.id.clone()));
    }

    pub fn undo(&mut self, sure: bool) {
        if self.kept.is_some()
            && self
                .ov
                .as_ref()
                .is_none_or(|o| matches!(o, Overlay::Conflict(_)))
            && let Some(p) = self.kept.take()
        {
            if let Some(Overlay::Conflict(current)) = self.ov.take() {
                self.conflicts.push_front(*current);
            }
            if let Some(live) = &mut self.live {
                live.keep(p.key.clone(), false);
            }
            self.ov = Some(Overlay::Conflict(p));
            self.toast = None;
            return;
        }
        if self.guard && !sure {
            self.guard = false;
            return self.say(
                "Key changes have no undo. The Vault shows who has access.",
                ToastAct::Vault,
            );
        }
        self.guard = false;
        let Some((db, item, keys, pages)) = self.undo.pop() else {
            return;
        };
        if !pages.is_empty() {
            let said = self.undo_pages(pages);
            return self.say(said, ToastAct::None);
        }
        if let Some(live) = &mut self.live
            && !keys.is_empty()
        {
            live.undo(keys);
            return self.say("Undo requested", ToastAct::None);
        }
        if let Some(db) = db {
            let pages = std::mem::replace(&mut self.db, db).pages;
            self.keep_pages(pages);
        }
        self.item = item;
        let known = |id: &String| {
            self.db.inbox.iter().any(|a| a.id == *id) || self.db.quiet.iter().any(|q| q.id == *id)
        };
        if !self.item.as_ref().is_some_and(known) {
            self.item = self.db.inbox.first().map(|a| a.id.clone());
        }
        self.repair();
        self.say("Undone", ToastAct::None);
    }
    /// Drop references to things that no longer exist.
    fn repair(&mut self) {
        let db = &self.db;
        self.sel.retain(|i| db.issue(i).is_some());
        if self.open.as_ref().is_some_and(|i| db.issue(i).is_none()) {
            self.open = None;
        }
        if let Some(Overlay::Peek { id }) = &self.ov
            && db.issue(id).is_none()
        {
            self.ov = None;
        }
        if self.proj.as_ref().is_some_and(|p| db.project(p).is_none()) {
            self.proj = None;
        }
        if db.page(&self.page).is_none() {
            self.page = db.pages.first().map(|p| p.id.clone()).unwrap_or_default();
        }
        if db.issue(&self.cur).is_none() {
            self.cur = self.first();
        }
        self.follow_inspector();
        self.repair_contacts();
    }
    /// The live replica changed underneath us. Keeps every bit of view state that still makes sense.
    pub fn replace_db(&mut self, mut db: Db) {
        let place = self.place();
        keep_handled(&mut db, &self.db, &self.dismissed);
        shown::keep_ticks(&self.db, &mut db);
        // Sync already replaced any local-only changes. Z must never restore a
        // snapshot that predates a live update, or undo the preceding write.
        if self.live.is_some() {
            for step in &mut self.undo {
                step.0 = None;
            }
        }
        // What somebody types in goes away. The words are sent while Zack still knows where they
        // belong, and come back as a refused edit if the server has no place for them either.
        if self.open.as_ref().is_some_and(|id| db.issue(id).is_none()) {
            self.commit_inspector();
        }
        self.follow_page(&db);
        self.db = db;
        let known = |id: &String| {
            self.db.inbox.iter().any(|a| a.id == *id) || self.db.quiet.iter().any(|q| q.id == *id)
        };
        if !self.item.as_ref().is_some_and(known) {
            self.item = self.db.inbox.first().map(|a| a.id.clone());
        }
        if self.cols.is_empty() {
            self.cols
                .extend(self.db.vault.first().map(|c| c.name.clone()));
        }
        self.tidy(place);
        self.repair();
        self.wiki_sync();
    }

    /// Close the workspace. Content, undo steps, open dialogs and typed text all belong to it.
    pub(crate) fn lock(&mut self, text: String) {
        let mut s = Self::new(Db::empty(), Theme::Dark, Accent::Steel);
        (s.t, s.mini) = (self.t, self.mini);
        (s.offline, s.queued, s.ids) = (self.offline, self.queued, self.ids);
        s.legacy = std::mem::take(&mut self.legacy);
        s.agents_open = self.agents_open.take();
        s.prefs = self.prefs.take();
        s.live = self.live.take();
        s.shell = std::mem::take(&mut self.shell);
        s.locked = Some(text);
        *self = s;
    }

    fn set_theme(&mut self, theme: Theme, accent: Accent) {
        self.t = Tokens::new(theme, accent);
        if let Some(p) = &self.prefs {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = std::fs::write(
                p,
                format!("{} {}\n", theme.id(), accent.name().to_lowercase()),
            ) {
                tracing::warn!("theme not saved: {e}");
            }
        }
    }

    // ── Actions ────────────────────────────────────────────────────────────

    /// Run an action and arm its timers.
    pub fn run(&mut self, act: Act, tx: &mut Tx) {
        if self.stops(&act, tx) {
            return;
        }
        if let Act::CopyDraft = act
            && let Some(Overlay::Conflict(p)) = &self.ov
            && let Some(text) = p.copy_text(self)
        {
            tx.copy(text);
        }
        if let Act::CopyLink(id) = &act {
            let draft = self.db.issue(id).is_some_and(|i| i.draft);
            tx.copy(format!(
                "zack://{}/{id}",
                if draft { "proposal" } else { "issue" }
            ));
        }
        if let Act::CopyLine(id) = &act
            && let Some(q) = self.db.quiet.iter().find(|q| q.id == *id)
        {
            tx.copy(q.line.clone());
        }
        if let Act::CopyPrompt = act {
            tx.copy(self.connect_prompt());
        }
        // These pages need a session that no agent on this computer finds in a file.
        let page = match &act {
            Act::Choose(id, 0) => self.release_page(id),
            Act::AddKey if !self.offline => {
                let live = self.live.as_ref();
                live.map(|l| format!("{}/keys", l.origin))
            }
            _ => None,
        };
        if let Some(url) = page {
            let shown = url.clone();
            let opened = tx.open_url_then(&url, move |s: &mut Self, result, _| {
                if result.is_err() {
                    s.say(
                        format!("Your browser did not open. Go to {shown}"),
                        ToastAct::None,
                    );
                }
            });
            if let Err(e) = opened {
                tracing::warn!("page not opened: {e:?}");
            }
        }
        if let Act::OpenUrl(u) = &act
            && let Err(e) = tx.open_url(u)
        {
            tracing::warn!("link not opened: {e:?}");
        }
        self.menu_lost = false;
        self.cut_off = None;
        let rows = self.layout();
        let before = (
            self.screen,
            self.open.clone(),
            self.page.clone(),
            self.field(),
        );
        let comment = matches!(act, Act::EditComment(_));
        let confirm = matches!(act, Act::Sure(Some(_))) && !self.pointer;
        let jump = match &act {
            Act::Jump(k) => Some(*k),
            _ => None,
        };
        self.apply(act);
        let field = self.field();
        if let Some(key) = self.contacts.focus.take() {
            tx.focus_when_shown(key, false);
        } else if confirm {
            tx.focus_when_shown("keep", true);
        } else if comment {
            tx.focus_when_shown("comment", false);
        } else if field.is_some() && field != before.3 {
            tx.focus_when_shown(field.unwrap_or_default(), false);
        } else if (before.0, &before.1, &before.2) != (self.screen, &self.open, &self.page)
            || (before.3.is_some() && field.is_none())
        {
            tx.blur();
        }
        if let Some(k) = jump {
            tx.scroll_key_to(k, 20.0);
        }
        if comment || field.is_some() || self.screen != Screen::Wiki {
            // The caret goes there and not into the page.
            self.wiki.want = None;
        }
        self.wiki_done(tx);
        if let Some(Overlay::Menu(m)) = &self.ov {
            tx.scroll_into_view(m.anchor.clone());
        } else if !self.pointer
            && rows != self.layout()
            && let Some(row) = self.cursor_row()
        {
            tx.scroll_into_view(row);
        }
        self.arm(tx);
        crate::platform::links::poll(self, tx);
    }
    /// The text field the open dialog starts in.
    fn field(&self) -> Option<&'static str> {
        match &self.ov {
            Some(Overlay::Palette { .. }) => Some("palette-input"),
            Some(Overlay::Evidence) => Some("proof-source"),
            Some(Overlay::NewIssue) => Some("new-title"),
            Some(Overlay::NewProject) => Some("newp-title"),
            Some(Overlay::Connect) => Some("server"),
            Some(Overlay::Question { .. }) => Some("question-input"),
            _ => None,
        }
    }
    pub(crate) fn arm(&mut self, tx: &mut Tx) {
        crate::platform::frame::dress(self, tx);
        let now = tx.clock();
        self.timers
            .extend(self.pending.drain(..).map(|(d, t)| (now + d, t)));
        if let Some(due) = self.timers.iter().map(|t| t.0).min_by(f64::total_cmp) {
            tx.wake_at(due);
        }
    }
    /// Rune calls this on wakes. Returns whether anything visible changed.
    pub fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        if let Some(k) = self.scene_scroll.take() {
            tx.instant();
            tx.scroll_key_to(k, 20.0);
            changed = true;
        }
        let (due, later) = std::mem::take(&mut self.timers)
            .into_iter()
            .partition(|t| t.0 <= now);
        self.timers = later;
        for (_, t) in Vec::<(f64, Timer)>::from_iter(due as Vec<_>) {
            changed |= self.fire(t);
        }
        changed |= self.window(tx.window_visible());
        changed |= self.hear_sign_in(tx);
        let writing = self.writing();
        let heard = self.hear();
        changed |= heard;
        self.offer_dialog();
        self.offer_proof();
        self.offer_conflict();
        self.follow_menu(heard, tx);
        self.after_caret(writing, tx);
        self.arm(tx);
        changed
    }
    /// The same for a sign-in that runs. The browser opens from here, so it needs `tx`.
    fn hear_sign_in(&mut self, tx: &mut Tx) -> bool {
        let steps = self.welcome.as_ref().and_then(|w| w.running.as_ref());
        let news = steps.map(signin::Handle::drain).unwrap_or_default();
        let changed = !news.is_empty();
        for n in news {
            match n {
                signin::News::Step(step) => {
                    if let Step::Approve { link, .. } = &step
                        && let Err(e) = tx.open_url(link)
                    {
                        tracing::warn!("sign-in page not opened: {e:?}");
                    }
                    if let Some(w) = &mut self.welcome {
                        w.step = step;
                    }
                }
                signin::News::Done(login, agents, note) => {
                    self.signed_in(|| crate::app::open(*login), &agents, note);
                }
            }
        }
        changed
    }
    /// What the worker says since the last time. True if there was something.
    pub(crate) fn hear(&mut self) -> bool {
        let before = self.before_news();
        let mut closed = false;
        let news = self.live.as_mut().map(|l| l.drain()).unwrap_or_default();
        let changed = !news.is_empty();
        for n in news {
            match n {
                sync::News::Db(db) => {
                    (self.locked, self.closing) = (None, None);
                    self.replace_db(*db);
                    self.wiki_told();
                }
                sync::News::VaultUnavailable(v) => self.vault_unavailable = v,
                sync::News::Locked(text) => closed |= self.close(text),
                sync::News::Drafts(d) => self.bring_back(d),
                sync::News::Link {
                    offline,
                    queued,
                    unconfirmed,
                } => {
                    self.unconfirmed = unconfirmed;
                    (self.offline, self.queued) = (offline, queued);
                    // A list from before the connection broke is not fresh.
                    self.current = !offline;
                }
                sync::News::Retired(key) => self.forget_write(&key),
                sync::News::UnknownDelivery {
                    write,
                    undo,
                    original,
                } => {
                    self.forget_write(&write.key);
                    let question = if undo {
                        DeliveryQuestion::CheckUndo
                    } else {
                        DeliveryQuestion::Resend
                    };
                    self.keep_conflict(Conflict {
                        write,
                        before: original.map(Value::String),
                        restored: false,
                        decision: None,
                        delivery: Some(question),
                    });
                }
                sync::News::Rejected {
                    write,
                    before,
                    text,
                    stale,
                    restored,
                } => {
                    self.forget_write(&write.key);
                    if write.op != "issue.create"
                        && write.op != "issue.comment"
                        && (stale || write.input.get("evidence").is_none())
                        && (restored || write.reviewable(stale))
                    {
                        let decision = ((stale && write.is_decision())
                            || (!restored && write.decision_kind().is_some()))
                        .then(|| text.clone());
                        if !stale && decision.is_none() {
                            self.say(text, ToastAct::None);
                        }
                        self.keep_conflict(Conflict {
                            write,
                            before,
                            restored,
                            decision,
                            delivery: None,
                        });
                        if self.toast.as_ref().is_some_and(|t| t.act == ToastAct::Undo)
                            && self.kept.is_none()
                        {
                            self.toast = None;
                        }
                    } else if write.op == "issue.comment" {
                        if self.db.issues.iter().any(|i| {
                            i.remote
                                .as_ref()
                                .is_some_and(|r| write.input["issue"] == r.id)
                        }) {
                            if !self.refused_comments.iter().any(|p| p.key == write.key) {
                                self.refused_comments.push_back(write);
                            }
                            self.offer_comment();
                        } else {
                            self.keep_conflict(Conflict {
                                write,
                                before,
                                restored,
                                decision: None,
                                delivery: None,
                            });
                        }
                    } else if write.input.get("evidence").is_some() {
                        let open = self.refused_proof.as_ref() == Some(&write.key);
                        if !open && !self.refused_proofs.iter().any(|p| p.key == write.key) {
                            self.refused_proofs.push_back(write);
                        }
                        self.say(text, ToastAct::None);
                    } else if write.op == "issue.create" {
                        let f = &write.input["fields"];
                        let mut d = draft();
                        d.replaces = Some(write.key);
                        d.title = TextEdit::new(f["title"].as_str().unwrap_or_default());
                        d.desc = TextEdit::new(f["body"].as_str().unwrap_or_default());
                        d.prio = PRIORITY_WIRE
                            .iter()
                            .position(|v| f["priority"] == *v)
                            .unwrap_or(0) as u8;
                        d.who = self
                            .db
                            .who
                            .iter()
                            .find(|w| w.remote.as_ref().is_some_and(|r| f["assignee"] == r.id))
                            .map(|w| w.id.clone())
                            .unwrap_or_default();
                        d.project = self
                            .db
                            .projects
                            .iter()
                            .find(|p| p.remote.as_ref().is_some_and(|r| f["project"] == r.id))
                            .map(|p| p.id.clone())
                            .unwrap_or_default();
                        if self.ov.is_none() {
                            self.draft = d;
                            self.ov = Some(Overlay::NewIssue);
                            self.say(text, ToastAct::None);
                        } else {
                            self.refused_drafts.push(d);
                            self.say(
                                "Not saved. Open New issue to edit your draft.",
                                ToastAct::None,
                            );
                        }
                    } else {
                        self.say(text, ToastAct::Retry(write.key));
                    }
                }
                sync::News::Unreadable(file) => {
                    if !self.legacy.contains(&file) {
                        self.legacy.push(file);
                    }
                }
                sync::News::Say(text) => self.say(text, ToastAct::None),
                sync::News::Kept(k) => self.wiki_kept(k),
                sync::News::Settled(page) => self.wiki_done_with(&page),
                sync::News::Archive { page, seen } => self.wiki_changed_page(page, seen),
                sync::News::History { page, found } => self.wiki_history(&page, found),
                sync::News::Refused(text) => {
                    self.refused = Some(text.clone());
                    self.say(text, ToastAct::None);
                }
            }
        }
        self.after_news(before, closed);
        changed
    }
    /// Scenes are still pictures: nothing in them expires.
    pub fn freeze(&mut self) {
        self.pending.clear();
        self.timers.clear();
    }

    fn fire(&mut self, t: Timer) -> bool {
        match t {
            Timer::Toast(id) => {
                let mine = self.toast.as_ref().is_some_and(|x| x.id == id);
                if mine {
                    self.kept = None;
                    self.toast = None;
                }
                mine
            }
            Timer::SavePage => {
                self.wiki_save();
                true
            }
            Timer::Close => {
                if let Some(why) = self.closing.clone() {
                    let before = self.before_news();
                    let closed = self.close(why);
                    self.after_news(before, closed);
                }
                true
            }
            Timer::LiveEvents => {
                self.secure(|db| {
                    if let Some(i) = db.issue_mut("Z-42") {
                        log(
                            i,
                            "codex-hetzner",
                            "replayed 3 live events, all signatures match",
                        );
                        i.stand = Some(Stand {
                            by: "codex-hetzner".into(),
                            at: "now".into(),
                            done: "3 live events verified on hetzner-01".into(),
                            next: "Reject events older than 5 minutes".into(),
                            ..Stand::default()
                        });
                    }
                    if let Some(c) = db.vault.first_mut() {
                        c.last = "codex-hetzner".into();
                    }
                });
                true
            }
            Timer::AgentConnects => {
                self.connect_studio();
                true
            }
            Timer::Lease => {
                for db in self
                    .undo
                    .iter_mut()
                    .filter_map(|u| u.0.as_mut())
                    .chain([&mut self.db])
                {
                    db.leases.iter_mut().for_each(|l| l.min -= 1);
                    db.leases.retain(|l| l.min > 0);
                }
                self.after(60.0, Timer::Lease);
                self.screen == Screen::Agents && self.vault_tab
            }
        }
    }
    /// The demo agent answers the connect prompt.
    pub fn connect_studio(&mut self) {
        const ID: &str = "claude-studio";
        let guard = self.guard;
        self.secure(|db| {
            if db.person(ID).is_none() {
                db.who.push(Who {
                    id: ID.into(),
                    name: ID.into(),
                    human: false,
                    boss: db.me.clone(),
                    short: "cs".into(),
                    remote: None,
                });
            }
            if db.agent(ID).is_none() {
                let a = Agent {
                    id: ID.into(),
                    state: AgentState::Idle,
                    on: String::new(),
                    machine: "Mac Studio".into(),
                    wake: "Instantly".into(),
                    access: "issues".into(),
                    target: None,
                };
                db.agents.insert(0, a);
            }
        });
        self.guard = guard;
        self.conn = 2;
    }
    /// The server to sign in to: the one just typed, else the one this window belongs to.
    fn origin(&self) -> String {
        let typed = self.server.text.trim();
        let field = matches!(self.ov, Some(Overlay::Connect))
            || self.welcome.as_ref().is_some_and(|w| w.ask);
        let typed = (field && !typed.is_empty()).then(|| typed.to_owned());
        typed
            .or_else(|| self.welcome.as_ref()?.origin.clone())
            .or_else(|| self.live.as_ref().map(|l| l.origin.clone()))
            .or_else(|| signin::server(&signin::root(|k| std::env::var_os(k))?))
            .unwrap_or_default()
    }
    fn sign_in(&mut self) {
        let origin = self.origin();
        let ask = origin.is_empty() || self.welcome.as_ref().is_some_and(|w| w.ask);
        let returning = self.live.is_some() || self.welcome.as_ref().is_some_and(|w| w.returning);
        if origin.is_empty() {
            // Nobody named a server, so nobody is asked. The screen has the field for it.
            let shown = self.ov.is_none() && self.welcome.as_ref().is_some_and(|w| w.ask);
            self.ov = None;
            self.welcome = Some(Welcome {
                step: match shown {
                    true => Step::Failed("Type the address of your team's server first.".into()),
                    false => Step::Ready,
                },
                problem: self.welcome.take().and_then(|w| w.problem),
                returning,
                origin: None,
                ask,
                running: None,
            });
            return;
        }
        let running = signin::root(|k| std::env::var_os(k))
            .ok_or_else(|| "This device has no home folder for Zack.".to_string())
            .and_then(|root| {
                let options = signin::Options {
                    origin: origin.clone(),
                    root,
                    cli: signin::cli(),
                    browser: zack_proto::loopback::browser().is_some(),
                    second: std::time::Duration::from_secs(1),
                };
                signin::start(options, crate::app::wake)
            });
        let (step, running) = match running {
            Ok(h) => (Step::Asking, Some(h)),
            Err(why) => (Step::Failed(why), None),
        };
        self.ov = None;
        self.welcome = Some(Welcome {
            step,
            problem: None,
            returning,
            origin: Some(origin),
            ask,
            running,
        });
    }
    /// The browser approved. The workspace takes the place of whatever was on screen.
    pub(crate) fn signed_in(
        &mut self,
        open: impl FnOnce() -> Result<sync::Handle, String>,
        agents: &[signin::Agent],
        note: Option<String>,
    ) {
        // The workspace that was open goes with every typed word in it. They have to be on the disk
        // first, also because the same person reads them from there again.
        let mut kept = self.keep_text();
        // The store says what it had right after the first rows, and takes no draft before that is
        // heard. It has said so by now.
        if !self.drafts_known && self.hear() {
            kept = self.keep_text();
        }
        let kept = match kept {
            Err(e) if !self.gone() || self.unsent().is_some() => Err(e),
            _ => Ok(()),
        };
        let handle = match kept.and_then(|()| open()) {
            Ok(handle) => handle,
            Err(why) => {
                if let Some(w) = &mut self.welcome {
                    w.step = Step::Failed(why);
                }
                return;
            }
        };
        let before = self.before_news();
        let mut s = Self::live(handle);
        (s.t, s.mini, s.ids) = (self.t, self.mini, self.ids);
        s.prefs = self.prefs.take();
        s.shell = std::mem::take(&mut self.shell);
        *self = s;
        self.after_news(before, true);
        let names = |ok: bool| -> Vec<&str> {
            let of = agents.iter().filter(|a| a.ok == ok);
            of.map(|a| a.name.as_str()).collect()
        };
        let (good, bad) = (names(true), names(false));
        let bad = (!bad.is_empty()).then(|| {
            format!(
                "{} needs a look. Run zack doctor in a terminal.",
                bad.join(", ")
            )
        });
        // What is still open has a place of its own and stays there.
        let open = self.agents_open.is_some();
        let lines: Vec<String> = note.filter(|_| !open).into_iter().chain(bad).collect();
        if !lines.is_empty() {
            self.say(lines.join(" "), ToastAct::None);
        } else if !good.is_empty() && !open {
            // More names than this do not fit in one line.
            let what = match good.len() {
                ..=3 => good.join(", "),
                n => format!("{n} agents"),
            };
            self.say(format!("Connected {what}"), ToastAct::None);
        }
    }
    /// For an agent, which may not have the `zack` command yet.
    pub fn connect_prompt(&self) -> String {
        match &self.live {
            Some(l) => format!(
                "Read {0}/setup.md and run zack connect --url {0} to connect yourself to this workspace.",
                l.origin
            ),
            None => "Connect to my Zack workspace: open https://zack.example/connect/K7Q4-M2XD and follow the steps \
                     there. The code works once and expires in 10 minutes."
                .into(),
        }
    }

    pub fn apply(&mut self, act: Act) {
        // One rule for menus, keys, links and clicks: unsent text survives. What a dialog does itself
        // and what leaves it open is named here, so a new action cannot break the rule.
        let stays = matches!(
            act,
            Act::CloseOverlay
                | Act::MenuRun(_)
                | Act::DraftMenu(_)
                | Act::DraftSet(..)
                | Act::Create
                | Act::CreateProject
                | Act::SubmitEvidence
                | Act::Ask(_)
                | Act::Retry(_)
                | Act::Undo { .. }
                | Act::CopyPrompt
                | Act::CopyDraft
                | Act::CopyLink(_)
                | Act::CopyLine(_)
                | Act::OpenUrl(_)
                | Act::Theme(_)
                | Act::Accent(_)
                | Act::Mini
        ) || matches!((&act, &self.ov), (Act::SignIn, Some(Overlay::Connect)));
        if !stays && self.holding() {
            return self.say("Finish or close this dialog first", ToastAct::None);
        }
        let place = self.place();
        if self.sure.is_some()
            && !matches!(act, Act::Sure(_) | Act::Revoke(_) | Act::RevokeAgent(_))
        {
            self.sure = None;
        }
        // Letters of the open page never wait for longer than the next action.
        self.wiki_save();
        self.act(act);
        self.wiki_sync();
        self.tidy(place);
    }
    fn act(&mut self, act: Act) {
        let was_vault = self.screen == Screen::Agents && self.vault_tab;
        match act {
            Act::Go(v) => {
                self.commit_inspector();
                self.wiki.lost = None;
                self.screen = v;
                self.proj = None;
                self.contacts.leave();
                self.open = None;
                self.ov = None;
                self.team = false;
                self.cur = self.first();
            }
            Act::OpenProject(p) => {
                self.commit_inspector();
                self.screen = Screen::Projects;
                self.proj = Some(p);
                self.contacts.leave();
                self.open = None;
                self.ov = None;
                self.team = false;
                self.cur = self.first();
            }
            Act::OpenPage(p) => {
                self.commit_inspector();
                self.wiki.lost = None;
                self.screen = Screen::Wiki;
                self.page = p;
                self.open = None;
                self.ov = None;
                self.team = false;
            }
            Act::Item(v) => {
                self.commit_inspector();
                self.item = Some(v);
                self.listing = false;
                self.open = None;
            }
            Act::Answer(issue) => match self
                .db
                .inbox
                .iter()
                .find(|a| a.issue == issue)
                .map(|a| a.id.clone())
            {
                Some(id) => {
                    self.apply(Act::Go(Screen::Inbox));
                    self.item = Some(id);
                }
                None => self.apply(Act::Open(issue)),
            },
            Act::Choose(id, n) => self.decide(&id, n, None),
            Act::Reply(id) => {
                let text = self
                    .reply
                    .get(&id)
                    .map(|t| t.text.trim().to_string())
                    .unwrap_or_default();
                if !text.is_empty() {
                    self.decide(&id, 0, Some(text));
                }
            }
            Act::Tick(id, n) => {
                if let Some(o) = self
                    .db
                    .inbox
                    .iter_mut()
                    .find(|a| a.id == id)
                    .and_then(|a| a.opts.get_mut(n))
                {
                    o.on = !o.on;
                }
            }
            Act::TickKey(id, n) => {
                if let Some(o) = self
                    .db
                    .inbox
                    .iter_mut()
                    .find(|a| a.id == id)
                    .and_then(|a| a.keys.get_mut(n))
                {
                    o.on = !o.on;
                }
            }
            Act::Access(id, min) => {
                self.access.insert(id, min);
            }
            Act::SnoozeMenu(id) => {
                let item = |t: &str, z| MenuItem {
                    glyph: Glyph::None,
                    text: t.into(),
                    on: false,
                    act: Act::Snooze(id.clone(), z),
                };
                let items = vec![
                    item("In 1 hour", Snooze::Hour),
                    item("Tomorrow, 9:00", Snooze::Tomorrow),
                    item("Monday, 9:00", Snooze::Monday),
                ];
                self.menu(About::Question(id), "Snooze until", "snooze", items);
            }
            Act::Snooze(id, z) => {
                let next = self.next_item(&id);
                let Some(remote) = self.ask(&id).map(|a| a.remote.clone()) else {
                    return;
                };
                let msg = match z {
                    Snooze::Hour => "Snoozed for 1 hour",
                    Snooze::Tomorrow => "Snoozed until tomorrow",
                    Snooze::Monday => "Snoozed until Monday",
                };
                self.change(msg, |db| {
                    if let Some(n) = db.inbox.iter().position(|a| a.id == id) {
                        let a = db.inbox.remove(n);
                        db.snoozed.push(a);
                    }
                });
                self.send(
                    "request.answer",
                    remote,
                    json!({"reply": {"type": "snooze", "until": sync::snooze_time(z)}}),
                );
                self.item = next;
            }
            Act::Dismiss(id) => {
                let next = self.next_item(&id);
                if let Some(a) = self.ask(&id).filter(|a| a.kind == AskKind::Notice).cloned() {
                    self.change("Dismissed", |db| db.inbox.retain(|x| x.id != id));
                    self.send("request.stop", a.remote, json!({"reason":"Seen"}));
                    self.item = next;
                } else if let Some(a) = self.ask(&id).cloned() {
                    let me = self.db.me.clone();
                    self.change(
                        format!("Closed without an answer. {} is blocked.", a.issue),
                        |db| {
                            db.inbox.retain(|x| x.id != id);
                            if let Some(i) = db.issue_mut(&a.issue) {
                                i.unmet = true;
                                log(i, &me, "closed the question without an answer");
                            }
                        },
                    );
                    match a.kind {
                        AskKind::Single | AskKind::Multi => self.send(
                            "request.stop",
                            a.remote,
                            json!({"reason":"Closed without an answer"}),
                        ),
                        AskKind::Keys => self.send_answer(&a, 1, None, self.access_of(&a)),
                        AskKind::Handoff => self.send(
                            "request.answer",
                            a.remote,
                            json!({"reply":{"type":"reject"}}),
                        ),
                        AskKind::Notice => {}
                    }
                    self.item = next;
                } else {
                    self.dismissed.insert(id.clone());
                    self.change("Dismissed", |db| db.quiet.retain(|x| x.id != id));
                    self.item = self.db.inbox.first().map(|a| a.id.clone());
                }
            }
            Act::Open(id) => {
                if self.db.issue(&id).is_none() {
                    return;
                }
                self.commit_inspector();
                self.drop_emptied();
                let thread = self.thread(&id);
                if self.comment_on != thread {
                    let text = std::mem::take(&mut self.comment);
                    let of = std::mem::replace(&mut self.comment_on, thread);
                    if let Some(key) = self.editing_comment.take()
                        && let Some(p) = self.refused_comments.iter_mut().find(|p| p.key == key)
                    {
                        p.input["body"] = json!(text.text);
                    } else if typed(&text) {
                        self.comments.insert(of, text);
                    }
                    self.comment = self.comments.remove(&self.comment_on).unwrap_or_default();
                }
                self.go_to(id.clone());
                if self.open.as_ref() != Some(&id) {
                    self.inspector_of = None;
                }
                self.open = Some(id);
                self.ov = None;
                self.team = false;
                self.offer_comment();
                self.load_inspector();
            }
            Act::Close => {
                self.commit_inspector();
                self.drop_emptied();
                self.open = None;
            }
            Act::Pick(id) => {
                if !self.sel.remove(&id) {
                    self.sel.insert(id.clone());
                }
                self.go_to(id);
            }
            Act::PickTo(id) => {
                let o = self.order();
                let at = |x: &String| o.iter().position(|y| y == x);
                let Some(b) = at(&id) else {
                    return;
                };
                let a = at(self.open.as_ref().unwrap_or(&self.from)).unwrap_or(b);
                self.sel.extend(o[a.min(b)..=a.max(b)].iter().cloned());
                self.go_to(id);
            }
            Act::Unselect => self.sel.clear(),
            Act::BulkMenu(p) => {
                let ids = self.sel.iter().cloned().collect();
                self.issue_menu(p, ids, &format!("bulk-{p:?}"));
            }
            Act::PropMenu(p, id) => {
                // The inspector shows one issue, and its menus stand at that one.
                if self.open.is_none() && !self.sel.is_empty() {
                    self.apply(Act::BulkMenu(p));
                } else {
                    let anchor = if self.open.as_ref() == Some(&id) {
                        format!("prop-{p:?}")
                    } else {
                        format!("row-{id}")
                    };
                    self.issue_menu(p, vec![id], &anchor);
                }
            }
            Act::Status(ids, st) => self.set_status(ids, st),
            Act::Priority(ids, p) => {
                let name = PRIORITY[p as usize];
                let done = self.set(
                    &ids,
                    format!("set to {name}"),
                    |_, _| format!("changed priority to {name}"),
                    |i| i.prio = p,
                );
                for id in done {
                    let r = self.remote(&id);
                    self.send(
                        "issue.update",
                        r,
                        json!({"patch": {"priority": PRIORITY_WIRE[p as usize]}}),
                    );
                }
            }
            Act::Assign(ids, who) => {
                let name = self.db.name(&who).to_string();
                let done = self.set(
                    &ids,
                    format!("assigned to {name}"),
                    |_, _| format!("changed assignee to {name}"),
                    |i| {
                        i.who = who.clone();
                    },
                );
                let to = self.person_id(&who);
                for id in done {
                    let r = self.remote(&id);
                    self.send("issue.update", r, json!({"patch": {"assignee": to}}));
                }
            }
            Act::Move(ids, p) => {
                let name = self
                    .db
                    .project(&p)
                    .map(|p| p.name.clone())
                    .unwrap_or_default();
                let done = self.set(
                    &ids,
                    format!("moved to {name}"),
                    |_, _| format!("changed project to {name}"),
                    |i| {
                        i.project = p.clone();
                    },
                );
                let to = self.project_id(&p);
                for id in done {
                    let r = self.remote(&id);
                    self.send("issue.update", r, json!({"patch": {"project": to}}));
                }
            }
            Act::Block(id, by) => {
                let me = self.db.me.clone();
                let ends = (self.remote(&by), self.remote(&id).map(|r| r.id));
                self.change(format!("{id} is blocked by {by}"), |db| {
                    if let Some(b) = db.issue_mut(&by) {
                        b.blocks.push(id.clone());
                    }
                    if let Some(i) = db.issue_mut(&id) {
                        log(i, &me, &format!("marked it as blocked by {by}"));
                    }
                });
                if let (Some(a), Some(b)) = ends {
                    self.send(
                        "issue.relate",
                        Some(a),
                        json!({"to": b, "relation": "blocks", "remove": false}),
                    );
                }
            }
            Act::Ask(id) => {
                let text = self.question.text.trim().to_string();
                self.ov = None;
                if text.is_empty() {
                    return;
                }
                let me = self.db.me.clone();
                let ask = Ask {
                    minutes: None,
                    id: self.id("ask"),
                    issue: id.clone(),
                    kind: AskKind::Single,
                    from: me.clone(),
                    to: String::new(),
                    at: "now".into(),
                    q: text.clone(),
                    cx: "You parked this question here. The issue continues once you answer it."
                        .into(),
                    key: String::new(),
                    collection: String::new(),
                    opts: vec![],
                    keys: vec![],
                    remote: None,
                    target: None,
                };
                self.question.clear();
                let to = self.person_id(&me);
                let issue = self.remote(&id).map(|r| r.id);
                self.change(format!("{id} waits for your answer"), |db| {
                    if let Some(i) = db.issue_mut(&id) {
                        log(i, &me, &format!("asked: {text}"));
                    }
                    db.inbox.insert(0, ask);
                });
                self.item = self.db.inbox.first().map(|a| a.id.clone());
                let mut input = json!({"id": uuid::Uuid::new_v4(), "to": to, "question": text,
                    "deadline": sync::snooze_time(Snooze::Monday)});
                if let Some(i) = issue {
                    input["issue"] = json!(i);
                }
                self.send("request.ask", None, input);
            }
            Act::Approve(id) => self.approve(&id),
            Act::Discard(id) => {
                let remote = self.remote(&id);
                self.open = None;
                self.change("Draft discarded", |db| db.issues.retain(|i| i.id != id));
                self.repair();
                self.send("proposal.resolve", remote, json!({"decision": "reject"}));
            }
            Act::UndoActivity(id, n) => {
                let event = self
                    .db
                    .issue(&id)
                    .and_then(|i| i.act.get(n))
                    .and_then(|a| a.event.clone());
                if self.live.is_some() && event.is_none() {
                    return self.say("This change has no undo event.", ToastAct::None);
                }
                self.change(
                    if self.live.is_some() {
                        "Undo requested"
                    } else {
                        "Agent change undone"
                    },
                    |db| {
                        let Some(i) = db.issue_mut(&id) else { return };
                        let Some(a) = i.act.get_mut(n) else { return };
                        a.undone = true;
                        match a.undo.clone() {
                            Some(Change::Status(s)) => i.stored = s,
                            Some(Change::Priority(p)) => i.prio = p,
                            None => {}
                        }
                    },
                );
                if let Some(e) = event {
                    self.send("event.undo", None, json!({"event_id": e}));
                }
            }
            Act::EditComment(id) => {
                self.apply(Act::Open(id));
                self.toast = None;
            }
            Act::Comment => {
                let (Some(id), text) = (self.open.clone(), self.comment.text.trim().to_string())
                else {
                    return;
                };
                if text.is_empty() {
                    return;
                }
                self.comment.clear();
                let me = self.db.me.clone();
                self.change("", |db| {
                    if let Some(i) = db.issue_mut(&id) {
                        log(i, &me, &text);
                        i.act[0].say = true;
                    }
                });
                if let Some(r) = self.remote(&id) {
                    self.send(
                        "issue.comment",
                        None,
                        json!({"id": uuid::Uuid::new_v4(), "issue": r.id, "body": text}),
                    );
                    if let Some(key) = self.editing_comment.take() {
                        self.refused_comments.retain(|p| p.key != key);
                        self.toast = None;
                    }
                    self.offer_comment();
                }
            }
            Act::Fold(s) => {
                if !self.fold.remove(&s) {
                    self.fold.insert(s);
                }
            }
            Act::Listing => self.listing = !self.listing,
            Act::FoldQuiet => self.fold_quiet = !self.fold_quiet,
            Act::Board(b) => {
                self.board = b;
                if !self.order().contains(&self.cur) {
                    self.cur = self.first();
                }
            }
            Act::View(name) => {
                self.commit_inspector();
                let view = self.db.views.iter().find(|v| v.name == name);
                if let Some(v) = view {
                    self.board = v.board;
                }
                self.filter = view.map(|v| v.filter.clone()).unwrap_or_default();
                self.view = name;
                self.screen = Screen::Issues;
                self.proj = None;
                self.contacts.leave();
                self.open = None;
                self.ov = None;
                self.cur = self.first();
            }
            Act::FilterMenu => {
                let items = [
                    "Status",
                    "Project",
                    "Assignee",
                    "Label",
                    "Agent drafts",
                    "High and urgent",
                ]
                .iter()
                .enumerate()
                .map(|(n, t)| MenuItem {
                    glyph: Glyph::None,
                    text: (*t).into(),
                    on: false,
                    act: Act::FilterBy(n as u8),
                })
                .collect();
                self.menu(About::Nothing, "Filter by", "filter", items);
            }
            Act::FilterBy(n) => self.filter_by(n),
            Act::SetFilter(f) => {
                self.view = if f.is_empty() {
                    "All".into()
                } else {
                    String::new()
                };
                self.filter = f;
                self.cur = self.first();
            }
            Act::ClearFilter => self.apply(Act::SetFilter(Filter::default())),
            Act::SaveView => {
                if !self.can_save_view() {
                    return self.say(
                        "Remove the unsupported filter to save this view.",
                        ToastAct::None,
                    );
                }
                let parts = self.filter_names();
                let name = parts
                    .iter()
                    .map(|p| p.rsplit(": ").next().unwrap_or(p))
                    .collect::<Vec<_>>()
                    .join(", ");
                let view = SavedView {
                    board: self.board,
                    name: name.clone(),
                    filter: self.filter.clone(),
                    caption: parts.join(", "),
                };
                self.change(format!("View “{name}” saved"), |db| {
                    db.views.insert(0, view)
                });
                let input = sync::view_input(&name, &self.filter, self.board, &self.db);
                self.send("view.save", None, input);
                self.view = name;
            }
            Act::ProjectTab(t) => {
                self.ptab = t;
                self.cur = self.first();
            }
            Act::Side(s) => {
                self.side = s;
                self.cur = self.first();
            }
            Act::Health(h) => {
                let Some(p) = self.proj.as_ref().and_then(|p| self.db.project(p)).cloned() else {
                    return;
                };
                self.change(format!("{} is {}", p.name, h.name().to_lowercase()), |db| {
                    db.projects
                        .iter_mut()
                        .filter(|x| x.id == p.id)
                        .for_each(|x| x.health = h);
                });
                self.send("project.save", p.remote, json!({"health": h.wire()}));
            }
            Act::Facts => self.facts = !self.facts,
            Act::Jump(k) => {
                if k == "facts" {
                    self.facts = true;
                }
            }
            Act::Wiki(a) => self.wiki_do(a),
            Act::VaultTab(v) => self.vault_tab = v,
            Act::Collection(c) => {
                if !self.cols.remove(&c) {
                    self.cols.insert(c);
                }
            }
            Act::CopyPrompt => {
                self.conn = 1;
                if self.live.is_none() && self.db.agent("claude-studio").is_none() {
                    self.after(3.0, Timer::AgentConnects);
                }
            }
            Act::Sure(v) => self.sure = v,
            Act::RevokeAgent(id) => {
                if self.live.is_some() {
                    // The API has no operation that removes an agent. Taking its keys away is what we can do.
                    let leases: Vec<_> = self
                        .db
                        .leases
                        .iter()
                        .filter(|l| l.who == id)
                        .cloned()
                        .collect();
                    self.secure(|db| db.leases.retain(|l| l.who != id));
                    self.say(format!("{id} can no longer read any key"), ToastAct::Vault);
                    for l in leases {
                        self.send("key.revoke", l.remote, json!({}));
                    }
                    return;
                }
                self.secure(|db| {
                    db.agents.retain(|a| a.id != id);
                    db.leases.retain(|l| l.who != id);
                });
                self.say(format!("{id} no longer has access"), ToastAct::None);
            }
            Act::Revoke(id) => {
                let Some(l) = self.db.leases.iter().find(|l| l.id == id).cloned() else {
                    return;
                };
                self.secure(|db| db.leases.retain(|x| x.id != id));
                self.say(format!("{} revoked for {}", l.key, l.who), ToastAct::None);
                self.send("key.revoke", l.remote, json!({}));
            }
            Act::AddKey => self.say(
                if self.offline {
                    "Needs a connection. Keys are added in your browser."
                } else {
                    "Add it in your browser"
                },
                ToastAct::None,
            ),
            Act::OpenVault => {
                self.apply(Act::Go(Screen::Agents));
                self.vault_tab = true;
            }
            Act::Palette => {
                self.query.clear();
                self.team = false;
                self.pick_first();
            }
            Act::PaletteRun(id) => {
                let found = self.results().into_iter().flatten().find(|i| i.id() == id);
                let Some(found) = found else {
                    let kept = self.kept.take();
                    self.say(target::NO_RESULT, ToastAct::None);
                    self.kept = kept;
                    return;
                };
                self.ov = None;
                self.apply(found.act);
            }
            Act::MenuRun(n) => {
                let Some(Overlay::Menu(m)) = self.ov.take() else {
                    return;
                };
                if let Some(i) = m.items.get(n) {
                    self.apply(i.act.clone());
                }
                if self.ov.is_none() {
                    self.ov = m.back.map(|b| *b);
                }
            }
            Act::SubmitEvidence => {
                let proof = json!({"note": self.evidence.text.trim(), "source_ref": self.source_ref.text.trim()});
                if self.evidence.text.trim().is_empty()
                    || serde_json::from_value::<zack_proto::Proof>(proof.clone()).is_err()
                {
                    return self.say("Enter a source like Z-1 and a short note.", ToastAct::None);
                }
                if let Some(live) = &mut self.live {
                    for (op, base, mut input, seen) in self.awaiting_proof.drain(..) {
                        input["evidence"] = proof.clone();
                        let kept = (op == "page.save").then(|| self.wiki.sent(&input));
                        let kept = kept.flatten().or_else(|| self.refused_proof.take());
                        live.send_seen(&op, base, input, kept, seen);
                    }
                }
                self.ov = None;
                self.toast = None;
                self.refresh_drafts();
            }
            Act::CloseOverlay => {
                self.question.clear();
                self.ov = match self.ov.take() {
                    Some(Overlay::Conflict(p)) => {
                        if let Some(live) = &mut self.live {
                            live.keep(p.key.clone(), true);
                        }
                        self.say(
                            if p.delivery.is_some() {
                                "Nothing sent"
                            } else {
                                "Kept current version"
                            },
                            ToastAct::Undo,
                        );
                        self.kept = Some(p);
                        None
                    }
                    Some(Overlay::NewIssue) => {
                        if self.draft.replaces.is_some() {
                            self.refused_drafts
                                .push(std::mem::replace(&mut self.draft, draft()));
                            self.say("Draft kept. Open New issue to continue.", ToastAct::None);
                        }
                        None
                    }
                    Some(Overlay::Evidence) => {
                        let create = self
                            .awaiting_proof
                            .iter()
                            .any(|(op, ..)| op == "issue.create");
                        self.awaiting_proof.clear();
                        if create {
                            self.draft.replaces = self.refused_proof.take();
                        } else {
                            self.refused_proof = None;
                        }
                        if let Some(live) = &mut self.live {
                            // Pages already look as if it had been sent. Show the replica again.
                            live.refresh();
                        }
                        create.then_some(Overlay::NewIssue)
                    }
                    Some(Overlay::Menu(m)) => m.back.map(|b| *b),
                    _ => None,
                };
                self.refresh_drafts();
            }
            Act::CheckUpdates => self.shell.update.wanted = true,
            Act::ThemePicker => {
                self.team = false;
                self.ov = Some(Overlay::Theme);
                self.accent_over = None;
            }
            Act::Theme(t) => self.set_theme(t, self.t.accent_name),
            Act::Accent(a) => self.set_theme(self.t.theme, a),
            Act::Team => self.team = !self.team,
            Act::Mini => self.mini = !self.mini,
            Act::Undo { sure } => self.undo(sure),
            Act::New(title) => {
                if title.is_empty()
                    && let Some(draft) = self.refused_drafts.pop()
                {
                    self.draft = draft;
                    self.ov = Some(Overlay::NewIssue);
                    return;
                }
                self.draft = draft();
                self.draft.title = TextEdit::new(title);
                self.draft.project = self
                    .proj
                    .clone()
                    .or_else(|| self.db.projects.first().map(|p| p.id.clone()))
                    .unwrap_or_default();
                self.draft.who = self.db.me.clone();
                self.ov = Some(Overlay::NewIssue);
            }
            Act::DraftMenu(p) => {
                let d = &self.draft;
                let now = match p {
                    Prop::Priority => d.prio.to_string(),
                    Prop::Who => d.who.clone(),
                    Prop::Project => d.project.clone(),
                    Prop::Lead => d.lead.clone(),
                    _ => d.target.clone(),
                };
                let (title, items) = self.pick_items(p, Some(now), |v| Act::DraftSet(p, v));
                self.menu(About::Nothing, title, &format!("new-{p:?}"), items);
            }
            Act::DraftSet(p, v) => match p {
                Prop::Priority => self.draft.prio = v.parse().unwrap_or(0),
                Prop::Who => self.draft.who = v,
                Prop::Project => self.draft.project = v,
                Prop::Lead => self.draft.lead = v,
                _ => self.draft.target = v,
            },
            Act::Create => {
                let d = self.draft.clone();
                let title = d.title.text.trim().to_string();
                if title.is_empty() {
                    return;
                }
                self.ov = None;
                self.seq += 1;
                let id = if self.live.is_some() {
                    format!("New {}", self.seq)
                } else {
                    format!("Z-{}", self.seq)
                };
                let desc = d.desc.text.trim().to_string();
                let issue = Issue {
                    project: d.project.clone(),
                    prio: d.prio,
                    who: d.who.clone(),
                    up: "now".into(),
                    desc: if desc.is_empty() {
                        "No details yet.".into()
                    } else {
                        desc.clone()
                    },
                    side: self.side,
                    ..Issue::new(&id, &title, Stored::Todo)
                };
                let msg = if self.live.is_some() {
                    "Issue added locally".into()
                } else {
                    format!("{id} created")
                };
                self.change(msg, |db| db.issues.insert(0, issue));
                self.go_to(id);
                let mut fields = json!({
                    "title": title, "body": desc, "project": self.project_id(&d.project),
                    "priority": PRIORITY_WIRE[d.prio as usize], "assignee": self.person_id(&d.who),
                });
                // Unlike a patch, absent create fields must be omitted.
                fields.as_object_mut().unwrap().retain(|_, v| !v.is_null());
                let input = json!({"id": uuid::Uuid::new_v4(), "mode": zack_proto::Mode::Commit, "fields": fields});
                self.send("issue.create", None, input);
            }
            Act::NewProject => {
                self.draft = draft();
                self.draft.lead = self.db.me.clone();
                self.ov = Some(Overlay::NewProject);
            }
            Act::CreateProject => self.create_project(),
            Act::CopyDraft => self.say("Draft copied", ToastAct::None),
            Act::CopyLink(_) => self.say("Link copied", ToastAct::None),
            Act::CopyLine(_) => self.say("Copied. Paste it into that session.", ToastAct::None),
            Act::Shortcuts => self.ov = Some(Overlay::Keys),
            Act::ToggleOffline => {
                self.offline = !self.offline;
                self.queued = 2;
            }
            Act::HideLegacy(n) => {
                if n < self.legacy.len() {
                    self.legacy.remove(n);
                }
            }
            Act::ResetDemo => {
                let (t, prefs, demo) = (self.t, self.prefs.take(), self.demo);
                let shell = std::mem::take(&mut self.shell);
                *self = Self::mock();
                (self.t, self.prefs, self.demo, self.shell) = (t, prefs, demo, shell);
            }
            Act::Connect => {
                self.server.clear();
                self.ov = Some(Overlay::Connect);
            }
            Act::SignIn => self.sign_in(),
            Act::SignInCancel => {
                // Behind the sign-in is still the workspace that was open.
                let behind = self.live.is_some();
                match &mut self.welcome {
                    Some(w) if !behind => (w.step, w.running) = (Step::Ready, None),
                    _ => self.welcome = None,
                }
            }
            Act::Sample => {
                let (t, prefs) = (self.t, self.prefs.take());
                let shell = std::mem::take(&mut self.shell);
                *self = Self::demo();
                (self.t, self.prefs, self.shell) = (t, prefs, shell);
            }
            Act::Retry(key) => {
                let mut reviewed = None;
                if let Some(Overlay::Conflict(p)) = &self.ov
                    && p.key == key
                {
                    if p.settled(self).is_some() {
                        return;
                    }
                    if p.is_save() && !p.create_again(self) {
                        reviewed = p.reviewed(self);
                        if reviewed.is_none() || p.archived(self) {
                            return;
                        }
                    }
                    self.ov = None;
                }
                if let Some(live) = &mut self.live {
                    let sent = live.retry_reviewed(key, reviewed);
                    self.change("", |_| {});
                    self.undo.last_mut().unwrap().2.push(sent);
                }
                self.toast = None;
            }
            Act::OpenUrl(_) => {}
            Act::Contact(a) => self.contact(a),
        }
        let vault = self.screen == Screen::Agents && self.vault_tab;
        if was_vault != vault
            && let Some(live) = &mut self.live
        {
            live.vault(vault);
        }
        if !self.awaiting_proof.is_empty() {
            self.ov = Some(Overlay::Evidence);
        }
        self.offer_conflict();
    }

    fn set_status(&mut self, ids: Vec<String>, st: St) {
        let Some(stored) = st.writes() else {
            // Needs you and Blocked follow from questions and relations, so ask for one.
            let Some(id) = ids.first().cloned() else {
                return;
            };
            if self.db.issue(&id).is_none_or(|i| i.draft) {
                return self.say("Approve the draft first", ToastAct::None);
            }
            if st == St::Needs {
                self.question.clear();
                self.ov = Some(Overlay::Question { issue: id });
            } else {
                let items = self
                    .db
                    .issues
                    .iter()
                    .filter(|i| i.id != id && !i.draft && i.st != St::Done)
                    .map(|i| MenuItem {
                        glyph: Glyph::Ring(i.st),
                        text: format!("{} {}", i.id, i.title),
                        on: false,
                        act: Act::Block(id.clone(), i.id.clone()),
                    })
                    .collect();
                let title = format!("Blocked by, {id}");
                self.menu(
                    About::Blocker(id.clone()),
                    &title,
                    &format!("row-{id}"),
                    items,
                );
            }
            return;
        };
        let done = self.set(
            &ids,
            format!("moved to {}", st.name()),
            |_, i| format!("changed status from {} to {}", i.st.name(), st.name()),
            |i| {
                i.stored = stored;
                i.unmet = false;
            },
        );
        // An open question or blocker still decides what is shown. Say so instead of looking broken.
        if let [id] = &done[..]
            && let Some(i) = self.db.issue(id)
            && i.st != st
        {
            let why = if i.st == St::Needs {
                "a question is still open"
            } else {
                "another issue still blocks it"
            };
            self.say(
                format!("{id} is set to {}, but {why}", st.name()),
                ToastAct::Undo,
            );
        }
        for id in done {
            let r = self.remote(&id);
            self.send("issue.transition", r, json!({"status": stored.wire()}));
        }
    }

    fn approve(&mut self, id: &str) {
        if !self.db.issue(id).is_some_and(|i| i.draft) {
            return;
        }
        let remote = self.remote(id);
        self.seq += 1;
        let new = format!("Z-{}", self.seq);
        let me = self.db.me.clone();
        let msg = if self.live.is_some() {
            "Approval requested".into()
        } else {
            format!("Approved as {new}")
        };
        self.change(msg, |db| {
            if let Some(i) = db.issue_mut(id) {
                i.id = new.clone();
                i.draft = false;
                log(i, &me, "approved the draft");
            }
        });
        if self.open.as_deref() == Some(id) {
            self.open = Some(new.clone());
            self.inspector_of.clone_from(&self.open);
        }
        if self.comment_on == id {
            self.comment_on = new.clone();
        }
        if let Some(text) = self.comments.remove(id) {
            self.comments.insert(new.clone(), text);
        }
        for at in [&mut self.cur, &mut self.from] {
            if at == id {
                *at = new.clone();
            }
        }
        if self.sel.remove(id) {
            self.sel.insert(new);
        }
        self.send("proposal.resolve", remote, json!({"decision": "approve"}));
    }

    fn create_project(&mut self) {
        let d = self.draft.clone();
        let name = d.title.text.trim().to_string();
        if name.is_empty() {
            return;
        }
        let id = self.id("project-");
        let used: Vec<Bead> = self.db.projects.iter().map(|p| p.bead).collect();
        let target = chrono::NaiveDate::parse_from_str(&d.target, "%b %d %Y").ok();
        let day = match d.target.as_str() {
            "Jan 30" => 90,
            "Feb 27" => 118,
            "Mar 27" => 146,
            _ => target.map_or(0, |date| {
                self.db.timeline.today
                    + (date - chrono::Local::now().date_naive()).num_days() as i32
            }),
        };
        let goal = d.desc.text.trim().to_string();
        let project = Project {
            id: id.clone(),
            name: name.clone(),
            bead: Bead::ALL
                .into_iter()
                .find(|b| !used.contains(b))
                .unwrap_or(Bead::Slate),
            health: Health::Unknown,
            lead: d.lead.clone(),
            target: d.target,
            goal: goal.clone(),
            product: false,
            from: self.db.timeline.today,
            to: day,
            ms: vec![],
            remote: None,
        };
        self.ov = None;
        self.change(format!("{name} created"), |db| db.projects.push(project));
        let mut input = json!({"id": uuid::Uuid::new_v4(), "expected": "0", "name": name,
            "goal": goal, "lead_id": self.person_id(&d.lead), "health": "unknown"});
        if let Some(date) = target {
            input["target_date"] = json!(date.to_string());
        }
        self.send("project.save", None, input);
        if self.ptab != PTab::Roadmap || self.proj.is_some() {
            self.apply(Act::OpenProject(id));
        }
    }

    fn filter_by(&mut self, n: u8) {
        let f = self.filter.clone();
        let with = |g: &dyn Fn(&mut Filter)| {
            let mut x = f.clone();
            g(&mut x);
            Act::SetFilter(x)
        };
        let item = |glyph, text: &str, act| MenuItem {
            glyph,
            text: text.into(),
            on: false,
            act,
        };
        let (title, items) = match n {
            0 => (
                "Status",
                St::ORDER
                    .map(|s| item(Glyph::Ring(s), s.name(), with(&|f| f.st = Some(s))))
                    .to_vec(),
            ),
            1 => (
                "Project",
                self.db
                    .projects
                    .iter()
                    .map(|p| {
                        item(
                            Glyph::Bead(p.bead),
                            &p.name,
                            with(&|f| f.project = Some(p.id.clone())),
                        )
                    })
                    .collect(),
            ),
            2 => (
                "Assignee",
                vec![
                    item(
                        Glyph::Icon(&icons::USERS),
                        "People",
                        with(&|f| f.agent = Some(false)),
                    ),
                    item(
                        Glyph::Icon(&icons::BOLT),
                        "Agents",
                        with(&|f| f.agent = Some(true)),
                    ),
                ],
            ),
            3 => (
                "Label",
                self.db
                    .labels()
                    .iter()
                    .map(|l| item(Glyph::None, l, with(&|f| f.label = Some(l.clone()))))
                    .collect(),
            ),
            4 => return self.apply(with(&|f| f.draft = true)),
            _ => return self.apply(with(&|f| f.high = true)),
        };
        self.menu(About::Nothing, title, "filter", items);
    }
    pub fn can_save_view(&self) -> bool {
        self.live.is_none()
            || (self.filter.st.is_none_or(|s| s.writes().is_some())
                && self
                    .filter
                    .label
                    .as_ref()
                    .is_none_or(|l| self.db.label_ids.contains_key(l))
                && self
                    .filter
                    .project
                    .as_ref()
                    .is_none_or(|p| self.db.project(p).is_some_and(|p| p.remote.is_some())))
    }
    /// Names of the active filter parts, in chip order.
    pub fn filter_names(&self) -> Vec<String> {
        self.filter_parts().into_iter().map(|p| p.0).collect()
    }
    /// Chips with the filter that remains when the chip is removed.
    pub fn filter_parts(&self) -> Vec<(String, Filter)> {
        let f = &self.filter;
        let mut out = vec![];
        let mut add = |name: String, g: &dyn Fn(&mut Filter)| {
            let mut x = f.clone();
            g(&mut x);
            out.push((name, x));
        };
        if let Some(s) = f.st {
            add(format!("Status: {}", s.name()), &|f| f.st = None);
        }
        if let Some(p) = &f.project {
            let name = self.db.project(p).map_or(p.as_str(), |p| &p.name);
            add(format!("Project: {name}"), &|f| f.project = None);
        }
        if let Some(a) = f.agent {
            add(
                format!("Assignee: {}", if a { "Agents" } else { "People" }),
                &|f| f.agent = None,
            );
        }
        if let Some(l) = &f.label {
            add(format!("Label: {l}"), &|f| f.label = None);
        }
        if f.draft {
            add("Agent drafts".into(), &|f| f.draft = false);
        }
        if f.high {
            add("High and urgent".into(), &|f| f.high = false);
        }
        out
    }

    // ── Command palette ────────────────────────────────────────────────────

    fn commands(&self) -> Vec<PalItem> {
        let c = |text: &str, icon, act, keys| PalItem {
            glyph: Glyph::Icon(icon),
            text: text.into(),
            number: String::new(),
            draft: false,
            keys,
            act,
        };
        let mut v = vec![
            c("New issue", &icons::PLUS, Act::New(String::new()), "C"),
            c("Go to Inbox", &icons::INBOX, Act::Go(Screen::Inbox), "G I"),
            c("Go to My Issues", &icons::USER, Act::Go(Screen::My), "G M"),
            c(
                "Go to All Issues",
                &icons::ISSUES,
                Act::Go(Screen::Issues),
                "G A",
            ),
            c(
                "Go to Projects",
                &icons::PROJECT,
                Act::Go(Screen::Projects),
                "G P",
            ),
            c("Go to Views", &icons::VIEWS, Act::Go(Screen::Views), "G V"),
            c(
                "Go to Wiki & Memory",
                &icons::WIKI,
                Act::Go(Screen::Wiki),
                "G W",
            ),
            c(
                "Go to Agents & Vault",
                &icons::KEY,
                Act::Go(Screen::Agents),
                "G K",
            ),
            c(
                "Open roadmap",
                &icons::CAL2,
                Act::ProjectTab(PTab::Roadmap),
                "",
            ),
            c("New project", &icons::PROJECT, Act::NewProject, ""),
        ];
        if self.proj.is_some() {
            v.push(c(
                "Add contact",
                &icons::USERS,
                Act::Contact(ContactAct::Start),
                if self.on_contacts() { "N" } else { "" },
            ));
        }
        v.extend([
            c("Copy connect prompt", &icons::COPY, Act::CopyPrompt, ""),
            c(
                "Theme and accent",
                &icons::PALETTE,
                Act::ThemePicker,
                "Shift V",
            ),
        ]);
        v.extend(Theme::ALL.map(|t| {
            c(
                &format!("Theme: {}", t.name()),
                &icons::PALETTE,
                Act::Theme(t),
                "",
            )
        }));
        v.extend(Accent::ALL.map(|a| {
            c(
                &format!("Accent: {}", a.name()),
                &icons::PALETTE,
                Act::Accent(a),
                "",
            )
        }));
        if self.demo {
            v.push(c("Sign in", &icons::PLUG, Act::SignIn, ""));
        }
        v.push(c("Keyboard shortcuts", &icons::CMD, Act::Shortcuts, "?"));
        v.push(c("Check for updates", &icons::CYCLE, Act::CheckUpdates, ""));
        if self.live.is_none() {
            v.push(c(
                "Demo: toggle offline state",
                &icons::OFF,
                Act::ToggleOffline,
                "",
            ));
            v.push(c(
                "Demo: reset the sample data",
                &icons::UNDO,
                Act::ResetDemo,
                "",
            ));
        }
        v
    }
    /// Palette rows: `Err` is a group title.
    pub fn results(&self) -> Vec<PalRow> {
        let raw = self.query.text.trim();
        let q = raw.to_lowercase();
        let hit = |t: &str| {
            let t = t.to_lowercase();
            q.split_whitespace().all(|w| t.contains(w))
        };
        let mut out: Vec<PalRow> = vec![];
        let mut group = |title, items: Vec<PalItem>| {
            if !items.is_empty() {
                out.push(Err(title));
                out.extend(items.into_iter().map(Ok));
            }
        };
        let row = |i: &Issue, act| PalItem {
            glyph: Glyph::Ring(i.st),
            text: i.title.clone(),
            number: i.number().into(),
            draft: i.draft,
            keys: "",
            act,
        };
        let plain = |glyph, text: &str, act| PalItem {
            glyph,
            text: text.into(),
            number: String::new(),
            draft: false,
            keys: "",
            act,
        };
        let cmds = self.commands().into_iter().filter(|c| hit(&c.text));
        if q.is_empty() {
            // Two questions about one issue are one result.
            let mut seen = HashSet::new();
            let waiting = self.db.inbox.iter().filter_map(|a| self.db.issue(&a.issue));
            let waiting = waiting.filter(|i| seen.insert(&i.id));
            group(
                "Waiting for you",
                waiting.map(|i| row(i, Act::Answer(i.id.clone()))).collect(),
            );
            group("Commands", cmds.take(8).collect());
            return out;
        }
        let cmds: Vec<_> = cmds.take(7).collect();
        let mut issues: Vec<&Issue> = self
            .db
            .issues
            .iter()
            .filter(|i| hit(&format!("{} {}", i.number(), i.title)))
            .collect();
        issues.sort_by_key(|i| i.id.to_lowercase() != q);
        let issues = issues
            .into_iter()
            .take(6)
            .map(|i| row(i, Act::Open(i.id.clone())))
            .collect();
        let mut contacts = self.contact_results(&q, &hit);
        let named = |items: &[PalItem]| {
            items
                .first()
                .is_some_and(|c| c.text.to_lowercase().starts_with(&q))
        };
        if named(&cmds) {
            group("Commands", cmds);
            group("Issues", issues);
        } else {
            // Who types a name means the person, not the issues that mention them.
            if named(&contacts) {
                group("Contacts", std::mem::take(&mut contacts));
            }
            group("Issues", issues);
            group("Commands", cmds);
        }
        group("Contacts", contacts);
        let projects = self.db.projects.iter().filter(|p| hit(&p.name));
        group(
            "Projects",
            projects
                .map(|p| plain(Glyph::Bead(p.bead), &p.name, Act::OpenProject(p.id.clone())))
                .collect(),
        );
        let pages = self.db.pages.iter().filter(|p| hit(&p.name));
        group(
            "Pages",
            pages
                .map(|p| {
                    plain(
                        Glyph::Icon(&icons::PAGE),
                        &p.name,
                        Act::OpenPage(p.id.clone()),
                    )
                })
                .collect(),
        );
        let agents = self.db.agents.iter().filter(|a| hit(&a.id));
        group(
            "Agents",
            agents
                .map(|a| plain(Glyph::Badge(a.id.clone()), &a.id, Act::Go(Screen::Agents)))
                .collect(),
        );
        group(
            "Create",
            vec![plain(
                Glyph::Icon(&icons::PLUS),
                &format!("New issue “{raw}”"),
                Act::New(raw.into()),
            )],
        );
        out
    }

    // ── Chord ──────────────────────────────────────────────────────────────

    pub fn chord_start(&mut self, now: f64) {
        self.chord = Some(now);
    }
    /// Whether `G` was pressed within the last second. Consumes it.
    pub fn chord_take(&mut self, now: f64) -> bool {
        self.chord.take().is_some_and(|t| now - t < 1.0)
    }
}

pub fn log(i: &mut Issue, who: &str, text: &str) {
    i.act.insert(
        0,
        Activity {
            who: who.into(),
            text: text.into(),
            at: "now".into(),
            ..Activity::default()
        },
    );
    i.up = "now".into();
}

/// `[[page]]` targets in Markdown.
pub fn wiki_links(s: &str) -> Vec<String> {
    s.split("[[")
        .skip(1)
        .filter_map(|x| x.split_once("]]"))
        .map(|x| x.0.to_string())
        .collect()
}

/// Everything one answer changes, in one pass: issue, agents, leases, wiki facts, history.
/// Returns the toast.
fn answer(
    db: &mut Db,
    a: &Ask,
    choice: usize,
    text: Option<&str>,
    min: u16,
    tag: &str,
    me: &str,
) -> String {
    fn agent(db: &mut Db, id: &str, st: AgentState, on: Option<&str>) {
        if let Some(x) = db.agent_mut(id) {
            x.state = st;
            if let Some(on) = on {
                x.on = on.into();
            }
        }
    }
    let hrs = access_label(min);
    let from = db.name(&a.from).to_string();
    let label = |n: usize| a.opts.get(n).map(|o| o.label.clone()).unwrap_or_default();
    let lease = |n: usize, key: &str, who: &str, machine: String| Lease {
        id: format!("{tag}-{n}"),
        key: key.into(),
        who: who.into(),
        machine,
        min: i64::from(min),
        all: false,
        remote: None,
    };
    let machine = |db: &Db, who: &str| db.agent(who).map(|x| x.machine.clone()).unwrap_or_default();
    let mut stored = Some(Stored::InProgress);
    let mut unmet = false;
    let mut who = None;
    type Change = Box<dyn Fn(&mut Stand)>;
    let mut stand: Option<Change> = None;
    let mut grant = false;
    let (msg, result, note);
    if let Some(t) = text {
        msg = if a.from == me {
            "Answered.".into()
        } else {
            format!("Answer sent. {from} continues on {}.", a.issue)
        };
        result = format!("You answered: “{t}”");
        note = format!("answered: “{t}”");
        agent(db, &a.from, AgentState::Working, None);
    } else {
        match (a.kind, choice) {
            (AskKind::Handoff, c) if c >= 2 || (c == 1 && a.key.is_empty()) => {
                msg = format!("{from} keeps {}.", a.issue);
                result = format!("You kept it with {from}.");
                note = format!("kept the work with {from}");
                who = Some(a.from.clone());
                agent(db, &a.from, AgentState::Working, None);
                agent(db, &a.to, AgentState::Idle, Some(""));
            }
            (AskKind::Handoff, c) => {
                let key = c == 0 && !a.key.is_empty();
                who = Some(a.to.clone());
                agent(db, &a.to, AgentState::Working, Some(&a.issue));
                agent(db, &a.from, AgentState::Idle, Some(""));
                if key {
                    grant = true;
                    let l = lease(0, &a.key, &a.to, machine(db, &a.to));
                    db.leases.insert(0, l);
                    msg = format!("{} · {} started · key for {hrs}", a.issue, a.to);
                    result = format!("You released it with {} for {hrs}.", a.key);
                    note = format!("released the handoff to {} with {} for {hrs}", a.to, a.key);
                } else {
                    msg = format!("{} · {} started · no key", a.issue, a.to);
                    result = "You released it without a key.".into();
                    note = "released the handoff without a key".into();
                }
                let needs = if key { String::new() } else { a.key.clone() };
                stand = Some(Box::new(move |s| s.needs = needs.clone()));
            }
            (AskKind::Single, c) => {
                let o = label(c);
                msg = format!("{o}. {from} continues.");
                result = format!("You chose: {o}.");
                note = format!("decided: {o}");
                agent(db, &a.from, AgentState::Working, None);
                if a.issue == "Z-38" && a.remote.is_none() {
                    let o2 = o.clone();
                    stand = Some(Box::new(move |s| {
                        *s = Stand {
                            by: "codex-mini".into(),
                            at: "now".into(),
                            done: format!("Rule decided: {o2}"),
                            next: "Build it, then unblock Z-40".into(),
                            ..Stand::default()
                        }
                    }));
                    if let Some(p) = db.page_mut("import") {
                        for f in p
                            .facts
                            .iter_mut()
                            .filter(|f| f.text == "Skip rows that already exist")
                        {
                            f.superseded = Some("Dec 27".into());
                        }
                        p.facts.insert(
                            0,
                            Fact {
                                date: "Dec 27".into(),
                                text: o,
                                source: "Your decision, Z-38".into(),
                                superseded: None,
                            },
                        );
                    }
                }
            }
            (AskKind::Keys, c) => {
                let on: Vec<&str> = a
                    .keys
                    .iter()
                    .filter(|k| k.on)
                    .map(|k| k.name.as_str())
                    .collect();
                if c != 0 || on.is_empty() {
                    msg = format!("Declined. {} is blocked.", a.issue);
                    result = "You declined the keys.".into();
                    note = "declined the deploy keys".into();
                    stored = None;
                    unmet = true;
                    agent(db, &a.from, AgentState::Idle, None);
                } else {
                    grant = true;
                    let m = machine(db, &a.from);
                    for (n, k) in on.iter().enumerate().rev() {
                        db.leases.insert(0, lease(n, k, &a.from, m.clone()));
                    }
                    let n = format!("{} {}", on.len(), if on.len() > 1 { "keys" } else { "key" });
                    msg = format!("{} · {from} started · {n} for {hrs}", a.issue);
                    result = format!("You approved {n} for {hrs}.");
                    note = format!("approved {} for {hrs}", on.join(", "));
                    agent(db, &a.from, AgentState::Working, None);
                    stand = Some(Box::new(|s| s.needs.clear()));
                }
            }
            (AskKind::Notice, _) => return String::new(),
            (AskKind::Multi, _) => {
                let on: Vec<&str> = a
                    .opts
                    .iter()
                    .filter(|o| o.on)
                    .map(|o| o.label.as_str())
                    .collect();
                msg = format!("{} confirmed.", on.join(" and "));
                result = format!("You chose {}.", on.join(", "));
                note = format!("confirmed {}", on.join(", "));
                if a.issue == "Z-61"
                    && a.remote.is_none()
                    && let Some(p) = db.page_mut("regions")
                {
                    let text = format!("Launch in {}", on.join(" and "));
                    p.facts.insert(
                        0,
                        Fact {
                            date: "Dec 27".into(),
                            text,
                            source: "Your decision, Z-61".into(),
                            superseded: None,
                        },
                    );
                }
            }
        }
    }
    if let Some(i) = db.issue_mut(&a.issue) {
        if let Some(s) = stored {
            i.stored = s;
        }
        i.unmet = unmet;
        if let Some(w) = who {
            i.who = w;
        }
        if let (Some(s), Some(f)) = (&mut i.stand, stand) {
            f(s);
        }
        log(i, me, &note);
    }
    db.inbox.retain(|x| x.id != a.id);
    db.snoozed.retain(|x| x.id != a.id);
    let receipt = if grant { Receipt::Key } else { Receipt::Undo };
    db.quiet.insert(
        0,
        Quiet {
            id: format!("d-{}", a.id),
            issue: a.issue.clone(),
            from: a.from.clone(),
            at: "now".into(),
            q: a.q.clone(),
            text: result,
            went: String::new(),
            line: String::new(),
            receipt,
            made: Some(std::time::Instant::now()),
        },
    );
    msg
}

/// Cards that were handled here stay for a day like all others, although the replica does not have
/// them yet. Dismissed ones stay away.
fn keep_handled(new: &mut Db, old: &Db, dismissed: &HashSet<String>) {
    const DAY: std::time::Duration = std::time::Duration::from_secs(24 * 3600);
    let young = |q: &&Quiet| q.made.is_some_and(|at| at.elapsed() < DAY);
    for card in old.quiet.iter().filter(young) {
        let open = |a: &Ask| card.id.strip_prefix("d-") == Some(&a.id);
        let back = new.inbox.iter().chain(&new.snoozed).any(open);
        if !back && !new.quiet.iter().any(|q| q.id == card.id) {
            // Undo takes back the newest change, which by now can be another one.
            let receipt = match card.receipt {
                Receipt::Undo => Receipt::None,
                other => other,
            };
            new.quiet.push(Quiet {
                at: String::new(),
                receipt,
                ..card.clone()
            });
        }
    }
    new.quiet.retain(|q| !dismissed.contains(&q.id));
}
