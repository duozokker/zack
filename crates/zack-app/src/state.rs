//! App state and every action. Views only send [`Act`]s, keys do the same, so pointer and keyboard
//! can never drift apart.
use crate::model::*;
use crate::signin::{self, Step};
use crate::sound::Sound;
use crate::store::{Legacy, Pending};
use crate::theme::{Accent, Bead, Theme, Tokens};
use crate::{demo, icons, sync};
use rune::{Icon, TextEdit, Tx};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use zack_proto::card::Card;

pub(crate) mod caret;
pub mod contacts;
mod drafts;
mod shown;
mod target;
pub mod wiki;
use contacts::{ContactAct, Contacts};
pub(crate) use drafts::Unsent;
pub use shown::{FADE, REST, Sheet};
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

    /// Whether this lets something happen. The dialog names the question and does not show all of it,
    /// so whoever agrees reads the card again first. Turning it down or putting it off needs less.
    pub(crate) fn agrees(&self) -> bool {
        match self.op.as_str() {
            "proposal.resolve" => self.input["decision"] != "reject",
            "request.answer" => !matches!(
                self.input["reply"]["type"].as_str(),
                Some("reject" | "snooze" | "progress")
            ),
            "key.grant" => true,
            _ => false,
        }
    }
    /// Until when somebody put the question away in the meantime. It cannot be read again before that.
    pub(crate) fn snoozed(&self, s: &State) -> Option<String> {
        let row = s.live.as_ref()?.current(self)?;
        let until = sync::ahead(&row["snoozed_until"])?;
        self.agrees().then_some(until)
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
    /// The last day of a project, counted as in [`Timeline`].
    Target(String, i32),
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
    /// Closes what is open. Typed text stays, see [`State::lay_by`].
    CloseOverlay,
    /// Throws away what the open dialog holds.
    DropDraft,
    /// Opens the n-th dialog somebody closed with text in it, or the last one.
    Resume(usize),
    ThemePicker,
    CheckUpdates,
    Theme(Theme),
    Accent(Accent),
    Sounds,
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
    /// Opens the dialog that just closed with text in it.
    Continue,
    /// Show own words whose wiki page is gone, by the key of that page.
    Lost(String),
    /// Open this wiki page.
    Page(String),
}
/// What a dialog is about is not here. Nothing is sent without it.
pub(crate) const GONE: &str = "This issue is not in your workspace now.";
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
    /// The decision that it says is made. It goes if that one does not count.
    pub of: Option<String>,
}

/// What the newest change was, if it has no undo. The first Z after it was meant for it, so that one
/// says so instead of taking back something older.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Final {
    Key,
    Decision,
}

#[derive(Clone, Debug, PartialEq)]
enum Timer {
    Toast(u64),
    LiveEvents,
    AgentConnects,
    Lease,
    SavePage,
    /// What was typed since the last action goes to the disk.
    Drafts,
    /// Another try to save what is on screen before the workspace closes.
    Close,
}

/// Fields of the New issue and New project dialogs.
#[derive(Clone, Debug)]
pub struct Draft {
    replaces: Option<String>,
    /// Evidence typed for it so far: the note and its source.
    proof: [String; 2],
    pub title: TextEdit,
    pub desc: TextEdit,
    pub project: String,
    pub prio: u8,
    pub who: String,
    pub lead: String,
    pub target: String,
}

/// What Undo brings back into its dialog.
enum Kept {
    Conflict(Box<Conflict>),
    /// As in [`State::laid`].
    Draft(Value),
}

const APPROVE: &str = "Approve the draft first.";
const NO_PROJECT: &str = "This project is not in your workspace now. Choose another one.";
const NO_PERSON: &str = "This person is not in your workspace now. Choose somebody else.";

const SUGGESTED: &str = "Approve or reject this suggestion.";
/// How far the question for a proof has come.
#[derive(Clone, Debug, PartialEq)]
pub enum Looked {
    Asked,
    Failed,
    At(Option<Proof>),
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
    /// Somebody was writing when news took the field away or a dialog came over it.
    cut_off: Option<caret::CutOff>,
    pub fold: HashSet<St>,
    pub fold_quiet: bool,
    /// In a narrow window the inbox shows its list and not the question.
    pub listing: bool,
    pub open: Option<String>,
    pub proj: Option<String>,
    pub ptab: PTab,
    pub span: Span,
    /// The end of a project while it is dragged.
    pub drag: Option<(String, i32)>,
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
    /// The card in the hand.
    pub lift: Option<String>,
    /// The issue that was just dropped, and the column it was dropped on.
    pub landing: Option<(String, St)>,
    pub drop_on: Option<St>,
    pub contacts: Contacts,

