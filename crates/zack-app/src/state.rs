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
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

pub mod capture;
pub mod contacts;
pub mod history;
pub mod lists;
pub mod palette;
pub mod plan;
pub mod proposals;
pub mod props;
mod shown;
pub use capture::Draft;
use contacts::{ContactAct, Contacts};
pub use palette::PalItem;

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
    /// The dialog that opened the menu and comes back after it.
    pub back: Option<Box<Overlay>>,
}
#[derive(Clone, Debug)]
pub enum Overlay {
    Palette {
        sel: usize,
    },
    Peek {
        id: String,
    },
    Menu(Menu),
    Theme,
    Conflict(Box<Pending>),
    Evidence,
    NewIssue,
    /// The small window of the global shortcut. `views::capture` draws what is in it.
    Capture,
    /// Menus on an issue that stay open or have a field.
    Props(props::Sheet),
    /// Small forms of a project: a day, a milestone, a cycle.
    Plan(plan::Sheet),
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
    /// The choices for exactly these issues, whatever is selected.
    IssueMenu(Prop, Vec<String>),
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
    Source(bool),
    NewPage,
    Edit(usize),
    EndEdit,
    LinkPage(String),
    VaultTab(bool),
    Collection(String),
    CopyPrompt,
    Sure(Option<String>),
    RevokeAgent(String),
    Revoke(String),
    AddKey,
    OpenVault,
    OpenPalette,
    PaletteRun(usize),
    MenuRun(usize),
    SubmitEvidence,
    CloseOverlay,
    ThemePicker,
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
    Props(props::Do),
    History(history::Do),
    Capture(capture::Do),
    Plan(plan::Do),
    Lists(lists::Do),
    Palette(palette::Do),
    Proposals(proposals::Do),
}

/// How many answers are kept at a time.
const ASKED: usize = 32;
/// Names one question to the server. See [`State::ask`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Token(pub(crate) u64);

#[derive(Clone, Debug, PartialEq)]
pub enum ToastAct {
    None,
    Undo,
    Vault,
    Comment(String),
    Retry(String),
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

pub struct State {
    pub db: Db,
    pub t: Tokens,
    pub screen: Screen,
    /// Selected inbox entry.
    pub item: Option<String>,
    /// Cursor in issue lists.
    pub cur: String,
    pub view: String,
    pub filter: Filter,
    pub board: bool,
    pub sel: BTreeSet<String>,
    pub fold: HashSet<St>,
    pub fold_quiet: bool,
    pub open: Option<String>,
    pub proj: Option<String>,
    pub ptab: PTab,
    pub side: Side,
    pub page: String,
    pub facts: bool,
    pub source: bool,
    /// Block of the current page being edited. `usize::MAX` is the title.
    pub editing: Option<usize>,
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
    // What each part keeps for itself. The part owns the type, in its own file.
    pub props: props::Local,
    pub history: history::Local,
    pub capture: capture::Local,
    pub plan: plan::Local,
    pub lists: lists::Local,
    pub palette: palette::Local,
    pub proposals: proposals::Local,
    /// Answers to [`State::ask`], by token.
    replies: HashMap<Token, Option<Result<Value, String>>>,
    /// Text that is not sent yet, by a name its part chose.
    drafts: HashMap<String, String>,
    /// The text field [`State::run`] puts the cursor in next, for a field that is in no dialog.
    pub focus: Option<&'static str>,

    pub reply: HashMap<String, TextEdit>,
    pub comment: TextEdit,
    pub query: TextEdit,
    // The title, body and revision shown when editing began travel together.
    inspector_base: Option<(String, String, Option<Remote>)>,
    inspector_seen: Option<sync::Seen>,
    block_base: Option<(Page, Option<sync::Seen>)>,
    pub title_edit: TextEdit,
    pub desc_edit: TextEdit,
    pub block_edit: TextEdit,
    pub question: TextEdit,
    pub source_ref: TextEdit,
    pub evidence: TextEdit,
    awaiting_proof: Vec<(String, String, Value, Option<sync::Seen>)>,
    refused_proof: Option<String>,
    pub draft: Draft,
    refused_drafts: Vec<Draft>,
    conflicts: VecDeque<Pending>,
    kept: Option<Box<Pending>>,
    refused_comments: VecDeque<Pending>,
    editing_comment: Option<String>,
    /// Server typed into the connect sheet.
    pub server: TextEdit,

