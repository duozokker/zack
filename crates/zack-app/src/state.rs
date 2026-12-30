//! App state and every action. Views only send [`Act`]s, keys do the same, so pointer and keyboard
//! can never drift apart.
use crate::actions::On;
use crate::look::{Look, file};
use crate::model::{lasting, *};
use crate::now::Lives;
use crate::platform::shares;
use crate::signin::{self, Step};
use crate::sound::Sound;
use crate::store::{Legacy, Pending};
use crate::table::Row as _;
use crate::theme::{Accent, Bead, Theme};
use crate::{actions, demo, icons, sync};
use rune::{Icon, TextEdit, Tx};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use zack_proto::TalkReadOutput;
use zack_proto::access::{Access, End, What};
use zack_proto::card::Card;
use zack_proto::nudge::Nudge;
use zack_proto::parts::Part;
use zack_proto::runner::Halted;

pub mod adding;
pub(crate) mod caret;
pub mod clips;
mod comments;
pub mod contacts;
pub mod crm;
pub mod crm_field;
pub mod crm_import;
pub mod crm_lists;
pub mod crm_merge;
pub mod crm_record;
pub mod crm_views;
mod customer;
mod drafts;
pub mod feedback;
pub mod files;
mod flick;
pub mod history;
pub mod house;
pub mod import;
pub mod lists;
pub mod map;
pub mod pad;
pub mod plan;
pub mod props;
pub mod settings;
mod shown;
mod target;
pub mod templates;
pub mod time;
pub mod voice;
pub mod wiki;
use adding::{Add, Adding};
use contacts::{ContactAct, Contacts};
use crm::{Crm, CrmAct};
pub(crate) use drafts::Unsent;
use lists::{By, Group, Lists};
use map::{Map, MapAct};
pub use shown::{FADE, REST, Sheet};
use target::About;
use time::{Time, TimeAct};
use voice::Voice;
use zack_i18n::worded;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Inbox,
    Today,
    My,
    Issues,
    Projects,
    Views,
    Wiki,
    Access,
    Time,
    Agents,
    Settings,
    /// The customers of the team, as a list and as a board.
    Customers,
    CrmImport,
}
/// The same thing twice: who may use what.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessTab {
    List,
    Map,
}
/// The two pages of Agents & Vault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentTab {
    Agents,
    Vault,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PTab {
    Overview,
    Roadmap,
    Cycles,
    Archive,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prop {
    Status,
    Priority,
    Who,
    Due,
    Project,
    Lead,
    Target,
    Kind,
    Private,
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
    /// How a deal came to its end.
    Ended(StageKind),
    /// How far something is, in percent.
    Far(u8),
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
impl MenuItem {
    pub fn new(glyph: impl Into<Glyph>, text: impl Into<String>, act: impl Into<Act>) -> Self {
        Self {
            glyph: glyph.into(),
            text: text.into(),
            on: false,
            act: act.into(),
        }
    }
    /// It is what holds now.
    pub fn on(self, on: bool) -> Self {
        Self { on, ..self }
    }
}
impl From<&'static rune::Icon> for Glyph {
    fn from(icon: &'static rune::Icon) -> Self {
        Glyph::Icon(icon)
    }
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
        fields.retain(|key, mine| crate::store::field(current, key) != mine);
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
            *value = crate::store::field(row, key).clone();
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
    /// One property of one or many issues.
    Props(props::Sheet),
    /// A small form about a project, a milestone or a cycle.
    Plan(plan::Sheet),
    /// A picture of the open issue, large.
    File(zack_proto::Id),
    /// What is in a file of another program, before anything is made of it.
    Import(Arc<import::Found>),
    /// A sheet to draw a picture for the open issue.
    Pad,
    Theme,
    Conflict(Box<Conflict>),
    Evidence,
    NewIssue,
    NewProject,
    /// A word about Zack to whoever looks after this server.
    Feedback,
    /// Name, picture and readers of a saved view, see [`lists::Form`].
    ViewForm,
    Keys,
    /// Documents on their way into the wiki.
    Adding,
    /// How to get from the sample data to a real workspace.
    Connect,
    /// A card was dropped on Needs you: which question?
    Question {
        issue: String,
    },
    /// A dialog about customers.
    /// Two people or two firms become one, see [`crm_merge`].
    Merge,
}

#[derive(Clone, Debug)]
pub enum Act {
    Go(Screen),
    /// Everything about customers, see [`crm`].
    Crm(CrmAct),
    /// Documents, transcripts and recordings on their way into the wiki.
    Adding(Add),
    /// The microphone and the model behind it.
    Voice(Voice),
    OpenProject(String),
    OpenPage(String),
    Item(String),
    Answer(String),
    /// Opens this question and never another one of its issue.
    Question(String),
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
    Peek(String),
    PropMenu(Prop, Vec<String>),
    Props(props::Do),
    Plan(plan::Do),
    Files(files::Do),
    Pad(pad::Do),
    Template(templates::Do),
    /// Choose files for the open issue.
    PickFiles,
    SaveFile(zack_proto::Id),
    /// Choose a backup of TickTick, and make issues of what is in it.
    PickImport,
    Import,
    Status(Vec<String>, St),
    Priority(Vec<String>, u8),
    Assign(Vec<String>, String),
    Move(Vec<String>, String),
    Due(Vec<String>, Option<chrono::NaiveDate>),
    /// Type the day into Cmd K.
    OtherDay(Vec<String>),
    Cancel(Vec<String>),
    Archive(String),
    ArchiveProject(String),
    /// By [`Archived::id`].
    BringBack(String),
    Block(String, String),
    Ask(String),
    Approve(String),
    Discard(String),
    UndoActivity(String, usize),
    /// Takes one line of the history back.
    UndoEvent(zack_proto::Id),
    FoldPast(zack_proto::Id),
    /// Shows what happened before the oldest line.
    EarlierPast,
    /// Folds and unfolds what was said on the open issue.
    Talk,
    /// Reads on from this step.
    TalkFrom(u32),
    EditComment(String),
    Revise(String),
    SaveComment(String),
    CancelComment(String),
    Comment,
    /// Writes the n-th name of [`State::mentions`] into the comment.
    Mention(usize),
    Fold(Group),
    GroupBy(By),
    SortBy(By),
    Listing,
    FoldQuiet,
    Board(bool),
    View(String),
    FilterMenu,
    FilterBy(u8),
    SetFilter(Box<Filter>),
    ClearFilter,
    SaveView,
    ProjectTab(PTab),
    Side(Side),
    Health(Health),
    /// Which one of these issues to open: title, anchor, issues.
    DueMenu(String, String, Vec<String>),
    Facts,
    Jump(&'static str),
    Wiki(wiki::Do),
    House(house::Do),
    /// Says this to a session of an own agent that went quiet.
    Nudge(String, Nudge),
    /// Writes these words into the house rules of the person, not saved yet.
    Always(String),
    AgentTab(AgentTab),
    /// Goes to Access as well.
    AccessTab(AccessTab),
    Map(MapAct),
    Collection(String),
    CopyPrompt,
    Sure(Option<String>),
    /// Ends the sign-in of an agent, with its keys and what it has open: its ID here, and the
    /// connection if there is a server.
    Disconnect(String, Option<String>),
    Screen(crate::screens::ScreenAct),
    /// Takes a way or a whole thing away from whoever has it.
    End(End),
    AddComputer,
    /// A shell on the computer with this name.
    VisitComputer(String),
    /// What can be done with a computer in Access.
    ThingMenu(zack_proto::Id),
    /// How the inbox is ordered.
    InboxMenu,
    AddKey,
    Services,
    /// What the server shows about a thing on the page Access, by its path there.
    Thing(String),
    /// Help somebody outside who shows us their screen: this contact, or nobody we know.
    Help(String),
    /// The page in the browser where folders are shared.
    Folders,
    /// Somebody outside: ask about this one, or see everything that is open to them.
    Outside(On),
    /// This computer does not hand out the folder any more.
    StopShare(shares::Shared),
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
    Language(zack_i18n::Choice),
    /// 0 solid to 100 clear.
    Glass(u8),
    /// Choose a look by its id.
    Look(String),
    CopyLook,
    PasteLook,
    /// The folder with a person's looks.
    LookFolder,
    Sounds,
    /// The click of buttons, on or off.
    Clicks,
    PeopleFirst,
    Clip(clips::Clip),
    Team,
    Wall,
    Mini,
    Undo {
        sure: bool,
    },
    New(String),
    DraftMenu(Prop),
    DraftSet(Prop, String),
    Create,
    /// Creates it and keeps the form for the next one.
    CreateMore,
    /// The form for a new issue as one line, private until somebody says otherwise.
    Capture,
    /// Makes the whole form out of the line.
    Spread,
    DraftDay(Option<chrono::NaiveDate>),
    /// The words offered as a day are the day.
    DraftTake,
    DraftLabels,
    DraftLabel(String),
    NewProject,
    CreateProject,
    CopyLink(String),
    /// Of a page that did not open.
    CopyAddress(String),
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
    /// Sends the agents away that this sign-in let onto this computer.
    StopAgents(String),
    SignInCancel,
    /// Look around in the sample workspace.
    Sample,
    Retry(String),
    OpenUrl(String),
    /// All lines of what was said elsewhere, or a few.
    AllHeard(bool),
    /// The next page of them.
    OlderHeard,
    Contact(ContactAct),
    List(lists::Do),
    Settings(settings::Do),
    Feedback(feedback::Do),
    Time(TimeAct),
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
    /// These words refused something. They can become a rule for the own agents.
    Always(String),
    /// Makes two of what a merge made one, by its event on the server.
    Unmerge(Id),
    /// Puts these words into the clipboard.
    Copy(String),
    /// This copy goes to Applications. It stays until something else is said.
    Move,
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
    /// The address that a `zack://connect` link put into the field.
    pub linked: Option<String>,
    /// The system could not open the page of this sign-in, so the person has to.
    pub lost: bool,
    running: Option<signin::Handle>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub id: u64,
    pub text: String,
    pub act: ToastAct,
    /// Something did not happen, or not all of it. That never looks like a confirmation.
    pub warning: bool,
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
    /// A word about time on the screen is over, see [`State::ages`].
    Quiet,
    /// Something on the map says something else by now.
    Map,
    /// A light on the map has arrived.
    Light(u64),
    /// The next press may end something again.
    Ended,
    SavePage,
    /// The timer goes on.
    Minute,
    /// What was typed since the last action goes to the disk.
    Drafts,
    /// Another try to save what is on screen before the workspace closes.
    Close,
    /// Looks how far an import is.
    Import,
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
    /// Of a project, as the server calls it. [`tier`] has the word for it.
    pub kind: String,
    /// Only its owner and their agents see the issue.
    pub private: bool,
    /// One line and nothing else, until somebody wants the whole form.
    pub line: bool,
    /// A day picked by hand, or that it has none. It wins over the words of the title.
    pub due: Option<Option<chrono::NaiveDate>>,
    /// Words of the title that were only offered as a day, and taken.
    took: String,
    /// By their ID.
    pub labels: Vec<String>,
    /// The customer it is for.
    pub about: Vec<RecordId>,
    /// What a template adds once it is created.
    pub more: templates::More,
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
/// What was said elsewhere about the open project, as far as the server has told.
#[derive(Clone, Debug, Default)]
pub struct Said {
    /// What never changes about the project.
    project: String,
    /// It was asked for since the page opened.
    asked: bool,
    pub failed: bool,
    /// The newest ones, and how many there are.
    pub lines: Option<(Vec<Heard>, u32)>,
    pub all: bool,
    /// How many pages somebody asked for after the first one.
    older: usize,
}
impl Said {
    /// How many lines the server has, when it has more than came.
    pub fn out_of(mut self, total: u32) -> Self {
        if let Some(lines) = &mut self.lines {
            lines.1 = total;
        }
        self
    }
    pub fn of(&self, p: &Project) -> bool {
        self.project == lasting(p.remote.as_ref(), &p.id)
    }
    pub fn new(p: &Project, lines: Vec<Heard>) -> Self {
        let total = lines.len() as u32;
        Self {
            project: lasting(p.remote.as_ref(), &p.id).into(),
            asked: true,
            lines: Some((lines, total)),
            ..Self::default()
        }
    }
}
pub const ACCESS: [u16; 5] = [15, 30, 60, 480, 1440];
pub fn access_label(min: u16) -> String {
    if min < 60 {
        t!("state.access_minutes", min = min)
    } else {
        format!("{} h", min / 60)
    }
}
/// "2 h 14 min", the countdown of a lease.
pub fn left(min: i64) -> String {
    match (min / 60, min % 60) {
        (0, 0) => t!("map.under_a_minute").into(),
        (0, m) => t!("model.min", min = m),
        (h, _) if h >= 48 => tn!("access.days", h / 24),
        (h, 0) => format!("{h} h"),
        (h, m) => t!("state.h_min", h = h, m = m),
    }
}
/// Stands in an empty address field.
pub const SERVER: &str = "https://zack.example.com";

/// What its changes touched, one after the other, the item, the writes they sent, or what was done to
/// whole wiki pages instead.
type Undo = (Vec<Before>, Option<String>, Vec<String>, Vec<wiki::Did>);

pub struct State {
    pub db: Db,
    pub t: Look,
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
    pub sel: BTreeSet<String>,
    /// A menu or a dialog closed on its own. The next key was meant for it.
    pub menu_lost: bool,
    /// Somebody was writing when news took the field away or a dialog came over it.
    cut_off: Option<caret::CutOff>,
    pub fold: HashSet<Group>,
    pub fold_quiet: bool,
    /// In a narrow window the inbox shows its list and not the question.
    pub listing: bool,
    pub open: Option<String>,
    pub proj: Option<String>,
    pub ptab: PTab,
    pub span: Span,
    /// What is dragged on the timeline, and where it is by now.
    pub drag: Option<plan::Drag>,
    pub side: Side,
    pub page: String,
    pub facts: bool,
    pub wiki: wiki::Wiki,
    pub house: house::Form,
    pub adding: Adding,
    pub speech: voice::Speech,
    pub clips: clips::Clips,
    pub agent_tab: AgentTab,
    pub access_tab: AccessTab,
    pub map: Map,
    pub vault_unavailable: bool,
    /// Who may use what, as the server said it the last time. None before the first answer.
    pub allowed: Option<Access>,
    /// The computers that reach each other, with what agents want at their screens.
    pub computers: Option<Vec<zack_proto::road::Computer>>,
    /// It could not be asked for since, so what is there may be old.
    pub access_old: bool,
    /// What somebody ended and the server has not answered. Until it did, it is still open.
    pub ending: Vec<End>,
    /// What the server did not end. It stays there and says so.
    pub still_open: Vec<End>,
    /// Whether these are over nobody knows, until the next list comes.
    pub unconfirmed_ends: Vec<End>,
    /// The connections of agents that somebody ended and the server has not answered.
    pub leaving: Vec<String>,
    /// Something was ended just now, and the line below it may have moved up under the pointer.
    ended: bool,
    pub cols: HashSet<String>,
    pub ov: Option<Overlay>,
    pub team: bool,
    /// What every agent of yours does, over the whole window and large enough for the other end of
    /// the room.
    pub wall: bool,
    /// See [`crate::now`].
    pub lives: Lives,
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
    pub landing: Option<(String, Group)>,
    /// How the issue lists look, and what is about to be dropped on them.
    pub lists: Lists,
    pub contacts: Contacts,
    pub crm: Crm,
    pub props: props::Local,
    pub plan: plan::Local,
    pub past: history::Local,
    pub files: files::Local,
    pub pad: pad::Local,
    /// On the heap, because a window and a test hold a whole state on the stack.
    pub time: Box<Time>,

    pub reply: HashMap<String, TextEdit>,
    /// The suggestion that is shown in full, and what it said then.
    full: Option<(String, Card)>,
    pub comment: TextEdit,
    pub(crate) revisions: HashMap<String, comments::Revision>,
    /// The marked name under the "@" of a comment.
    pub mention: Option<usize>,
    /// The issue `comment` is about, and unsent comments on others. See [`State::thread`].
    comment_on: String,
    comments: HashMap<String, TextEdit>,
    pub query: TextEdit,
    /// The server's answer to one text of the palette, best first.
    pub(crate) found: (String, Vec<sync::Hit>),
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
    /// What was said and done on the open issue, and whether it is unfolded.
    pub talk: Option<TalkReadOutput>,
    pub talk_open: bool,
    talk_of: Option<Remote>,
    /// Where the agents are, and what about.
    places: Vec<zack_proto::runner::Place>,
    pub heard: Option<Said>,
    pub(crate) placing: Option<sync::Asked>,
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
    /// The card each sentence of a send-back was written on, by the key of its comment.
    sent_back: HashMap<String, String>,
    /// The refused sentence that stands in the field of a card again.
    resend: HashMap<String, String>,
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
    /// What agents want and do at the screens of the computers.
    pub screens: crate::screens::Screens,
    /// The agents from other computers that work on this one.
    pub agents_here: Vec<crate::signin::Visitor>,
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
    pub language: zack_i18n::Choice,
    /// The switch in the theme popover.
    pub sounds: bool,
    /// Whether a button is heard too. Off at first: a hundred clicks a day are a lot.
    pub clicks: bool,
    /// How often something sounded, so a button is silent when its answer is heard.
    sounded: std::cell::Cell<u32>,
    pub settings: settings::Settings,
    pub feedback: feedback::Sheet,
    /// Where a sound goes. Nowhere, unless this is the app itself.
    pub play: fn(Sound),
    /// When the workspace came up, and when a waiting agent was last heard.
    loaded: Option<f64>,
    rang: Option<f64>,
    /// The agent that connected while you watched. Its row fades in, once.
    pub newcomer: Option<String>,
    /// The question that follows the one you just answered with the pointer. It steps in, once.
    pub stepping: Option<String>,
    /// The fingers on the open card.
    flick: flick::Flick,
    /// In the Inbox, what a person asks stands before what an agent asks.
    pub people: bool,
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
        kind: "firma".into(),
        private: false,
        line: false,
        due: None,
        took: String::new(),
        labels: vec![],
        about: vec![],
        more: templates::More::default(),
    }
}

/// What follows "due " in the palette. Both words count in both languages.
fn after_due(q: &str) -> Option<&str> {
    ["due ", "fällig "].iter().find_map(|w| q.strip_prefix(w))
}
fn typed(t: &TextEdit) -> bool {
    !t.text.trim().is_empty()
}

impl State {
    pub fn new(mut db: Db, theme: Theme, accent: Accent) -> Self {
        db.arrange(false);
        let mut s = Self {
            item: db.inbox.first().map(|a| a.id.clone()),
            page: wiki::first_page(&db).unwrap_or_default(),
            cols: db
                .vault
                .first()
                .map(|c| c.name.clone())
                .into_iter()
                .collect(),
            access: HashMap::new(),
            db,
            t: Look::new(theme, accent),
            screen: Screen::Inbox,
            cur: String::new(),
            from: String::new(),
            view: "All".into(),
            filter: Filter::default(),
            sel: BTreeSet::new(),
            menu_lost: false,
            cut_off: None,
            fold: HashSet::from([Group::Status(St::Done)]),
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
            adding: Adding::default(),
            clips: clips::Clips::default(),
            house: house::Form::default(),
            speech: voice::Speech::default(),
            agent_tab: AgentTab::Agents,
            access_tab: AccessTab::List,
            map: Map::default(),
            vault_unavailable: false,
            allowed: None,
            computers: None,
            access_old: false,
            ending: vec![],
            still_open: vec![],
            leaving: vec![],
            unconfirmed_ends: vec![],
            ended: false,
            ov: None,
            team: false,
            wall: false,
            lives: Lives::default(),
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
            lists: Lists::default(),
            contacts: Contacts::default(),
            crm: Crm::default(),
            props: props::Local::default(),
            plan: plan::Local::default(),
            past: history::Local::default(),
            files: files::Local::default(),
            pad: pad::Local::default(),
            time: Box::default(),
            reply: HashMap::new(),
            full: None,
            comment: TextEdit::default(),
            revisions: HashMap::new(),
            mention: Some(0),
            comment_on: String::new(),
            comments: HashMap::new(),
            query: TextEdit::default(),
            found: Default::default(),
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
            talk: None,
            talk_open: false,
            talk_of: None,
            places: vec![],
            placing: None,
            heard: None,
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
            sent_back: HashMap::new(),
            resend: HashMap::new(),
            editing_comment: None,
            server: TextEdit::default(),
            current: false,
            demo: false,
            welcome: None,
            locked: None,
            legacy: vec![],
            refused: None,
            agents_open: None,
            screens: Default::default(),
            agents_here: vec![],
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
            language: Default::default(),
            sounds: true,
            clicks: false,
            sounded: Default::default(),
            settings: settings::Settings::default(),
            feedback: feedback::Sheet::default(),
            play: |_| {},
            loaded: None,
            rang: None,
            newcomer: None,
            stepping: None,
            flick: flick::Flick::default(),
            people: false,
        };
        s.cur = s.first();
        s.wiki_sync();
        s
    }
    /// The deterministic demo workspace.
    pub fn mock() -> Self {
        let mut s = Self::new(demo::db(), Theme::Dark, Accent::Steel);
        s.page = "payments".into();
        s.allowed = Some(demo::access());
        s.sample_keys();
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
            lost: false,
            origin,
            linked: None,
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
    /// Remember the look, the sound switch and how lists are shown on this device, and be heard.
    pub fn with_prefs(mut self, path: std::path::PathBuf) -> Self {
        self.t = self.t.read(&path.with_file_name("looks"));
        if let Ok(text) = std::fs::read_to_string(&path) {
            self.t = self.t.parse(&text);
            for w in text.split_whitespace().skip(1) {
                match w {
                    "silent" => self.sounds = false,
                    "people" => self.people = true,
                    "clicks" => self.clicks = true,
                    "light-icon" => self.settings.light = true,
                    "lestack" => self.settings.asked = true,
                    w => self.read_shape(w),
                }
            }
        }
        self.language = language(&path);
        self.prefs = Some(path);
        self.play = crate::sound::play;
        self
    }

    // ── Reading ────────────────────────────────────────────────────────────

    /// Whether the current screen is about this issue.
    pub fn shows(&self, i: &Issue) -> bool {
        let d = &self.db;
        match (self.screen, &self.proj) {
            (Screen::Today, _) => self.today_group(i).is_some(),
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
    /// The issues the current screen is about.
    pub fn pool(&self) -> Vec<&Issue> {
        self.db
            .issues
            .iter()
            .map(|i| &**i)
            .filter(|i| self.shows(i))
            .collect()
    }
    fn first(&self) -> String {
        self.ids()
            .first()
            .map_or_else(String::new, |id| (*id).into())
    }
    pub fn is_board(&self) -> bool {
        let board = matches!(self.screen, Screen::Issues | Screen::My) || self.on_customers();
        self.shape().board && board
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
        matches!(self.screen, Screen::Issues | Screen::My | Screen::Today)
            || self.on_customers()
            || (self.screen == Screen::Projects
                && !self.on_contacts()
                && (self.proj.is_some() || self.ptab == PTab::Cycles))
    }
    pub fn ask(&self, id: &str) -> Option<&Ask> {
        self.db.inbox.iter().find(|a| a.id == id)
    }
    /// Whether this card is finished work. It stays until it is accepted or sent back.
    fn reviews(&self, id: &str) -> bool {
        self.ask(id).is_some_and(|a| a.kind == AskKind::Review)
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
    /// Where a link for somebody outside is made. Needs a server that can be reached and that knows it.
    pub fn outside_page(&self, on: &On) -> Option<String> {
        let live = self.live.as_ref().filter(|_| !self.offline)?;
        let known = |r: Option<&Remote>| r.filter(|r| !r.id.is_empty()).map(|r| r.id.clone());
        let about = match on {
            On::App => String::new(),
            On::Issues(ids) => {
                let [id] = &ids[..] else { return None };
                let issue = self.db.issue(id).filter(|i| !i.draft)?;
                format!("/issue/{}", known(issue.remote.as_ref())?)
            }
            On::Project(id) => {
                let project = self.db.project(id)?;
                format!("/project/{}", known(project.remote.as_ref())?)
            }
            _ => return None,
        };
        Some(format!("{}/outside{about}", live.origin))
    }
    /// Where a customer gets a link to show their screen. Needs a server that can be reached.
    pub fn help_page(&self, contact: &str) -> Option<String> {
        let live = self.live.as_ref().filter(|_| !self.offline)?;
        let known = self.db.contact(contact).and_then(|c| c.remote.as_ref());
        let known = known.filter(|r| !r.id.is_empty());
        let whom = known.map_or(String::new(), |r| format!("?contact={}", r.id));
        Some(format!("{}/help{whom}", live.origin))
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
        let (id, stays) = (self.ids, act == ToastAct::Move);
        self.toast = Some(Toast {
            id,
            text: text.into(),
            act,
            warning: false,
            of: None,
        });
        self.pending.retain(|(_, t)| !matches!(t, Timer::Toast(_)));
        self.timers.retain(|(_, t)| !matches!(t, Timer::Toast(_)));
        if !stays {
            self.after(7.0, Timer::Toast(id));
        }
    }
    /// Says that something did not happen, and why.
    pub fn warn(&mut self, text: impl Into<String>, act: ToastAct) {
        self.say(text, act);
        if let Some(t) = &mut self.toast {
            t.warning = true;
        }
    }
    /// An ordinary change: one undo step.
    fn change(&mut self, msg: impl Into<String>, f: impl FnOnce(&mut Db)) {
        self.kept = None;
        let before = self.db.changed(f);
        self.undo
            .push((vec![before], self.item.clone(), vec![], vec![]));
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.guard = None;
        let msg = msg.into();
        if !msg.is_empty() {
            self.say(msg, ToastAct::Undo);
        }
    }
    /// Everything that this changes goes back with one undo.
    fn one_step(&mut self, f: impl FnOnce(&mut Self)) {
        let older = std::mem::take(&mut self.undo);
        f(self);
        let made = std::mem::replace(&mut self.undo, older);
        let one = made.into_iter().reduce(|mut one, next| {
            one.0.extend(next.0);
            one.2.extend(next.2);
            one.3.extend(next.3);
            one
        });
        self.undo.extend(one);
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
    }
    #[cfg(test)]
    pub(crate) fn undo_steps(&self) -> usize {
        self.undo.len()
    }
    /// Something new is there.
    fn create(&mut self, what: &str, f: impl FnOnce(&mut Db)) {
        self.change(self.created(what), f);
    }
    /// How that is said. Without a connection nobody else has it yet.
    fn created(&self, what: &str) -> String {
        match self.offline && self.live.is_some() {
            true => t!("state.saved_on_this_computer_others", what = what),
            false => t!("state.created", what = what),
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
        for b in self.undo.iter_mut().flat_map(|u| &mut u.0) {
            f(&mut b.rows);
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
            let seen = seen.or_else(|| input["id"].as_str().map(|id| live.seen(op, id)));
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
        let last = ["request.", "key.", "proposal.", "time.lock"];
        // An undo of one line is no part of what was done before it.
        if !page
            && !matches!(op, "event.undo" | "comment.edit")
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

    fn nudge(&mut self, session: String, nudge: Nudge) {
        if self.offline {
            return self.warn(t!("asks.needs_a_connection"), ToastAct::None);
        }
        let Some(live) = &mut self.live else {
            return self.say(t!("asks.sample_told"), ToastAct::None);
        };
        live.page(sync::PageCmd::Nudge(session, nudge));
    }

    /// Answer an open question. `text` wins over `choice`.
    fn decide(&mut self, id: &str, choice: usize, text: Option<String>) {
        let Some(mut ask) = self.ask(id).cloned() else {
            return;
        };
        // Words are all that a report takes.
        let report = matches!(ask.kind, AskKind::Report(_)) && text.is_some();
        if ask.kind.tells() && !report {
            return;
        }
        ask.opts = self.offered(&ask);
        if text.is_none() && ask.opts.get(choice).is_some_and(|o| o.does == Does::Open) {
            return;
        }
        if text.is_some() && ask.kind == AskKind::Proposal {
            return self.warn(SUGGESTED, ToastAct::None);
        }
        if self.live.is_some()
            && text.is_some()
            && matches!(ask.kind, AskKind::Handoff | AskKind::Keys)
        {
            return self.warn(t!("state.choose_a_decision_on_this"), ToastAct::None);
        }
        if text.is_none() && ask.kind == AskKind::Proposal {
            return self.resolve(&ask, choice);
        }
        if ask.kind == AskKind::Backlog {
            return self.renew(&ask, choice == 0);
        }
        let min = self.access_of(&ask);
        let ticked = ask.keys.iter().any(|k| k.on);
        let grant = text.is_none()
            && choice == 0
            && ((ask.kind == AskKind::Handoff && !ask.key.is_empty())
                || (ask.kind == AskKind::Keys && ticked));
        if grant && self.offline {
            return self.warn(t!("state.needs_a_connection_keys_are_2"), ToastAct::None);
        }
        if grant && self.live.is_some() {
            // The card goes when the decision arrives.
            return self.say(t!("state.release_it_in_your_browser"), ToastAct::None);
        }
        let picked = ask.opts.iter().filter(|o| o.on).count();
        if ask.kind == AskKind::Multi && text.is_none() && !ask.pick.takes(picked) {
            let what = ask.pick.says();
            let why = t!("asks.first", what = zack_i18n::worded(&what));
            return self.warn(why, ToastAct::None);
        }
        if text.is_none() && ask.kind == AskKind::Keys && choice == 0 && !ticked {
            return self.warn(t!("state.select_a_key_first"), ToastAct::None);
        }
        if text.is_none() && ask.opts.is_empty() {
            return;
        }
        if self.clips_first(&ask, choice, text.as_deref()) {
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
            let refused = text.as_deref().filter(|_| refuses(&ask));
            let refused =
                refused.filter(|_| !self.needs_proof() && self.house_slug(true).is_some());
            let act = refused.map_or(ToastAct::None, |words| ToastAct::Always(words.into()));
            self.say(msg, act);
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
            Some(Does::Approve) => (t!("state.approved"), t!("state.you_approved_it"), "approve"),
            Some(Does::Reject) => (t!("state.rejected"), t!("state.you_rejected_it"), "reject"),
            Some(Does::ShowAll) => {
                let shown = ask.suggested.clone();
                self.full = shown.filter(|s| !s.full).map(|s| (ask.id.clone(), s.card));
                if self.full.is_none()
                    && let Some(a) = self.db.inbox.iter_mut().find(|a| a.id == ask.id)
                    && let Some(s) = &mut a.suggested
                {
                    s.full = false;
                    a.opts = s.options();
                }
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
    /// Keeps an issue in the backlog for another week, or cancels it, which can be undone.
    fn renew(&mut self, ask: &Ask, keep: bool) {
        let next = self.next_item(&ask.id);
        if keep {
            let gone = |db: &mut Db| db.inbox.retain(|a| a.id != ask.id);
            self.settled(t!("state.kept_for_another_week"), gone);
            let patch = json!({"patch": {"renew_backlog": true}});
            self.send("issue.update", ask.remote.clone(), patch);
        } else {
            let ids = [ask.issue.clone()];
            let gone = |i: &mut Issue| i.stored = Stored::Canceled;
            let done = self.set(
                &ids,
                "canceled".into(),
                Issue::canceled,
                |_, _| t!("state.let_it_go").into(),
                gone,
            );
            for id in done {
                let r = self.remote(&id);
                self.send(
                    "issue.transition",
                    r,
                    json!({"status": Stored::Canceled.wire()}),
                );
            }
        }
        self.db.inbox.retain(|a| a.id != ask.id);
        self.item = next;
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
        if ask.kind == AskKind::Review {
            let Some(issue) = ask.remote.clone() else {
                return;
            };
            let Some(text) = text else {
                return self.send("issue.transition", Some(issue), json!({"status": "done"}));
            };
            if let Some(live) = &mut self.live {
                let keys = live.send_back(&issue, text, self.resend.remove(&ask.id));
                self.sent_back.insert(keys[0].clone(), ask.id.clone());
                if let Some(step) = self.undo.last_mut() {
                    step.2.extend(keys);
                }
            }
            return;
        }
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
                let on: Vec<_> = ask.opts.iter().filter(|o| o.on).map(Opt::answer).collect();
                json!({"type": "answer", "text": on.join(", ")})
            }
            (_, AskKind::Single, c) => json!({"type": "answer", "text": ask.opts[c].answer()}),
            // `resolve` and `renew` answer these.
            (
                _,
                AskKind::Proposal
                | AskKind::Notice
                | AskKind::Mention
                | AskKind::Review
                | AskKind::Backlog
                | AskKind::Report(_)
                | AskKind::Reported,
                _,
            ) => return,
        };
        let mut input = json!({"reply": reply});
        if self.db.readers(ask).is_some() {
            input["told"] = json!(true);
        }
        self.send("request.answer", ask.remote.clone(), input);
    }

    /// One field on one or many issues, as one undo step. Those that `has` it already stay as they
    /// are, and where all do nothing happened.
    fn set(
        &mut self,
        ids: &[String],
        verb: String,
        has: impl Fn(&Issue) -> bool,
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
            self.warn(if drafts { APPROVE } else { GONE }, ToastAct::None);
            return ids;
        }
        // What was marked for this is done. An edit in the inspector leaves every mark.
        if !matches!(&ids[..], [one] if self.open.as_ref() == Some(one)) {
            self.sel.retain(|id| !ids.contains(id));
        }
        let new = |id: &String| self.db.issue(id).is_some_and(|i| !has(i));
        let ids: Vec<String> = ids.into_iter().filter(new).collect();
        if ids.is_empty() {
            return ids;
        }
        let what = if ids.len() > 1 {
            t!("state.issues_2", ids = ids.len())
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

    /// Who can have a private issue. Whether an agent of yours may read it, only the server knows.
    fn only_me(&self, people: &mut Vec<MenuItem>) {
        people.retain(|i| matches!(&i.glyph, Glyph::Badge(w) if *w == self.db.me));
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
                t!("actions.status"),
                [St::Working, St::Todo, St::Backlog, St::Done]
                    .map(|s| item(Glyph::Ring(s), s.name(), s.name()))
                    .to_vec(),
            ),
            Prop::Priority => (
                t!("actions.priority"),
                (0..5u8)
                    .rev()
                    .map(|p| {
                        item(
                            Glyph::Prio(p),
                            &worded(PRIORITY[p as usize]),
                            &p.to_string(),
                        )
                    })
                    .collect(),
            ),
            Prop::Who => (
                t!("actions.assign_to"),
                self.helpers()
                    .map(|w| item(Glyph::Badge(w.id.clone()), &w.name, &w.id))
                    .collect(),
            ),
            Prop::Project => (
                t!("actions.project"),
                d.projects
                    .iter()
                    .map(|p| item(Glyph::Bead(p.bead), &p.name, &p.id))
                    .collect(),
            ),
            Prop::Lead | Prop::Due => (
                t!("linear-edit.lead"),
                d.who
                    .iter()
                    .filter(|w| !w.gone && w.human)
                    .map(|w| item(Glyph::Badge(w.id.clone()), &w.name, &w.id))
                    .collect(),
            ),
            Prop::Kind => (
                t!("state.kind"),
                ["firma", "produkt", "beratung"]
                    .map(|k| item(Glyph::Icon(&icons::PROJECT), tier(k), k))
                    .to_vec(),
            ),
            Prop::Private => ("", vec![]),
            Prop::Target if self.live.is_some() => {
                let today = chrono::Local::now().date_naive();
                let mut options =
                    vec![item(Glyph::Icon(&icons::CALENDAR), t!("state.no_date"), "")];
                for months in 1..=3 {
                    let date = today + chrono::Months::new(months);
                    let label = date.format("%b %-d %Y").to_string();
                    options.push(item(Glyph::Icon(&icons::CALENDAR), &worded(&label), &label));
                }
                (t!("state.target_date"), options)
            }
            Prop::Target => (
                t!("state.target_date"),
                ["", "Jan 30", "Feb 27", "Mar 27"]
                    .map(|x| {
                        item(
                            Glyph::Icon(&icons::CALENDAR),
                            if x.is_empty() { t!("state.no_date") } else { x },
                            x,
                        )
                    })
                    .to_vec(),
            ),
        }
    }
    /// Where an agent is and whether it can take this now, as far as the server said so. Nothing for a
    /// person.
    pub fn whereabouts(&self, who: &str) -> Option<String> {
        let agent = self.db.agent(who)?;
        let remote = self.db.person(who).and_then(|w| w.remote.as_ref());
        let is = |id: String| remote.is_some_and(|r| r.id == id);
        let Some(p) = self.places.iter().find(|p| is(p.agent.to_string())) else {
            return Some(agent.machine.clone());
        };
        let halted = p.halted.filter(|h| h.holds(self.db.now()));
        let state = match halted {
            Some(Halted::LimitedUntil(at)) => {
                t!("resume.is_limited_until", at = sync::moment(at))
            }
            Some(Halted::SignedOut) => t!("resume.is_signed_out").into(),
            None => worded(p.state.name()).into_owned(),
        };
        Some(format!("{} · {state}", p.computers.join(", ")))
    }
    /// Asks where the agents are as long as somebody chooses between them.
    pub(crate) fn find_places(&mut self) {
        let want = match &self.ov {
            Some(Overlay::Menu(m)) => match (&m.about, m.items.first().map(|i| &i.act)) {
                (About::Issues(Prop::Who, ids), _) => match &ids[..] {
                    [one] => self.db.issue(one).and_then(|i| i.remote.as_ref()),
                    _ => None,
                }
                .map(|r| sync::Asked::Issue(r.id.clone())),
                (_, Some(Act::DraftSet(Prop::Who, _))) => {
                    let project = self.db.projects.iter().find(|p| p.id == self.draft.project);
                    let project = project.and_then(|p| p.remote.as_ref());
                    project.map(|r| sync::Asked::Project(r.id.clone()))
                }
                _ => None,
            },
            _ => None,
        };
        if want != self.placing {
            self.places.clear();
            if let Some(live) = &mut self.live {
                live.places(want.clone());
            }
            self.placing = want;
        }
    }
    /// You, the other people, then the agents that are here, each by name.
    fn helpers(&self) -> impl Iterator<Item = &Who> {
        let d = &self.db;
        let here = |w: &&Who| !w.gone && (w.human || d.agent(&w.id).is_some());
        let mut all: Vec<&Who> = d.who.iter().filter(here).collect();
        // People first, then the agents of this person and those that are at work.
        all.sort_by_cached_key(|w| {
            let agent = d.agent(&w.id).filter(|_| !w.human);
            let rests =
                agent.is_some_and(|a| matches!(a.state, AgentState::Idle | AgentState::Unknown));
            let other = agent.is_some() && w.boss != d.me;
            (w.id != d.me, !w.human, other, rests, w.name.to_lowercase())
        });
        all.into_iter()
    }
    fn issue_items(&self, p: Prop, ids: &[String]) -> (&'static str, Vec<MenuItem>) {
        let one = match ids {
            [one] => self.db.issue(one),
            _ => None,
        };
        if p == Prop::Due {
            let now = one
                .and_then(|i| i.due.as_ref())
                .map(|d| self.db.timeline.date(d.day));
            return (t!("actions.due_date"), self.due_items(ids, now));
        }
        let now = one.map(|i| match p {
            Prop::Status => i.st.name().into(),
            Prop::Priority => i.prio.to_string(),
            Prop::Who => i.who.clone(),
            _ => i.project.clone(),
        });
        let (title, mut items) = self.pick_items(p, now, |v| {
            let ids = ids.to_vec();
            let st = || St::ORDER.into_iter().find(|s| s.name() == v);
            match p {
                Prop::Status => Act::Status(ids, st().unwrap_or(St::Todo)),
                Prop::Priority => Act::Priority(ids, v.parse().unwrap_or(0)),
                Prop::Who => Act::Assign(ids, v),
                _ => Act::Move(ids, v),
            }
        });
        let set = |f: fn(&Issue) -> &String| {
            let mut all = ids.iter().filter_map(|id| self.db.issue(id));
            all.any(|i| !f(i).is_empty())
        };
        let hidden = |id: &String| self.db.issue(id).is_some_and(|i| i.private);
        let private = ids.iter().any(hidden);
        if p == Prop::Who && private {
            self.only_me(&mut items);
        }
        let none = |glyph, text: &str, act| MenuItem {
            glyph,
            text: text.into(),
            on: false,
            act,
        };
        let nothing = String::new;
        if p == Prop::Who && !private && set(|i| &i.who) {
            let act = Act::Assign(ids.to_vec(), nothing());
            items.push(none(Glyph::Badge(nothing()), t!("lists.nobody"), act));
        }
        if p == Prop::Project && set(|i| &i.project) {
            let act = Act::Move(ids.to_vec(), nothing());
            items.push(none(
                Glyph::Icon(&icons::PROJECT),
                t!("lists.no_project"),
                act,
            ));
        }
        if p == Prop::Status {
            // What every one of them has already or can become.
            let all = |to| {
                let mut found = ids.iter().filter_map(|id| self.db.issue(id));
                found.all(|i| i.stored == to || self.db.takes(i, to))
            };
            items.retain(|m| match &m.act {
                Act::Status(_, st) => st.writes().is_some_and(all),
                _ => true,
            });
        }
        (title, items)
    }
    /// The actions of a thing for a menu of its own, from this group on.
    fn action_items(&self, on: &actions::On, from: u8) -> Vec<MenuItem> {
        let rows = actions::rows(self, on).into_iter();
        rows.filter(|r| r.group >= from)
            .map(|r| MenuItem {
                glyph: r.glyph,
                text: r.name,
                on: false,
                act: r.act,
            })
            .collect()
    }
    /// What an action that only opens a menu offers there.
    pub fn choices(&self, act: &Act) -> Vec<MenuItem> {
        match act {
            Act::PropMenu(p, ids) => self.issue_items(*p, ids).1,
            Act::Plan(act) => self.plan_choices(act),
            Act::Time(TimeAct::More(id)) => self.time_items(id),
            Act::Crm(CrmAct::Lists(act)) => crm_lists::choices(self, act),
            _ => vec![],
        }
    }

    /// Write inspector text back once the person leaves the field.
    pub fn commit_inspector(&mut self) {
        self.commit_project();
        self.crm_commit();
        let Some(edit) = self.edited_issue() else {
            return;
        };
        let seen = self.inspector_seen.take();
        // From here on it is a change, and the disk has it as nothing else.
        self.inspector_base = None;
        match serde_json::from_value(edit["record"]["kind"].clone()) {
            Ok(kind) => {
                let id = edit["record"]["id"].as_str().unwrap_or_default();
                let on = RecordId::new(kind, id);
                crm_record::finish(self, &on, edit["patch"].clone(), seen);
            }
            Err(_) => self.save_issue(&edit, seen),
        }
        self.load_inspector();
    }
    /// The change that leaving the title and the description of the open issue would make.
    fn edited_issue(&self) -> Option<Value> {
        if self.record().is_some() {
            return crm_record::renames(self);
        }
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
        self.change(t!("state.edited", name = name), |db| {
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
    /// Asks for what was said on the open issue, once for each of its versions, if an agent was there.
    fn ask_talk(&mut self) {
        let agent = |who: &str| self.db.person(who).is_some_and(|w| !w.human);
        let open = self.open.as_deref().and_then(|id| self.db.issue(id));
        let open = open.filter(|i| agent(&i.who) || i.act.iter().any(|a| agent(&a.who)));
        let about = open.and_then(|i| i.remote.clone());
        if self.live.is_none() || self.talk_of == about {
            return;
        }
        let id = |of: &Option<Remote>| of.as_ref().map(|r| r.id.clone());
        if id(&self.talk_of) != id(&about) {
            (self.talk, self.talk_open) = (None, false);
        }
        if let (Some(live), Some(r)) = (&mut self.live, &about) {
            live.talk(r.id.clone(), None);
        }
        self.talk_of = about;
    }
    /// Asks for what stands behind the open issue, once for each of its versions.
    fn look(&mut self) {
        self.ask_talk();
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

    /// Asks what was said elsewhere about the open project, once each time it opens. The old lines
    /// stay until the new ones are there.
    fn listen(&mut self) {
        let open = self.proj.as_deref().and_then(|p| self.db.project(p));
        let Some(p) = open.filter(|_| self.screen == Screen::Projects) else {
            if let Some(h) = &mut self.heard {
                h.asked = false;
            }
            return;
        };
        if !self.heard.as_ref().is_some_and(|h| h.of(p)) {
            self.heard = Some(Said {
                project: lasting(p.remote.as_ref(), &p.id).into(),
                ..Said::default()
            });
        }
        if let (Some(live), Some(h), Some(_)) = (&mut self.live, &mut self.heard, &p.remote)
            && !std::mem::replace(&mut h.asked, true)
        {
            live.listen(h.project.clone(), 1 + h.older);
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
            Some(Overlay::Feedback) => typed(&self.feedback.text),
            Some(Overlay::Plan(x)) => self.plan.touched(x),
            Some(Overlay::ViewForm) => self.lists.form.touched(),
            Some(Overlay::Pad) => !self.pad.is_empty(),
            Some(Overlay::Evidence | Overlay::Conflict(_)) => true,
            _ => false,
        }
    }
    /// It asks which of two versions stays. Closing it is an answer, so only a person does that.
    pub(crate) fn deciding(&self) -> bool {
        matches!(self.ov, Some(Overlay::Conflict(_)))
    }
    /// The workspace is there, and nothing in it has to be finished or decided first.
    pub(crate) fn free(&self) -> bool {
        use Overlay::*;
        let passing = matches!(
            self.dialog(),
            None | Some(Palette { .. } | Peek { .. } | Menu(_) | Props(_) | Theme | Keys)
        );
        let here = self.live.is_none() || !self.db.who.is_empty();
        let shut = self.welcome.is_some() || self.locked.is_some();
        passing && here && !shut && self.broken().is_none()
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
            Act::Peek(i) => Act::Peek(id(i)),
            Act::PropMenu(p, i) => Act::PropMenu(p, all(i)),
            Act::Props(x) => Act::Props(x.named(&self.db)),
            Act::Plan(x) => Act::Plan(x.named(&self.db)),
            Act::Status(i, v) => Act::Status(all(i), v),
            Act::Priority(i, v) => Act::Priority(all(i), v),
            Act::Assign(i, v) => Act::Assign(all(i), v),
            Act::Move(i, v) => Act::Move(all(i), project(v)),
            Act::Due(i, v) => Act::Due(all(i), v),
            Act::OtherDay(i) => Act::OtherDay(all(i)),
            Act::Cancel(i) => Act::Cancel(all(i)),
            Act::Archive(i) => Act::Archive(id(i)),
            Act::ArchiveProject(p) => Act::ArchiveProject(project(p)),
            Act::OpenProject(p) => Act::OpenProject(project(p)),
            Act::Block(a, b) => Act::Block(id(a), id(b)),
            Act::Ask(i) => Act::Ask(id(i)),
            Act::Approve(i) => Act::Approve(id(i)),
            Act::Discard(i) => Act::Discard(id(i)),
            Act::UndoActivity(i, n) => Act::UndoActivity(id(i), n),
            Act::EditComment(i) => Act::EditComment(id(i)),
            Act::List(x) => Act::List(x.named(&self.db)),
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
        self.props.adding.iter_mut().for_each(issue);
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
        self.plan.typing.iter_mut().for_each(|x| project(&mut x.0));
        if let Some(Overlay::Plan(x)) = &mut self.ov {
            x.project().into_iter().for_each(project);
        }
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
        let old = self.undo.iter_mut().flat_map(|step| &mut step.0);
        for db in old.map(|b| &mut b.rows).chain([&mut self.db]) {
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
            return self.warn(t!("state.this_is_no_longer_in"), ToastAct::None);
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
        let picked = ask.kind == AskKind::Multi || ask.opts.iter().any(|o| o.answer() == words);
        let card = self.card(&ask);
        if !words.is_empty() && !picked && self.reply.get(&ask.id).is_none_or(|e| e.text.is_empty())
        {
            caret::put(self.write(&card), words);
        }
        self.say(t!("state.nothing_sent_read_it_and"), ToastAct::Undo);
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
                self.warn(target::SETTLED, ToastAct::None);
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
                self.draft = self.issue_draft(&p.input["fields"]);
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
        let msg = tn!("state.comments_not_saved", count);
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
                Final::Key => self.warn(t!("state.key_changes_have_no_undo"), ToastAct::Vault),
                Final::Decision => self.warn(t!("state.this_is_final_and_has"), ToastAct::None),
            };
        }
        let Some((before, item, keys, pages)) = self.undo.pop() else {
            return;
        };
        if !pages.is_empty() {
            return match self.undo_pages(pages) {
                Ok(()) => self.say(t!("state.undone"), ToastAct::None),
                Err(why) => self.warn(why, ToastAct::None),
            };
        }
        if let Some(live) = &mut self.live
            && !keys.is_empty()
        {
            live.undo(keys);
            return self.say(t!("state.undo_requested"), ToastAct::None);
        }
        if !before.is_empty() {
            let pages = self.db.pages.to_vec();
            for before in before.into_iter().rev() {
                self.db.rewind(before);
            }
            self.keep_pages(pages);
        }
        self.item = item;
        self.repair();
        self.say(t!("state.undone"), ToastAct::None);
    }
    /// Whom the "@" before the caret of the comment can mean, and where it stands.
    pub fn mentions(&self) -> Option<(usize, Vec<&Who>)> {
        self.mention?;
        let c = Some(&self.comment).filter(|c| c.focused)?;
        let before = c.text.get(..c.focus)?;
        let (head, name) = before.rsplit_once('@')?;
        let starts = head.is_empty() || head.ends_with(char::is_whitespace);
        let name = name.to_lowercase();
        // A whole name and a space: that one is written.
        let whole = |w: &Who| name.starts_with(&format!("{} ", w.name.to_lowercase()));
        if !starts || name.starts_with(char::is_whitespace) || self.helpers().any(whole) {
            return None;
        }
        let who = self.helpers();
        let who = who.filter(|w| w.name.to_lowercase().contains(&name));
        let who: Vec<_> = who.take(6).collect();
        (!who.is_empty()).then_some((head.len(), who))
    }
    fn write_mention(&mut self, n: usize) {
        let Some((at, who)) = self.mentions() else {
            return;
        };
        let Some(name) = who.get(n).map(|w| format!("@{} ", w.name)) else {
            return;
        };
        self.comment
            .text
            .replace_range(at..self.comment.focus, &name);
        self.comment.set_caret(at + name.len());
        self.mention = Some(0);
    }
    /// Drop references to things that no longer exist.
    fn repair(&mut self) {
        // A customer may have another row by now.
        crm_lists::follow(self);
        let db = &self.db;
        let known = |id: &String| {
            db.inbox.iter().any(|a| a.id == *id) || db.quiet.iter().any(|q| q.id == *id)
        };
        if !self.item.as_ref().is_some_and(known) {
            self.item = db.inbox.first().map(|a| a.id.clone());
        }
        let crm = self.has_crm();
        let here = |id: &String| db.issue(id).is_some() || crm && db.customer_at(id).is_some();
        self.sel.retain(here);
        self.open.take_if(|id| !here(id));
        if let Some(Overlay::Peek { id }) = &self.ov
            && db.issue(id).is_none()
        {
            self.ov = None;
        }
        if self.proj.as_ref().is_some_and(|p| db.project(p).is_none()) {
            self.proj = None;
        }
        // The house rules can be open before anybody wrote them.
        if db.page(&self.page).is_none() && !zack_proto::House::reserved(&self.page) {
            self.page = wiki::first_page(db).unwrap_or_default();
        }
        if !here(&self.cur) {
            self.cur = self.first();
        }
        self.crm_follow();
        self.follow_inspector();
        self.props_tidy();
        self.files_tidy();
        self.repair_project();
        self.follow_worth();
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
        db.arrange(self.people);
        shown::keep_ticks(&self.db, &mut db);
        self.roster = self.agents().iter().map(|a| a.id.clone()).collect();
        // Sync already replaced any local-only changes. Z must never restore a
        // snapshot that predates a live update, or undo the preceding write.
        if self.live.is_some() {
            for step in &mut self.undo {
                step.0.clear();
            }
        }
        // What somebody types in goes away. The words are sent while Zack still knows where they
        // belong, and come back as a refused edit if the server has no place for them either.
        let open = self.open.as_ref().map(|id| self.db.lasting_issue(id));
        if open.is_some_and(|id| db.issue(&id).is_none() && db.customer_at(&id).is_none()) {
            self.commit_inspector();
        }
        self.follow_page(&db);
        self.follow_comments(&db);
        // The very same rows keep what was worked out from them.
        db.contacts.follow(&self.db.contacts);
        db.companies.follow(&self.db.companies);
        db.deals.follow(&self.db.deals);
        db.notes.follow(&self.db.notes);
        let old = std::mem::replace(&mut self.db, db);
        self.map.forget();
        self.settle_lives();
        self.follow(&old);
        self.unfold();
        if self.cols.is_empty() {
            self.cols
                .extend(self.db.vault.first().map(|c| c.name.clone()));
        }
        crm_lists::follow(self);
        self.tidy(place);
        self.repair();
        self.wiki_sync();
        self.leave_what_is_off(&old.off);
        // Something changed in the workspace, and that can be one of these lines. The same workspace
        // again is only the answer to a question, and to ask then would never end.
        if let Some(h) = self.heard.as_mut().filter(|_| old != self.db) {
            h.asked = false;
        }
        self.listen();
    }

    /// Close the workspace. Content, undo steps, open dialogs and typed text all belong to it.
    pub(crate) fn lock(&mut self, text: String) {
        let mut s = Self::new(Db::empty(), Theme::Dark, Accent::Steel);
        s.on_this_device(self);
        (s.offline, s.queued, s.ids) = (self.offline, self.queued, self.ids);
        s.legacy = std::mem::take(&mut self.legacy);
        s.agents_open = self.agents_open.take();
        s.agents_here = std::mem::take(&mut self.agents_here);
        s.live = self.live.take();
        s.map.keys_told = self.map.keys_told;
        s.locked = Some(text);
        s.cut_off = self.cut_off.take();
        // Closing the old workspace must not end the sign-in that is about to open one.
        s.welcome = self.welcome.take().filter(|w| w.running.is_some());
        *self = s;
    }

    /// What belongs to this device and not to a workspace.
    fn on_this_device(&mut self, old: &mut Self) {
        self.t = old.t.clone();
        self.prefs = old.prefs.take();
        self.shell = std::mem::take(&mut old.shell);
        (self.sounds, self.clicks) = (old.sounds, old.clicks);
        (self.play, self.mini) = (old.play, old.mini);
        self.people = old.people;
        self.language = old.language;
        // A saved view belongs to the workspace, and how the lists of this device look does not.
        self.lists = Lists {
            all: std::mem::take(&mut old.lists.all),
            project: std::mem::take(&mut old.lists.project),
            cycle: std::mem::take(&mut old.lists.cycle),
            ..Lists::default()
        };
        self.settings = settings::Settings::stays(&mut old.settings);
        // Nobody signs in there, so the address is for the copy in Applications.
        if self.shell.away.is_some() {
            self.server = std::mem::take(&mut old.server);
        }
    }
    fn look_dir(&self) -> Option<std::path::PathBuf> {
        Some(self.prefs.as_ref()?.with_file_name("looks"))
    }
    fn paste_look(&mut self, text: &str) {
        let Some(dir) = self.look_dir() else { return };
        match file::Sheet::read(text).and_then(|sheet| sheet.add(&dir)) {
            Ok(id) => {
                self.t = self.t.read(&dir);
                self.apply(Act::Look(id));
            }
            Err(why) => self.say(t!("state.not_a_look", why = why), ToastAct::None),
        }
    }
    fn open_looks(&mut self, tx: &mut Tx) {
        let Some(dir) = self.look_dir() else { return };
        let made = std::fs::create_dir_all(&dir);
        if made.is_err() || tx.open_path(&dir).is_err() {
            self.say(
                t!("state.your_looks_are_in", display = dir.display()),
                ToastAct::None,
            );
        }
    }
    fn set_look(&mut self, look: Look) {
        self.t = look;
        self.save_prefs();
    }
    fn save_prefs(&self) {
        let mut text = self.t.text();
        let mut word = |said: bool, w: String| {
            if said {
                text = format!("{text} {w}");
            }
        };
        word(!self.sounds, "silent".into());
        word(self.clicks, "clicks".into());
        word(self.settings.light, "light-icon".into());
        word(self.settings.asked, "lestack".into());
        word(self.people, "people".into());
        let language = self.language.id();
        word(!language.is_empty(), format!("language:{language}"));
        let lists = self.shape_words();
        word(!lists.is_empty(), lists.trim().into());
        if let Some(p) = &self.prefs {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = std::fs::write(p, text + "\n") {
                tracing::warn!("theme not saved: {e}");
            }
        }
    }

    pub fn sound(&self, sound: Sound) {
        if self.sounds {
            self.sounded.set(self.sounded.get().wrapping_add(1));
            (self.play)(sound);
        }
    }
    /// What a button does, and its click unless something else is heard.
    pub fn press(&mut self, act: impl FnOnce(&mut Self)) {
        let before = self.sounded.get();
        act(self);
        if self.clicks && self.sounded.get() == before {
            self.sound(Sound::Click);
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
    /// What the entry somebody chose in a menu or in Cmd K does.
    fn entry(&self, act: &Act) -> Option<Act> {
        match (act, &self.ov) {
            (Act::MenuRun(n), Some(Overlay::Menu(m))) => m.items.get(*n).map(|i| i.act.clone()),
            (Act::PaletteRun(id), _) => {
                let mut all = self.results().into_iter().flatten();
                all.find(|i| i.id() == *id).map(|i| i.act)
            }
            _ => None,
        }
    }
    fn run_from(&mut self, act: Act, pressed: bool, tx: &mut Tx) {
        self.time_touch();
        if self.stops(&act, tx) {
            return;
        }
        // An entry of a menu or of Cmd K does what it stands for. Only here is there a clipboard, a
        // browser and a dialog.
        let entry = self.entry(&act);
        let does = entry.as_ref().unwrap_or(&act);
        if let Act::CopyDraft = does
            && let Some(Overlay::Conflict(p)) = &self.ov
            && let Some(text) = p.copy_text(self)
        {
            tx.copy(text);
        }
        if let Act::CopyLink(id) = does {
            let draft = self.db.issue(id).is_some_and(|i| i.draft);
            tx.copy(format!(
                "zack://{}/{id}",
                if draft { "proposal" } else { "issue" }
            ));
        }
        if let Act::Voice(voice::Voice::Copy(words)) = does {
            tx.copy(words.clone());
        }
        if let Act::Crm(crm::CrmAct::Lists(crm_lists::Do::Mail)) = does
            && let Some(mail) = self.crm_mail()
        {
            tx.copy(mail);
        }
        if let Act::CopyLine(id) = does
            && let Some(q) = self.db.quiet.iter().find(|q| q.id == *id)
        {
            tx.copy(q.line.clone());
        }
        if let Act::CopyPrompt = does {
            tx.copy(self.connect_prompt());
        }
        if let Act::Question(id) = does {
            if entry.is_some() {
                self.ov = None;
            }
            // Exactly this one. Somebody can have answered it since the button was drawn, and then
            // the person hears that instead of getting the next one.
            let link = crate::platform::links::Link::Ask(id.clone());
            return crate::platform::links::follow(self, link, None, tx);
        }
        match does {
            Act::CopyLook => {
                if let Some(text) = self.t.sheet() {
                    tx.copy(text);
                    self.say(t!("state.look_copied"), ToastAct::None);
                }
            }
            Act::PasteLook => tx.read_clipboard(|s: &mut Self, c, _| s.paste_look(c.text())),
            Act::LookFolder => self.open_looks(tx),
            Act::PickFiles | Act::SaveFile(_) => self.file_dialog(does, tx),
            Act::PickImport => self.import_dialog(tx),
            Act::Settings(settings::Do::CopyReport) => {
                if let Some(text) = &self.settings.report {
                    tx.copy(text.clone());
                }
            }
            Act::Adding(add) => self.add_with(add, tx),
            Act::Clip(clip) => self.clip_with(clip, tx),
            Act::Time(TimeAct::Import) => {
                let options = rune::FileDialogOptions::new().filter("CSV", &["csv"]);
                tx.open_file(options, |s: &mut Self, answer, tx| {
                    if let Ok(Some(path)) = answer {
                        s.take_table(&path);
                        tx.instant();
                    }
                });
            }
            _ => {}
        }
        // These pages need a session that no agent on this computer finds in a file.
        let page = match does {
            Act::Choose(id, n) => {
                let release = || self.release_page(id).filter(|_| *n == 0);
                self.page_of(id, *n).or_else(release)
            }
            Act::AddKey if !self.offline => {
                let live = self.live.as_ref();
                live.map(|l| format!("{}/keys", l.origin))
            }
            Act::Services if !self.offline => {
                let live = self.live.as_ref();
                live.map(|l| format!("{}/access", l.origin))
            }
            Act::Thing(path) if !self.offline => {
                let live = self.live.as_ref();
                live.map(|l| format!("{}{path}", l.origin))
            }
            Act::Help(contact) => self.help_page(contact),
            Act::Folders if !self.offline => {
                let live = self.live.as_ref();
                live.map(|l| format!("{}/folders", l.origin))
            }
            Act::Outside(on) => self.outside_page(on),
            _ => None,
        };
        if let Some(url) = page {
            self.open_page(&url, tx);
        }
        if let Act::OpenUrl(u) = does {
            match u.strip_prefix("tel:") {
                Some(number) => self.call(number, tx),
                None => self.open_page(u, tx),
            }
        }
        let visit = match does {
            Act::AddComputer => Some(vec!["computer", "add"]),
            // The name comes from the server, and nothing else of it may get into a command.
            Act::VisitComputer(name) if zack_proto::road::is_name(name) => Some(vec!["on", name]),
            _ => None,
        };
        if let Some(args) = visit {
            use crate::platform::terminal;
            let zack = self.live.is_some().then(crate::signin::cli).flatten();
            if !zack.is_some_and(|zack| terminal::open(&zack, &args)) {
                tx.copy(format!("zack {}", args.join(" ")));
                self.say(t!("access.paste_into_a_terminal"), ToastAct::None);
            }
        }
        if let Act::CopyAddress(u) = does {
            tx.copy(u.clone());
        }
        self.menu_lost = false;
        let (cut_off, dialog) = (self.cut_off.take(), self.dialog_name());
        let (rows, beside) = (self.layout(), self.open.is_some());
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
        let asked = self.asked_from_map();
        self.apply(act);
        self.sample_keys();
        self.map.forget();
        self.back_to_map(asked);
        self.landed();
        let field = self.field();
        if let Some(key) = self.time.focus.take() {
            tx.focus_when_shown(key, false);
        } else if let Some(key) = self.crm.focus.take() {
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
        } else if let Some(Overlay::Props(x)) = &self.ov {
            tx.scroll_into_view(x.anchor.clone());
        } else if let Some(Overlay::Plan(x)) = &self.ov {
            tx.scroll_into_view(x.anchor());
        } else if let Some(row) = self.crm.lists.show.take() {
            tx.scroll_into_view(row);
        } else if !beside
            && self.open.is_some()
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
            && self.open.is_none()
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
        if self.look_at_map() {
            crate::views::motion::unasked(tx);
        }
        if rows != self.layout() {
            tx.scroll_into_view("tab-on");
        }
        self.arm(tx);
        crate::platform::links::poll(self, tx);
    }
    /// A dropped card is heard once it stands in its new column. Some columns ask something first.
    fn landed(&mut self) {
        if self.ov.is_some() {
            return;
        }
        let Some((id, g)) = self.landing.take() else {
            return;
        };
        let there = match self.db.issue(&id) {
            Some(i) => self.holds(&g, i),
            None => self.group_at(&id) == Some(g),
        };
        if there {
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
            Some(Overlay::Feedback) => Some("feedback-text"),
            Some(Overlay::ViewForm) => Some("view-name"),
            Some(Overlay::Question { .. }) => Some("question-input"),
            Some(Overlay::Props(x)) => x.field(),
            Some(Overlay::Plan(x)) => Some(x.field()),
            None if self.props.adding.is_some() && self.props.adding == self.open => {
                Some("sub-title")
            }
            None => self.plan.typing.as_ref().map(|x| x.1.field()),
            _ => None,
        }
    }
    pub(crate) fn arm(&mut self, tx: &mut Tx) {
        crate::platform::frame::dress(self, tx);
        let now = tx.clock();
        // The word that is over first counts. Another one can have come since this was set.
        let set = self.timers.iter().find(|t| t.1 == Timer::Quiet);
        let due = self.ages().map(|secs| now + secs);
        let due = due.map(|due| set.map_or(due, |t| t.0.min(due)));
        self.timers.retain(|t| t.1 != Timer::Quiet);
        self.timers.extend(due.map(|due| (due, Timer::Quiet)));
        if let Some(live) = &self.live {
            live.lives(self.wants_lives(tx.window_visible()));
        }
        // One that is set already stays: what it was for can be over by now, and not drawn yet.
        let set = self.timers.iter().find(|t| matches!(t.1, Timer::Map));
        let set = set.filter(|_| self.shows_keys());
        let set = set.map(|t| (t.0 - now).max(0.0));
        self.timers.retain(|t| !matches!(t.1, Timer::Map));
        if let Some(turns) = set
            .into_iter()
            .chain(self.map_turns())
            .min_by(f64::total_cmp)
        {
            self.after(turns, Timer::Map);
        }
        let ticks = self.timers.iter().any(|t| matches!(t.1, Timer::Minute));
        if !ticks && self.time_ticks() {
            let first = self.first_tick();
            self.after(if first { 0.5 } else { 60.0 }, Timer::Minute);
        }
        self.timers
            .extend(self.pending.drain(..).map(|(d, t)| (now + d, t)));
        if let Some(due) = self.timers.iter().map(|t| t.0).min_by(f64::total_cmp) {
            tx.wake_at(due);
        }
    }
    /// Whether the time a key has left is on screen.
    /// The one that can use this key of a collection right now, the longest first.
    pub fn uses_key(&self, from: &str, key: &str) -> Option<&Lease> {
        let now = self.db.now();
        let full = format!("{from}/{key}");
        let holds = |l: &&Lease| match l.refs.is_empty() {
            true => l.from == from && l.key.split(", ").any(|k| k == key),
            false => l.refs.contains(&full),
        };
        let open = self.db.leases.iter().filter(|l| l.open(now));
        open.filter(holds).max_by_key(|l| l.left(now))
    }
    fn shows_keys(&self) -> bool {
        let vault = self.screen == Screen::Agents && self.agent_tab == AgentTab::Vault;
        (self.screen == Screen::Access || vault) && !self.unseen()
    }
    /// It is over. What the map shows of it goes in the same moment.
    fn take_away(&mut self, end: &End) {
        if let Some(all) = &mut self.allowed {
            all.take(end);
        }
        if end.kind == What::Key {
            self.finally(|db| {
                db.leases.retain(|l| demo::key_id(&l.id) != end.thing);
            });
        }
        self.map.forget();
    }
    /// In the sample workspace nobody else says which keys are open.
    fn sample_keys(&mut self) {
        if let Some(all) = self.allowed.as_mut().filter(|_| self.live.is_none()) {
            all.things.retain(|t| t.kind != What::Key);
            all.things.extend(demo::keys(&self.db));
        }
    }
    /// Whether the second half of a double click would end the next line as well.
    fn ended_just_now(&mut self) -> bool {
        let just = std::mem::replace(&mut self.ended, true);
        if !just {
            self.after(0.4, Timer::Ended);
        }
        just
    }
    /// Whether this person may end that agent: it is theirs, or they run the workspace.
    pub fn may_disconnect(&self, a: &Agent) -> bool {
        let there = self.live.is_none() || a.connection().is_some();
        there && (self.db.is_mine(&a.id) || self.db.is_admin())
    }
    /// It is over. The workspace says the same with its next change.
    fn disconnected(&mut self, id: &str, connection: Option<&str>) {
        let gone = |a: &Agent| match connection {
            Some(_) => a.connection() == connection,
            None => a.id == id,
        };
        self.secure(|db| {
            db.agents.retain(|a| !gone(a));
            // On another computer it goes on, with the keys it has there.
            if !db.agents.iter().any(|a| a.id == id) {
                db.leases.retain(|l| l.who != id);
            }
        });
        self.say(t!("agents.disconnected", id = id), ToastAct::None);
    }
    /// The worker asks for them only while that is so.
    fn tell_keys(&mut self) {
        let shows = self.shows_keys();
        if shows != self.map.keys_told
            && let Some(live) = &mut self.live
        {
            live.vault(shows);
            live.access(shows);
            self.map.keys_told = shows;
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
            self.map.forget();
            for (_, t) in due {
                changed |= self.fire(t);
            }
            self.arrived(&before, now);
        }
        changed |= self.window(tx.window_visible());
        self.tell_keys();
        changed |= self.hear_sign_in(tx);
        changed |= self.hear_files(tx);
        changed |= self.hear_voice(tx);
        let caret = self.before_caret();
        let news = self.drain();
        let heard = self.receive(news, now);
        if heard {
            // Nobody asked for it, so it is simply there. A workspace that closes is gone with it.
            tx.instant();
            changed = true;
        }
        changed |= self.clips_there();
        changed |= self.look_at_files();
        changed |= self.finish_fields();
        self.keep_typing();
        self.offer_dialog();
        self.offer_proof();
        self.offer_conflict();
        self.follow_menu(heard, tx);
        self.find_places();
        self.after_caret(caret, tx);
        changed |= self.keep_hint();
        if self.newcomer != newcomer {
            crate::views::motion::unasked(tx);
        }
        if self.look_at_map() {
            crate::views::motion::unasked(tx);
            changed = true;
        }
        self.arm(tx);
        changed
    }
    /// Opens a page in the browser. When that does not work, the person gets the address.
    /// The program for it takes the number. Where there is none, and in the sample, it is copied.
    fn call(&mut self, number: &str, tx: &mut Tx) {
        if self.live.is_none() || !crate::platform::phone::call(number) {
            tx.copy(number.to_owned());
            self.say(t!("crm_box.number_copied", number = number), ToastAct::None);
        }
    }
    fn open_page(&mut self, url: &str, tx: &mut Tx) {
        let link = url.to_owned();
        let opened = tx.open_url_then(url, move |s: &mut Self, result, _| {
            if result.is_err() {
                s.not_opened(&link);
            }
        });
        if let Err(e) = opened {
            tracing::warn!("page not opened: {e:?}");
            self.not_opened(url);
        }
    }
    pub fn not_opened(&mut self, url: &str) {
        match &mut self.welcome {
            Some(w) if matches!(&w.step, Step::Approve { link, .. } if link == url) => {
                w.lost = true;
            }
            _ => self.warn(
                t!("state.your_browser_did_not_open", url = url),
                ToastAct::None,
            ),
        }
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
                    let page = match &step {
                        Step::Approve { link, .. } => Some(link.clone()),
                        _ => None,
                    };
                    if let Some(w) = &mut self.welcome {
                        w.step = step;
                    }
                    if let Some(link) = page {
                        self.open_page(&link, tx);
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
    /// What was read on goes between what is there already.
    fn talk_told(&mut self, from: Option<u32>, mut found: TalkReadOutput) {
        if let Some(old) = self.talk.take().filter(|_| from.is_some()) {
            let new: HashSet<u32> = found.steps.iter().map(|step| step.n).collect();
            let old = old.steps.into_iter().filter(|step| !new.contains(&step.n));
            found.steps.extend(old);
            found.steps.sort_by_key(|step| step.n);
        }
        self.talk = Some(found);
    }
    fn take_in(&mut self, news: Vec<sync::News>) -> bool {
        let before = self.before_news();
        let mut closed = false;
        // Every round tells these, and mostly nothing new.
        let quiet = |n: &_| {
            use sync::News::{Access, AgentsHere, Computers, Link, Lost, Now, VaultUnavailable};
            matches!(
                n,
                Link { .. }
                    | VaultUnavailable(_)
                    | Access(_)
                    | Computers(_)
                    | AgentsHere(_)
                    | Now(_)
                    | Lost
            )
        };
        let told = |s: &Self| {
            let failed = matches!(s.proof, Some((_, Looked::Failed)));
            let link = (s.offline, s.queued, s.unconfirmed, s.current);
            let access = (s.allowed.clone(), s.access_old);
            (
                link,
                s.vault_unavailable,
                s.computers.clone(),
                s.agents_here.clone(),
                access,
                failed,
                s.past.failed,
            )
        };
        let (was, changed) = (told(self), !news.iter().all(quiet));
        let asked = self.asked_from_map();
        let mut moved = false;
        for n in news {
            match n {
                sync::News::Db(db) => {
                    (self.locked, self.closing) = (None, None);
                    self.house.behind = false;
                    self.replace_db(*db);
                    self.look_for_lestack();
                    self.wiki_told();
                }
                sync::News::Answer(key, said) => self.crm_answered(&key, said),
                sync::News::VaultUnavailable(v) => self.vault_unavailable = v,
                sync::News::Computers(found) => self.computers = found,
                sync::News::AgentsHere(found) => self.agents_here = found,
                sync::News::Access(found) => {
                    self.access_old = found.is_none();
                    // The last list stays, and says that it is old. An empty one would say that
                    // nobody may use anything.
                    if found.is_some() && self.allowed != found {
                        self.allowed = found;
                    }
                    // A new list knows what became of an end without an answer.
                    if !self.access_old {
                        for end in std::mem::take(&mut self.unconfirmed_ends) {
                            match self.allowed.as_ref().is_some_and(|all| all.holds(&end)) {
                                true => self.still_open.push(end),
                                false => self.take_away(&end),
                            }
                        }
                    }
                    let things = self.allowed.iter().flat_map(|all| &all.things);
                    let there: Vec<_> = things.map(|t| (t.kind, t.id)).collect();
                    self.still_open
                        .retain(|e| there.contains(&(e.kind, e.thing)));
                    self.map.forget();
                }
                sync::News::Ended(end, done) => {
                    self.ending.retain(|e| *e != end);
                    match done {
                        sync::Ended::Done => self.take_away(&end),
                        sync::Ended::Refused => self.still_open.push(end),
                        sync::Ended::Unknown => self.unconfirmed_ends.push(end),
                    }
                }
                sync::News::Left(id, connection, done) => {
                    self.leaving.retain(|c| *c != connection);
                    match done {
                        sync::Ended::Done => self.disconnected(&id, Some(&connection)),
                        sync::Ended::Refused => {
                            self.warn(t!("agents.still_connected", id = id), ToastAct::None);
                        }
                        sync::Ended::Unknown => {
                            self.warn(t!("agents.perhaps_connected", id = id), ToastAct::None);
                        }
                    }
                }
                sync::News::Locked(text) => closed |= self.close(text),
                sync::News::Moved(id, moved) => {
                    if let Some(moved) = self.clip_moved(id, moved) {
                        self.file_moved(id, moved);
                    }
                }
                sync::News::Drafts(d) => {
                    self.bring_back(d);
                    self.house_sync();
                }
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
                    if !offline {
                        self.trace_again();
                        self.ask_files_again();
                    }
                    if !offline && let Some(h) = self.heard.as_mut().filter(|h| h.failed) {
                        (h.failed, h.asked) = (false, false);
                        self.listen();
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
                    if write.op == "event.undo" {
                        self.not_undone(&write.input["event_id"]);
                    }
                    if write.op != "issue.create"
                        && write.op != "issue.comment"
                        && (stale || write.input.get("evidence").is_none())
                        && (restored || write.reviewable(stale))
                    {
                        let decision = ((stale && write.is_decision())
                            || (!restored && write.decision_kind().is_some()))
                        .then(|| text.clone());
                        if !stale && decision.is_none() {
                            self.warn(text, ToastAct::None);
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
                    } else if let Some(ask) = self.sent_back.remove(&write.key) {
                        // The move went with it, so the card is there again, and so are its words.
                        let body = write.input["body"].as_str().unwrap_or_default();
                        let reply = self.reply.entry(ask.clone()).or_default();
                        if reply.text.is_empty() {
                            *reply = TextEdit::new(body);
                        }
                        self.resend.insert(ask, write.key);
                        self.say(text, ToastAct::None);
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
                        self.warn(text, ToastAct::None);
                    } else if write.op == "issue.create" {
                        let mut d = self.issue_draft(&write.input["fields"]);
                        d.replaces = Some(write.key);
                        if self.ov.is_none() {
                            self.draft = d;
                            self.ov = Some(Overlay::NewIssue);
                            self.brought = true;
                            self.warn(text, ToastAct::None);
                        } else {
                            self.laid.push(drafts::laid(self.dialog_of("issue", &d)));
                            self.warn(t!("state.not_saved_open_new_issue"), ToastAct::None);
                        }
                    } else {
                        // An undo that was refused is refused again.
                        let retry = (write.op != "event.undo").then_some(write.key);
                        self.warn(text, retry.map_or(ToastAct::None, ToastAct::Retry));
                    }
                }
                sync::News::Unreadable(file) => {
                    if !self.legacy.contains(&file) {
                        self.legacy.push(file);
                    }
                }
                sync::News::Say(text) => self.say(text, ToastAct::None),
                sync::News::Now(_) if self.locked.is_some() => {}
                sync::News::Now(now) => moved |= self.live_now(Lives::from(*now)),
                sync::News::Lost if self.locked.is_some() => {}
                sync::News::Lost => moved |= self.live_now(Lives::lost()),
                // Nothing of a workspace that closed meanwhile.
                sync::News::Found(..) if self.locked.is_some() => {}
                sync::News::Found(query, hits) => self.found = (query, hits),
                sync::News::Warn(text) => self.warn(text, ToastAct::None),
                sync::News::Places(about, places) => {
                    if self.placing.as_ref() == Some(&about) {
                        self.places = places;
                    }
                }
                sync::News::Proof(id, found) => {
                    if let Some((_, p)) = self.proof.as_mut().filter(|(r, _)| r.id == id) {
                        *p = found.map_or(Looked::Failed, Looked::At);
                    }
                }
                sync::News::Past(id, found) => self.traced(&id, found),
                sync::News::File(told) => self.file_told(told),
                sync::News::Settings(said) => self.settings_told(said),
                sync::News::Feedback(told) => self.feedback_told(told),
                sync::News::Heard(project, found) => {
                    if let Some(h) = self.heard.as_mut().filter(|h| h.project == project) {
                        h.failed = found.is_none();
                        if found.is_some() {
                            h.lines = found;
                        }
                    }
                }
                sync::News::Changed(issues) => self.files_changed(&issues),
                sync::News::Talk(id, from, found) => {
                    if self.talk_of.as_ref().is_some_and(|r| r.id == id) {
                        self.talk_told(from, *found);
                    }
                }
                sync::News::Kept(k) => self.wiki_kept(k),
                sync::News::Settled(page) => self.wiki_done_with(&page),
                sync::News::Archive { page, seen } => self.wiki_changed_page(page, seen),
                sync::News::History { page, found } => self.wiki_history(&page, found),
                sync::News::House(handed_on) => self.house.handed_on = Some(handed_on),
                sync::News::Page { address, found } => self.wiki_found(&address, found),
                sync::News::Imported(of, done) => self.imported(&of, done),
                sync::News::Refused(text) => {
                    self.refused = Some(text.clone());
                    self.warn(text, ToastAct::None);
                }
            }
        }
        self.after_news(before, closed);
        // Answered in the browser, the question is gone from here too.
        self.back_to_map(asked);
        changed || moved || was != told(self)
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
        // A word about Zack holds nobody up, and neither does its answer.
        let waits = new.any(|a| a.asked == *me && a.from != *me && !a.kind.about_zack());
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
            Timer::Import => {
                crm_import::tick(self);
                true
            }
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
                        log(i, "codex-hetzner", t!("state.replayed_3_live_events_all"));
                        i.stand = Some(Stand {
                            by: "codex-hetzner".into(),
                            at: "now".into(),
                            done: t!("state.3_live_events_verified_on").into(),
                            next: t!("state.reject_events_older_than_5").into(),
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
            Timer::Quiet => self.ages().is_some(),
            Timer::Map => self.screen == Screen::Access,
            Timer::Light(id) => self.light_out(id),
            Timer::Ended => std::mem::take(&mut self.ended),
            Timer::Minute => self.time_tick(),
            Timer::Lease => {
                self.finally(|db| {
                    db.leases.iter_mut().for_each(|l| l.min -= 1);
                    db.leases.retain(|l| l.min > 0);
                });
                self.after(60.0, Timer::Lease);
                self.sample_keys();
                self.shows_keys()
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
                    client: String::new(),
                    admin: false,
                    remote: None,
                });
            }
            if db.agent(ID).is_none() {
                let a = Agent {
                    id: ID.into(),
                    state: AgentState::Idle,
                    halted: None,
                    on: String::new(),
                    machine: t!("demo.mac_studio").into(),
                    wake: t!("demo.instantly").into(),
                    access: "issues".into(),
                    target: None,
                    session: None,
                    heard: None,
                    t3: None,
                    moved: None,
                    seen: None,
                };
                db.agents.push(a);
            }
        });
        self.guard = guard;
        self.conn = 2;
    }
    /// Whether this address is a page of the server this window belongs to.
    pub fn leads_home(&self, to: &str) -> bool {
        let home = self.live.as_ref().map(|l| l.origin.as_str());
        let rest = home.and_then(|home| to.strip_prefix(home));
        rest.is_some_and(|rest| rest.starts_with('/'))
    }
    /// The server to sign in to: the one just typed, else the one this window belongs to.
    pub(crate) fn origin(&self) -> String {
        let typed = self.server.text.trim();
        let field = matches!(self.ov, Some(Overlay::Connect))
            || self.welcome.as_ref().is_some_and(|w| w.ask);
        let typed = (field && !typed.is_empty()).then(|| typed.to_owned());
        if typed.is_none() && self.welcome.as_ref().is_some_and(|w| w.linked.is_some()) {
            // Somebody emptied the field, so what a link had put there counts no longer.
            return String::new();
        }
        typed
            .or_else(|| self.welcome.as_ref()?.origin.clone())
            .or_else(|| self.live.as_ref().map(|l| l.origin.clone()))
            .or_else(|| signin::server(&signin::root(|k| std::env::var_os(k))?))
            .unwrap_or_default()
    }
    /// A link names a server. It fills the field of the sign-in screen and leaves the rest to the
    /// person. Returns what there is to say if it changed nothing.
    pub(crate) fn fill_server(&mut self, origin: String) -> Option<String> {
        if let Some(live) = &self.live {
            return Some(t!("state.this_zack_belongs_to", origin = live.origin));
        }
        let choosing = |w: &Welcome| matches!(w.step, Step::Ready | Step::Failed(_));
        let why = match self.unsent() {
            _ if !self.welcome.as_ref().is_none_or(choosing) => {
                t!("state.zack_is_already_signing_in").into()
            }
            _ if !self.server.text.trim().is_empty() => {
                t!("state.there_is_an_address_already").into()
            }
            Some(text) => t!("state.your_not_sent", words = text.words()),
            None => String::new(),
        };
        if !why.is_empty() {
            return Some(t!("state.so_the_link_changed_nothing", why = why));
        }
        self.ov = None;
        self.server = TextEdit::new(origin.clone());
        let old = self.welcome.take();
        let old = old.or_else(|| Self::welcome(None, None).welcome);
        self.welcome = old.map(|w| Welcome {
            step: Step::Ready,
            origin: None,
            ask: true,
            linked: Some(origin),
            running: None,
            ..w
        });
        None
    }
    fn sign_in(&mut self) {
        let origin = self.origin();
        let linked = self.welcome.as_ref().and_then(|w| w.linked.clone());
        let ask = origin.is_empty() || self.welcome.as_ref().is_some_and(|w| w.ask);
        let returning = self.live.is_some() || self.welcome.as_ref().is_some_and(|w| w.returning);
        if origin.is_empty() {
            // Nobody named a server, so nobody is asked. The screen has the field for it.
            let shown = self.ov.is_none() && self.welcome.as_ref().is_some_and(|w| w.ask);
            self.ov = None;
            self.welcome = Some(Welcome {
                step: match shown {
                    true => Step::Failed(t!("state.type_the_address_of_your").into()),
                    false => Step::Ready,
                },
                problem: self.welcome.take().and_then(|w| w.problem),
                returning,
                origin: None,
                ask,
                linked,
                lost: false,
                running: None,
            });
            return;
        }
        let running = signin::root(|k| std::env::var_os(k))
            .ok_or_else(|| t!("state.this_device_has_no_home").to_string())
            .and_then(|root| {
                if self.shell.away.is_some() {
                    return Err(crate::platform::moving::AWAY.into());
                }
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
            linked,
            lost: false,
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
        s.on_this_device(self);
        s.ids = self.ids;
        *self = s;
        self.after_news(before, true);
        let names = |ok: bool| -> Vec<&str> {
            let of = agents.iter().filter(|a| a.ok == ok);
            of.map(|a| a.name.as_str()).collect()
        };
        let (good, bad) = (names(true), names(false));
        let bad =
            (!bad.is_empty()).then(|| t!("state.needs_a_look_run_zack", join = bad.join(", ")));
        // What is still open has a place of its own and stays there.
        let open = self.agents_open.is_some();
        let lines: Vec<String> = note.filter(|_| !open).into_iter().chain(bad).collect();
        if !lines.is_empty() {
            self.warn(lines.join(" "), ToastAct::None);
        } else if !good.is_empty() && !open {
            // More names than this do not fit in one line.
            let what = match good.len() {
                ..=3 => good.join(", "),
                n => t!("state.agents_2", n = n),
            };
            self.say(t!("state.connected", what = what), ToastAct::None);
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
                | Act::DraftDay(_)
                | Act::DraftTake
                | Act::Props(props::Do::DraftCustomer)
                | Act::DraftLabels
                | Act::DraftLabel(_)
                | Act::Spread
                | Act::CreateMore
                | Act::Template(
                    templates::Do::Choose(_) | templates::Do::Use(..) | templates::Do::Only
                )
                | Act::Create
                | Act::CreateProject
                | Act::SubmitEvidence
                | Act::Ask(_)
                | Act::Retry(_)
                | Act::Undo { .. }
                | Act::CopyPrompt
                | Act::CopyDraft
                | Act::CopyLink(_)
                | Act::CopyAddress(_)
                | Act::CopyLine(_)
                | Act::OpenUrl(_)
                | Act::Files(_)
                | Act::SaveFile(_)
                | Act::Import
                | Act::Pad(_)
                | Act::Plan(plan::Do::Save | plan::Do::NoDay | plan::Do::Own(_))
                | Act::Help(_)
                | Act::Outside(_)
                | Act::Theme(_)
                | Act::Accent(_)
                | Act::Language(_)
                | Act::Mini
                | Act::List(lists::Do::Icon(_) | lists::Do::Private(_) | lists::Do::Named)
                | Act::Voice(_)
                | Act::Feedback(feedback::Do::Kind(_) | feedback::Do::Look | feedback::Do::Send)
        ) || matches!(
            (&act, &self.ov),
            (Act::SignIn, Some(Overlay::Connect)) | (Act::Adding(_), Some(Overlay::Adding))
        );
        let same = match (&act, self.dialog()) {
            (Act::New(title), Some(Overlay::NewIssue)) => title.is_empty(),
            (Act::Capture, Some(Overlay::NewIssue)) => true,
            (Act::NewProject, Some(Overlay::NewProject)) => true,
            (Act::Connect, Some(Overlay::Connect)) => true,
            (Act::Feedback(feedback::Do::Open), Some(Overlay::Feedback)) => true,
            _ => false,
        };
        if same {
            return;
        }
        if !stays && self.deciding() {
            return self.warn(t!("state.finish_or_close_this_dialog"), ToastAct::None);
        }
        if !stays && !self.lay_all() {
            return;
        }
        let place = self.place();
        if self.sure.is_some() && !matches!(act, Act::Sure(_) | Act::Disconnect(..) | Act::End(_)) {
            self.sure = None;
        }
        // Letters of the open page never wait for longer than the next action.
        self.wiki_save();
        self.act(self.named(act));
        self.wiki_sync();
        self.listen();
        self.tidy(place);
    }
    fn act(&mut self, act: Act) {
        match act {
            Act::Go(Screen::Wiki) if self.off(Part::Wiki) => {
                self.ov = None;
                self.say(t!("company.wiki_is_off"), ToastAct::None);
            }
            Act::Go(Screen::Access | Screen::Time) | Act::Time(_)
                if self.db.older && self.running().is_none() =>
            {
                self.ov = None;
                self.say(t!("company.server_is_older"), ToastAct::None);
            }
            // Whatever still runs can be stopped.
            Act::Go(Screen::Time) | Act::Time(_)
                if self.off(Part::Time) && self.running().is_none() =>
            {
                self.ov = None;
                self.say(t!("company.time_is_off"), ToastAct::None);
            }
            Act::Go(v) if v.crm() && self.crm_shut().is_some() => {
                self.ov = None;
                let why = self.crm_shut().unwrap_or_default();
                self.say(why, ToastAct::None);
            }
            Act::Go(v) => {
                self.commit_inspector();
                self.leave_time();
                self.wiki.lost = None;
                self.screen = v;
                self.proj = None;
                self.contacts.on = false;
                self.open = None;
                self.ov = None;
                (self.team, self.wall) = (false, false);
                self.cur = self.first();
                if v == Screen::Settings {
                    self.settings_opened();
                }
                self.crm_went();
            }
            Act::Settings(act) => self.settings_act(act),
            Act::Crm(act) => self.crm(act),
            Act::OpenProject(p) => {
                self.commit_inspector();
                self.screen = Screen::Projects;
                self.proj = Some(p);
                self.follow_worth();
                self.contacts.on = false;
                self.open = None;
                self.ov = None;
                (self.team, self.wall) = (false, false);
                self.cur = self.first();
            }
            // A link in a text or from outside still leads here.
            Act::OpenPage(_) if self.off(Part::Wiki) => {
                self.ov = None;
                self.say(t!("company.wiki_is_off"), ToastAct::None);
            }
            Act::OpenPage(p) => {
                self.commit_inspector();
                self.wiki.lost = None;
                self.screen = Screen::Wiki;
                // An older server takes these pages and hands them to nobody. The view says so.
                if zack_proto::House::reserved(&p)
                    && let Some(live) = &mut self.live
                {
                    live.page(sync::PageCmd::House);
                }
                self.page = p;
                self.open = None;
                self.ov = None;
                (self.team, self.wall) = (false, false);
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
                } else if self.reviews(&id) {
                    self.say(t!("state.say_what_is_missing"), ToastAct::None);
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
            Act::SnoozeMenu(id) | Act::Dismiss(id) if self.reviews(&id) => {
                self.say(t!("state.accept_it_or_send_it"), ToastAct::None);
            }
            Act::SnoozeMenu(id) | Act::Snooze(id, _) | Act::Dismiss(id)
                if self.ask(&id).is_some_and(|a| a.kind == AskKind::Proposal) =>
            {
                self.warn(SUGGESTED, ToastAct::None);
            }
            Act::SnoozeMenu(id) | Act::Snooze(id, _) | Act::Dismiss(id)
                if self.ask(&id).is_some_and(|a| a.kind == AskKind::Backlog) =>
            {
                self.warn(t!("state.keep_it_or_let_it"), ToastAct::None);
            }
            Act::SnoozeMenu(id) => {
                let item = |t: &str, z| MenuItem {
                    glyph: Glyph::None,
                    text: t.into(),
                    on: false,
                    act: Act::Snooze(id.clone(), z),
                };
                let items = vec![
                    item(t!("state.in_1_hour"), Snooze::Hour),
                    item(t!("state.tomorrow_9_00"), Snooze::Tomorrow),
                    item(t!("state.monday_9_00"), Snooze::Monday),
                ];
                self.menu(
                    About::Question(id),
                    t!("state.snooze_until"),
                    "snooze",
                    items,
                );
            }
            Act::Snooze(id, z) => {
                let next = self.next_item(&id);
                let Some(remote) = self.ask(&id).map(|a| a.remote.clone()) else {
                    return;
                };
                let msg = match z {
                    Snooze::Hour => t!("state.snoozed_for_1_hour"),
                    Snooze::Tomorrow => t!("state.snoozed_until_tomorrow"),
                    Snooze::Monday => t!("state.snoozed_until_monday"),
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
                if let Some(a) = self.ask(&id).filter(|a| a.kind.tells()).cloned() {
                    self.settled(t!("state.dismissed"), |db| db.inbox.retain(|x| x.id != id));
                    self.send("request.stop", a.remote, json!({"reason":"Seen"}));
                    self.item = next;
                } else if let Some(a) = self.ask(&id).cloned() {
                    let me = self.db.me.clone();
                    self.settled(
                        t!(
                            "state.closed_without_an_answer_2",
                            issue = blocks(&self.db, &a.issue)
                        ),
                        |db| {
                            db.inbox.retain(|x| x.id != id);
                            if let Some(i) = db.issue_mut(&a.issue) {
                                i.unmet = true;
                                log(i, &me, t!("state.closed_the_question_without_an"));
                            }
                        },
                    );
                    match a.kind {
                        AskKind::Single | AskKind::Multi | AskKind::Review => self.send(
                            "request.stop",
                            a.remote,
                            json!({"reason":t!("state.closed_without_an_answer")}),
                        ),
                        AskKind::Keys => self.send_answer(&a, 1, None, self.access_of(&a)),
                        AskKind::Proposal | AskKind::Backlog => {}
                        AskKind::Handoff => self.send(
                            "request.answer",
                            a.remote,
                            json!({"reply":{"type":"reject"}}),
                        ),
                        AskKind::Notice
                        | AskKind::Mention
                        | AskKind::Report(_)
                        | AskKind::Reported => {}
                    }
                    self.item = next;
                } else {
                    self.dismissed.insert(id.clone());
                    self.settled(t!("state.dismissed"), |db| db.quiet.retain(|x| x.id != id));
                    self.item = self.db.inbox.first().map(|a| a.id.clone());
                }
            }
            Act::Open(id) => {
                if !self.has_row(&id) {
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
                // An issue of a customer lies over the list, and the cursor waits at the customer.
                if self.on_customers() == self.db.issue(&id).is_none() {
                    self.go_to(id.clone());
                }
                if self.open.as_ref() != Some(&id) {
                    self.inspector_of = None;
                }
                self.open = Some(id);
                self.ov = None;
                (self.team, self.wall) = (false, false);
                crm_record::opened(self);
                self.offer_comment();
                self.load_inspector();
            }
            Act::Close => {
                self.commit_inspector();
                self.drop_emptied();
                self.open = None;
                crm_record::opened(self);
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
            Act::Peek(id) => self.ov = Some(Overlay::Peek { id }),
            Act::PropMenu(p, ids) if self.are_customers(&ids) => {
                if let Some(field) = crm_lists::field_of(p) {
                    self.crm(CrmAct::Lists(crm_lists::Do::Ask(field, ids)));
                }
            }
            Act::PropMenu(p, ids) => {
                let (anchor, what) = match &ids[..] {
                    [] => return,
                    // The inspector shows one issue, and its menus stand at that one.
                    [one] if self.open.as_ref() == Some(one) => {
                        (self.chip(p, one), self.db.called(one))
                    }
                    [one] if !self.sel.contains(one) => (format!("row-{one}"), self.db.called(one)),
                    [one] => (format!("bulk-{p:?}"), self.db.called(one)),
                    _ => (format!("bulk-{p:?}"), t!("state.issues_2", ids = ids.len())),
                };
                let (title, items) = self.issue_items(p, &ids);
                let title = format!("{title}, {what}");
                self.menu(About::Issues(p, ids), &title, &anchor, items);
            }
            Act::Props(act) => self.props(act),
            Act::Plan(act) => self.plan(act),
            Act::Files(act) => self.file_do(act),
            Act::Template(act) => self.template(act),
            Act::Due(ids, to) => self.set_due(ids, to),
            Act::OtherDay(ids) => {
                // Cmd K acts on what is open, selected or under the cursor.
                if ids.len() != 1 || self.open.as_ref() != ids.first() {
                    self.apply(Act::Close);
                    self.sel.clear();
                    match &ids[..] {
                        [one] => self.go_to(one.clone()),
                        _ => self.sel.extend(ids),
                    }
                }
                self.query = TextEdit::new(format!("{} ", t!("state.due")));
                self.pick_first();
            }
            Act::Cancel(ids) => {
                self.store_status(ids, Stored::Canceled, t!("state.canceled"), St::Done)
            }
            Act::Archive(id) => {
                self.commit_inspector();
                let Some(i) = self.db.issue(&id).cloned() else {
                    return;
                };
                self.change(t!("state.archived", name = i.called()), |db| {
                    db.archive_issues(|i| i.id == id)
                });
                self.repair();
                let input = json!({"patch": {"archived": true}});
                self.send("issue.update", i.remote, input);
            }
            Act::ArchiveProject(id) => {
                self.commit_inspector();
                let Some(p) = self.db.project(&id).cloned() else {
                    return;
                };
                self.change(t!("state.archived", name = p.name), |db| {
                    db.archive_project(&id)
                });
                self.repair();
                self.send("project.save", p.remote, json!({"archived": true}));
            }
            Act::BringBack(id) => {
                let Some(a) = self.db.archived.iter().find(|a| a.id() == id).cloned() else {
                    return;
                };
                self.change(t!("state.is_back", name = a.name()), |db| {
                    db.bring_back(&id)
                });
                match (a.project, a.issues.into_iter().next()) {
                    (Some(p), _) => {
                        self.send("project.save", p.remote, json!({"archived": false}));
                    }
                    (None, Some(i)) => {
                        let input = json!({"patch": {"archived": false}});
                        self.send("issue.update", i.remote.clone(), input);
                    }
                    _ => {}
                }
            }
            Act::Status(ids, st) => self.set_status(ids, st),
            Act::Priority(ids, p) => {
                let name = worded(PRIORITY[p as usize]);
                let done = self.set(
                    &ids,
                    t!("state.set_to", name = name),
                    |i| i.prio == p,
                    |_, _| t!("state.changed_priority_to", name = name),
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
                    return self.warn(NO_PERSON, ToastAct::None);
                }
                let name = match who.is_empty() {
                    true => "nobody".to_string(),
                    false => self.db.name(&who).to_string(),
                };
                let done = self.set(
                    &ids,
                    t!("state.assigned_to", name = name),
                    |i| i.who == who,
                    |_, _| t!("state.changed_assignee_to", name = name),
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
                    return self.warn(NO_PROJECT, ToastAct::None);
                }
                let project = self.db.project(&p);
                let name = project.map_or("no project", |p| &p.name).to_string();
                // A sub-issue is always in the project of the issue above it.
                let family = |id: &&String| {
                    let i = self.db.issue(id);
                    i.is_some_and(|i| i.project != p && !i.subs.is_empty())
                };
                if let Some(id) = ids.iter().find(family) {
                    let why = t!(
                        "linear-edit.has_sub_issues_take_them_out",
                        a = self.db.called(id)
                    );
                    return self.warn(why, ToastAct::None);
                }
                // What belongs to the old project stays there.
                let mut patches = HashMap::new();
                for i in ids.iter().filter_map(|id| self.db.issue(id)) {
                    let mut patch = json!({"project": to});
                    for field in self.leaves(i, &p) {
                        patch[field] = Value::Null;
                    }
                    patches.insert(i.id.clone(), patch);
                }
                let left: Vec<_> = ids.iter().filter_map(|id| self.db.issue(id)).collect();
                let left = left.iter().map(|i| (i.parent.clone(), i.id.clone()));
                let left: Vec<_> = left.filter(|x| !x.0.is_empty()).collect();
                let done = self.set(
                    &ids,
                    t!("state.moved_to", name = name),
                    |i| i.project == p,
                    |_, _| t!("state.changed_project_to", name = name),
                    |i| {
                        i.project = p.clone();
                        for field in ["milestone", "cycle", "parent", "side"] {
                            if patches[&i.id].get(field).is_some() {
                                i.leave(field);
                            }
                        }
                    },
                );
                for (above, id) in left {
                    if done.contains(&id)
                        && let Some(i) = self.db.issue_mut(&above)
                    {
                        i.subs.retain(|x| *x != id);
                    }
                }
                for id in done {
                    let r = self.remote(&id);
                    self.send("issue.update", r, json!({"patch": patches[&id]}));
                }
            }
            Act::Block(id, by) => {
                let (Some(a), Some(b)) = (self.db.issue(&id), self.db.issue(&by)) else {
                    return self.warn(GONE, ToastAct::None);
                };
                if b.blocks.contains(&a.id) {
                    return;
                }
                let (what, of) = (a.called(), b.called());
                let me = self.db.me.clone();
                let ends = (self.remote(&by), self.remote(&id).map(|r| r.id));
                self.change(t!("state.is_blocked_by", what = what, of = of), |db| {
                    if let Some(b) = db.issue_mut(&by) {
                        b.blocks.push(id.clone());
                    }
                    if let Some(i) = db.issue_mut(&id) {
                        log(i, &me, &t!("state.marked_it_as_blocked_by", of = of));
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
                    let why = t!("state.your_question_is_kept", why = worded(GONE));
                    return self.warn(why, ToastAct::None);
                };
                let (name, issue) = (i.called(), i.remote.as_ref().map(|r| r.id.clone()));
                self.ov = None;
                let me = self.db.me.clone();
                let new = Remote {
                    id: uuid::Uuid::new_v4().to_string(),
                    rev: "0".into(),
                };
                let ask = Ask {
                    pick: Default::default(),
                    files: vec![],
                    facts: vec![],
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
                    cx: t!("state.you_parked_this_question_here").into(),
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
                self.settled(t!("state.waits_for_your_answer", name = name), |db| {
                    if let Some(i) = db.issue_mut(&id) {
                        log(i, &me, &t!("state.asked", text = text));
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
                self.settled(t!("state.draft_discarded"), |db| {
                    db.inbox.retain(|a| format!("draft-{}", a.id) != id);
                    db.issues.retain(|i| i.id != id);
                });
                self.repair();
                self.send("proposal.resolve", remote, json!({"decision": "reject"}));
            }
            Act::Talk => self.talk_open = !self.talk_open,
            Act::TalkFrom(n) => {
                if let (Some(live), Some(r)) = (&mut self.live, &self.talk_of) {
                    live.talk(r.id.clone(), Some(n));
                }
            }
            Act::UndoActivity(id, n) => {
                let event = self
                    .db
                    .issue(&id)
                    .and_then(|i| i.act.get(n))
                    .and_then(|a| a.event.clone());
                if self.live.is_some() && event.is_none() {
                    return self.warn(t!("state.this_change_has_no_undo"), ToastAct::None);
                }
                self.change(
                    if self.live.is_some() {
                        t!("state.undo_requested")
                    } else {
                        t!("state.agent_change_undone")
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
                    // The server takes it back, so there is no step here to undo.
                    self.undo.pop();
                    self.say(t!("state.undo_requested"), ToastAct::None);
                    self.send("event.undo", None, json!({"event_id": e}));
                }
            }
            Act::UndoEvent(id) => self.undo_event(id),
            Act::FoldPast(id) => self.fold_past(id),
            Act::EarlierPast => self.earlier_past(),
            Act::Revise(id) => self.revise(id),
            Act::SaveComment(id) => self.save_comment(&id),
            Act::CancelComment(id) => {
                self.revisions.remove(&id);
            }
            Act::EditComment(id) => {
                self.apply(Act::Open(id));
                self.toast = None;
            }
            Act::Comment if self.record().is_some() => crm_record::write_down(self),
            Act::Comment => {
                let (Some(id), text) = (self.open.clone(), self.comment.text.trim().to_string())
                else {
                    return;
                };
                let text = match self.with_files(&text) {
                    Ok(text) => text,
                    Err(why) => return self.warn(why, ToastAct::None),
                };
                if text.is_empty() {
                    return;
                }
                // An empty field says it was sent.
                let here = self.db.issue(&id);
                if self.live.is_some() && here.is_none_or(|i| i.draft || i.remote.is_none()) {
                    let why = if here.is_some() { APPROVE } else { GONE };
                    return self.warn(t!("state.your_comment_is_kept", why = why), ToastAct::None);
                }
                self.comment.clear();
                self.files_sent();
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
            Act::Mention(n) => self.write_mention(n),
            Act::GroupBy(by) => self.group_by(by),
            Act::SortBy(by) => self.sort_by(by),
            Act::List(act) => self.list_act(act),
            Act::Fold(s) => {
                if self.is_board() || self.on_customers() {
                    self.list_act(lists::Do::Hide(s));
                } else if !self.fold.remove(&s) {
                    self.fold.insert(s);
                }
            }
            Act::Listing => self.listing = !self.listing,
            Act::FoldQuiet => self.fold_quiet = !self.fold_quiet,
            Act::Board(b) => self.set_board(b),
            Act::View(id) => self.open_view(id),
            Act::FilterMenu => self.filter_menu(),
            Act::FilterBy(n) => self.filter_by(n),
            Act::SetFilter(f) => self.set_filter(*f),
            // A saved view without its filter is another list.
            Act::ClearFilter if self.on_customers() => {
                let tab = self.crm.lists.tab;
                self.show_customers(tab, None);
            }
            Act::ClearFilter if self.saved().is_some() => self.open_view("All".into()),
            Act::ClearFilter => self.set_filter(Filter::default()),
            Act::SaveView => {
                if self.check_view() {
                    self.save_view(self.as_view());
                }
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
                let p = self.proj.as_ref().and_then(|p| self.db.project(p));
                let Some(p) = p.filter(|p| p.health != h).cloned() else {
                    return;
                };
                self.change(
                    t!(
                        "state.is",
                        name = p.name,
                        health = zack_i18n::lower(h.name())
                    ),
                    |db| {
                        if let Some(x) = db.projects.row(|x| x.id == p.id) {
                            x.health = h;
                        }
                    },
                );
                self.send("project.save", p.remote, json!({"health": h.wire()}));
            }
            Act::DueMenu(title, anchor, ids) => {
                let issues = ids.iter().filter_map(|id| self.db.issue(id));
                let items = issues.map(|i| MenuItem {
                    glyph: Glyph::Ring(i.st),
                    text: format!("{} {}", i.number(), i.title),
                    on: false,
                    act: Act::Open(i.lasting().into()),
                });
                let items = items.collect();
                self.menu(About::Nothing, &title, &anchor, items);
            }
            Act::Facts => self.facts = !self.facts,
            Act::Jump(k) => {
                if k == "facts" {
                    self.facts = true;
                }
            }
            Act::Wiki(a) => self.wiki_do(a),
            Act::House(a) => self.house_do(a),
            Act::Nudge(session, nudge) => self.nudge(session, nudge),
            Act::Always(words) => {
                if let Some(page) = self.house_slug(true) {
                    self.apply(Act::OpenPage(page));
                    self.always(&words);
                }
            }
            Act::AgentTab(v) => self.agent_tab = v,
            Act::AccessTab(v) => {
                self.apply(Act::Go(Screen::Access));
                self.access_tab = v;
            }
            Act::Map(a) => self.map_do(a),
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
            Act::Disconnect(id, connection) => {
                self.sure = None;
                let Some(live) = &mut self.live else {
                    return self.disconnected(&id, None);
                };
                if let Some(connection) = connection
                    && !self.leaving.contains(&connection)
                {
                    self.leaving.push(connection.clone());
                    live.disconnect(id, connection);
                }
            }
            Act::End(end) => {
                self.sure = None;
                if self.ended_just_now() {
                    return;
                }
                if let Some(live) = &mut self.live {
                    if !self.ending.contains(&end) {
                        self.still_open.retain(|e| *e != end);
                        self.unconfirmed_ends.retain(|e| *e != end);
                        self.ending.push(end);
                        live.end(end);
                    }
                } else {
                    self.take_away(&end);
                }
            }
            Act::Screen(act) => self.screen(act),
            // In a terminal, see `run`.
            Act::AddComputer | Act::VisitComputer(_) => {}
            Act::InboxMenu => {
                let order = MenuItem {
                    glyph: Glyph::Icon(&icons::USER),
                    text: t!("asks.people_first").into(),
                    on: self.people,
                    act: Act::PeopleFirst,
                };
                self.menu(About::Nothing, "", "inbox-more", vec![order]);
            }
            Act::ThingMenu(id) => {
                let on = actions::On::Thing(id);
                let Some(name) = self.things().iter().find(|x| x.id == id) else {
                    return;
                };
                let (name, items) = (name.title().to_string(), self.action_items(&on, 1));
                self.menu(About::Nothing, &name, &format!("thing-{id}"), items);
            }
            Act::AddKey => self.say(
                if self.offline {
                    t!("state.needs_a_connection_keys_are")
                } else {
                    t!("state.add_it_in_your_browser")
                },
                ToastAct::None,
            ),
            Act::StopShare(one) => match shares::stop(&one) {
                Ok(()) => {
                    self.shell.shared.retain(|other| *other != one);
                    let name = one.folder.rsplit(['/', '\\']).next().unwrap_or_default();
                    self.say(t!("files.app_stopped", name = name), ToastAct::None);
                }
                Err(why) => self.say(why, ToastAct::None),
            },
            Act::Folders => self.say(
                if self.offline {
                    t!("files.app_offline")
                } else {
                    t!("files.app_browser")
                },
                ToastAct::None,
            ),
            Act::Services | Act::Thing(_) => self.say(
                if self.offline {
                    t!("access.needs_a_connection")
                } else {
                    t!("access.goes_on_in_the_browser")
                },
                ToastAct::None,
            ),
            Act::OpenVault => {
                self.apply(Act::Go(Screen::Agents));
                self.agent_tab = AgentTab::Vault;
            }
            Act::Palette => {
                self.query.clear();
                (self.team, self.wall) = (false, false);
                self.pick_first();
            }
            Act::PaletteRun(id) => {
                let found = self.results().into_iter().flatten().find(|i| i.id() == id);
                let Some(found) = found else {
                    let kept = self.kept.take();
                    self.warn(target::NO_RESULT, ToastAct::None);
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
                    return self.warn(t!("state.enter_a_source_like_z"), ToastAct::None);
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
                                t!("state.nothing_sent")
                            } else {
                                t!("state.kept_current_version")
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
            // The Settings have the same choices on a page of their own.
            Act::ThemePicker if self.screen == Screen::Settings => {
                self.settings.page = settings::Page::Look;
                if let Some(dir) = self.look_dir() {
                    self.set_look(self.t.read(&dir));
                }
            }
            Act::ThemePicker => {
                (self.team, self.wall) = (false, false);
                self.ov = Some(Overlay::Theme);
                self.accent_over = None;
                if let Some(dir) = self.look_dir() {
                    self.set_look(self.t.read(&dir));
                }
            }
            Act::Theme(t) => self.set_look(self.t.theme(t)),
            Act::Sounds => {
                self.sounds = !self.sounds;
                self.save_prefs();
                // Turning it on says what it sounds like.
                self.sound(Sound::Answer);
            }
            Act::Clicks => {
                self.clicks = !self.clicks;
                // Who wants to hear the buttons wants to hear something.
                self.sounds |= self.clicks;
                self.save_prefs();
                if self.clicks {
                    self.sound(Sound::Click);
                }
            }
            Act::PeopleFirst => {
                self.people = !self.people;
                self.save_prefs();
                self.db.arrange(self.people);
            }
            Act::Accent(a) => self.set_look(self.t.with_accent(a)),
            Act::Language(choice) => {
                self.language = choice;
                zack_i18n::follow(choice);
                self.save_prefs();
                self.settings_language();
                // The rows are worded when they are read, so they are read again.
                match &mut self.live {
                    Some(live) => live.refresh(),
                    None if self.demo && self.undo.is_empty() => {
                        let here = self.screen == Screen::Settings;
                        self.apply(Act::ResetDemo);
                        if here {
                            self.apply(Act::Go(Screen::Settings));
                        }
                    }
                    None => {}
                }
            }
            Act::Glass(to) => self.set_look(self.t.with_glass(to)),
            Act::Look(id) => {
                if let Some(e) = self.t.shelf.find(&id) {
                    self.set_look(self.t.from_file(e));
                }
            }
            // These need the system, see `run`.
            Act::CopyLook | Act::PasteLook | Act::LookFolder | Act::Question(_) => {}
            Act::Team => self.team = !self.team,
            Act::Wall => (self.team, self.wall) = (false, !self.wall),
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
                self.draft.project = self.proj.clone().unwrap_or_default();
                self.draft.who = self.db.me.clone();
                if let Some(r) = self.record() {
                    self.draft_for(&r);
                }
                self.ov = Some(Overlay::NewIssue);
            }
            Act::DraftMenu(Prop::Private) => {
                self.draft.private = !self.draft.private;
                if self.draft.private {
                    self.draft.who.clone_from(&self.db.me);
                }
            }
            Act::DraftMenu(Prop::Due) => {
                let now = self.draft_day().1;
                let act = |a| match a {
                    Act::Due(_, day) => Some(Act::DraftDay(day)),
                    _ => None,
                };
                let items = self.due_items(&[], now).into_iter();
                let items = items.filter_map(|i| {
                    Some(MenuItem {
                        act: act(i.act)?,
                        ..i
                    })
                });
                let items = items.collect();
                self.menu(About::Nothing, t!("actions.due_date"), "new-Due", items);
            }
            Act::DraftMenu(p) => {
                let d = &self.draft;
                let now = match p {
                    Prop::Priority => d.prio.to_string(),
                    Prop::Who => d.who.clone(),
                    Prop::Project => d.project.clone(),
                    Prop::Lead => d.lead.clone(),
                    Prop::Kind => d.kind.clone(),
                    _ => d.target.clone(),
                };
                let (title, mut items) = self.pick_items(p, Some(now), |v| Act::DraftSet(p, v));
                if p == Prop::Who && d.private {
                    self.only_me(&mut items);
                }
                self.menu(About::Nothing, title, &format!("new-{p:?}"), items);
            }
            Act::DraftSet(p, v) => match p {
                Prop::Priority => self.draft.prio = v.parse().unwrap_or(0),
                Prop::Who => self.draft.who = v,
                Prop::Project => self.draft.project = v,
                Prop::Lead => self.draft.lead = v,
                Prop::Kind => self.draft.kind = v,
                _ => self.draft.target = v,
            },
            Act::Create => self.create_issue(),
            Act::CreateMore => {
                let last = self.draft.clone();
                self.create_issue();
                // Behind the evidence form it does not exist yet.
                if self.ov.is_none() {
                    let next = Draft {
                        replaces: None,
                        title: TextEdit::default(),
                        desc: TextEdit::default(),
                        due: None,
                        proof: Default::default(),
                        more: templates::More::default(),
                        ..last
                    };
                    self.draft = next;
                    self.ov = Some(Overlay::NewIssue);
                }
            }
            Act::Capture => {
                if let Some(v) = self.take_laid(|v| v["kind"] == "issue") {
                    return self.reopen(v);
                }
                self.brought = false;
                self.draft = draft();
                self.draft.who = self.db.me.clone();
                (self.draft.line, self.draft.private) = (true, true);
                self.ov = Some(Overlay::NewIssue);
            }
            Act::Spread => self.draft.line = false,
            Act::DraftDay(day) => self.draft.due = Some(day),
            Act::DraftTake => {
                if let Some(f) = self.day_said() {
                    self.draft.took = self.draft.title.text[f.range].trim().into();
                }
            }
            Act::DraftLabels => {
                let label = |l: &Label| MenuItem {
                    glyph: Glyph::Icon(&icons::TAG),
                    text: l.name.clone(),
                    on: self.draft.labels.contains(&l.id),
                    act: Act::DraftLabel(l.id.clone()),
                };
                let items = self.db.labels.iter().map(label).collect();
                self.menu(
                    About::Nothing,
                    t!("linear-edit.labels"),
                    "new-Labels",
                    items,
                );
            }
            Act::DraftLabel(id) => {
                let had = self.draft.labels.len();
                self.draft.labels.retain(|l| *l != id);
                if self.draft.labels.len() == had {
                    self.draft.labels.push(id);
                }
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
            Act::CopyDraft => self.say(t!("state.draft_copied"), ToastAct::None),
            Act::CopyLink(_) => self.say(t!("state.link_copied"), ToastAct::None),
            Act::CopyAddress(_) => self.say(t!("state.address_copied"), ToastAct::None),
            Act::CopyLine(_) => self.say(t!("state.copied_paste_it_into_that"), ToastAct::None),
            Act::Shortcuts => self.ov = Some(Overlay::Keys),
            Act::Feedback(act) => self.feedback_act(act),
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
                let mut s = Self::mock();
                s.on_this_device(self);
                s.demo = self.demo;
                *self = s;
            }
            Act::Connect => {
                // Nobody is signed in there, so an address stays in this window and on no disk.
                self.server = TextEdit::new(std::mem::take(&mut self.server.text));
                self.ov = Some(Overlay::Connect);
            }
            Act::SignIn => self.sign_in(),
            Act::StopAgents(profile) => {
                if let Some(live) = &mut self.live {
                    live.stop_agents(profile);
                }
            }
            Act::SignInCancel => {
                // Behind the sign-in is still the workspace that was open.
                let behind = self.live.is_some();
                match &mut self.welcome {
                    Some(w) if !behind => (w.step, w.running) = (Step::Ready, None),
                    _ => self.welcome = None,
                }
            }
            Act::Sample => {
                let mut s = Self::demo();
                s.on_this_device(self);
                *self = s;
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
            Act::OpenUrl(_)
            | Act::Help(_)
            | Act::PickFiles
            | Act::SaveFile(_)
            | Act::PickImport => {}
            Act::Outside(on) => {
                if self.outside_page(&on).is_none() {
                    self.say(t!("rooms.needs_a_connection"), ToastAct::None);
                }
            }
            Act::Import => self.bring_in(),
            Act::Pad(a) => self.pad(a),
            Act::AllHeard(all) => {
                if let Some(h) = &mut self.heard {
                    h.all = all;
                }
            }
            Act::OlderHeard => {
                if let Some(h) = &mut self.heard {
                    // Pressed again before the answer came, it means the same page.
                    let loaded = h.lines.as_ref().map_or(0, |l| l.0.len());
                    (h.older, h.asked) = (loaded.div_ceil(100).max(1), false);
                }
                self.listen();
            }
            Act::Contact(a) => self.contact(a),
            Act::Adding(a) => self.add(a),
            Act::Voice(v) => self.voice(v),
            Act::Clip(clip) => self.clip(clip),
            Act::Time(a) => self.act_time(a),
        }
        self.tell_keys();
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
                return self.warn(GONE, ToastAct::None);
            };
            if i.draft {
                return self.warn(APPROVE, ToastAct::None);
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
                let title = t!("state.blocked_by", id = self.db.called(&id));
                self.menu(
                    About::Blocker(id.clone()),
                    &title,
                    &format!("row-{id}"),
                    items,
                );
            }
            return;
        };
        self.store_status(ids, stored, st.name(), st);
    }
    fn store_status(&mut self, ids: Vec<String>, stored: Stored, name: &str, st: St) {
        let done = self.set(
            &ids,
            t!("state.moved_to", name = name),
            |i| i.stored == stored && !i.unmet,
            |_, i| t!("state.changed_status", from = i.st.name(), to = name),
            |i| {
                i.stored = stored;
                i.unmet = false;
            },
        );
        // An open question or blocker still decides what is shown. Say so instead of looking broken.
        if let [id] = &ids[..]
            && let Some(i) = self.db.issue(id).filter(|i| !i.draft)
            && i.st != st
        {
            let why = if i.st == St::Needs {
                t!("state.a_question_is_still_open")
            } else {
                t!("state.another_issue_still_blocks_it")
            };
            self.warn(
                t!(
                    "state.is_set_to_but",
                    called = i.called(),
                    name = name,
                    why = why
                ),
                match done.is_empty() {
                    true => ToastAct::None,
                    false => ToastAct::Undo,
                },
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
                return self.warn(t!("state.somebody_else_decides_about_this"), ToastAct::None);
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
        self.settled(t!("state.approved_as", new = new), |db| {
            db.inbox.retain(|a| format!("draft-{}", a.id) != id);
            if let Some(i) = db.issue_mut(id) {
                i.id = new.clone();
                i.draft = false;
                log(i, &me, t!("state.approved_the_draft"));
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

    /// The day that stands in the title of the new issue, unless the person said it is none.
    pub fn day_said(&self) -> Option<zack_proto::when::Found> {
        let d = &self.draft;
        if d.due.is_some() {
            return None;
        }
        let mut found = zack_proto::when::find(&d.title.text, self.today())?;
        // A day alone is no title.
        if !found.rest.chars().any(char::is_alphanumeric) {
            return None;
        }
        found.taken |= d.title.text[found.range.clone()].trim() == d.took;
        Some(found)
    }
    /// The title without the day in it, and that day or the one picked by hand.
    pub fn draft_day(&self) -> (String, Option<chrono::NaiveDate>) {
        let whole = self.draft.title.text.trim().to_string();
        match self.day_said().filter(|f| f.taken) {
            Some(f) => (f.rest.trim().to_string(), Some(f.day)),
            None => (whole, self.draft.due.flatten()),
        }
    }
    fn create_issue(&mut self) {
        let d = self.draft.clone();
        let (title, due) = self.draft_day();
        if title.is_empty() {
            return;
        }
        let (project, who) = (self.project_id(&d.project), self.person_id(&d.who));
        if self.live.is_some() {
            let gone = |id: &str, v: &Value| !id.is_empty() && v.is_null();
            if gone(&d.project, &project) {
                return self.warn(NO_PROJECT, ToastAct::None);
            }
            if gone(&d.who, &who) {
                return self.warn(NO_PERSON, ToastAct::None);
            }
        }
        if !d.private
            && let Some(r) = self.draft_hides()
        {
            let name = self.db.record_name(r).unwrap_or_default();
            let why = t!("linear-edit.share_first", a = name);
            return self.warn(why, ToastAct::None);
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
            due: due.map(|d| self.due_on(d)),
            labels: self
                .db
                .labels
                .iter()
                .filter(|l| d.labels.contains(&l.id))
                .map(|l| l.name.clone())
                .collect(),
            side: self.side,
            private: d.private,
            about: d.about.clone(),
            remote: remote.clone(),
            ..Issue::new(&id, &title, stored)
        };
        self.create(&issue.new_name("Issue"), |db| {
            db.issues.insert(0, issue.into())
        });
        self.go_to(id.clone());
        let mut fields = json!({
            "title": title, "body": desc, "project": project,
            "priority": PRIORITY_WIRE[d.prio as usize], "assignee": who,
        });
        if let Some(due) = due {
            fields["due_on"] = json!(due.to_string());
        }
        if !d.labels.is_empty() {
            fields["labels"] = json!(d.labels);
        }
        if d.private {
            fields["scope"] = json!("private");
        }
        if !d.about.is_empty() {
            fields["about"] = json!(crate::model::about(&d.about));
        }
        // Unlike a patch, absent create fields must be omitted.
        fields.as_object_mut().unwrap().retain(|_, v| !v.is_null());
        let input =
            json!({"id": remote.map(|r| r.id), "mode": zack_proto::Mode::Commit, "fields": fields});
        self.send("issue.create", None, input);
        for title in &d.more.subs {
            self.sub_issue(&id, title);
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
            return self.warn(NO_PERSON, ToastAct::None);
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
            product: d.kind == "produkt",
            tier: d.kind.clone(),
            started: false,
            from: self.db.timeline.today,
            to: day,
            ms: vec![],
            undated: vec![],
            remote: self.live.is_some().then(|| Remote {
                id: new.clone(),
                rev: "0".into(),
            }),
        };
        self.ov = None;
        self.create(&name, |db| db.projects.push(project));
        let mut input = json!({"id": new, "expected": "0", "name": name,
            "goal": goal, "lead_id": lead, "health": "unknown", "tier": d.kind});
        if let Some(date) = target {
            input["target_date"] = json!(date.to_string());
        }
        self.send("project.save", None, input);
        // Behind the evidence form it does not exist yet.
        let made = self.db.project(&id).is_some();
        if made {
            let today = chrono::Local::now().date_naive();
            for (name, after) in d.more.stones {
                let day = after.map(|n| today + chrono::Duration::days(n));
                self.add_milestone(&id, name, day);
            }
        }
        if made && (self.ptab != PTab::Roadmap || self.proj.is_some()) {
            self.apply(Act::OpenProject(id));
        }
    }

    // ── Command palette ────────────────────────────────────────────────────

    /// The actions for what is open, selected or under the cursor, then those of the app.
    fn commands(&self, hit: &dyn Fn(&str) -> bool) -> [(&'static str, Vec<PalItem>); 2] {
        let on = actions::current(self);
        let rows = |on: &actions::On| {
            let rows = actions::rows(self, on).into_iter();
            // What is on screen needs no "Open".
            let opens = |a: &Act| {
                use Act::*;
                matches!(a, Open(_) | OpenProject(_) | OpenPage(_))
            };
            let rows = rows.filter(|r| !opens(&r.act) && hit(&format!("{} {}", r.name, r.also)));
            rows.map(|r| PalItem {
                glyph: r.glyph,
                text: r.name,
                number: String::new(),
                draft: false,
                keys: r.keys,
                act: r.act,
            })
            .collect()
        };
        let app = actions::On::App;
        let here = if on == app { vec![] } else { rows(&on) };
        [(on.title(), here), (app.title(), rows(&app))]
    }
    /// "due friday" for the issues Cmd K is about. `None` as long as that is no day.
    fn due_typed(&self, q: &str) -> Option<PalItem> {
        let actions::On::Issues(ids) = actions::current(self) else {
            return None;
        };
        let ready = |id: &String| self.db.issue(id).is_some_and(|i| !i.draft);
        let ids: Vec<_> = ids.into_iter().filter(ready).collect();
        let d = zack_proto::when::day(after_due(q)?, self.today()).filter(|_| !ids.is_empty())?;
        Some(PalItem {
            glyph: Glyph::Icon(&icons::CALENDAR),
            text: t!(
                "state.due_on",
                weekday = worded(&d.format("%A").to_string()),
                date = worded(&d.format("%b %-d %Y").to_string())
            ),
            number: String::new(),
            draft: false,
            keys: "",
            act: Act::Due(ids, Some(d)),
        })
    }
    /// Whether there is glass to turn: the system can draw it and the look on screen has some.
    pub fn can_glass(&self) -> bool {
        let own = match &self.t.file {
            Some(look) => look.sheet.glass > 0,
            None => self.t.theme == Theme::Glass,
        };
        self.shell.glass.can() && (own || self.t.glass > 0)
    }
    /// The text of the palette changed. The rows we know come at once, the server's follow.
    pub fn palette_typed(&mut self) {
        self.pick_first();
        if let Some(live) = &self.live {
            live.find(self.query.text.trim());
        }
    }
    /// Palette rows: `Err` is a group title.
    pub fn results(&self) -> Vec<PalRow> {
        let raw = self.query.text.trim();
        let q = raw.to_lowercase();
        // Of several words each is a whole one, the last may still be typed: "on" is not in
        // "notifications".
        let last = q.split_whitespace().count().saturating_sub(1);
        let hit = |t: &str| {
            let t = t.to_lowercase();
            let letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
            q.split_whitespace().enumerate().all(|(n, w)| {
                t.match_indices(w).any(|(at, _)| {
                    let (before, after) = (&t[..at], &t[at + w.len()..]);
                    last == 0
                        || !letter(before.chars().next_back())
                            && (n == last || !letter(after.chars().next()))
                })
            })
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
        let [(mut this, mut here), (app, mut cmds)] = self.commands(&hit);
        if q.is_empty() {
            // Two questions about one issue are one result.
            let mut seen = HashSet::new();
            let waiting = self.db.inbox.iter().filter_map(|a| self.db.issue(&a.issue));
            let waiting = waiting.filter(|i| seen.insert(&i.id));
            group(
                t!("model.needs_you"),
                waiting
                    .map(|i| row(i, Act::Answer(i.lasting().into())))
                    .collect(),
            );
            group(t!("state.drafts"), laid);
            group(this, here);
            cmds.truncate(8);
            group(app, cmds);
            return out;
        }
        cmds.truncate(7);
        if q == "due" && !here.is_empty() {
            this = t!("state.type_a_day_friday_jan");
        }
        here.splice(0..0, self.due_typed(&q));
        here.extend(self.values(&actions::current(self), &hit));
        group(this, here);
        // `z42` and `Z 42` mean the issue as well.
        let number = zack_proto::Ref::typed_issue(raw).map(|n| format!("Z-{n}"));
        let numbered = |i: &Issue| number.as_ref() == Some(&i.id);
        let mut issues: Vec<&Issue> = self
            .db
            .issues
            .iter()
            .map(|i| &**i)
            .filter(|i| numbered(i) || hit(&format!("{} {}", i.number(), i.title)))
            .collect();
        // The whole name comes before names that contain it, or six of those would hide it.
        let whole = |name: &str| name.trim().to_lowercase() == q;
        issues.sort_by_key(|i| (!numbered(i), !whole(&i.title)));
        let sure = issues.first().is_some_and(|i| numbered(i));
        let issues_named = issues.first().is_some_and(|i| whole(&i.title));
        issues.truncate(6);
        let listed: Vec<_> = issues.iter().map(|i| i.id.clone()).collect();
        let issues = issues
            .into_iter()
            .map(|i| row(i, Act::Open(i.lasting().into())))
            .collect();
        let wiki = !self.off(Part::Wiki);
        let mut pages: Vec<_> = self
            .db
            .pages
            .iter()
            .filter(|p| wiki && !p.house() && hit(&p.name))
            .collect();
        pages.sort_by_key(|p| !whole(&p.name));
        let titled = pages.first().is_some_and(|p| whole(&p.name));
        let mut pages: Vec<_> = pages
            .into_iter()
            .map(|p| {
                let act = Act::OpenPage(p.id.clone());
                plain(Glyph::Icon(&icons::PAGE), &p.name, act)
            })
            .collect();
        let [mut contacts, firms, deals] = self.crm_results(&q, &hit);
        let named = |items: &[PalItem]| {
            items
                .first()
                .is_some_and(|c| c.text.to_lowercase().starts_with(&q))
        };
        if named(&cmds) {
            group(app, cmds);
            group(t!("state.issues"), issues);
        } else {
            // Who types a name means the person, not the issues that mention them.
            if named(&contacts) && !sure {
                group(t!("state.contacts"), std::mem::take(&mut contacts));
            }
            // The whole title of a page means the page, not the issues that have it in theirs.
            if titled && !sure && !issues_named {
                group(t!("state.pages"), std::mem::take(&mut pages));
            }
            group(t!("state.issues"), issues);
            group(app, cmds);
        }
        group(t!("state.contacts"), contacts);
        group(t!("crm_app.companies"), firms);
        group(t!("crm_app.deals"), deals);
        group(t!("state.drafts"), laid);
        let mut projects: Vec<_> = self.db.projects.iter().filter(|p| hit(&p.name)).collect();
        projects.sort_by_key(|p| !whole(&p.name));
        group(
            t!("actions.projects"),
            projects
                .into_iter()
                .map(|p| plain(Glyph::Bead(p.bead), &p.name, Act::OpenProject(p.id.clone())))
                .collect(),
        );
        group(t!("state.pages"), pages);
        for (title, items) in self.places_named(&hit) {
            group(title, items);
        }
        let agents = self.db.agents.iter().filter(|a| hit(&a.id));
        group(
            t!("state.agents"),
            agents
                .map(|a| plain(Glyph::Badge(a.id.clone()), &a.id, Act::Go(Screen::Agents)))
                .collect(),
        );
        // "Other date…" starts with this word, and a mistyped day is no title.
        let day =
            after_due(raw).is_some() && matches!(actions::current(self), actions::On::Issues(_));
        if !day {
            let (name, new) = (t!("state.new_issue", raw = raw), Act::New(raw.into()));
            group(
                t!("state.create"),
                vec![plain(Glyph::Icon(&icons::PLUS), &name, new)],
            );
        }
        // By text and meaning, without what is listed above. The rows are our own, so nothing shows
        // here that this window does not have. Last, because they come late: no row above may move
        // under the selection. What only means something similar stands apart, it may not answer.
        let (asked, hits) = &self.found;
        for (title, related) in [
            (t!("state.found_in_text"), false),
            (t!("state.related"), true),
        ] {
            let hits = hits.iter().filter(|h| asked == raw && h.related == related);
            let rows = hits.filter_map(|h| {
                let same = |r: &Option<Remote>| r.as_ref().is_some_and(|r| r.id == h.id);
                match h.kind.as_str() {
                    "issue" => {
                        let i = self.db.issues.iter().find(|i| same(&i.remote))?;
                        (!listed.contains(&i.id)).then(|| row(i, Act::Open(i.lasting().into())))
                    }
                    "page" if wiki => {
                        let p = self
                            .db
                            .pages
                            .iter()
                            .find(|p| same(&p.remote) && !p.house())?;
                        let icon = Glyph::Icon(&icons::PAGE);
                        (!hit(&p.name)).then(|| plain(icon, &p.name, Act::OpenPage(p.id.clone())))
                    }
                    _ => None,
                }
            });
            group(title, rows.take(6).collect());
        }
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

/// The language this device was set to, from the file that [`State::with_prefs`] reads.
pub(crate) fn language(prefs: &std::path::Path) -> zack_i18n::Choice {
    let text = std::fs::read_to_string(prefs).unwrap_or_default();
    let mut words = text.split_whitespace();
    let own = words.find_map(|w| w.strip_prefix("language:"));
    zack_i18n::Choice::parse(own.unwrap_or_default())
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
        name => t!("state.is_blocked", name = name),
    }
}
/// Everything one answer changes, in one pass: issue, agents, leases, wiki facts, history.
/// Returns the toast.
/// Whether own words on this card say no to what it offers: work goes back, or no option was right.
fn refuses(a: &Ask) -> bool {
    let offered = matches!(a.kind, AskKind::Single | AskKind::Multi) && !a.opts.is_empty();
    a.kind == AskKind::Review || offered
}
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
    let vault = db.vault.clone();
    // Keys of two collections can have one name, so a card names both.
    let place = |key: &str| {
        let named = key.split_once('/').map(|k| k.0);
        let holds = |c: &&Collection| match named {
            Some(slug) => c.name.eq_ignore_ascii_case(slug),
            None => c.keys.iter().any(|k| k.0 == key),
        };
        let found = vault.iter().find(holds);
        found.map(|c| c.name.clone()).unwrap_or_default()
    };
    let lease = |n: usize, key: &str, who: &str, machine: String| Lease {
        id: format!("{tag}-{n}"),
        key: key.into(),
        who: who.into(),
        machine,
        min: i64::from(min),
        from: place(key),
        given: Some(i64::from(min)),
        ..Lease::default()
    };
    let machine = |db: &Db, who: &str| db.agent(who).map(|x| x.machine.clone()).unwrap_or_default();
    let mut stored = Some(Stored::InProgress);
    let mut unmet = false;
    let mut who = None;
    type Change = Box<dyn Fn(&mut Stand)>;
    let mut stand: Option<Change> = None;
    let mut grant = false;
    let (msg, result, note);
    if a.kind == AskKind::Review {
        if let Some(t) = text {
            stored = Some(Stored::Todo);
            msg = t!("state.sent_back", issue = a.issue);
            result = t!("state.you_sent_it_back", t = t);
            note = t!("state.sent_it_back", t = t);
        } else {
            stored = Some(Stored::Done);
            msg = t!("state.accepted_is_done", issue = a.issue);
            result = t!("state.you_accepted_it").into();
            note = t!("state.accepted_the_work").into();
        }
    } else if let Some(t) = text {
        msg = if a.kind.about_zack() {
            t!("feedback.answered", name = from)
        } else if a.from == me {
            t!("state.answered_2").into()
        } else {
            t!("state.answer_sent_continues_on", from = from, issue = issue)
        };
        result = t!("state.you_answered", t = t);
        note = t!("state.answered", t = t);
        agent(db, &a.from, AgentState::Working, None);
    } else {
        match (a.kind, choice) {
            (AskKind::Handoff, c) if c >= 2 || (c == 1 && a.key.is_empty()) => {
                msg = t!("state.keeps", from = from, issue = issue);
                result = t!("state.you_kept_it_with", from = from);
                note = t!("state.kept_the_work_with", from = from);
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
                    msg = t!("state.started_key_for", issue = issue, to = a.to, hrs = hrs);
                    result = t!("state.you_released_it_with_for", key = a.key, hrs = hrs);
                    note = t!(
                        "state.released_the_handoff_to_with",
                        to = a.to,
                        key = a.key,
                        hrs = hrs
                    );
                } else {
                    msg = t!("state.started_no_key", issue = issue, to = a.to);
                    result = t!("state.you_released_it_without_a").into();
                    note = t!("state.released_the_handoff_without_a").into();
                }
                let needs = if key { String::new() } else { a.key.clone() };
                stand = Some(Box::new(move |s| s.needs = needs.clone()));
            }
            (AskKind::Single, c) => {
                let o = label(c);
                msg = t!("state.continues", o = o, from = from);
                result = t!("state.you_chose_2", o = o);
                note = t!("state.decided", o = o);
                agent(db, &a.from, AgentState::Working, None);
                if a.issue == "Z-38" && a.remote.is_none() {
                    let o2 = o.clone();
                    stand = Some(Box::new(move |s| {
                        *s = Stand {
                            by: "codex-mini".into(),
                            at: "now".into(),
                            done: t!("state.rule_decided", o2 = o2),
                            next: t!("state.build_it_then_unblock_z").into(),
                            ..Stand::default()
                        }
                    }));
                    if let Some(p) = db.page_mut("import") {
                        for f in p
                            .facts
                            .iter_mut()
                            .filter(|f| f.text == t!("demo.skip_rows_that_already_exist"))
                        {
                            f.superseded = Some("Dec 27".into());
                        }
                        p.facts.insert(
                            0,
                            Fact {
                                date: "Dec 27".into(),
                                text: o,
                                source: t!("state.your_decision_z_38").into(),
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
                    msg = t!("state.declined", blocked = blocks(db, &a.issue));
                    result = t!("state.you_declined_the_keys").into();
                    note = t!("state.declined_the_deploy_keys").into();
                    stored = None;
                    unmet = true;
                    agent(db, &a.from, AgentState::Idle, None);
                } else {
                    grant = true;
                    let m = machine(db, &a.from);
                    for (n, k) in on.iter().enumerate().rev() {
                        db.leases.insert(0, lease(n, k, &a.from, m.clone()));
                    }
                    let n = format!(
                        "{} {}",
                        on.len(),
                        if on.len() > 1 {
                            t!("state.keys")
                        } else {
                            t!("state.key")
                        }
                    );
                    msg = t!(
                        "state.started_for",
                        issue = issue,
                        from = from,
                        n = n,
                        hrs = hrs
                    );
                    result = t!("state.you_approved_for", n = n, hrs = hrs);
                    note = t!("state.approved_for", join = on.join(", "), hrs = hrs);
                    agent(db, &a.from, AgentState::Working, None);
                    stand = Some(Box::new(|s| s.needs.clear()));
                }
            }
            // Answered in `State::resolve`, or not at all.
            (
                AskKind::Proposal
                | AskKind::Notice
                | AskKind::Mention
                | AskKind::Backlog
                | AskKind::Report(_)
                | AskKind::Reported,
                _,
            ) => {
                return String::new();
            }
            (AskKind::Multi | AskKind::Review, _) => {
                let on: Vec<&str> = a
                    .opts
                    .iter()
                    .filter(|o| o.on)
                    .map(|o| o.label.as_str())
                    .collect();
                msg = t!("state.confirmed_2", join = on.join(" and "));
                result = t!("state.you_chose", join = on.join(", "));
                note = t!("state.confirmed", join = on.join(", "));
                if a.issue == "Z-61"
                    && a.remote.is_none()
                    && let Some(p) = db.page_mut("regions")
                {
                    let text = t!("state.launch_in", join = on.join(" and "));
                    p.facts.insert(
                        0,
                        Fact {
                            date: "Dec 27".into(),
                            text,
                            source: t!("state.your_decision_z_61").into(),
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
            // The clock of this window is all that is known about it until the replica has it.
            let since = card.made.map(|at| at.elapsed()).unwrap_or_default();
            let at = chrono::Utc::now() - since;
            new.quiet.push(Quiet {
                at: sync::ago(&at.to_rfc3339()),
                ..card.clone()
            });
        }
    }
    new.quiet.retain(|q| !dismissed.contains(&q.id));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "Try again" signs in while the workspace is open. If that one closes meanwhile, the page in the
    /// browser still has a window to come back to.
    #[test]
    fn a_workspace_that_closes_ends_no_sign_in() {
        for running in [true, false] {
            let options = signin::Options {
                origin: "http://127.0.0.1:9".into(),
                root: std::env::temp_dir().join("zack-no-such-folder"),
                cli: None,
                browser: false,
                second: std::time::Duration::from_secs(1),
            };
            let mut s = State::new(Db::empty(), Theme::Dark, Accent::Steel);
            s.welcome = Some(Welcome {
                step: Step::Asking,
                problem: None,
                returning: true,
                origin: None,
                ask: false,
                linked: None,
                lost: false,
                running: running.then(|| signin::start(options, || {}).unwrap()),
            });
            s.lock("Workspace closed".into());
            assert_eq!(s.welcome.is_some(), running);
            assert!(s.locked.is_some());
        }
    }
}