    pub reply: HashMap<String, TextEdit>,
    /// The suggestion that is shown in full, and what it said then.
    full: Option<(String, Card)>,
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
    /// What stands behind the open issue, at this version of it.
    pub proof: Option<(Remote, Looked)>,
    pub draft: Draft,
    /// Dialogs somebody closed with text in them, the latest last, as [`drafts`] writes them down.
    laid: Vec<Value>,
    /// The open dialog shows text that was kept.
    pub brought: bool,
    conflicts: VecDeque<Conflict>,
    kept: Option<Kept>,
    refused_comments: VecDeque<Pending>,
    /// Changes with evidence that nobody took. Each comes back in its dialog once none is open.
    refused_proofs: VecDeque<Pending>,
    /// Dialogs of the last window, as [`drafts`] wrote them down.
    returning: VecDeque<Value>,
    /// Edits of the last window whose field nobody left. Each is saved once its object is here.
    unfinished: Vec<Value>,
    /// The store said what it had. Only then may something else take its place.
    drafts_known: bool,
    /// What this window last gave the store. `None` if there was nothing.
    drafts_last: Option<Value>,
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
    /// The agents that were on the page before the last news, from top to bottom.
    roster: Vec<String>,
    /// The newest change was a key change, which has no undo.
    guard: Option<Final>,
    seq: u32,
    ids: u64,
    pending: Vec<(f64, Timer)>,
    timers: Vec<(f64, Timer)>,
    sight: shown::Sight,
    chord: Option<f64>,
    prefs: Option<std::path::PathBuf>,
    /// The switch in the theme popover.
    pub sounds: bool,
    /// Where a sound goes. Nowhere, unless this is the app itself.
    pub play: fn(Sound),
    /// When the workspace came up, and when a waiting agent was last heard.
    loaded: Option<f64>,
    rang: Option<f64>,
    /// The agent that connected while you watched. Its row fades in, once.
    pub newcomer: Option<String>,
    /// The question that follows the one you just answered with the pointer. It steps in, once.
    pub stepping: Option<String>,
}
/// Agents may ask many times a minute. You hear it once in this many seconds, and not at all while
/// the workspace is still catching up.
const RING: f64 = 10.0;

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
        proof: Default::default(),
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
            span: Span::OPENS,
            drag: None,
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
            lift: None,
            landing: None,
            drop_on: None,
            contacts: Contacts::default(),
            reply: HashMap::new(),
            full: None,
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
            proof: None,
            draft: draft(),
            laid: vec![],
            brought: false,
            conflicts: VecDeque::new(),
            kept: None,
            refused_comments: VecDeque::new(),
            refused_proofs: VecDeque::new(),
            returning: VecDeque::new(),
            unfinished: vec![],
            drafts_known: false,
            drafts_last: None,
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
            roster: vec![],
            guard: None,
            seq: demo::LAST_NUMBER,
            ids: 0,
            pending: vec![],
            timers: vec![],
            sight: Default::default(),
            chord: None,
            prefs: None,
            sounds: true,
            play: |_| {},
            loaded: None,
            rang: None,
            newcomer: None,
            stepping: None,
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
    /// Remember theme, accent and the sound switch on this device, and be heard.
    pub fn with_prefs(mut self, path: std::path::PathBuf) -> Self {
        if let Ok(text) = std::fs::read_to_string(&path) {
            let mut w = text.split_whitespace();
            let theme = w.next().and_then(Theme::parse).unwrap_or(self.t.theme);
            let accent = w
                .next()
                .and_then(Accent::parse)
                .unwrap_or(self.t.accent_name);
            self.t = Tokens::new(theme, accent);
            self.sounds = w.next() != Some("silent");
        }
        self.prefs = Some(path);
        self.play = crate::sound::play;
        self
    }

    // ── Reading ────────────────────────────────────────────────────────────

    /// Whether the current screen is about this issue.
    pub fn shows(&self, i: &Issue) -> bool {
        let d = &self.db;
        match (self.screen, &self.proj) {
            (Screen::My, _) => {
                !d.me.is_empty() && (i.who == d.me || d.inbox.iter().any(|a| a.issue == i.id))
            }
            (Screen::Projects, Some(p)) => {
                i.project == *p && (!d.project(p).is_some_and(|p| p.product) || i.side == self.side)
            }
            (Screen::Projects, None) => d.in_cycle.contains(&i.id),
            _ => {
                d.matches(i, &self.filter)
                    && (self.view != "Active" || !matches!(i.st, St::Done | St::Backlog))
            }
        }
    }
    /// Where the issues of this screen stand in the database, one list per state in [`St::ORDER`].
    pub fn by_state(&self) -> [Vec<usize>; 6] {
        let mut out: [Vec<usize>; 6] = Default::default();
        let all = self.db.issues.iter().enumerate();
        for (n, i) in all.filter(|(_, i)| self.shows(i)) {
            if let Some(at) = St::ORDER.iter().position(|st| *st == i.st) {
                out[at].push(n);
            }
        }
        out
    }
    /// Issues in the order they are drawn, folded groups left out.
    pub fn ordered(&self) -> Vec<&Issue> {
        let folds = |st: St| self.fold.contains(&st) && (!self.is_board() || st == St::Done);
        let groups = St::ORDER.into_iter().zip(self.by_state());
        groups
            .filter(|(st, _)| !folds(*st))
            .flat_map(|(_, group)| group)
            .map(|n| &*self.db.issues[n])
            .collect()
    }
    /// The IDs of [`State::ordered`].
    pub fn order(&self) -> Vec<String> {
        self.ordered().into_iter().map(|i| i.id.clone()).collect()
    }
    fn first(&self) -> String {
        self.ordered()
            .first()
            .map_or_else(String::new, |i| i.id.clone())
    }
    pub fn is_board(&self) -> bool {
        self.board && matches!(self.screen, Screen::Issues | Screen::My)
    }
    pub fn on_roadmap(&self) -> bool {
        self.screen == Screen::Projects && self.proj.is_none() && self.ptab == PTab::Roadmap
    }
    /// The middle of the roadmap never leaves the days on which something is planned.
    pub fn show_span(&mut self, mut to: Span) {
        let db = &self.db;
        let ends = db.projects.iter().flat_map(|p| {
            let marks = p.ms.iter().map(|m| m.day);
            marks.chain(p.to).chain([p.from])
        });
        let due = db.issues.iter().filter_map(|i| Some(i.due.as_ref()?.day));
        let (first, last) = ends
            .chain(due)
            .fold((0, Span::OPENS.days as i32), |(a, b), d| {
                (a.min(d), b.max(d))
            });
        let half = to.days / 2.0;
        to.from = to.from.clamp(first as f32 - half, last as f32 - half);
        self.span = to;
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
            of: None,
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
        self.guard = None;
        f(&mut self.db);
        self.db.derive();
        let msg = msg.into();
        if !msg.is_empty() {
            self.say(msg, ToastAct::Undo);
        }
    }
    /// Security effects are no undo steps.
    fn secure(&mut self, f: impl Fn(&mut Db)) {
        self.finally(f);
        self.guard = Some(Final::Key);
        self.sure = None;
    }
    /// An answer or another decision. An agent may already work with it, so the server takes none back
    /// and no undo is offered. Sample data promises nothing else.
    fn settled(&mut self, msg: impl Into<String>, f: impl Fn(&mut Db)) {
        self.finally(f);
        self.guard = Some(Final::Decision);
        self.say(msg, ToastAct::None);
    }
    /// A change that cannot be undone. It is written into every older undo state too, so undoing
    /// something else can never bring a grant back or take a revocation away.
    fn finally<T>(&mut self, f: impl Fn(&mut Db) -> T) -> T {
        for db in self.undo.iter_mut().filter_map(|u| u.0.as_mut()) {
            f(db);
        }
        let out = f(&mut self.db);
        self.db.derive();
        out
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
        if (matches!(
            op,
            "issue.create" | "issue.update" | "page.save" | "project.save" | "label.save"
        ) || (op == "issue.transition"
            && matches!(input["status"].as_str(), Some("done" | "canceled"))))
            && self.db.person(&self.db.me).is_some_and(|p| !p.human)
        {
            let seen = seen.or_else(|| input["id"].as_str().map(|id| live.seen(id)));
            // `page_step` makes no step while a page waits for evidence.
            if self.awaiting_proof.is_empty() {
                if !page {
                    // A proposal cannot change the underlying object before review.
                    self.undo(true);
                }
                let [note, source] = match op {
                    // A new issue or project has a form, and its evidence waits there.
                    "issue.create" => std::mem::take(&mut self.draft.proof),
                    "project.save" if base == "0" => std::mem::take(&mut self.draft.proof),
                    _ => self.take_proof(op, &mut input),
                };
                self.brought = !note.is_empty() || !source.is_empty();
                self.evidence = TextEdit::new(note);
                self.source_ref = TextEdit::new(source);
            }
            if op == "issue.create" {
                input["mode"] = json!(zack_proto::Mode::Draft);
                self.refused_proof = self.draft.replaces.take();
            } else if op == "project.save" && base == "0" {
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
        // What was just said is about this decision.
        if matches!(op, "proposal.resolve" | "request.answer" | "key.grant")
            && let Some(toast) = &mut self.toast
        {
            toast.of = Some(key.clone());
        }
        // Pages have an undo of their own, and what is final belongs to no step.
        let last = ["request.", "key.", "proposal."];
        if !page
            && !last.iter().any(|kind| op.starts_with(kind))
            && let Some(step) = self.undo.last_mut()
        {
            step.2.push(key);
        }
        self.refresh_drafts();
    }
    fn remote(&self, issue: &str) -> Option<Remote> {
        self.db.issue(issue).and_then(|i| i.remote.clone())
    }
    /// What a new issue is called until the server gave it a number, and who it is there from the
    /// start. The sample counts by itself.
    fn new_issue_id(&self) -> (String, Option<Remote>) {
        if self.live.is_none() {
            return (format!("Z-{}", self.seq), None);
        }
        let id = uuid::Uuid::new_v4().to_string();
        let rev = "0".into();
        (id.clone(), Some(Remote { id, rev }))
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
        let Some(mut ask) = self.ask(id).cloned() else {
            return;
        };
        if ask.kind == AskKind::Notice {
            return;
        }
        ask.opts = self.offered(&ask);
        if text.is_none() && ask.opts.get(choice).is_some_and(|o| o.does == Does::Open) {
            return;
        }
        if text.is_some() && ask.kind == AskKind::Proposal {
            return self.say(SUGGESTED, ToastAct::None);
        }
        if self.live.is_some()
            && text.is_some()
            && matches!(ask.kind, AskKind::Handoff | AskKind::Keys)
        {
            return self.say("Choose a decision on this request.", ToastAct::None);
        }
        if text.is_none() && ask.kind == AskKind::Proposal {
            return self.resolve(&ask, choice);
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
        let msg = self.finally(effects);
        if grant {
            (self.guard, self.sure) = (Some(Final::Key), None);
            self.say(msg, ToastAct::Vault);
        } else {
            self.guard = Some(Final::Decision);
            self.say(msg, ToastAct::None);
        }
        self.send_answer(&ask, choice, text.as_deref(), min);
        self.sound(Sound::Answer);
        if grant && ask.kind == AskKind::Handoff {
            self.after(2.6, Timer::LiveEvents);
        }
        self.stepping = next.clone().filter(|_| self.pointer);
        self.item = next;
        self.reply.remove(id);
    }

    /// Answers a suggestion by what the pressed option does.
    fn resolve(&mut self, ask: &Ask, choice: usize) {
        let (told, did, decision) = match ask.opts.get(choice).map(|o| o.does) {
            Some(Does::Approve) => ("Approved", "You approved it.", "approve"),
            Some(Does::Reject) => ("Rejected", "You rejected it.", "reject"),
            Some(Does::ShowAll) => {
                self.full = ask.suggested.clone().map(|s| (ask.id.clone(), s.card));
                return self.unfold();
            }
            Some(Does::Open | Does::Answer) | None => return,
        };
        let next = self.next_item(&ask.id);
        // The record itself changes only once the server has accepted the answer.
        self.settled(told, |db| {
            db.issues.retain(|i| i.id != format!("draft-{}", ask.id));
            settle(db, ask, did.into(), Receipt::None);
        });
        self.send(
            "proposal.resolve",
            ask.remote.clone(),
            json!({"decision": decision}),
        );
        self.item = next;
        self.reply.remove(&ask.id);
    }
    /// Puts the suggestion that was asked for in full on screen again, as long as it says the same.
    fn unfold(&mut self) {
        let Some((id, card)) = &self.full else { return };
        for a in self.db.inbox.iter_mut().filter(|a| a.id == *id) {
            if let Some(s) = a.suggested.as_mut().filter(|s| s.card == *card) {
                s.full = true;
                a.opts = s.options();
            }
        }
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
            // `resolve` answers these.
            (_, AskKind::Proposal | AskKind::Notice, _) => return,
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
        let drafts = ids.iter().any(|i| self.db.issue(i).is_some());
        let ids: Vec<String> = ids
            .iter()
            .filter(|i| self.db.issue(i).is_some_and(|i| !i.draft))
            .cloned()
            .collect();
        if ids.is_empty() {
            self.say(if drafts { APPROVE } else { GONE }, ToastAct::None);
            return ids;
        }
        let what = if ids.len() > 1 {
            format!("{} issues", ids.len())
        } else {
            self.db.called(&ids[0])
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
                    .filter(|w| !w.gone && (w.human || d.agent(&w.id).is_some()))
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
                    .filter(|w| !w.gone && w.human)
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
            [one] => self.db.called(one),
            _ => format!("{} issues", ids.len()),
        };
        let title = format!("{title}, {what}");
        self.menu(About::Issues(p, ids), &title, anchor, items);
    }

    /// Write inspector text back once the person leaves the field.
    pub fn commit_inspector(&mut self) {
        self.commit_contact();
        let Some(edit) = self.edited_issue() else {
            return;
        };
        let seen = self.inspector_seen.take();
        // From here on it is a change, and the disk has it as nothing else.
        self.inspector_base = None;
        self.save_issue(&edit, seen);
        self.load_inspector();
    }
    /// The change that leaving the title and the description of the open issue would make.
    fn edited_issue(&self) -> Option<Value> {
        let i = self.db.issue(self.open.as_ref()?)?;
        let (old_title, old_desc, remote) = self.inspector_base.as_ref()?;
        let (title, desc) = (self.title_edit.text.trim(), self.desc_edit.text.trim_end());
        let mut patch = json!({});
        // Compared the way they were cut above, or looking at a text that ends in a blank edits it.
        if !title.is_empty() && title != old_title.trim() {
            patch["title"] = json!(title);
        }
        if desc != old_desc.trim_end() {
            patch["body"] = json!(desc);
        }
        let on = remote.as_ref().map(|r| json!([r.id, r.rev]));
        let seen = self.inspector_seen.as_ref().map(sync::Seen::written);
        (patch != json!({}))
            .then(|| json!({"issue": i.lasting(), "on": on, "patch": patch, "seen": seen}))
    }
    /// Saves such a change. The words may be from the last window.
    fn save_issue(&mut self, edit: &Value, seen: Option<sync::Seen>) {
        let Some(i) = edit["issue"].as_str().and_then(|id| self.db.issue(id)) else {
            return;
        };
        let (id, name, patch) = (i.id.clone(), i.called(), &edit["patch"]);
        self.change(format!("{name} edited"), |db| {
            if let Some(i) = db.issue_mut(&id) {
                if let Some(title) = patch["title"].as_str() {
                    i.title = title.into();
                }
                if let Some(desc) = patch["body"].as_str() {
                    i.desc = desc.into();
                }
            }
        });
        let on = edit["on"][0].as_str().zip(edit["on"][1].as_str());
        let remote = on.map(|(id, rev)| Remote {
            id: id.into(),
            rev: rev.into(),
        });
        self.send_seen("issue.update", remote, json!({"patch": patch}), seen);
    }
    /// Asks for what stands behind the open issue, once for each of its versions.
    fn look(&mut self) {
        use Stored::{Canceled, Done, InReview};
        let open = self.open.as_deref().and_then(|id| self.db.issue(id));
        let ended = open.filter(|i| matches!(i.stored, InReview | Done | Canceled));
        let want = ended.and_then(|i| i.remote.clone());
        if self.proof.as_ref().map(|p| &p.0) == want.as_ref() {
            return;
        }
        self.proof = None;
        if let (Some(live), Some(r)) = (&mut self.live, want) {
            live.look(r.id.clone());
            self.proof = Some((r, Looked::Asked));
        }
    }

    /// The dialog on screen, also while one of its menus is open.
    fn dialog(&self) -> Option<&Overlay> {
        match &self.ov {
            Some(Overlay::Menu(m)) => m.back.as_deref(),
            o => o.as_ref(),
        }
    }
    /// The open dialog holds something typed or undecided.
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
    /// It asks which of two versions stays. Closing it is an answer, so only a person does that.
    pub(crate) fn deciding(&self) -> bool {
        matches!(self.ov, Some(Overlay::Conflict(_)))
    }
    /// What came from a menu, a dialog, a link or a draft names an issue by its lasting ID. From here on
    /// it has the one of this moment.
    fn named(&self, act: Act) -> Act {
        let id = |id: String| self.db.issue(&id).map_or(id, |i| i.id.clone());
        let all = |ids: Vec<String>| ids.into_iter().map(id).collect();
        let project = |id: String| self.db.project(&id).map_or(id, |p| p.id.clone());
        match act {
            Act::Answer(i) => Act::Answer(id(i)),
            Act::Open(i) => Act::Open(id(i)),
            Act::Pick(i) => Act::Pick(id(i)),
            Act::PickTo(i) => Act::PickTo(id(i)),
            Act::PropMenu(p, i) => Act::PropMenu(p, id(i)),
            Act::Status(i, v) => Act::Status(all(i), v),
            Act::Priority(i, v) => Act::Priority(all(i), v),
            Act::Assign(i, v) => Act::Assign(all(i), v),
            Act::Move(i, v) => Act::Move(all(i), project(v)),
            Act::OpenProject(p) => Act::OpenProject(project(p)),
            Act::Block(a, b) => Act::Block(id(a), id(b)),
            Act::Ask(i) => Act::Ask(id(i)),
            Act::Approve(i) => Act::Approve(id(i)),
            Act::Discard(i) => Act::Discard(id(i)),
            Act::UndoActivity(i, n) => Act::UndoActivity(id(i), n),
            Act::EditComment(i) => Act::EditComment(id(i)),
            act => act,
        }
    }
    /// Everything on screen that names something in the workspace names the same thing in the new
    /// picture of it: a new issue got its number, a draft became an issue, somebody renamed a project.
    fn follow(&mut self, old: &Db) {
        let new = &self.db;
        let issue = |id: &mut String| {
            let lasting = old.lasting_issue(id);
            *id = new.issue(&lasting).map_or(lasting, |i| i.id.clone());
        };
        let project = |id: &mut String| {
            let lasting = old.lasting_project(id);
            *id = new.project(&lasting).map_or(lasting, |p| p.id.clone());
        };
        let person = |id: &mut String| {
            let lasting = old.lasting_person(id);
            *id = new.person(&lasting).map_or(lasting, |w| w.id.clone());
        };
        issue(&mut self.cur);
        issue(&mut self.from);
        self.open.iter_mut().for_each(issue);
        self.inspector_of.iter_mut().for_each(issue);
        match &mut self.ov {
            Some(Overlay::Peek { id }) => issue(id),
            Some(Overlay::Menu(m)) => match &mut m.about {
                About::Issues(_, ids) => ids.iter_mut().for_each(issue),
                About::Blocker(id) => issue(id),
                _ => {}
            },
            _ => {}
        }
        self.sel = std::mem::take(&mut self.sel)
            .into_iter()
            .map(|mut id| {
                issue(&mut id);
                id
            })
            .collect();
        self.proj.iter_mut().for_each(project);
        project(&mut self.draft.project);
        person(&mut self.draft.who);
        person(&mut self.draft.lead);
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

    /// A decision that did not count is not said to be made, neither in the message nor under Handled.
    fn take_back(&mut self, write: &Pending) {
        if self.toast.as_ref().and_then(|t| t.of.as_ref()) == Some(&write.key) {
            self.toast = None;
        }
        if write.decision_kind().is_none() {
            return;
        }
        let card = format!("d-{}", write.input["id"].as_str().unwrap_or_default());
        let old = self.undo.iter_mut().filter_map(|step| step.0.as_mut());
        for db in old.chain([&mut self.db]) {
            db.quiet.retain(|q| q.id != card || q.made.is_none());
        }
    }
    /// The store says it again whenever the workspace opens.
    fn keep_conflict(&mut self, write: Conflict) {
        if !matches!(&self.ov, Some(Overlay::Conflict(p)) if p.key == write.key)
            && !self.conflicts.iter().any(|p| p.key == write.key)
        {
            self.conflicts.push_back(write);
        }
    }
    /// From a decision that did not count to its card, as it is now. An own answer waits there in the
    /// field. Nothing is sent.
    fn read_again(&mut self) {
        let Some(Overlay::Conflict(p)) = &self.ov else {
            return;
        };
        let here = |a: &&Ask| a.remote.as_ref().is_some_and(|r| p.input["id"] == r.id);
        let Some(ask) = self.db.inbox.iter().find(here).cloned() else {
            return self.say("This is no longer in your Inbox.", ToastAct::None);
        };
        let Some(Overlay::Conflict(p)) = self.ov.take() else {
            return;
        };
        if let Some(live) = &mut self.live {
            live.keep(p.key.clone(), true);
        }
        self.apply(Act::Go(Screen::Inbox));
        self.item = Some(ask.id.clone());
        let words = p.input["reply"]["text"].as_str().unwrap_or_default();
        // An answer that was picked is picked again.
        let picked = ask.kind == AskKind::Multi || ask.opts.iter().any(|o| o.label == words);
        let card = self.card(&ask);
        if !words.is_empty() && !picked && self.reply.get(&ask.id).is_none_or(|e| e.text.is_empty())
        {
            caret::put(self.write(&card), words);
        }
        self.say("Nothing sent. Read it and decide again.", ToastAct::Undo);
        self.kept = Some(Kept::Conflict(p));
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
            } else if p.op == "project.save" && p.base_rev == "0" {
                self.draft = self.project_draft(&p.input);
            }
            self.refused_proof = Some(p.key).filter(|k| !k.is_empty());
            let text = |k: &str| TextEdit::new(p.input["evidence"][k].as_str().unwrap_or_default());
            (self.source_ref, self.evidence) = (text("source_ref"), text("note"));
            self.awaiting_proof.push((p.op, p.base_rev, p.input, None));
            self.ov = Some(Overlay::Evidence);
            self.brought = true;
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
        let free = self
            .ov
            .as_ref()
            .is_none_or(|o| matches!(o, Overlay::Conflict(_)));
        if let Some(Kept::Draft(v)) = &self.kept {
            let v = v.clone();
            if !self.lay_all() {
                self.kept = Some(Kept::Draft(v));
                return;
            }
            if let Some(Overlay::Conflict(current)) = self.ov.take() {
                self.conflicts.push_front(*current);
            }
            self.keep_refused(&v, false);
            self.resume(v);
            self.toast = None;
            self.kept = None;
            return;
        }
        if free && let Some(Kept::Conflict(p)) = self.kept.take() {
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
        if let Some(last) = self.guard.take().filter(|_| !sure) {
            return match last {
                Final::Key => self.say(
                    "Key changes have no undo. The Vault shows who has access.",
                    ToastAct::Vault,
                ),
                Final::Decision => self.say("This is final and has no undo.", ToastAct::None),
            };
        }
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
            self.db.derive();
            self.keep_pages(pages);
        }
        self.item = item;
        self.repair();
        self.say("Undone", ToastAct::None);
    }
    /// Drop references to things that no longer exist.
    fn repair(&mut self) {
        let db = &self.db;
        let known = |id: &String| {
            db.inbox.iter().any(|a| a.id == *id) || db.quiet.iter().any(|q| q.id == *id)
        };
        if !self.item.as_ref().is_some_and(known) {
            self.item = db.inbox.first().map(|a| a.id.clone());
        }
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
    /// The agents as their page lists them. The server puts the latest sign first. Here a row stays
    /// where it is, and a new agent goes below.
    pub fn agents(&self) -> Vec<&Agent> {
        let mut all: Vec<_> = self.db.agents.iter().collect();
        let place = |a: &&Agent| self.roster.iter().position(|id| *id == a.id);
        all.sort_by_key(|a| place(a).unwrap_or(self.roster.len()));
        all
    }
    /// The live replica changed underneath us. Keeps every bit of view state that still makes sense.
    pub fn replace_db(&mut self, mut db: Db) {
        let place = self.place();
        keep_handled(&mut db, &self.db, &self.dismissed);
        shown::keep_ticks(&self.db, &mut db);
        self.roster = self.agents().iter().map(|a| a.id.clone()).collect();
        // Sync already replaced any local-only changes. Z must never restore a
        // snapshot that predates a live update, or undo the preceding write.
        if self.live.is_some() {
            for step in &mut self.undo {
                step.0 = None;
            }
        }
        // What somebody types in goes away. The words are sent while Zack still knows where they
        // belong, and come back as a refused edit if the server has no place for them either.
        let open = self.open.as_ref().map(|id| self.db.lasting_issue(id));
        if open.is_some_and(|id| db.issue(&id).is_none()) {
            self.commit_inspector();
        }
        self.follow_page(&db);
        let old = std::mem::replace(&mut self.db, db);
        self.follow(&old);
        self.unfold();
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
        (s.sounds, s.play) = (self.sounds, self.play);
        s.live = self.live.take();
        s.shell = std::mem::take(&mut self.shell);
        s.locked = Some(text);
        s.cut_off = self.cut_off.take();
        *self = s;
    }

    fn set_theme(&mut self, theme: Theme, accent: Accent) {
        self.t = Tokens::new(theme, accent);
        self.save_prefs();
    }
    fn save_prefs(&self) {
        let (theme, accent) = (self.t.theme, self.t.accent_name);
        let silent = if self.sounds { "" } else { " silent" };
        if let Some(p) = &self.prefs {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = std::fs::write(
                p,
                format!("{} {}{silent}\n", theme.id(), accent.name().to_lowercase()),
            ) {
                tracing::warn!("theme not saved: {e}");
            }
        }
    }

    pub fn sound(&self, sound: Sound) {
        if self.sounds {
            (self.play)(sound);
        }
    }
    /// Where an option leads that opens a question on the server's own page.
    pub fn page_of(&self, id: &str, choice: usize) -> Option<String> {
        let ask = self.ask(id)?;
        if self.offered(ask).get(choice)?.does != Does::Open {
            return None;
        }
        let page = match &ask.suggested {
            Some(s) => s.page.clone(),
            None => format!("/approve/{}", ask.remote.as_ref()?.id),
        };
        Some(format!("{}{page}", self.live.as_ref()?.origin))
    }

    // ── Actions ────────────────────────────────────────────────────────────

    /// Run an action and arm its timers.
    pub fn run(&mut self, act: Act, tx: &mut Tx) {
        self.run_from(act, false, tx);
    }
    /// The same for a press on a row, which is in sight.
    pub fn run_on_row(&mut self, act: Act, tx: &mut Tx) {
        self.run_from(act, true, tx);
    }
    fn run_from(&mut self, act: Act, pressed: bool, tx: &mut Tx) {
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
            Act::Choose(id, n) => {
                let release = || self.release_page(id).filter(|_| *n == 0);
                self.page_of(id, *n).or_else(release)
            }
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
        let (cut_off, dialog) = (self.cut_off.take(), self.dialog_name());
        let (rows, beside) = (self.layout(), self.beside());
        let before = (
            self.screen,
            self.open.clone(),
            self.page.clone(),
            self.field(),
        );
        self.newcomer = None;
        self.stepping = None;
        let comment = matches!(act, Act::EditComment(_));
        let confirm = matches!(act, Act::Sure(Some(_))) && !self.pointer;
        let jump = match &act {
            Act::Jump(k) => Some(*k),
            _ => None,
        };
        self.apply(act);
        self.landed();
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
        self.person_did(cut_off, dialog, tx);
        // What somebody left half-typed anywhere is on the disk from here on.
        self.refresh_drafts();
        if let Some(Overlay::Menu(m)) = &self.ov {
            // Only rows in sight are built, and a menu needs its row to stand beside.
            tx.scroll_into_view(m.anchor.clone());
        } else if !beside
            && self.beside()
            && let Some(row) = self.cursor_row()
        {
            // The list gets narrower and what stands above its rows higher. Whoever opened it, the
            // row stays in sight. On a page of a project only the page grows, so a pressed row
            // stays where it is.
            if pressed && self.screen == Screen::Projects && self.is_list() {
                tx.keep_on_screen(row);
            } else {
                tx.scroll_into_view(row);
            }
        } else if beside
            && !self.beside()
            && self.screen == Screen::Projects
            && rows == self.layout()
            && let Some(id) = &before.1
        {
            // The page goes back by as much as it grew, or it would creep with every issue.
            tx.keep_on_screen(format!("row-{id}"));
        } else if !self.pointer
            && rows != self.layout()
            && let Some(row) = self.cursor_row()
        {
            tx.scroll_into_view(row);
        }
        self.arm(tx);
        crate::platform::links::poll(self, tx);
    }
    /// A dropped card is heard once it stands in its new column. Some columns ask something first.
    fn landed(&mut self) {
        if self.ov.is_some() {
            return;
        }
        let Some((id, st)) = self.landing.take() else {
            return;
        };
        if self.db.issue(&id).is_some_and(|i| i.st == st) {
            self.sound(Sound::Drop);
        }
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
        let newcomer = self.newcomer.clone();
        let mut changed = false;
        if let Some(k) = self.scene_scroll.take() {
            tx.instant();
            tx.scroll_key_to(k, 20.0);
            changed = true;
        }
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.timers)
            .into_iter()
            .partition(|t| t.0 <= now);
        self.timers = later;
        if !due.is_empty() {
            let before = self.known();
            for (_, t) in due {
                changed |= self.fire(t);
            }
            self.arrived(&before, now);
        }
        changed |= self.window(tx.window_visible());
        changed |= self.hear_sign_in(tx);
        let caret = self.before_caret();
        let news = self.drain();
        let heard = self.receive(news, now);
        if heard {
            // Nobody asked for it, so it is simply there. A workspace that closes is gone with it.
            tx.instant();
            changed = true;
        }
        changed |= self.finish_fields();
        self.keep_typing();
        self.offer_dialog();
        self.offer_proof();
        self.offer_conflict();
        self.follow_menu(heard, tx);
        self.after_caret(caret, tx);
        changed |= self.keep_hint();
        if self.newcomer != newcomer {
            crate::views::motion::unasked(tx);
        }
        self.arm(tx);
        changed
    }
    /// The same for a sign-in that runs. The browser opens from here, so it needs `tx`.
    fn hear_sign_in(&mut self, tx: &mut Tx) -> bool {
        let steps = self.welcome.as_ref().and_then(|w| w.running.as_ref());
        let news = steps.map(signin::Handle::drain).unwrap_or_default();
        let changed = !news.is_empty();
        if changed {
            tx.instant();
        }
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
    fn drain(&mut self) -> Vec<sync::News> {
        self.live.as_mut().map(|l| l.drain()).unwrap_or_default()
    }
    /// What the worker says since the last time. True if there was something.
    pub(crate) fn hear(&mut self) -> bool {
        let news = self.drain();
        self.take_in(news)
    }
    /// The same while the window is open: what came in by itself is heard.
    pub fn receive(&mut self, news: Vec<sync::News>, now: f64) -> bool {
        let known = self.known();
        let heard = self.take_in(news);
        if heard {
            self.arrived(&known, now);
        }
        heard
    }
    fn take_in(&mut self, news: Vec<sync::News>) -> bool {
        let before = self.before_news();
        let mut closed = false;
        // Every round tells these two, and mostly nothing new.
        let quiet = |n: &_| matches!(n, sync::News::Link { .. } | sync::News::VaultUnavailable(_));
        let told = |s: &Self| {
            let failed = matches!(s.proof, Some((_, Looked::Failed)));
            let link = (s.offline, s.queued, s.unconfirmed, s.current);
            (link, s.vault_unavailable, failed)
        };
        let (was, changed) = (told(self), !news.iter().all(quiet));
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
                    if !offline && matches!(self.proof, Some((_, Looked::Failed))) {
                        self.proof = None;
                        self.look();
                    }
                }
                sync::News::Retired(key) => self.forget_write(&key),
                sync::News::UnknownDelivery {
                    write,
                    undo,
                    original,
                } => {
                    self.forget_write(&write.key);
                    self.take_back(&write);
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
                    // A write a restored server never saw is no refusal.
                    if !restored {
                        self.sound(Sound::Refused);
                    }
                    self.forget_write(&write.key);
                    self.take_back(&write);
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
                        // One that is gone keeps its place, so the dialog can say so.
                        let who = f["assignee"].as_str().unwrap_or_default();
                        d.who = self.db.person(who).map_or(who, |w| &w.id).into();
                        let project = f["project"].as_str().unwrap_or_default();
                        d.project = self.db.project(project).map_or(project, |p| &p.id).into();
                        if self.ov.is_none() {
                            self.draft = d;
                            self.ov = Some(Overlay::NewIssue);
                            self.brought = true;
                            self.say(text, ToastAct::None);
                        } else {
                            self.laid.push(drafts::laid(self.dialog_of("issue", &d)));
                            self.say(
                                "Not saved. Open New issue to edit your draft.",
                                ToastAct::None,
                            );
                        }
                    } else {
                        // An undo that was refused is refused again.
                        let retry = (write.op != "event.undo").then_some(write.key);
                        self.say(text, retry.map_or(ToastAct::None, ToastAct::Retry));
                    }
                }
                sync::News::Unreadable(file) => {
                    if !self.legacy.contains(&file) {
                        self.legacy.push(file);
                    }
                }
                sync::News::Say(text) => self.say(text, ToastAct::None),
                sync::News::Proof(id, found) => {
                    if let Some((_, p)) = self.proof.as_mut().filter(|(r, _)| r.id == id) {
                        *p = found.map_or(Looked::Failed, Looked::At);
                    }
                }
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
        changed || was != told(self)
    }
    /// The questions and the agents there are.
    fn known(&self) -> [HashSet<String>; 2] {
        let asks = self.db.inbox.iter().map(|a| a.id.clone());
        let agents = self.db.agents.iter().map(|a| a.id.clone());
        [asks.collect(), agents.collect()]
    }
    /// Say what came in by itself: a question somebody else asks you, an agent that connected.
    fn arrived(&mut self, [asks, agents]: &[HashSet<String>; 2], now: f64) {
        if self.db.who.is_empty() {
            return;
        }
        // The first load is not news, and neither is what a sleeping computer catches up on.
        let up = *self.loaded.get_or_insert(now);
        if self.live.is_some() && now < up + RING {
            return;
        }
        let mut new = self.db.agents.iter().filter(|a| !agents.contains(&a.id));
        if let (Some(a), None) = (new.next(), new.next()) {
            self.newcomer = Some(a.id.clone());
            self.sound(Sound::Connected);
        }
        let me = &self.db.me;
        let mut new = self.db.inbox.iter().filter(|a| !asks.contains(&a.id));
        let waits = new.any(|a| a.asked == *me && a.from != *me);
        if waits && self.rang.is_none_or(|at| now >= at + RING) {
            self.rang = Some(now);
            self.sound(Sound::Waiting);
        }
    }
    /// Scenes are still pictures: nothing in them expires.
    pub fn freeze(&mut self) {
        self.pending.clear();
        self.timers.clear();
    }

    fn fire(&mut self, t: Timer) -> bool {
        match t {
            Timer::Toast(id) => {
                let hint = self.hint();
                let over = |x: &Toast| x.id == id && Some(&*x.text) != hint;
                let mine = self.toast.as_ref().is_some_and(over);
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
            Timer::Drafts => {
                self.refresh_drafts();
                false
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
                self.finally(|db| {
                    db.leases.iter_mut().for_each(|l| l.min -= 1);
                    db.leases.retain(|l| l.min > 0);
                });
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
                    gone: false,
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
                db.agents.push(a);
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
        (s.sounds, s.play) = (self.sounds, self.play);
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
        // One rule for menus, keys, links and clicks: whatever opens something else closes the dialog
        // and keeps its text. What a dialog does itself and what leaves it open is named here, so a
        // new action cannot break the rule.
        let stays = matches!(
            act,
            Act::CloseOverlay
                | Act::DropDraft
                | Act::CheckUpdates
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
        let same = match (&act, self.dialog()) {
            (Act::New(title), Some(Overlay::NewIssue)) => title.is_empty(),
            (Act::NewProject, Some(Overlay::NewProject)) => true,
            (Act::Connect, Some(Overlay::Connect)) => true,
            _ => false,
        };
        if same {
            return;
        }
        if !stays && self.deciding() {
            return self.say("Finish or close this dialog first", ToastAct::None);
        }
        if !stays && !self.lay_all() {
            return;
        }
        let place = self.place();
        if self.sure.is_some()
            && !matches!(act, Act::Sure(_) | Act::Revoke(_) | Act::RevokeAgent(_))
        {
            self.sure = None;
        }
        // Letters of the open page never wait for longer than the next action.
        self.wiki_save();
        self.act(self.named(act));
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
            Act::SnoozeMenu(id) | Act::Snooze(id, _) | Act::Dismiss(id)
                if self.ask(&id).is_some_and(|a| a.kind == AskKind::Proposal) =>
            {
                self.say(SUGGESTED, ToastAct::None);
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
                self.settled(msg, |db| {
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
                    self.settled("Dismissed", |db| db.inbox.retain(|x| x.id != id));
                    self.send("request.stop", a.remote, json!({"reason":"Seen"}));
                    self.item = next;
                } else if let Some(a) = self.ask(&id).cloned() {
                    let me = self.db.me.clone();
                    self.settled(
                        format!("Closed without an answer.{}", blocks(&self.db, &a.issue)),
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
                        AskKind::Proposal => {}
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
                    self.settled("Dismissed", |db| db.quiet.retain(|x| x.id != id));
                    self.item = self.db.inbox.first().map(|a| a.id.clone());
                }
            }
            Act::Open(id) => {
                if self.db.issue(&id).is_none() {
                    return;
                }
                self.commit_inspector();
                self.drop_emptied();
                let thread = self.db.lasting_issue(&id);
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
                let to = self.person_id(&who);
                if self.live.is_some() && !who.is_empty() && to.is_null() {
                    return self.say(NO_PERSON, ToastAct::None);
                }
                let name = self.db.name(&who).to_string();
                let done = self.set(
                    &ids,
                    format!("assigned to {name}"),
                    |_, _| format!("changed assignee to {name}"),
                    |i| {
                        i.who = who.clone();
                    },
                );
                for id in done {
                    let r = self.remote(&id);
                    self.send("issue.update", r, json!({"patch": {"assignee": to}}));
                }
            }
            Act::Move(ids, p) => {
                let to = self.project_id(&p);
                if self.live.is_some() && !p.is_empty() && to.is_null() {
                    return self.say(NO_PROJECT, ToastAct::None);
                }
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
                for id in done {
                    let r = self.remote(&id);
                    self.send("issue.update", r, json!({"patch": {"project": to}}));
                }
            }
            Act::Block(id, by) => {
                let (Some(a), Some(b)) = (self.db.issue(&id), self.db.issue(&by)) else {
                    return self.say(GONE, ToastAct::None);
                };
                let (what, of) = (a.called(), b.called());
                let me = self.db.me.clone();
                let ends = (self.remote(&by), self.remote(&id).map(|r| r.id));
                self.change(format!("{what} is blocked by {of}"), |db| {
                    if let Some(b) = db.issue_mut(&by) {
                        b.blocks.push(id.clone());
                    }
                    if let Some(i) = db.issue_mut(&id) {
                        log(i, &me, &format!("marked it as blocked by {of}"));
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
                if text.is_empty() {
                    self.ov = None;
                    return;
                }
                let live = self.live.is_some();
                let here = self.db.issue(&id).filter(|i| !live || i.remote.is_some());
                let Some(i) = here else {
                    let why = format!("{GONE} Your question is kept.");
                    return self.say(why, ToastAct::None);
                };
                let (name, issue) = (i.called(), i.remote.as_ref().map(|r| r.id.clone()));
                self.ov = None;
                let me = self.db.me.clone();
                let new = Remote {
                    id: uuid::Uuid::new_v4().to_string(),
                    rev: "0".into(),
                };
                let ask = Ask {
                    minutes: None,
                    id: match issue {
                        Some(_) => new.id.clone(),
                        None => self.id("ask"),
                    },
                    issue: id.clone(),
                    kind: AskKind::Single,
                    from: me.clone(),
                    to: String::new(),
                    asked: me.clone(),
                    at: "now".into(),
                    q: text.clone(),
                    cx: "You parked this question here. The issue continues once you answer it."
                        .into(),
                    key: String::new(),
                    collection: String::new(),
                    opts: vec![],
                    suggested: None,
                    keys: vec![],
                    remote: issue.is_some().then(|| new.clone()),
                    target: None,
                };
                self.question.clear();
                let to = self.person_id(&me);
                self.settled(format!("{name} waits for your answer"), |db| {
                    if let Some(i) = db.issue_mut(&id) {
                        log(i, &me, &format!("asked: {text}"));
                    }
                    db.inbox.insert(0, ask.clone());
                });
                self.item = self.db.inbox.first().map(|a| a.id.clone());
                let input = json!({"id": new.id, "to": to, "question": text, "issue": issue,
                    "deadline": sync::snooze_time(Snooze::Monday)});
                self.send("request.ask", None, input);
            }
            Act::Approve(id) => self.approve(&id),
            Act::Discard(id) => {
                let remote = self.remote(&id);
                self.open = None;
                self.settled("Draft discarded", |db| {
                    db.inbox.retain(|a| format!("draft-{}", a.id) != id);
                    db.issues.retain(|i| i.id != id);
                });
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
                // An empty field says it was sent.
                let here = self.db.issue(&id);
                if self.live.is_some() && here.is_none_or(|i| i.draft || i.remote.is_none()) {
                    let why = if here.is_some() { APPROVE } else { GONE };
                    return self.say(format!("{why} Your comment is kept."), ToastAct::None);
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
                if !self.ordered().iter().any(|i| i.id == self.cur) {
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
            Act::Target(id, day) => {
                let Some(p) = self.db.project(&id).cloned() else {
                    return;
                };
                let date = self.db.timeline.date(day);
                self.change(format!("{} ends {}", p.name, date.format("%b %-d")), |db| {
                    let all = db.projects.iter_mut();
                    all.filter(|x| x.id == id).for_each(|x| {
                        x.to = Some(day);
                        x.target = date.format("%b %-d %Y").to_string();
                    });
                });
                let input = json!({"target_date": date.to_string()});
                self.send("project.save", p.remote, input);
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
                        self.kept = Some(Kept::Conflict(p));
                        None
                    }
                    Some(Overlay::Menu(m)) => m.back.map(|b| *b),
                    Some(o) => {
                        self.lay_by(o);
                        self.ov.take()
                    }
                    None => None,
                };
            }
            Act::DropDraft => self.discard(),
            Act::Resume(n) => {
                if let Some(last) = self.laid.len().checked_sub(1) {
                    self.take_up(n.min(last));
                }
            }
            Act::CheckUpdates => self.shell.update.wanted = true,
            Act::ThemePicker => {
                self.team = false;
                self.ov = Some(Overlay::Theme);
                self.accent_over = None;
            }
            Act::Theme(t) => self.set_theme(t, self.t.accent_name),
            Act::Sounds => {
                self.sounds = !self.sounds;
                self.save_prefs();
                // Turning it on says what it sounds like.
                self.sound(Sound::Answer);
            }
            Act::Accent(a) => self.set_theme(self.t.theme, a),
            Act::Team => self.team = !self.team,
            Act::Mini => self.mini = !self.mini,
            Act::Undo { sure } => self.undo(sure),
            Act::New(title) => {
                if title.is_empty()
                    && let Some(v) = self.take_laid(|v| v["kind"] == "issue")
                {
                    return self.reopen(v);
                }
                self.brought = false;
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
                let (project, who) = (self.project_id(&d.project), self.person_id(&d.who));
                if self.live.is_some() {
                    let gone = |id: &str, v: &Value| !id.is_empty() && v.is_null();
                    if gone(&d.project, &project) {
                        return self.say(NO_PROJECT, ToastAct::None);
                    }
                    if gone(&d.who, &who) {
                        return self.say(NO_PERSON, ToastAct::None);
                    }
                }
                self.ov = None;
                self.seq += 1;
                let (id, remote) = self.new_issue_id();
                let desc = d.desc.text.trim().to_string();
                // A workspace puts it where the server will have it, or it jumps a moment later.
                let live = self.live.is_some();
                let stored = if live { Stored::Triage } else { Stored::Todo };
                let issue = Issue {
                    project: d.project.clone(),
                    prio: d.prio,
                    who: d.who.clone(),
                    up: "now".into(),
                    desc: if desc.is_empty() && !live {
                        "No details yet.".into()
                    } else {
                        desc.clone()
                    },
                    side: self.side,
                    remote: remote.clone(),
                    ..Issue::new(&id, &title, stored)
                };
                let msg = if live {
                    "Issue added locally".into()
                } else {
                    format!("{id} created")
                };
                self.change(msg, |db| db.issues.insert(0, issue.into()));
                self.go_to(id);
                let mut fields = json!({
                    "title": title, "body": desc, "project": project,
                    "priority": PRIORITY_WIRE[d.prio as usize], "assignee": who,
                });
                // Unlike a patch, absent create fields must be omitted.
                fields.as_object_mut().unwrap().retain(|_, v| !v.is_null());
                let input = json!({"id": remote.map(|r| r.id), "mode": zack_proto::Mode::Commit, "fields": fields});
                self.send("issue.create", None, input);
            }
            Act::NewProject => {
                if let Some(v) = self.take_laid(|v| v["kind"] == "project") {
                    return self.reopen(v);
                }
                self.brought = false;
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
                let heard = (self.sounds, self.play);
                *self = Self::mock();
                (self.t, self.prefs, self.demo, self.shell) = (t, prefs, demo, shell);
                (self.sounds, self.play) = heard;
            }
            Act::Connect => {
                // Nobody is signed in there, so an address stays in this window and on no disk.
                self.server = TextEdit::new(std::mem::take(&mut self.server.text));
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
                let heard = (self.sounds, self.play);
                *self = Self::demo();
                (self.t, self.prefs, self.shell) = (t, prefs, shell);
                (self.sounds, self.play) = heard;
            }
            Act::Retry(key) => {
                let mut reviewed = None;
                if let Some(Overlay::Conflict(p)) = &self.ov
                    && p.key == key
                {
                    if p.settled(self).is_some() {
                        return;
                    }
                    if p.agrees() {
                        return self.read_again();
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
            let Some(i) = self.db.issue(&id) else {
                return self.say(GONE, ToastAct::None);
            };
            if i.draft {
                return self.say(APPROVE, ToastAct::None);
            }
            if st == St::Needs {
                let issue = i.lasting().to_string();
                let of = |v: &Value| v["kind"] == "question" && v["issue"] == *issue;
                if let Some(v) = self.take_laid(of) {
                    return self.reopen(v);
                }
                self.brought = false;
                self.question.clear();
                self.ov = Some(Overlay::Question { issue });
            } else {
                let items = self
                    .db
                    .issues
                    .iter()
                    .filter(|i| i.id != id && !i.draft && i.st != St::Done)
                    .map(|i| MenuItem {
                        glyph: Glyph::Ring(i.st),
                        text: format!("{} {}", i.number(), i.title),
                        on: false,
                        act: Act::Block(id.clone(), i.id.clone()),
                    })
                    .collect();
                let title = format!("Blocked by, {}", self.db.called(&id));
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
                format!("{} is set to {}, but {why}", i.called(), st.name()),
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
        // A row shows the title only. The card shows what somebody says yes to.
        if self.live.is_some() {
            let card = id.strip_prefix("draft-").filter(|c| self.ask(c).is_some());
            let Some(card) = card.map(str::to_owned) else {
                return self.say("Somebody else decides about this one.", ToastAct::None);
            };
            self.open = None;
            self.apply(Act::Go(Screen::Inbox));
            return self.apply(Act::Item(card));
        }
        let was = self.db.lasting_issue(id);
        self.seq += 1;
        let new = format!("Z-{}", self.seq);
        let me = self.db.me.clone();
        self.sound(Sound::Answer);
        self.settled(format!("Approved as {new}"), |db| {
            db.inbox.retain(|a| format!("draft-{}", a.id) != id);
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
        if self.comment_on == was {
            self.comment_on = new.clone();
        }
        if let Some(text) = self.comments.remove(&was) {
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
    }

    fn create_project(&mut self) {
        let d = self.draft.clone();
        let name = d.title.text.trim().to_string();
        if name.is_empty() {
            return;
        }
        let lead = self.person_id(&d.lead);
        if self.live.is_some() && !d.lead.is_empty() && lead.is_null() {
            return self.say(NO_PERSON, ToastAct::None);
        }
        let new = uuid::Uuid::new_v4().to_string();
        let id = match self.live {
            Some(_) => new.clone(),
            None => self.id("project-"),
        };
        let used: Vec<Bead> = self.db.projects.iter().map(|p| p.bead).collect();
        let target = chrono::NaiveDate::parse_from_str(&d.target, "%b %d %Y").ok();
        let day = match d.target.as_str() {
            "Jan 30" => Some(90),
            "Feb 27" => Some(118),
            "Mar 27" => Some(146),
            _ => target.map(|date| {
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
            remote: self.live.is_some().then(|| Remote {
                id: new.clone(),
                rev: "0".into(),
            }),
        };
        self.ov = None;
        self.change(format!("{name} created"), |db| db.projects.push(project));
        let mut input = json!({"id": new, "expected": "0", "name": name,
            "goal": goal, "lead_id": lead, "health": "unknown"});
        if let Some(date) = target {
            input["target_date"] = json!(date.to_string());
        }
        self.send("project.save", None, input);
        // Behind the evidence form it does not exist yet.
        let made = self.db.project(&id).is_some();
        if made && (self.ptab != PTab::Roadmap || self.proj.is_some()) {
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
        v.push(c(
            if self.sounds {
                "Turn sounds off"
            } else {
                "Turn sounds on"
            },
            &icons::PALETTE,
            Act::Sounds,
            "",
        ));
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
        // Dialogs somebody closed half-way.
        let laid = self.laid.iter().enumerate().rev();
        let laid = laid.map(|(n, v)| {
            let mut item = plain(Glyph::Icon(&icons::PLUS), &drafts::name(v), Act::Resume(n));
            // Somebody looks for what it is about, or for the words.
            let (number, title) = self.about(v);
            let all = format!("{} {number} {title}", item.text);
            item.number = number;
            (all, item)
        });
        let laid = laid.filter(|(all, _)| hit(all)).map(|(_, item)| item);
        let laid = laid.take(4).collect();
        let cmds = self.commands().into_iter().filter(|c| hit(&c.text));
        if q.is_empty() {
            // Two questions about one issue are one result.
            let mut seen = HashSet::new();
            let waiting = self.db.inbox.iter().filter_map(|a| self.db.issue(&a.issue));
            let waiting = waiting.filter(|i| seen.insert(&i.id));
            group(
                "Waiting for you",
                waiting
                    .map(|i| row(i, Act::Answer(i.lasting().into())))
                    .collect(),
            );
            group("Drafts", laid);
            group("Commands", cmds.take(8).collect());
            return out;
        }
        let cmds: Vec<_> = cmds.take(7).collect();
        let mut issues: Vec<&Issue> = self
            .db
            .issues
            .iter()
            .map(|i| &**i)
            .filter(|i| hit(&format!("{} {}", i.number(), i.title)))
            .collect();
        issues.sort_by_key(|i| i.id.to_lowercase() != q);
        let issues = issues
            .into_iter()
            .take(6)
            .map(|i| row(i, Act::Open(i.lasting().into())))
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
        group("Drafts", laid);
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

/// What a question without an answer holds up. An agent may ask about no issue at all.
fn blocks(db: &Db, issue: &str) -> String {
    match db.called(issue) {
        name if name.is_empty() => name,
        name => format!(" {name} is blocked."),
    }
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
    let issue = db.called(&a.issue);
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
            format!("Answer sent. {from} continues on {issue}.")
        };
        result = format!("You answered: “{t}”");
        note = format!("answered: “{t}”");
        agent(db, &a.from, AgentState::Working, None);
    } else {
        match (a.kind, choice) {
            (AskKind::Handoff, c) if c >= 2 || (c == 1 && a.key.is_empty()) => {
                msg = format!("{from} keeps {issue}.");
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
                    msg = format!("{issue} · {} started · key for {hrs}", a.to);
                    result = format!("You released it with {} for {hrs}.", a.key);
                    note = format!("released the handoff to {} with {} for {hrs}", a.to, a.key);
                } else {
                    msg = format!("{issue} · {} started · no key", a.to);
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
                    msg = format!("Declined.{}", blocks(db, &a.issue));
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
                    msg = format!("{issue} · {from} started · {n} for {hrs}");
                    result = format!("You approved {n} for {hrs}.");
                    note = format!("approved {} for {hrs}", on.join(", "));
                    agent(db, &a.from, AgentState::Working, None);
                    stand = Some(Box::new(|s| s.needs.clear()));
                }
            }
            // Answered in `State::resolve`, or not at all.
            (AskKind::Proposal | AskKind::Notice, _) => return String::new(),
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
    let receipt = if grant { Receipt::Key } else { Receipt::None };
    settle(db, a, result, receipt);
    msg
}
/// Moves an answered question to the handled ones.
fn settle(db: &mut Db, a: &Ask, text: String, receipt: Receipt) {
    db.inbox.retain(|x| x.id != a.id);
    db.snoozed.retain(|x| x.id != a.id);
    db.quiet.insert(
        0,
        Quiet {
            id: format!("d-{}", a.id),
            issue: a.issue.clone(),
            from: a.from.clone(),
            at: "now".into(),
            q: a.q.clone(),
            text,
            went: String::new(),
            line: String::new(),
            receipt,
            made: Some(std::time::Instant::now()),
        },
    );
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
            new.quiet.push(Quiet {
                at: String::new(),
                ..card.clone()
            });
        }
    }
    new.quiet.retain(|q| !dismissed.contains(&q.id));
}