    /// Sample data because nothing is connected yet, which the sidebar says.
    pub demo: bool,
    /// The first screen, until a workspace is open.
    pub welcome: Option<Welcome>,
    /// Why the workspace was closed: the credentials are somebody else's.
    pub locked: Option<String>,
    /// Older caches on this device with edits that never reached a server.
    pub legacy: Vec<Legacy>,
    /// What the last sign-in left open about the agents on this computer.
    pub agents_open: Option<String>,
    pub live: Option<sync::Handle>,
    undo: Vec<(Option<Db>, Option<String>, Vec<String>)>,
    /// The newest change was a key change, which has no undo.
    guard: bool,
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
            view: "All".into(),
            filter: Filter::default(),
            board: false,
            sel: BTreeSet::new(),
            fold: HashSet::from([St::Done]),
            fold_quiet: true,
            open: None,
            proj: None,
            ptab: PTab::Overview,
            side: Side::Product,
            facts: true,
            source: false,
            editing: None,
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
            props: props::Local::default(),
            history: history::Local::default(),
            capture: capture::Local::default(),
            plan: plan::Local::default(),
            lists: lists::Local::default(),
            palette: palette::Local::default(),
            proposals: proposals::Local::default(),
            replies: HashMap::new(),
            drafts: HashMap::new(),
            focus: None,
            reply: HashMap::new(),
            comment: TextEdit::default(),
            query: TextEdit::default(),
            inspector_base: None,
            inspector_seen: None,
            block_base: None,
            title_edit: TextEdit::default(),
            desc_edit: TextEdit::default(),
            block_edit: TextEdit::default(),
            question: TextEdit::default(),
            source_ref: TextEdit::default(),
            evidence: TextEdit::default(),
            awaiting_proof: vec![],
            refused_proof: None,
            draft: capture::draft(),
            refused_drafts: vec![],
            conflicts: VecDeque::new(),
            kept: None,
            refused_comments: VecDeque::new(),
            editing_comment: None,
            server: TextEdit::default(),
            demo: false,
            welcome: None,
            locked: None,
            legacy: vec![],
            agents_open: None,
            live: None,
            undo: vec![],
            guard: false,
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
        s
    }
    /// The deterministic demo workspace.
    pub fn mock() -> Self {
        let mut s = Self::new(demo::db(), Theme::Dark, Accent::Steel);
        s.page = "payments".into();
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
        self.open_lists(&path);
        self.prefs = Some(path);
        self.play = crate::sound::play;
        self
    }

    // ── Reading ────────────────────────────────────────────────────────────

    pub fn is_board(&self) -> bool {
        self.board && matches!(self.screen, Screen::Issues | Screen::My)
    }
    pub fn is_list(&self) -> bool {
        matches!(self.screen, Screen::Issues | Screen::My)
            || (self.screen == Screen::Projects
                && !self.on_contacts()
                && (self.proj.is_some() || self.ptab == PTab::Cycles))
    }
    pub fn asked(&self, id: &str) -> Option<&Ask> {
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
            .asked(id)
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
            .push((Some(self.db.clone()), self.item.clone(), vec![]));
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
        if (matches!(op, "issue.create" | "issue.update" | "page.save")
            || (op == "issue.transition" && input["status"] == "done"))
            && self.db.person(&self.db.me).is_some_and(|p| !p.human)
        {
            let seen = seen.or_else(|| input["id"].as_str().map(|id| live.seen(id)));
            if self.awaiting_proof.is_empty() {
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
        } else if op == "issue.create" {
            live.send_replacing(op, base, input, self.draft.replaces.take())
        } else {
            live.send_seen(op, base, input, None, seen)
        };
        if !self.guard
            && let Some(step) = self.undo.last_mut()
        {
            step.2.push(key);
        }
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
        let Some(ask) = self.asked(id).cloned() else {
            return;
        };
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
        self.sound(Sound::Answer);
        if grant && ask.kind == AskKind::Handoff {
            self.after(2.6, Timer::LiveEvents);
        }
        self.stepping = next.clone().filter(|_| self.pointer);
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
        self.sel.clear();
        ids
    }

    /// The one way to change fields of issues: one toast, one undo step, one write each.
    /// `patch` is what the server gets, `f` the same change on this device.
    #[allow(dead_code)] // the parts call it
    pub(crate) fn patch(
        &mut self,
        ids: &[String],
        verb: &str,
        patch: Value,
        f: impl Fn(&mut Issue),
    ) {
        let note = format!("changed this: {verb}");
        self.patch_each(ids, verb, &note, |_| patch.clone(), f);
    }
    /// The same when the server needs something else for each issue. `note` goes into the activity.
    pub(crate) fn patch_each(
        &mut self,
        ids: &[String],
        verb: &str,
        note: &str,
        patch: impl Fn(&Issue) -> Value,
        f: impl Fn(&mut Issue),
    ) {
        let writes: HashMap<String, Value> = ids
            .iter()
            .filter_map(|id| Some((id.clone(), patch(self.db.issue(id)?))))
            .collect();
        for id in self.set(ids, verb.into(), |_, _| note.into(), f) {
            let remote = self.remote(&id);
            self.send("issue.update", remote, json!({"patch": writes[&id]}));
        }
    }

    /// Ask the server something. Only read operations, never queued. Look for the answer with
    /// [`State::answer`] while drawing, and keep only the newest token: the answers to the last
    /// [`ASKED`] questions are kept, later ones push out the oldest.
    #[allow(dead_code)] // the parts call it
    pub(crate) fn ask(&mut self, op: &str, input: Value) -> Token {
        self.ids += 1;
        let token = Token(self.ids);
        while self.replies.len() >= ASKED
            && let Some(old) = self.replies.keys().min_by_key(|t| t.0).copied()
        {
            self.replies.remove(&old);
        }
        let known = match &mut self.live {
            Some(live) if !self.offline => {
                (!live.ask(token, op, input)).then(|| Err("Only questions can be asked".into()))
            }
            _ => Some(Err("Offline".into())),
        };
        self.replies.insert(token, known);
        token
    }
    /// `None` as long as the answer is on its way.
    #[allow(dead_code)] // the parts call it
    pub(crate) fn answer(&self, t: Token) -> Option<&Result<Value, String>> {
        self.replies.get(&t)?.as_ref()
    }
    /// Keep typed text on this device until it is sent, also over a restart. An empty text forgets it.
    /// Put the id of the server into `key`, because the numbers of offline-made issues change.
    #[allow(dead_code)] // the parts call it
    pub(crate) fn keep_draft(&mut self, key: &str, text: &str) {
        let old = self.drafts.get(key).map_or("", String::as_str);
        if old == text {
            return;
        }
        if text.is_empty() {
            self.drafts.remove(key);
        } else {
            self.drafts.insert(key.into(), text.into());
        }
        if let Some(live) = &mut self.live {
            live.draft(key, text);
        }
    }
    #[allow(dead_code)] // the parts call it
    pub(crate) fn draft(&self, key: &str) -> Option<String> {
        self.drafts.get(key).cloned()
    }

    fn menu(&mut self, title: &str, anchor: &str, items: Vec<MenuItem>) {
        let back = match self.ov.take() {
            Some(o @ (Overlay::NewIssue | Overlay::Capture | Overlay::NewProject)) => {
                Some(Box::new(o))
            }
            _ => None,
        };
        let sel = items.iter().position(|i| i.on).unwrap_or(0);
        self.ov = Some(Overlay::Menu(Menu {
            title: title.into(),
            items,
            sel,
            anchor: anchor.into(),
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
                d.active()
                    .map(|p| item(Glyph::Bead(p.bead), &p.name, &p.id))
                    .chain([item(Glyph::Icon(&icons::PROJECT), "No project", "")])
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
        if ids.is_empty() || self.props_menu(p, &ids, anchor) {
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
        self.menu(title, anchor, items);
    }

    /// Write inspector text back once the person leaves the field.
    pub fn commit_inspector(&mut self) {
        self.commit_contact();
        self.commit_project();
        let Some(id) = self.open.clone() else { return };
        let Some(i) = self.db.issue(&id) else { return };
        let title = self.title_edit.text.trim().to_string();
        let desc = self.desc_edit.text.trim_end().to_string();
        let Some((old_title, old_desc, remote)) = &self.inspector_base else {
            return;
        };
        let mut patch = json!({});
        // Compared the way they were cut above, or looking at a text that ends in a blank edits it.
        if !title.is_empty() && title != old_title.trim() {
            patch["title"] = json!(title);
        }
        if desc != old_desc.trim_end() {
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
    pub fn load_inspector(&mut self) {
        self.inspector_base = self
            .open
            .as_ref()
            .and_then(|id| self.db.issue(id))
            .map(|i| (i.title.clone(), i.desc.clone(), i.remote.clone()));
        let (t, d, remote) = self.inspector_base.clone().unwrap_or_default();
        self.inspector_seen = remote.and_then(|r| self.live.as_ref().map(|h| h.seen(&r.id)));
        self.title_edit = TextEdit::new(t);
        self.desc_edit = TextEdit::new(d);
    }

    fn commit_block(&mut self) {
        let Some(n) = self.editing.take() else { return };
        let text = self.block_edit.text.clone();
        let page = self.page.clone();
        let Some(current) = self.db.page(&page) else {
            return;
        };
        let (p, seen) = self
            .block_base
            .take()
            .filter(|(p, _)| p.id == page)
            .unwrap_or_else(|| (current.clone(), None));
        let old = if n == usize::MAX {
            p.name.clone()
        } else {
            p.body.get(n).map(Block::source).unwrap_or_default()
        };
        if old == text {
            return;
        }
        let remote = p.remote.clone();
        let original = p;
        self.change("", |db| {
            let links: Vec<String> = wiki_links(&text);
            if let Some(p) = db.page_mut(&page) {
                *p = original;
                if n == usize::MAX {
                    p.name = if text.trim().is_empty() {
                        "Untitled".into()
                    } else {
                        text.trim().into()
                    };
                } else if let Some(b) = p.body.get_mut(n) {
                    b.set_source(&text);
                }
                p.editor = "you, now".into();
            }
            for l in links {
                if let Some(q) = db.page_mut(&l)
                    && l != page
                    && !q.back.contains(&page)
                {
                    q.back.push(page.clone());
                }
            }
        });
        let Some(p) = self.db.page(&page) else { return };
        let input = json!({"title": p.name, "markdown": markdown(p)});
        self.send_seen("page.save", remote, input, seen);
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

    fn offer_conflict(&mut self) {
        if self.ov.is_none()
            && let Some(p) = self.conflicts.pop_front()
        {
            self.ov = Some(Overlay::Conflict(Box::new(p)));
        }
    }

    fn leave_comment(&mut self) {
        if let Some(key) = self.editing_comment.take() {
            if self.comment.text.trim().is_empty() {
                self.refused_comments.retain(|p| p.key != key);
                if let Some(live) = &mut self.live {
                    live.keep(key, true);
                }
                if self
                    .toast
                    .as_ref()
                    .is_some_and(|t| matches!(t.act, ToastAct::Comment(_)))
                {
                    self.toast = None;
                }
            } else if let Some(p) = self.refused_comments.iter_mut().find(|p| p.key == key) {
                p.input["body"] = json!(self.comment.text);
            }
        }
        self.comment.clear();
    }

    fn offer_comment(&mut self) {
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
            self.comment = TextEdit::new(p.input["body"].as_str().unwrap_or_default());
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
        let Some((db, item, keys)) = self.undo.pop() else {
            return;
        };
        if let Some(live) = &mut self.live
            && !keys.is_empty()
        {
            live.undo(keys);
            return self.say("Undo requested", ToastAct::None);
        }
        if let Some(db) = db {
            self.db = db;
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
        let gone = |i: &String| self.db.issue(i).is_none();
        if self.open.as_ref().is_some_and(gone) {
            self.shut();
        }
        let db = &self.db;
        self.sel.retain(|i| db.issue(i).is_some());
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
            self.editing = None;
        }
        if db.issue(&self.cur).is_none() {
            self.cur = self.first();
        }
        self.load_inspector();
        self.repair_contacts();
        self.repair_project();
        self.repair_lists();
    }
    /// No issue is open any more.
    fn shut(&mut self) {
        if self.editing_comment.is_some() {
            self.leave_comment();
        }
        if self.open.take().is_some() {
            self.history_switch();
        }
    }
    /// The live replica changed underneath us. Keeps every bit of view state that still makes sense.
    pub fn replace_db(&mut self, mut db: Db) {
        shown::keep_ticks(&self.db, &mut db);
        // A new agent goes below the ones you look at, so their rows stay where they are.
        let old = &self.db.agents;
        db.agents
            .sort_by_key(|a| old.iter().position(|b| b.id == a.id).unwrap_or(old.len()));
        // Sync already replaced any local-only changes. Z must never restore a
        // snapshot that predates a live update, or undo the preceding write.
        if self.live.is_some() {
            for step in &mut self.undo {
                step.0 = None;
            }
        }
        let edits = self.inspector_base.take().map(|(title, desc, remote)| {
            let typing = [self.title_edit.text != title, self.desc_edit.text != desc];
            (
                typing,
                title,
                desc,
                remote,
                self.inspector_seen.take(),
                std::mem::take(&mut self.title_edit),
                std::mem::take(&mut self.desc_edit),
            )
        });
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
        self.repair();
        if let Some((typing, title, desc, remote, mut seen, title_edit, desc_edit)) = edits
            && typing.contains(&true)
            && let Some(base) = &mut self.inspector_base
        {
            if typing[0] {
                self.title_edit = title_edit;
                base.0 = title;
            }
            if typing[1] {
                self.desc_edit = desc_edit;
                base.1 = desc;
            }
            base.2 = remote;
            if let (Some(old), Some(latest)) = (&mut seen, &self.inspector_seen) {
                old.follow(latest, ["title", "body"], typing);
            }
            self.inspector_seen = seen;
        }
    }

    /// Close the workspace. Content, undo steps, open dialogs and typed text all belong to it.
    fn lock(&mut self, text: String) {
        let mut s = Self::new(Db::empty(), Theme::Dark, Accent::Steel);
        (s.t, s.mini) = (self.t, self.mini);
        (s.offline, s.queued, s.ids) = (self.offline, self.queued, self.ids);
        s.legacy = std::mem::take(&mut self.legacy);
        s.agents_open = self.agents_open.take();
        s.prefs = self.prefs.take();
        (s.sounds, s.play) = (self.sounds, self.play);
        s.live = self.live.take();
        s.locked = Some(text);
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

    // ── Actions ────────────────────────────────────────────────────────────

    /// Run an action and arm its timers.
    pub fn run(&mut self, act: Act, tx: &mut Tx) {
        if self.stops(&act, tx) {
            return;
        }
        if let Act::CopyDraft = act
            && let Some(Overlay::Conflict(p)) = &self.ov
            && let Some(text) = p.draft_text()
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
        let before = (
            self.screen,
            self.open.clone(),
            self.page.clone(),
            self.field(),
        );
        self.newcomer = None;
        self.stepping = None;
        let edit = matches!(act, Act::Edit(_));
        let comment = matches!(act, Act::EditComment(_));
        let confirm = matches!(act, Act::Sure(Some(_))) && !self.pointer;
        let jump = match &act {
            Act::Jump(k) => Some(*k),
            _ => None,
        };
        self.apply(act);
        self.landed();
        // Only rows in sight are built, and a menu needs its row to stand beside.
        if let Some(Overlay::Menu(m)) = &self.ov
            && m.anchor.starts_with("row-")
        {
            tx.scroll_into_view(m.anchor.clone());
        }
        let field = self.field();
        let page = self.focus.take();
        if let Some(key) = self.contacts.focus.take().or(page) {
            tx.focus_when_shown(key, false);
        } else if confirm {
            tx.focus_when_shown("keep", true);
        } else if comment {
            tx.focus_when_shown("comment", false);
        } else if edit {
            tx.focus_when_shown("block-edit", false);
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
        self.arm(tx);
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
            Some(Overlay::Capture) => Some("capture-input"),
            Some(Overlay::NewProject) => Some("newp-title"),
            Some(Overlay::Props(x)) => x.field(),
            Some(Overlay::Plan(x)) => x.field(),
            Some(Overlay::Connect) => Some("server"),
            Some(Overlay::Question { .. }) => Some("question-input"),
            _ => None,
        }
    }
    fn arm(&mut self, tx: &mut Tx) {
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
        let steps = self.welcome.as_ref().and_then(|w| w.running.as_ref());
        for n in steps.map(signin::Handle::drain).unwrap_or_default() {
            tx.instant();
            changed = true;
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
                signin::News::Done(login, agents, note) => self.signed_in(*login, &agents, note),
            }
        }
        let news = self.live.as_mut().map(sync::Handle::drain);
        let news = news.unwrap_or_default();
        if !news.is_empty() {
            // Nobody asked for it, so it is simply there. A workspace that closes is gone with it.
            tx.instant();
            changed = true;
        }
        self.receive(news, now);
        if self.newcomer != newcomer {
            crate::views::motion::unasked(tx);
        }
        self.offer_conflict();
        self.close_stale_menu(tx);
        self.arm(tx);
        changed
    }
    /// Take what the server said.
    pub fn receive(&mut self, news: Vec<sync::News>, now: f64) {
        if news.is_empty() {
            return;
        }
        let (before, typed) = (self.known(), self.before_news());
        let mut closed = false;
        for n in news {
            match n {
                sync::News::Db(db) => {
                    self.locked = None;
                    self.replace_db(*db);
                }
                sync::News::VaultUnavailable(v) => self.vault_unavailable = v,
                sync::News::Locked(text) => {
                    closed = true;
                    self.lock(text);
                }
                sync::News::Link {
                    offline,
                    queued,
                    unconfirmed,
                } => {
                    self.unconfirmed = unconfirmed;
                    (self.offline, self.queued) = (offline, queued)
                }
                sync::News::Retired(key) => self.forget_write(&key),
                sync::News::Rejected {
                    write,
                    text,
                    stale,
                    restored,
                } => {
                    // A write a restored server never saw is no refusal.
                    if !restored {
                        self.sound(Sound::Refused);
                    }
                    let undo = (write.op == "event.undo").then(|| write.clone());
                    self.forget_write(&write.key);
                    if write.op != "issue.create"
                        && write.op != "issue.comment"
                        && (stale || write.input.get("evidence").is_none() || self.ov.is_some())
                        && (restored || write.draft_text().is_some())
                    {
                        if !stale {
                            self.say(text, ToastAct::None);
                        }
                        self.conflicts.push_back(write);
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
                            self.refused_comments.push_back(write);
                            self.offer_comment();
                        } else {
                            self.conflicts.push_back(write);
                        }
                    } else if write.input.get("evidence").is_some() && self.ov.is_none() {
                        if write.op == "issue.create" {
                            let fields = &write.input["fields"];
                            self.draft.title =
                                TextEdit::new(fields["title"].as_str().unwrap_or_default());
                            self.draft.desc =
                                TextEdit::new(fields["body"].as_str().unwrap_or_default());
                        }
                        self.refused_proof = Some(write.key);
                        self.source_ref = TextEdit::new(
                            write.input["evidence"]["source_ref"]
                                .as_str()
                                .unwrap_or_default(),
                        );
                        self.evidence = TextEdit::new(
                            write.input["evidence"]["note"].as_str().unwrap_or_default(),
                        );
                        self.awaiting_proof
                            .push((write.op, write.base_rev, write.input, None));
                        self.ov = Some(Overlay::Evidence);
                        self.say(text, ToastAct::None);
                    } else if write.op == "issue.create" {
                        let f = &write.input["fields"];
                        let mut d = capture::draft();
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
                        self.refused_issue(f, &mut d);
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
                    if let Some(write) = undo {
                        self.history_refused(&write);
                    }
                }
                sync::News::Say(text) => self.say(text, ToastAct::None),
                // What was typed in the meantime is newer.
                sync::News::Drafts(kept) => {
                    for (key, text) in kept {
                        self.drafts.entry(key).or_insert(text);
                    }
                }
                // Nobody waits for the answer to a question that was pushed out.
                sync::News::Reply(token, answer) => {
                    if let Some(slot) = self.replies.get_mut(&token) {
                        *slot = Some(answer);
                    }
                }
            }
        }
        self.after_news(typed, closed);
        self.arrived(&before, now);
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
                let mine = self.toast.as_ref().is_some_and(|x| x.id == id);
                if mine {
                    self.kept = None;
                    self.toast = None;
                }
                mine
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
    fn signed_in(&mut self, login: sync::Login, agents: &[signin::Agent], note: Option<String>) {
        let handle = match crate::app::open(login) {
            Ok(handle) => handle,
            Err(why) => {
                if let Some(w) = &mut self.welcome {
                    w.step = Step::Failed(why);
                }
                return;
            }
        };
        let mut s = Self::live(handle);
        (s.t, s.mini, s.ids) = (self.t, self.mini, self.ids);
        (s.sounds, s.play) = (self.sounds, self.play);
        s.prefs = self.prefs.take();
        *self = s;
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
        let was_vault = self.screen == Screen::Agents && self.vault_tab;
        if self.sure.is_some()
            && !matches!(act, Act::Sure(_) | Act::Revoke(_) | Act::RevokeAgent(_))
        {
            self.sure = None;
        }
        if self.editing.is_some()
            && !matches!(
                act,
                Act::Edit(_)
                    | Act::EndEdit
                    | Act::LinkPage(_)
                    | Act::MenuRun(_)
                    | Act::CloseOverlay
            )
        {
            self.commit_block();
        }
        match act {
            Act::Go(v) => {
                self.commit_inspector();
                self.leave_archived();
                self.screen = v;
                self.proj = None;
                self.contacts.leave();
                self.shut();
                self.ov = None;
                self.team = false;
                self.sel.clear();
                self.cur = self.first();
            }
            Act::OpenProject(p) => {
                self.commit_inspector();
                self.leave_archived();
                self.screen = Screen::Projects;
                self.proj = Some(p);
                self.contacts.leave();
                self.shut();
                self.ov = None;
                self.team = false;
                self.sel.clear();
                self.cur = self.first();
            }
            Act::OpenPage(p) => {
                self.commit_inspector();
                self.screen = Screen::Wiki;
                self.page = p;
                self.shut();
                self.ov = None;
                self.team = false;
            }
            Act::Item(v) => {
                self.commit_inspector();
                self.item = Some(v);
                self.shut();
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
                self.menu("Snooze until", "snooze", items);
            }
            Act::Snooze(id, z) => {
                let next = self.next_item(&id);
                let Some(remote) = self.asked(&id).map(|a| a.remote.clone()) else {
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
                if let Some(a) = self.asked(&id).cloned() {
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
                    }
                    self.item = next;
                } else {
                    self.change("Dismissed", |db| db.quiet.retain(|x| x.id != id));
                    self.item = self.db.inbox.first().map(|a| a.id.clone());
                }
            }
            Act::Open(id) => {
                if self.db.issue(&id).is_none() {
                    return;
                }
                self.commit_inspector();
                let other = self.open.as_ref() != Some(&id);
                if other {
                    self.leave_comment();
                }
                self.cur = id.clone();
                self.open = Some(id);
                if other {
                    self.history_switch();
                }
                self.ov = None;
                self.team = false;
                self.offer_comment();
                self.load_inspector();
            }
            Act::Close => {
                self.commit_inspector();
                self.shut();
            }
            Act::Pick(id) => {
                if !self.sel.remove(&id) {
                    self.sel.insert(id.clone());
                }
                self.cur = id;
            }
            Act::PickTo(id) => {
                let o = self.order();
                let at = |x: &String| o.iter().position(|y| y == x).unwrap_or(0);
                let (a, b) = (at(&self.cur), at(&id));
                self.sel.extend(
                    o[a.min(b)..=a.max(b).min(o.len().saturating_sub(1))]
                        .iter()
                        .cloned(),
                );
                self.cur = id;
            }
            Act::Unselect => self.sel.clear(),
            Act::BulkMenu(p) => {
                let ids = self.sel.iter().cloned().collect();
                self.issue_menu(p, ids, &format!("bulk-{p:?}"));
            }
            Act::PropMenu(p, id) => {
                let ids = if self.sel.is_empty() {
                    vec![id]
                } else {
                    self.sel.iter().cloned().collect()
                };
                let anchor = if self.open.is_some() {
                    format!("prop-{p:?}")
                } else {
                    format!("row-{}", self.cur)
                };
                self.issue_menu(p, ids, &anchor);
            }
            Act::IssueMenu(p, ids) => {
                let anchor = match &ids[..] {
                    [one] if self.open.as_ref() == Some(one) => format!("prop-{p:?}"),
                    [one] => format!("row-{one}"),
                    _ => format!("bulk-{p:?}"),
                };
                self.issue_menu(p, ids, &anchor);
            }
            Act::Status(ids, st) => match st.writes() {
                Some(stored) => self.write_status(ids, stored),
                None => self.set_status(ids, st),
            },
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
            Act::Move(ids, p) => self.move_issues(ids, &p),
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
                    asked: me.clone(),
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
                self.shut();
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
            Act::Fold(s) => self.fold_group(s),
            Act::Board(b) => self.set_board(b),
            Act::View(name) => self.open_view(name),
            Act::FilterMenu => self.filter_menu(),
            Act::SetFilter(f) => self.set_filter(f),
            Act::FoldQuiet => self.fold_quiet = !self.fold_quiet,
            Act::FilterBy(n) => self.filter_by(n),
            Act::ClearFilter => self.apply(Act::SetFilter(Filter::default())),
            Act::SaveView => self.save_view(),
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
            Act::Source(v) => self.source = v,
            Act::NewPage => {
                let id = self.id("page-");
                let page = Page {
                    id: id.clone(),
                    name: "Untitled".into(),
                    parent: None,
                    editor: "you, now".into(),
                    body: vec![Block::P(String::new())],
                    facts: vec![],
                    back: vec![],
                    remote: None,
                };
                self.change("Page created", |db| db.pages.push(page));
                self.apply(Act::OpenPage(id));
            }
            Act::Edit(n) => {
                self.commit_block();
                let Some(p) = self.db.page(&self.page) else {
                    return;
                };
                let text = if n == usize::MAX {
                    Some(p.name.clone())
                } else {
                    p.body.get(n).map(Block::source)
                };
                if let Some(t) = text {
                    let seen = p
                        .remote
                        .as_ref()
                        .and_then(|r| self.live.as_ref().map(|h| h.seen(&r.id)));
                    self.block_base = Some((p.clone(), seen));
                    self.block_edit = TextEdit::new(t);
                    self.editing = Some(n);
                }
            }
            Act::EndEdit => self.commit_block(),
            Act::LinkPage(id) => {
                if self.block_edit.text.ends_with("[[") {
                    let t = format!("{}{id}]]", self.block_edit.text);
                    self.block_edit = TextEdit::new(t);
                }
            }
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
            Act::OpenPalette => self.open_palette(),
            Act::PaletteRun(n) => {
                let act = self.results().into_iter().flatten().nth(n).map(|i| i.act);
                self.ov = None;
                if let Some(a) = act {
                    self.apply(a);
                }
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
                        live.send_seen(&op, base, input, self.refused_proof.take(), seen);
                    }
                }
                self.ov = None;
                self.toast = None;
            }
            Act::CloseOverlay => {
                self.question.clear();
                self.ov = match self.ov.take() {
                    Some(Overlay::Conflict(p)) => {
                        if let Some(live) = &mut self.live {
                            live.keep(p.key.clone(), true);
                        }
                        self.say("Kept current version", ToastAct::Undo);
                        self.kept = Some(p);
                        None
                    }
                    Some(Overlay::NewIssue) => {
                        if self.draft.replaces.is_some() {
                            self.refused_drafts
                                .push(std::mem::replace(&mut self.draft, capture::draft()));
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
                        create.then_some(Overlay::NewIssue)
                    }
                    Some(Overlay::Menu(m)) => m.back.map(|b| *b),
                    _ => None,
                };
            }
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
            Act::New(title) => self.new_issue(title),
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
                self.menu(title, &format!("new-{p:?}"), items);
            }
            Act::DraftSet(p, v) => match p {
                Prop::Priority => self.draft.prio = v.parse().unwrap_or(0),
                Prop::Who => self.draft.who = v,
                Prop::Project => self.draft.project = v,
                Prop::Lead => self.draft.lead = v,
                _ => self.draft.target = v,
            },
            Act::Create => self.create_issue(),
            Act::NewProject => self.new_project(),
            Act::CreateProject => self.create_project(),
            Act::CopyDraft => self.say("Draft copied", ToastAct::None),
            Act::CopyLink(_) => self.say("Link copied", ToastAct::None),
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
                let heard = (self.sounds, self.play);
                *self = Self::mock();
                (self.t, self.prefs, self.demo) = (t, prefs, demo);
                (self.sounds, self.play) = heard;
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
                let heard = (self.sounds, self.play);
                *self = Self::demo();
                (self.t, self.prefs) = (t, prefs);
                (self.sounds, self.play) = heard;
            }
            Act::Retry(key) => {
                if matches!(&self.ov, Some(Overlay::Conflict(p)) if p.key == key) {
                    self.ov = None;
                }
                if let Some(live) = &mut self.live {
                    let sent = live.retry(key);
                    self.change("", |_| {});
                    self.undo.last_mut().unwrap().2.push(sent);
                }
                self.toast = None;
            }
            Act::OpenUrl(_) => {}
            Act::Contact(a) => self.contact(a),
            Act::Props(a) => self.props(a),
            Act::History(a) => self.history(a),
            Act::Capture(a) => self.capture(a),
            Act::Plan(a) => self.plan(a),
            Act::Lists(a) => self.lists(a),
            Act::Palette(a) => self.palette(a),
            Act::Proposals(a) => self.proposals(a),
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
            self.menu("Blocked by", &format!("row-{id}"), items);
        }
    }

    /// A milestone, a parent, a side and the cycle of a project belong to the project that is left,
    /// and the server refuses an issue that still points there. An empty `to` is no project at all.
    fn move_issues(&mut self, ids: Vec<String>, to: &str) {
        let p = self.db.project(to).cloned();
        if p.is_none() && !to.is_empty() {
            return;
        }
        let ids: Vec<String> = ids
            .into_iter()
            .filter(|i| self.db.issue(i).is_some_and(|i| i.project != to))
            .collect();
        if ids.is_empty() {
            return;
        }
        if let Some(id) = ids
            .iter()
            .find(|i| self.db.issue(i).is_some_and(|i| !i.subs.is_empty()))
        {
            return self.say(format!("Move the sub-issues of {id} first"), ToastAct::None);
        }
        if self.live.is_some()
            && let Some(p) = p.as_ref().filter(|p| p.remote.is_none())
        {
            let text = format!("{} is not saved yet. Try again in a moment", p.name);
            return self.say(text, ToastAct::None);
        }
        let bound: HashSet<String> = self
            .db
            .cycles
            .iter()
            .filter(|c| !c.project.is_empty() && c.project != to)
            .map(|c| c.id.clone())
            .collect();
        let above: Vec<(String, String)> = ids
            .iter()
            .filter_map(|i| Some((self.db.issue(i)?.parent.clone(), i.clone())))
            .collect();
        // Say what it lost on the way.
        let lost = |f: &dyn Fn(&Issue) -> bool| {
            ids.iter()
                .filter_map(|i| self.db.issue(i))
                .any(|i| !i.draft && f(i))
        };
        let mut cleared: Vec<&str> = [
            ("milestone", lost(&|i| !i.milestone.is_empty())),
            ("cycle", lost(&|i| bound.contains(&i.cycle))),
            ("parent", lost(&|i| !i.parent.is_empty())),
        ]
        .into_iter()
        .filter_map(|(name, gone)| gone.then_some(name))
        .collect();
        let (mut verb, note) = match &p {
            Some(p) => (
                format!("moved to {}", p.name),
                format!("changed project to {}", p.name),
            ),
            None => (
                "taken out of the project".into(),
                "removed the project".into(),
            ),
        };
        if let Some(last) = cleared.pop() {
            verb += ", ";
            if !cleared.is_empty() {
                verb += &format!("{} and ", cleared.join(", "));
            }
            verb += &format!("{last} cleared");
        }
        let product = p.is_some_and(|p| p.product);
        let project = self.project_id(to);
        self.patch_each(
            &ids,
            &verb,
            &note,
            |i| {
                let mut patch = json!({"project": project, "milestone": null, "parent": null});
                if !product {
                    patch["side"] = Value::Null;
                }
                // A cycle of the whole workspace goes along.
                if bound.contains(&i.cycle) {
                    patch["cycle"] = Value::Null;
                }
                patch
            },
            |i| {
                i.project = to.into();
                i.milestone.clear();
                i.parent.clear();
                if !product {
                    (i.side, i.sided) = (Side::Product, false);
                }
                if bound.contains(&i.cycle) {
                    i.cycle.clear();
                }
            },
        );
        // Drafts stay where they are, so ask each issue whether it left.
        for (parent, child) in above {
            if self.db.issue(&child).is_some_and(|i| i.parent.is_empty())
                && let Some(i) = self.db.issue_mut(&parent)
            {
                i.subs.retain(|x| *x != child);
            }
        }
        self.db.derive();
    }

    fn approve(&mut self, id: &str) {
        if !self.db.issue(id).is_some_and(|i| i.draft) {
            return;
        }
        let remote = self.remote(id);
        self.seq += 1;
        let new = format!("Z-{}", self.seq);
        let me = self.db.me.clone();
        self.sound(Sound::Answer);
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
        }
        if self.cur == id {
            self.cur = new.clone();
        }
        if self.sel.remove(id) {
            self.sel.insert(new);
        }
        self.send("proposal.resolve", remote, json!({"decision": "approve"}));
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
    i.changed = chrono::Utc::now().timestamp();
}

/// `[[page]]` targets in Markdown.
pub fn wiki_links(s: &str) -> Vec<String> {
    s.split("[[")
        .skip(1)
        .filter_map(|x| x.split_once("]]"))
        .map(|x| x.0.to_string())
        .collect()
}

/// The page as one Markdown document.
pub fn markdown(p: &Page) -> String {
    p.body
        .iter()
        .map(|b| match b {
            Block::P(s) => s.clone(),
            Block::H(s) => format!("## {s}"),
            Block::Ul(l) => l
                .iter()
                .map(|x| format!("- {x}"))
                .collect::<Vec<_>>()
                .join("\n"),
            Block::Issues(l) => l
                .iter()
                .map(|x| format!("{{{x}}}"))
                .collect::<Vec<_>>()
                .join("\n"),
            Block::Mermaid(s) => format!("```mermaid\n{s}\n```"),
        })
        .collect::<Vec<_>>()
        .join("\n\n")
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
            receipt,
        },
    );
    msg
}
