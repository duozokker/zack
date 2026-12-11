#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod api;
mod auth;
mod config;
mod i18n;
mod desktop;
mod live;
mod mock;
mod icons;
mod state;
mod text_limits;
mod theme;
mod views;
mod preferences;
mod transcripts;
mod voice;
mod composer;
mod task_detail;
mod plan;
mod dictate;
mod activity;
mod list_tools;
mod task_selection;
mod shell;
mod keys;
mod memo_audio;
mod wiki;
mod ideas;
mod time;
mod update;
mod requests;
mod inbox_ui;
mod card;
mod carry_over;

use crate::i18n::messages;
use api::{
    Api, ApiError, Comment, Edit, Field, Hits, InboxAction,
    InboxItem, Loaded, Outcome, Page, Snapshot, Status, Task, Undo,
};
use config::Config;
use live::{Request, Response, Worker};
use rune::{App, AppSpec, Key, KeyEvent, Live, TextEdit, Tx, WakeKey, Waker};
use state::{Model, Screen, inbox_status};
use std::sync::OnceLock;

static PLAIN: OnceLock<bool> = OnceLock::new();
/// The app's identifier: the macOS bundle, the keyring service, the single-instance claim, the
/// notification identity and the Linux desktop entry. Keep it equal to `scripts/package.py`.
const APP_ID: &str = "io.github.duozokker.zack";
const CARD_WAKE: WakeKey = WakeKey::new(1);
const FINISH_WAKE: WakeKey = WakeKey::new(2);
const TRAY_QUIT_WAKE: WakeKey = WakeKey::new(24);
/// How long a task clicked done stays in its row: the ring turns chrome and the title strikes.
const FINISH: f64 = 0.62;

pub struct Panel {
    task: Task,
    comments: Option<Vec<Comment>>,
    input: TextEdit,
    /// The evidence field shown while closing the task.
    closing: Option<TextEdit>,
    /// The blocker field shown while marking the task blocked.
    blocking: Option<TextEdit>,
    extra: task_detail::Extra,
    editors: Vec<PanelEditor>,
    confirm_discard: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PanelEditor {
    Inline,
    Stand,
    Answers,
    Due,
    Menu,
    Link,
    Closing,
    Blocking,
    RunAnswer,
}

impl Panel {
    fn activate_editor(&mut self, editor: PanelEditor) {
        self.editors.retain(|open| *open != editor);
        self.editors.push(editor);
    }

    fn top_editor(&self) -> Option<PanelEditor> {
        self.editors.iter().rev().copied().find(|editor| self.editor_is_open(*editor))
    }

    fn editor_is_open(&self, editor: PanelEditor) -> bool {
        match editor {
            PanelEditor::Inline => self.extra.inline.is_some(),
            PanelEditor::Stand => self.extra.stand.is_some(),
            PanelEditor::Answers => self.extra.answers.is_some(),
            PanelEditor::Due => self.extra.due.is_some(),
            PanelEditor::Menu => self.extra.menu,
            PanelEditor::Link => self.extra.link.is_some(),
            PanelEditor::Closing => self.closing.is_some(),
            PanelEditor::Blocking => self.blocking.is_some(),
            PanelEditor::RunAnswer => self.extra.run_answer.is_some(),
        }
    }

    fn editor_has_draft(&self, editor: PanelEditor) -> bool {
        match editor {
            PanelEditor::Inline => self.extra.inline.as_ref().is_some_and(|inline| inline.dirty()),
            PanelEditor::Stand => self.extra.stand.as_ref().is_some_and(|editor| {
                let original = self.task.stand.as_ref()
                    .map(|stand| [&*stand.goal, &*stand.done, &*stand.next, &*stand.where_, &*stand.open])
                    .unwrap_or_default();
                editor.value.iter().zip(original).any(|(field, original)| field.text != original)
            }),
            PanelEditor::Answers => self.extra.answers.as_ref().is_some_and(|editor| {
                let mut original = self.task.options.iter().flatten().map(String::as_str);
                editor.value.iter().any(|field| field.text != original.next().unwrap_or_default())
                    || original.next().is_some()
            }),
            PanelEditor::Due => self.extra.due.as_ref().is_some_and(|editor| {
                let original = if self.extra.due_plan { &self.task.planned_on } else { &self.task.due_on };
                editor.value.text != original.as_deref().unwrap_or_default()
            }),
            PanelEditor::Menu => false,
            PanelEditor::Link => self.extra.link.as_ref().is_some_and(|editor| !editor.input.text.is_empty() || editor.blocks),
            PanelEditor::Closing => self.closing.as_ref().is_some_and(|field| !field.text.is_empty()),
            PanelEditor::Blocking => self.blocking.as_ref().is_some_and(|field| !field.text.is_empty()),
            PanelEditor::RunAnswer => self.extra.run_answer.as_ref().is_some_and(|(_, field)| !field.text.is_empty()),
        }
    }

    fn has_draft(&self) -> bool {
        !self.input.text.is_empty() || self.editors.iter().any(|editor| self.editor_has_draft(*editor))
    }

    fn close_editor(&mut self, editor: PanelEditor) {
        match editor {
            PanelEditor::Inline => self.extra.inline = None,
            PanelEditor::Stand => self.extra.stand = None,
            PanelEditor::Answers => self.extra.answers = None,
            PanelEditor::Due => self.extra.due = None,
            PanelEditor::Menu => self.extra.menu = false,
            PanelEditor::Link => self.extra.link = None,
            PanelEditor::Closing => self.closing = None,
            PanelEditor::Blocking => self.blocking = None,
            PanelEditor::RunAnswer => self.extra.run_answer = None,
        }
        self.editors.retain(|open| *open != editor);
    }
}

/// What a picker sheet chooses, and for which task or card.
#[derive(Clone)]
pub enum Pick {
    Selection(Box<Pick>, Vec<u32>),
    Pass(InboxItem),
    Assign(Task),
    Project(Task),
    Priority(Task),
    Weight(Task),
    Due(Task),
    Plan(Task),
    FilterPerson,
    FilterProject,
    FilterWeight,
    FilterPriority,
    FilterTag,
    TranscriptProject,
    ComposerField(composer::Field),
    PanelSide(Task),
    PanelAuthor,
    FilterStatus,
    FilterTier,
}

pub struct Picker {
    pick: Pick,
    selected: usize,
}

pub struct Palette {
    query: TextEdit,
    searched: String,
    selected: usize,
    hits: Option<(String, Hits)>,
}

/// A closed editor contributes no value to passive dismissal.
fn draft_changed<T: PartialEq>(current: Option<T>, baseline: T) -> bool {
    current.is_some_and(|value| value != baseline)
}

#[cfg(test)]
#[test]
fn draft_checks_the_open_value_against_the_saved_value() {
    enum Step {
        Type(&'static str),
        Undo,
        Save,
        Close,
    }
    use Step::*;

    let cases: [(&str, &[Step], bool); 6] = [
        ("unchanged", &[], false),
        ("typed", &[Type("edited")], true),
        ("typed and undone", &[Type("edited"), Undo], false),
        ("saved", &[Type("edited"), Save], false),
        ("typed after Save", &[Type("edited"), Save, Type("later")], true),
        ("editor closed", &[Type("edited"), Close], false),
    ];
    for (case, steps, dirty) in cases {
        let mut baseline = "loaded".to_owned();
        let mut editor = TextEdit::new(&baseline);
        let mut open = true;
        for step in steps {
            match step {
                Type(text) => {
                    editor.set_selection(0, editor.text.len());
                    editor.insert(text);
                }
                Undo => editor.undo(),
                Save => baseline.clone_from(&editor.text),
                Close => open = false,
            }
        }
        assert_eq!(draft_changed(open.then_some(editor.text.as_str()), baseline.as_str()), dirty, "{case}");
    }
}

/// Identifies a draft across asynchronous work, even if a replacement has the same text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DraftId(u64);

impl Default for DraftId {
    fn default() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

enum Submitted {
    TaskDrop(String, Option<u32>),
    ProjectTaskSide(u32, &'static str, bool),
    None,
    BoardDrop(u32),
    Composer { revision: Box<composer::Revision>, keep: bool },
    Comment { id: String, text: String },
    Close { id: String },
    Block { id: String, text: String },
    Inbox,
    Undo,
    Agents(views::agents::Action),
    Keys(views::keys::Action),
    Meetings(views::meetings::Action),
    /// `request.stop` on the Agents screen, by request.
    StopRequest(String),
    Profile(DraftId),
    Language(DraftId),
    HistoryRevert(String, DraftId),
    Project(views::projects::Action),
    Graph(String, Option<DraftId>),
    Transcript(Box<transcripts::Revision>),
    SourceRetry { watch: bool },
    PanelEdit(u32, task_detail::Revision),
    PanelRun,
    PanelRevert(String),
    Restored,
    Idea(ideas::IdeaAction),
    Asse(views::asse::Action),
    Time(time::TimeSubmitted),
    /// An answer to a request; the text says where it went.
    Request(String),
}

struct Pending {
    before: Option<Snapshot>,
    submitted: Submitted,
    finish_sound: Option<preferences::Sound>,
    caption: Option<String>,
}

struct Flight {
    item: InboxItem,
    offset: Live<[f32; 2]>,
    launch: Option<(f64, [f32; 2], [f32; 2])>,
    until: f64,
}

#[derive(Clone, Copy)]
struct ExitWait {
    save_deadline: Option<f64>,
    after: f64,
}

struct State {
    model: Model,
    art: Option<theme::Art>,
    art_loaded: usize,
    mock: Option<mock::Mock>,
    config: Option<Config>,
    tray: Option<desktop::Tray>,
    tray_hidden: bool,
    tray_quit: Option<ExitWait>,
    waker: Option<Waker>,
    worker: Option<Worker>,
    url: TextEdit,
    url_fixed: bool,
    sign_in: auth::SignIn,
    composer: bool,
    title: TextEdit,
    panel: Option<Panel>,
    palette: Option<Palette>,
    picker: Option<Picker>,
    history: views::history::History,
    pending: Option<Pending>,
    undo: Option<Undo>,
    error: Option<String>,
    sync_error: Option<api::ApiError>,
    /// Tasks clicked done, with the time their row collapses.
    finishing: Vec<(Task, f64)>,
    focused: bool,
    drag: Live<[f32; 2]>,
    drag_sample: (f64, [f32; 2]),
    /// The card and clarification step a drag on the pile began on.
    pub(crate) drag_face: Option<(String, usize)>,
    velocity: [f32; 2],
    flight: Option<Flight>,
    /// A `zack://` link that arrived before the session was loaded; applied once connected.
    link: Option<desktop::Target>,
    inbox_ui: inbox_ui::InboxUi,
    agents: views::agents::Agents,
    keys: views::keys::Keys,
    meetings: views::meetings::Meetings,
    handoffs: views::handoffs::Handoffs,
    dictate: dictate::Dictate,
    preferences: preferences::Preferences,
    sound_engine: preferences::SoundEngine,
    notifications_enabled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    notification_permission: Option<rune_notify::Permission>,
    notification_job: Option<std::sync::mpsc::Receiver<views::settings::NotificationReply>>,
    settings: Option<views::settings::Settings>,
    projects: views::projects::Projects,
    timeline: views::timeline::Timeline,
    graph: views::graph::Graph,
    capture: transcripts::Capture,
    file_hover: Option<views::file_drop::Place>,
    voice: voice::Voice,
    compose: composer::Form,
    next_runs: f64,
    run_target: Option<Option<u32>>,
    active_runs: Option<api::Result<Vec<task_detail::Run>>>,
    activity: activity::Activity,
    lists: list_tools::Lists,
    task_drag: views::task_drag::TaskDrag,
    shell: shell::Shell,
    wiki: wiki::Wiki,
    ideas: ideas::Ideas,
    asse: views::asse::Asse,
    time: time::TimeState,
    update: update::Updater,
    resume: Option<update::Resume>,
    context: Option<views::context::Context>,
    menu_scope: std::cell::RefCell<Option<String>>,
}

impl State {
    fn workspace_language(&self) -> i18n::Lang {
        self.model.data.as_ref().map_or(i18n::Lang::En, |data| data.me.workspace_lang())
    }

    fn new() -> Self {
        let demo = std::env::args().any(|arg| arg == "--mock") || enabled("ZACK_MOCK");
        let mut mock = demo.then(mock::Mock::new);
        let mut model = Model::default();
        if let Some(snapshot) = mock.as_mut().and_then(|mock| mock.snapshot().ok()) {
            // Through `replace`, so the pile's order is remembered from the first frame.
            model.replace(snapshot);
        }
        let mut url = TextEdit::default();
        url.text = config::default_url();
        let url_fixed = config::server_url(&url.text).is_ok();
        let mut preferences = if demo { preferences::Preferences::default() } else { preferences::Preferences::load() };
        // `main` settled the look before the window opened (`ZACK_LOOK` wins).
        preferences.look = theme::appearance();
        let wiki = match &mut mock {
            Some(mock) => wiki::Wiki::mock(mock, model.data.as_ref()),
            None => wiki::Wiki::default(),
        };
        let mut state = Self {
            model,
            mock,
            art: None,
            art_loaded: 0,
            config: None,
            error: None,
            url_fixed,
            url,
            tray: None,
            tray_hidden: false,
            tray_quit: None,
            waker: None,
            worker: None,
            sign_in: auth::SignIn::default(),
            composer: false,
            title: TextEdit::default(),
            panel: None,
            palette: None,
            picker: None,
            history: views::history::History::default(),
            pending: None,
            undo: None,
            sync_error: None,
            finishing: Vec::new(),
            focused: true,
            drag: Live::new([0.0, 0.0]),
            drag_sample: (0.0, [0.0, 0.0]),
            drag_face: None,
            velocity: [0.0, 0.0],
            flight: None,
            link: None,
            inbox_ui: inbox_ui::InboxUi::default(),
            agents: views::agents::Agents::default(),
            keys: views::keys::Keys::default(),
            meetings: views::meetings::Meetings::default(),
            handoffs: views::handoffs::Handoffs::default(),
            dictate: dictate::Dictate::default(),
            notifications_enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(preferences.notifications)),
            notification_permission: None,
            notification_job: None,
            preferences,
            sound_engine: preferences::SoundEngine::default(),
            settings: None,
            projects: views::projects::Projects::default(),
            timeline: views::timeline::Timeline::default(),
            graph: views::graph::Graph::default(),
            capture: transcripts::Capture::default(),
            file_hover: None,
            voice: voice::Voice::default(),
            compose: composer::Form::default(),
            next_runs: 0.0,
            run_target: None,
            active_runs: None,
            activity: activity::Activity::default(),
            lists: list_tools::Lists::default(),
            task_drag: views::task_drag::TaskDrag::default(),
            shell: shell::Shell::default(),
            wiki,
            ideas: ideas::Ideas::default(),
            asse: views::asse::Asse::default(),
            update: update::Updater::new(),
            resume: update::Resume::load(),
            context: None,
            menu_scope: Default::default(),
            time: time::TimeState::default(),
        };
        state.sound_engine.sync_gate(state.preferences.sounds, state.focused);
        if state.mock.is_some() {
            state.time_connect();
            state.time_snapshot();
        }
        state
    }

    fn setup(state: &mut Self, waker: Waker) {
        state.art = Some(theme::Art::load(waker.clone()));
        state.tray = (!tooling()).then(|| desktop::Tray::new(&waker)).flatten();
        state.waker = Some(waker);
        state.load_login();
        state.refresh_dictation();
        if state.model.data.is_some() && let Some(resume) = state.resume.take() {
            resume.apply(state, &mut Tx::default());
        }
    }

    fn connect(&mut self) {
        if let (Some(config), Some(waker)) = (&self.config, &self.waker) {
            self.worker = Some(Worker::start(config.clone(), waker.clone(), self.notifications_enabled.clone()));
        }
        self.wiki_connect();
        self.time_connect();
        // A page opened before the connection existed loads now.
        match self.model.screen {
            Screen::Verlauf => self.load_history(),
            Screen::Agents => self.load_agents(),
            Screen::Team => self.load_team(),
            Screen::Keys => self.load_keys(),
            Screen::Meetings => self.load_meetings(),
            Screen::Alle if self.model.graph => self.load_graph(),
            Screen::Wiki => self.wiki_resume(),
            Screen::Ideen => self.load_ideas_overview(),
            Screen::Asse => self.load_asse_active(),
            _ => {}
        }
    }

    fn onboarding(&self) -> bool {
        self.config.is_none() && self.mock.is_none()
    }

    /// The server the web app runs on, for "Im Browser öffnen".
    fn origin(&self) -> Option<String> {
        self.config
            .as_ref()
            .map(|c| c.url.clone())
            .or_else(|| config::server_url(&config::default_url()).ok())
    }

    fn poll(state: &mut Self, clock: f64, tx: &mut Tx) -> bool {
        state.shell.clock = clock;
        state.poll_tray(tx);
        let mut changed = state.poll_auth(tx);
        changed |= state.poll_agents(clock, tx);
        changed |= state.poll_keys(clock, tx);
        changed |= state.poll_dictation(tx);
        changed |= state.poll_notification_settings(tx);
        if let Some(loaded) = state.art.as_ref().map(theme::Art::loaded) {
            changed |= loaded != state.art_loaded;
            state.art_loaded = loaded;
        }
        if state
            .flight
            .as_ref()
            .is_some_and(|flight| clock >= flight.until)
        {
            state.flight = None;
            changed = true;
        }
        if let Some(flight) = &mut state.flight {
            if let Some((_, target, velocity)) = flight.launch.take_if(|(at, _, _)| clock >= *at) {
                flight.offset.set_with_velocity(target, velocity);
                tx.wake_at_key(CARD_WAKE, flight.until);
                changed = true;
            }
        }
        if let Some(index) = state.finishing.iter().position(|(_, at)| clock >= *at) {
            if state.pending.is_none() {
                let (task, _) = state.finishing.remove(index);
                // The same path as X and the panel: a task in review finishes by approval.
                state.task_status(task, Status::Done, tx);
                changed = true;
            }
            if let Some(next) = state.finishing.iter().map(|(_, at)| *at).reduce(f64::min) {
                tx.wake_at_key(FINISH_WAKE, next.max(clock + 0.05));
            }
        }
        while let Some(response) = state
            .worker
            .as_ref()
            .and_then(|w| w.responses.try_recv().ok())
        {
            match response {
                Response::Snapshot(Err(error))
                    if state.model.data.is_none() && error.code == "unauthorized" =>
                {
                    state.end_expired_session();
                }
                Response::Snapshot(data) if state.pending.is_none() => {
                    let updated = data.is_ok();
                    state.snapshot(data);
                    if updated && let Some(resume) = state.resume.take() {
                        resume.apply(state, tx);
                    }
                    if updated && state.model.screen == Screen::Verlauf {
                        state.refresh_history();
                    }
                    if let Some(panel) = state.panel.as_ref().filter(|_| updated) {
                        if let Some(worker) = &state.worker {
                            worker.send(Request::Detail(panel.task.clone()));
                        }
                    }
                }
                Response::Snapshot(_) => continue,
                Response::Detail(id, result) => state.receive_detail(&id, result),
                Response::Edited(outcome, snapshot) => state.finish(outcome, snapshot, tx),
                Response::Loaded(api::Page::DateWords(target, text), result) => state.date_words(target, text, result, tx),
                Response::Loaded(page, result) => state.loaded(page, result),
                Response::OpenNotification(target, activation) => {
                    state.cancel_tray_quit();
                    desktop::activate_notification(activation);
                    state.defer_link(target, tx);
                }
            }
            changed = true;
        }
        if !state.screen_visible(state.model.screen) {
            state.show(Screen::Today, tx);
            changed = true;
        }
        // After every handler: nothing typed on a card outlives the card being on screen, and
        // the card and question now on top are watched until a frame shows them.
        state.inbox_check();
        state.watch_presented(tx);
        desktop::refresh_menus(state);
        if state.model.data.is_some() {
            // Blockers only: what an agent noted for itself waits for nobody; a submitted
            // week is already counted in waiting(), records are not.
            desktop::badge(state.model.waiting());
        }
        state.search();
        changed |= state.poll_sources(clock, tx);
        changed |= state.poll_voice(clock, tx);
        changed |= state.poll_task_detail(clock, tx);
        changed |= state.poll_activity(clock, tx);
        changed |= state.poll_tray_quit(clock, tx);
        let wiki_changed = state.wiki_poll(clock, tx);
        if wiki_changed && let Some(quit) = &mut state.tray_quit {
            // Handle an already queued reopen before a completed upload can trigger quit.
            quit.after = clock + 0.05;
            tx.wake_at_key(TRAY_QUIT_WAKE, quit.after);
        }
        changed |= wiki_changed;
        changed |= state.poll_update(clock, tx);
        changed |= state.poll_link(tx);
        changed |= state.time_poll(clock, tx);
        changed |= state.poll_ideas(clock, tx);
        changed |= state.poll_asse(tx);
        changed |= state.apply_meeting_control(tx);
        changed
    }

    fn snapshot(&mut self, snapshot: api::Result<Snapshot>) {
        match snapshot {
            Ok(data) => {
                let previous_language = i18n::lang();
                i18n::apply_server(data.me.language.as_deref(), data.me.workspace_language.as_deref());
                if i18n::lang() != previous_language {
                    self.refresh_connect_prompt();
                    self.clear_activity_notice();
                    if let Some(palette) = &mut self.palette {
                        palette.hits = None;
                        palette.searched.clear();
                    }
                    self.time.parse = None;
                    self.time.parse_requested = Default::default();
                }
                let workspace_language = data.me.workspace_lang();
                if workspace_language != self.workspace_language() {
                    if let Some(draft) = &mut self.ideas.playbook_dialog {
                        draft.refresh_workspace_defaults(workspace_language);
                    }
                    if let Some(draft) = &mut self.ideas.start_exp {
                        draft.refresh_workspace_defaults(workspace_language);
                    }
                }
                self.model.replace(data);
                if self.model.screen != Screen::Project {
                    let order = self.selection_order();
                    self.lists.selection.reconcile(&order);
                }
                // The card a link opened is not in the snapshot: read it again by its id.
                let linked = self.model.data.as_ref().and_then(|d| Some(d.linked.as_ref()?.request.as_ref()?.id.clone()));
                if let Some(id) = linked {
                    self.load(api::Page::Request(id));
                }
                if self.graph_active() { self.load_graph(); }
                if self.model.screen == Screen::Project && self.projects.tab == views::projects::Tab::Tasks {
                    self.load_project_tasks();
                }
                self.sync_error = None;
                if self.model.screen == Screen::Agents { self.load_agent_tokens(false); }
                if self.model.screen == Screen::Project && self.projects.tab == views::projects::Tab::Timeline {
                    self.load_timeline();
                }
                self.refresh_list_data();
                self.wiki_refresh();
                if self.model.screen == Screen::Ideen {
                    self.refresh_ideas_after_write();
                }
                if self.model.screen == Screen::Asse { self.load_asse_active(); }
                self.load_heute_routines();
                if self.model.screen == Screen::Project { self.load_project_assets(); }
                self.time_snapshot();
                self.refresh_project_archive();
            }
            Err(error) => self.sync_error = Some(error),
        }
    }

    fn load(&mut self, page: Page) {
        // No time call unless a snapshot confirmed Zeit is on.
        if matches!(page, Page::Time(_)) && !self.time_on() {
            return;
        }
        let poll = self.capture.poll_slot(&page);
        if poll.as_ref().is_some_and(|due| due.is_none()) {
            return;
        }
        if let Some(mock) = &mut self.mock {
            let result = mock.load(&page);
            self.loaded(page, result);
        } else if let Some(worker) = &self.worker
            && worker.send(Request::Load(page))
            && let Some(due) = poll
        {
            *due = None;
        }
    }

    fn loaded(&mut self, page: Page, result: api::Result<Loaded>) {
        self.capture.received_poll(&page, self.shell.clock);
        // A time reply that arrives after Zeit was switched off is dropped.
        if matches!(page, Page::Time(_)) && !self.time_on() {
            return;
        }
        match (page, result) {
            (_, Ok(Loaded::HistoryIndex(tasks))) => self.history_index(tasks),
            (Page::History(query), Ok(Loaded::History(events))) => self.history_loaded(query, Ok(events)),
            (Page::Search(_, language), Ok(Loaded::Search(query, hits))) if language == i18n::lang() => {
                if let Some(palette) = self
                    .palette
                    .as_mut()
                    .filter(|p| p.query.text.trim() == query)
                {
                    palette.hits = Some((query, hits));
                    palette.selected = 0;
                }
            }
            (Page::History(query), Err(error)) => self.history_loaded(query, Err(error)),
            (Page::HistoryIndex, Err(_)) => {},
            (Page::Search(_, language), Err(error)) if language == i18n::lang() => self.error = Some(error.one_line()),
            (Page::Search(..), _) | (_, Ok(Loaded::Search(..))) => {},
            (Page::Agents(page), result) => self.agent_loaded(page, result),
            (Page::Keys(page), result) => self.keys_loaded(page, result),
            (Page::Meetings(page), result) => self.meetings_loaded(page, result),
            (Page::Requests(query), result) => self.handoffs_loaded(query, result),
            (Page::Request(id), result) => self.linked_loaded(id, result),
            // Read with the tx it needs where the worker answers (`date_words`).
            (Page::DateWords(..), _) => {},
            (Page::Timeline(slugs), result) => self.timeline_loaded(slugs, result),
            (Page::TimelineSource(id), result) => self.timeline_source_loaded(id, result),
            (Page::Graph(project), result) => self.graph_loaded(project, result),
            (Page::ArchivedProjects, result) => self.archived_projects_loaded(result),
            (Page::ProjectTasks(slug), result) => {
                if self.model.screen == Screen::Project && self.model.project.as_ref() == Some(&slug) {
                    if let Ok(Loaded::ProjectTasks(tasks)) = result {
                        let scoped: std::collections::HashSet<_> = tasks.iter().map(|t| t.num).collect();
                        self.model.include_project_tasks(tasks);
                        self.projects.loading_tasks = false;
                        let mut order = self.selection_order();
                        order.retain(|id| scoped.contains(id));
                        self.lists.selection.reconcile(&order);
                    }
                }
            }
            (_, Ok(Loaded::Agents(_) | Loaded::Keys(_) | Loaded::Meetings(_) | Loaded::Requests(..) | Loaded::DateWords(_) | Loaded::History(_) | Loaded::Timeline(_) | Loaded::TimelineSource(_) | Loaded::Graph(_) | Loaded::ProjectTasks(_) | Loaded::ArchivedProjects(_))) => {},
            (Page::Sources(false), Ok(Loaded::Sources(sources))) => self.capture.recent = Some(Ok(sources)),
            (Page::Sources(false), Err(error)) => self.capture.recent = Some(Err(error)),
            (Page::Sources(true), Ok(Loaded::Sources(sources))) => self.checked_processing(sources),
            (Page::Source(_, false), Ok(Loaded::Source(source))) => self.received_source(source),
            (Page::Source(id, true), result) => self.voice.loaded(id, result),
            (Page::Sources(_) | Page::Source(..), _) => {},
            (_, Ok(Loaded::Sources(_) | Loaded::Source(_))) => {},
            (Page::LinkSearch(num, query), result) => {
                if let Some(search) = self.panel.as_mut()
                    .filter(|panel| panel.task.num == num).and_then(|panel| panel.extra.link.as_mut())
                    .filter(|search| search.query == query) {
                    match result {
                        Ok(Loaded::LinkHits(hits)) => search.results = hits,
                        Err(error) => search.error = Some(error.one_line()),
                        _ => {}
                    }
                }
            }
            (Page::TaskHistory(num), result) => {
                if let Some((_, rows)) = self.inbox_ui.linked_history.as_mut().filter(|(n, _)| *n == num) {
                    match &result {
                        Ok(Loaded::TaskHistory(data)) => *rows = Ok(data.clone()),
                        Err(error) => *rows = Err(error.clone()),
                        _ => {}
                    }
                }
                if let Some(panel) = self.panel.as_mut().filter(|panel| panel.task.num == num && panel.extra.history.is_some()) {
                    panel.extra.history = match result {
                        Ok(Loaded::TaskHistory(data)) => Some(Ok(data)),
                        Err(error) => Some(Err(error)),
                        _ => None,
                    };
                }
            }
            (Page::Runs(task), result) => {
                let runs = match result {
                    Ok(Loaded::Runs(runs)) => Some(Ok(runs)),
                    Err(error) => Some(Err(error)),
                    _ => None,
                };
                if let Some(num) = task {
                    if let Some(panel) = self.panel.as_mut().filter(|panel| panel.task.num == num) {
                        panel.extra.runs = runs;
                    }
                } else {
                    self.active_runs = runs;
                }
            }
            (_, Ok(Loaded::LinkHits(_) | Loaded::TaskHistory(_) | Loaded::Runs(_))) => {},
            (Page::Trash, result) => {
                self.lists.trash = match result {
                    Ok(Loaded::TaskList(tasks)) => Some(Ok(tasks)),
                    Err(error) => Some(Err(error)),
                    _ => None,
                };
                if self.lists.trash_focused {
                    let order = self.selection_order();
                    self.lists.selection.reconcile(&order);
                }
            }
            (Page::DoneTasks, Ok(Loaded::TaskList(tasks))) => {
                self.model.all_done = tasks;
                self.model.clamp_selection();
            }
            (Page::DoneTasks, Err(error)) => self.error = Some(error.one_line()),
            (_, Ok(Loaded::TaskList(_))) => {},
            (Page::Ideas(page), result) => self.ideas_loaded(page, result),
            (_, Ok(Loaded::Ideas(_))) => {},
            (Page::Asse(page), result) => self.asse_loaded(page, result),
            (_, Ok(Loaded::Asse(_))) => {},
            (Page::Time(page), result) => self.time_loaded(page, result),
            (_, Ok(Loaded::Time(_))) => {},
        }
    }

    fn close_overlays(&mut self, tx: &mut Tx) {
        self.context = None;
        self.dismiss_agents();
        self.dismiss_idea_dialogs();
        self.leave_keys();
        if self.model.screen != Screen::Meetings {
            self.leave_meetings();
        }
        self.shell.cancel_navigation();
        self.close_history_revert(tx);
        self.close_project_forms();
        self.close_timeline_form(tx);
        self.close_graph_editor(tx);
        self.settings = None;
        self.panel = None;
        self.shell.help = false;
        self.capture.visible = false;
        self.lists.restore = None;
        self.composer = false;
        self.palette = None;
        self.picker = None;
        self.close_asse_overlays();
        self.time_close_overlays();
        tx.blur();
    }

    pub(crate) fn area_on(&self, area: &str) -> bool {
        self.model.data.as_ref().and_then(|data| data.areas.iter().find(|item| item.id == area))
            .is_none_or(|item| item.enabled)
    }

    fn screen_visible(&self, screen: Screen) -> bool {
        screen.area().is_none_or(|area| self.area_on(area))
    }

    fn show(&mut self, screen: Screen, tx: &mut Tx) {
        if !self.screen_visible(screen) { return; }
        self.lists.selection = Default::default();
        self.lists.trash_focused = false;
        self.wiki_leave(tx);
        // Heute opens on the day's tasks; its routines are one link away.
        self.asse.heute_routines = false;
        self.model.show(screen);
        self.inbox_check();
        self.close_overlays(tx);
        self.drag.snap([0.0, 0.0]);
        self.flight = None;
        self.refresh_list_data();
        match screen {
            Screen::Verlauf => self.load_history(),
            Screen::Agents => self.load_agents(),
            Screen::Team => self.load_team(),
            Screen::Keys => self.load_keys(),
            Screen::Meetings => self.load_meetings(),
            Screen::Alle if self.model.graph => self.load_graph(),
            Screen::Wiki => self.wiki_show(tx),
            Screen::Ideen => {
                self.ideas.open = None;
                self.load_ideas_overview();
            }
            Screen::Asse => self.load_asse_active(),
            Screen::Zeit => self.time_load_current_tab(),
            _ => {}
        }
    }

    fn show_project(&mut self, slug: &str, tx: &mut Tx) {
        self.lists.selection = Default::default();
        self.model.show_project(slug);
        self.inbox_check();
        self.close_overlays(tx);
        self.reset_project_view();
        self.load_project_tasks();
        self.load_project_ideas(slug);
        self.load_project_assets();
        let today = self.time_today();
        self.load(Page::Time(api::time::TimePage::ProjectReport(slug.into(), today)));
    }

    fn open_doc(&mut self, slug: &str, tx: &mut Tx) {
        self.wiki_open(slug, tx);
    }

    /// Background shortcuts run only when Rune finds no open surface above the page.
    fn page_escape(&mut self, tx: &mut Tx) {
        if self.lists.restore.is_none() && !self.lists.selection.ids.is_empty() {
            self.lists.selection = Default::default();
            return;
        }
        if let Some((_, note)) = &self.lists.restore {
            if note.text.is_empty() { self.lists.restore = None; }
            tx.blur();
            return;
        }
        match self.model.screen {
            Screen::Wiki => {
                wiki::capture(self, &KeyEvent { key: Key::Escape, mods: Default::default() }, tx);
            }
            Screen::Zeit => { self.time_page_escape(tx); }
            Screen::Keys => { self.keys_back(tx); }
            Screen::Project | Screen::Projects => { self.project_page_escape(tx); }
            Screen::Agents => { self.agent_page_escape(tx); }
            Screen::Meetings => { self.meetings_back(tx); }
            Screen::Ideen => { self.idea_page_escape(tx); }
            Screen::Asse => { self.back_asse(tx); }
            Screen::Today if self.asse.heute_routines => { self.back_asse(tx); }
            Screen::Inbox => {
                let draft = self.inbox_ui.field.as_ref().map(|(_, field)| *field)
                    .is_some_and(|field| field != requests::Field::Credential && !self.inbox_ui.field_text(field).text.is_empty());
                if draft || self.inbox_ui.close_field() || self.inbox_ui.open.take().is_some() {
                    tx.blur();
                }
            }
            _ if tx.text_focused() => tx.blur(),
            _ => {}
        }
    }

    fn dismiss_palette(&mut self, _: &mut Tx) {
        // Rune returns focus to the surface underneath the palette.
        self.palette = None;
    }

    fn close_composer(&mut self, tx: &mut Tx) {
        self.composer = false;
        self.discard_voice();
        self.compose = composer::Form::default();
        self.title.clear();
        tx.blur();
    }

    fn composer_has_draft(&self) -> bool {
        !self.title.text.is_empty() || !self.compose.is_empty()
            || self.voice.attachment.is_some() || self.voice.recording.is_some() || self.voice.busy()
    }

    fn composer_escape(&mut self, tx: &mut Tx) {
        if self.composer_key(&KeyEvent { key: Key::Escape, mods: Default::default() }, tx) { return; }
        if self.composer_has_draft() {
            tx.blur();
        } else {
            self.close_composer(tx);
        }
    }

    fn dismiss_panel(&mut self, tx: &mut Tx) {
        let Some(panel) = &mut self.panel else { return; };
        match panel.top_editor() {
            Some(PanelEditor::Inline) => {
                if panel.extra.inline.as_ref().is_some_and(|inline| inline.error.is_some()) {
                    panel.confirm_discard = true;
                    tx.focus_when_shown("task-discard-stay", true);
                    return;
                }
                // Title and description save when leaving the field, as on the web.
                self.save_inline(tx);
            }
            Some(editor) if !panel.editor_has_draft(editor) => panel.close_editor(editor),
            None if panel.input.text.is_empty() => self.panel = None,
            _ => {}
        }
        tx.blur();
    }

    fn open_composer(&mut self, tx: &mut Tx) {
        self.open_composer_with_side(None, tx);
    }

    fn open_composer_with_side(&mut self, side: Option<&'static str>, tx: &mut Tx) {
        if !self.onboarding() && self.model.data.is_some() {
            self.palette = None;
            self.picker = None;
            self.capture.visible = false;
            if self.title.text.is_empty()
                && self.compose.is_empty()
                && self.voice.recording.is_none()
                && self.voice.attachment.is_none()
            {
                self.compose.origin = None;
            }
            self.compose.origin.get_or_insert_with(|| {
                (self.model.screen, self.model.project.clone(), side)
            });
            self.composer = true;
            tx.focus("composer-input", true);
        }
    }

    fn open_palette(&mut self, tx: &mut Tx) {
        if !self.onboarding() && self.model.data.is_some() {
            self.palette = Some(Palette {
                query: TextEdit::default(),
                searched: String::new(),
                selected: 0,
                hits: None,
            });
            tx.focus("palette-input", true);
        }
    }

    fn search(&mut self) {
        let Some(palette) = &mut self.palette else { return };
        let query = palette.query.text.trim().to_string();
        if palette.searched == query {
            return;
        }
        palette.searched.clone_from(&query);
        palette.selected = 0;
        if query.chars().count() >= 2 {
            self.load(Page::Search(query, i18n::lang()));
        } else if let Some(palette) = &mut self.palette {
            palette.hits = None;
            palette.selected = 0;
        }
    }

    fn open_in_browser(&mut self, tx: &mut Tx) {
        let Some(origin) = self.origin() else {
            self.error = Some(messages::desktop_app_no_server().into());
            return;
        };
        let path = if let Some(panel) = &self.panel {
            format!("{}?t={}", self.model.screen.path(), panel.task.num)
        } else {
            match self.model.screen {
                Screen::Project => format!(
                    "/projekte/{}",
                    self.model.project.as_deref().unwrap_or_default()
                ),
                Screen::Wiki => match self.wiki.current() {
                    Some(slug) => format!("/wiki/{slug}"),
                    None => "/wiki".into(),
                },
                Screen::Ideen => match self.ideas.open {
                    Some(num) => format!("/ideen/I-{num}"),
                    None if self.ideas.tab != ideas::IdeaTab::Wand => {
                        format!("/ideen?ansicht={}", self.ideas.tab.slug())
                    }
                    None => "/ideen".into(),
                },
                Screen::Asse => self.asse_path(),
                screen => screen.path().into(),
            }
        };
        self.open_url(&format!("{origin}{path}"), tx);
    }

    fn open_url(&mut self, url: &str, tx: &mut Tx) {
        if tx.open_url(url).is_err() {
            self.error = Some(messages::desktop_app_browser_failed().into());
        }
    }

    fn create(&mut self, keep: bool, tx: &mut Tx) {
        if self.voice.recording.is_some() || self.voice.busy() {
            return;
        }
        let task = composer::effective(self);
        if task.options.as_ref().is_some_and(|options| options.len() == 1) {
            self.error = Some(messages::desktop_app_answers_minimum().into());
            return;
        }
        if task.title.is_empty() && self.voice.attachment.is_none() {
            return;
        }
        let submitted = Submitted::Composer {
            revision: Box::new(composer::Revision::of(self)),
            keep,
        };
        if self.voice.attachment.is_some() {
            self.submit_voice(task, submitted, tx);
            return;
        }
        self.submit(Edit::Create(task), submitted, tx);
    }

    fn open_task(&mut self, num: u32, tx: &mut Tx) {
        let known = self.model.data.as_ref().and_then(|d| {
            d.tasks
                .iter()
                .chain(&d.done)
                .find(|t| t.num == num)
                .cloned()
        });
        let task = known.unwrap_or(Task {
            id: format!("num-{num}"),
            num,
            title: format!("Z-{num}"),
            ..Task::default()
        });
        self.close_overlays(tx);
        self.open_panel(task, tx);
    }

    fn open_panel(&mut self, task: Task, tx: &mut Tx) {
        tx.focus("close-panel", false);
        self.voice.collapsed = false;
        self.picker = None;
        self.palette = None;
        self.panel = Some(Panel {
            task: task.clone(),
            comments: None,
            input: TextEdit::default(),
            closing: None,
            blocking: None,
            extra: task_detail::Extra::default(),
            editors: Vec::new(),
            confirm_discard: false,
        });
        if let Some(mock) = &mut self.mock {
            let result = live::detail(mock, &task);
            self.receive_detail(&task.id, result);
        } else if let Some(worker) = &self.worker {
            worker.send(Request::Detail(task.clone()));
        }
        self.load(Page::Time(api::time::TimePage::TaskEntries(task.num)));
    }

    fn receive_detail(&mut self, id: &str, result: api::Result<(Task, Vec<Comment>)>) {
        self.inbox_detail(id, &result);
        let Some(panel) = self.panel.as_mut().filter(|panel| panel.task.id == id) else {
            return;
        };
        match result {
            Ok((task, comments)) => {
                panel.extra.detail_error = None;
                panel.task = task;
                panel.comments = Some(comments);
                // Keep the detail's body available for the list preview after opening it.
                if let Some(row) = self
                    .model
                    .data
                    .as_mut()
                    .and_then(|d| d.tasks.iter_mut().find(|t| t.id == panel.task.id))
                {
                    row.body.clone_from(&panel.task.body);
                }
            }
            Err(error) => panel.extra.detail_error = Some(error.one_line()),
        }
    }

    fn comment(&mut self, tx: &mut Tx) {
        let Some(panel) = &self.panel else { return };
        let body = panel.input.text.trim();
        if !body.is_empty() {
            let submitted = Submitted::Comment {
                id: panel.task.id.clone(),
                text: panel.input.text.clone(),
            };
            self.submit(
                Edit::Comment(panel.task.clone(), body.into()),
                submitted,
                tx,
            );
        }
    }

    /// Close the panel's task with the evidence typed into its field.
    fn close_with_note(&mut self, tx: &mut Tx) {
        let Some(panel) = &self.panel else { return };
        let note = panel.closing.as_ref().map(|n| n.text.clone());
        let task = panel.task.clone();
        let submitted = Submitted::Close { id: task.id.clone() };
        self.submit(Edit::Status(task, Status::Done, note), submitted, tx);
    }

    fn block_with_text(&mut self, tx: &mut Tx) {
        let Some(panel) = &self.panel else { return };
        let Some(text) = panel
            .blocking
            .as_ref()
            .map(|b| b.text.trim().to_string())
            .filter(|t| !t.is_empty())
        else {
            return;
        };
        let task = panel.task.clone();
        // The field stays until the server took this text, so a refused blocker can be fixed.
        let submitted = Submitted::Block { id: task.id.clone(), text: text.clone() };
        self.submit(Edit::Block(task, text), submitted, tx);
    }

    fn task_status(&mut self, task: Task, next: Status, tx: &mut Tx) {
        self.task_status_as(task, next, Submitted::None, tx);
    }

    fn task_status_as(&mut self, task: Task, next: Status, submitted: Submitted, tx: &mut Tx) {
        if task.status == next {
            return;
        }
        let edit = match (task.status, next) {
            (Status::Draft, Status::Todo) => Edit::Approve(task),
            (Status::Draft, Status::Done) => Edit::Reject(task),
            (Status::Draft, _) => return,
            (Status::Review, Status::Done) => Edit::Approve(task),
            _ => Edit::Status(task, next, None),
        };
        self.submit(edit, submitted, tx);
    }

    /// Done by click: the ring turns chrome, the title strikes through, then the row goes.
    fn finish_by_click(&mut self, task: Task, tx: &mut Tx) {
        if task.status == Status::Draft || self.finishing.iter().any(|(t, _)| t.id == task.id) {
            return;
        }
        let at = tx.clock() + FINISH;
        self.finishing.push((task, at));
        tx.wake_at_key(FINISH_WAKE, at);
    }

    fn finishing(&self, id: &str) -> bool {
        self.finishing.iter().any(|(t, _)| t.id == id)
    }

    fn card(&self) -> Option<&InboxItem> {
        self.model.inbox().first().copied()
    }

    /// A task card's write (the options of `card::card_options`). Whether the card left.
    fn act_task(&mut self, item: InboxItem, action: InboxAction, tx: &mut Tx) -> bool {
        if self.pending.is_some() {
            return false;
        }
        if let InboxAction::Pass(None) = action {
            self.picker = Some(Picker {
                pick: Pick::Pass(item),
                selected: 0,
            });
            return false;
        }
        if item.kind == api::InboxKind::Mention && action == InboxAction::Accept {
            if let Some(task) = item.task.clone() {
                self.submit(Edit::Inbox(item, action), Submitted::Inbox, tx);
                self.open_panel(task, tx);
                return true;
            }
        }
        if item.kind == api::InboxKind::ExperimentDue && action == InboxAction::Accept {
            if let Some(idea) = item.idea.clone() {
                self.submit(Edit::Inbox(item, action), Submitted::Inbox, tx);
                self.open_idea(idea.num, tx);
                return true;
            }
        }
        self.submit(Edit::Inbox(item, action), Submitted::Inbox, tx);
        true
    }

    fn pick(&mut self, index: usize, tx: &mut Tx) {
        let Some(picker) = self.picker.take() else { return };
        let options = views::pick_options(self, &picker.pick);
        let Some((_, value)) = options.into_iter().nth(index) else {
            return;
        };
        if value.as_deref() == Some("__disabled") {
            self.picker = Some(picker);
            return;
        }
        let (pick, targets) = match picker.pick {
            Pick::Selection(pick, tasks) => (*pick, tasks),
            pick => (pick, Vec::new()),
        };
        let edit = match pick {
            Pick::Selection(..) => unreachable!(),
            Pick::Pass(item) => Edit::Inbox(item, InboxAction::Pass(value)),
            Pick::Assign(task) => Edit::Assign(task, value),
            Pick::Project(task) => Edit::Update(task, Field::Project(value)),
            Pick::Priority(task) => Edit::Update(
                task,
                Field::Priority(match value.as_deref() {
                    Some("high") => api::Priority::High,
                    Some("low") => api::Priority::Low,
                    _ => api::Priority::Mid,
                }),
            ),
            Pick::Weight(task) => Edit::Update(
                task,
                Field::Weight(match value.as_deref() {
                    Some("big") => "big",
                    Some("hard") => "hard",
                    _ => "easy",
                }),
            ),
            Pick::Due(task) if value.as_deref() == Some("__custom") => {
                self.pick_panel_field(task, "dueOn", value, tx);
                return;
            }
            Pick::Due(task) => Edit::Update(task, Field::Due(value)),
            Pick::Plan(task) if value.as_deref() == Some("__custom") => return self.plan_custom(task, targets, tx),
            Pick::Plan(task) => Edit::Plan(task, value),
            Pick::FilterPerson => return self.model.filter.person = value,
            Pick::FilterProject => {
                self.model.filter.project = value;
                if self.model.filter.project.is_some() { self.model.filter.tier = None; }
                self.model.clamp_selection();
                return;
            }
            Pick::FilterStatus => {
                self.model.filter.show_done = value.as_deref() == Some("all");
                self.model.filter.status = value.and_then(|status| serde_json::from_value(serde_json::Value::String(status)).ok());
                self.model.clamp_selection();
                self.refresh_list_data();
                return;
            }
            Pick::FilterTier => {
                self.model.filter.tier = value;
                if self.model.filter.tier.is_some() { self.model.filter.project = None; }
                self.model.clamp_selection();
                return;
            }
            Pick::FilterTag => return self.model.filter.tag = value,
            Pick::FilterWeight => {
                self.model.filter.weight = match value.as_deref() {
                    Some("big") => Some("big"),
                    Some("hard") => Some("hard"),
                    Some("easy") => Some("easy"),
                    _ => None,
                };
                return;
            }
            Pick::FilterPriority => {
                self.model.filter.priority = match value.as_deref() {
                    Some("high") => Some(api::Priority::High),
                    Some("mid") => Some(api::Priority::Mid),
                    Some("low") => Some(api::Priority::Low),
                    _ => None,
                };
                return;
            }
            Pick::TranscriptProject => {
                if let Some(form) = &mut self.capture.form {
                    form.project = value;
                }
                tx.focus("transcript-project", false);
                return;
            }
            Pick::PanelSide(task) if self.panel.is_none() => {
                let side = if value.as_deref() == Some("sales") { "sales" } else { "produkt" };
                Edit::Update(task, Field::Side(side))
            }
            Pick::PanelSide(task) => {
                self.pick_panel_field(task, "side", value, tx);
                return;
            }
            Pick::PanelAuthor => {
                if let Some(panel) = &mut self.panel { panel.extra.author = value; }
                tx.focus("comment-filter", true);
                return;
            }
            Pick::ComposerField(field) => {
                self.choose_compose_field(field, value, tx);
                return;
            }
        };
        let submitted = if matches!(edit, Edit::Inbox(..)) {
            Submitted::Inbox
        } else {
            Submitted::None
        };
        self.submit(self.selection_edit(&targets, edit), submitted, tx);
        tx.blur();
    }

    fn submit(&mut self, edit: Edit, submitted: Submitted, tx: &mut Tx) {
        if self.pending.is_some() {
            return;
        }
        if matches!(edit, Edit::Time(_)) && !self.time_on() {
            return;
        }
        self.error = None;
        let before = self.model.data.clone();
        let me = self.model.data.as_ref().map(|d| d.me.clone());
        let by_agent = me.as_ref().is_some_and(api::Actor::agent);
        match &edit {
            Edit::Project(api::projects::ProjectEdit::Move { slug, patch }) => {
                if let Some(data) = &mut self.model.data {
                    let _ = api::projects::apply_move(data, slug, patch);
                }
            }
            Edit::Status(task, status, _) => {
                self.model.move_task(&task.id, task.status_after_change(*status, by_agent));
            }
            Edit::Approve(task) => self.model.move_task(
                &task.id,
                if task.status == Status::Review { Status::Done } else { Status::Todo },
            ),
            Edit::Reject(task) => self.model.move_task(
                &task.id,
                if task.status == Status::Review { Status::Todo } else { Status::Trash },
            ),
            Edit::Claim(task) => self.model.update_task(&task.id, |t| {
                if let Some(me) = &me {
                    t.assignee_id = Some(me.id.clone());
                    t.assignee = Some(me.handle.clone());
                }
            }),
            Edit::Release(task) => self.model.update_task(&task.id, |t| {
                t.assignee_id = None;
                t.assignee = None;
            }),
            Edit::Unblock(task) => self.model.update_task(&task.id, |t| t.blocker = None),
            Edit::Update(task, Field::Side(side)) => {
                self.model.update_task(&task.id, |t| t.side = Some((*side).into()));
            }
            Edit::Plan(task, on) => self.model.update_task(&task.id, |t| mock::plan(t, on.clone(), me.as_ref())),
            Edit::Extend(task) => self.model.update_task(&task.id, |t| {
                let now = chrono::Utc::now();
                t.expires_at = Some(t.expires_at.unwrap_or(now).max(now) + chrono::Days::new(7));
            }),
            Edit::Inbox(item, action) => {
                self.model.remove_card(&item.id);
                if let Some((task, status)) =
                    item.task.as_ref().zip(inbox_status(item.kind, action))
                {
                    self.model.move_task(&task.id, status);
                }
            }
            Edit::Request(edit) => self.model.remove_card(&edit.item.id),
            Edit::Clear(item, _) | Edit::RevertChange(item, _) => self.model.remove_card(&item.id),
            Edit::Drafts { card, approve, rows } => {
                for task in Edit::draft_tasks(card, rows) {
                    self.model.move_task(&task.id, if *approve { Status::Todo } else { Status::Trash });
                }
                self.model.remove_rows(&card.id, rows);
            }
            Edit::DigestLine { row, line } => self.model.settle_digest_line(row, &line.id),
            Edit::Records(items) => {
                for item in items {
                    self.model.remove_card(&item.id);
                    if let (api::InboxKind::Draft, Some(task)) = (item.kind, &item.task) {
                        self.model.move_task(&task.id, Status::Todo);
                    }
                }
            }
            _ => {}
        }
        self.sound_engine.note_interaction();
        let finish_sound = match (&edit, &submitted) {
            // Only a completion that really lands in Done: an agent's big task goes to review.
            (Edit::Status(task, Status::Done, _), _)
                if task.status != Status::Done
                    && task.status_after_change(Status::Done, by_agent) == Status::Done =>
            {
                Some(preferences::Sound::Complete)
            }
            (Edit::Approve(task), _) if task.status == Status::Review => {
                Some(preferences::Sound::Complete)
            }
            (Edit::Status(task, next, _), Submitted::BoardDrop(_))
                if *next != Status::Done && task.status != *next =>
            {
                Some(preferences::Sound::Drop)
            }
            (_, Submitted::ProjectTaskSide(..)) => {
                Some(preferences::Sound::Drop)
            }
            (_, Submitted::Project(views::projects::Action::Moved) | Submitted::TaskDrop(..)) => {
                Some(preferences::Sound::Drop)
            }
            (
                Edit::Inbox(..)
                | Edit::Request(..)
                | Edit::Clear(..)
                | Edit::RevertChange(..)
                | Edit::Drafts { .. }
                | Edit::DigestLine { .. }
                | Edit::Records(..),
                _,
            ) => Some(preferences::Sound::Clear),
            (
                _,
                Submitted::Profile(_)
                | Submitted::Transcript(_)
                | Submitted::Meetings(_),
            ) => Some(preferences::Sound::Success),
            _ => None,
        };
        let caption = match &edit {
            _ if let Submitted::TaskDrop(caption, _) = &submitted => Some(caption.clone()),
            Edit::Status(task, Status::Trash, _) if self.model.screen == Screen::Backlog && self.panel.is_none() =>
                Some(messages::desktop_app_dismissed_task(task.reference())),
            Edit::Status(task, next, _) if self.model.screen == Screen::Alle && self.model.board
                && self.panel.is_none() && list_tools::BOARD.contains(next) =>
                Some(messages::desktop_app_moved_task(next.label(), task.reference())),
            _ => edit.undo_caption(by_agent),
        };
        self.pending = Some(Pending { before, submitted, caption, finish_sound });
        let panel = self.panel.as_ref().map(|panel| panel.task.clone());
        if let Some(mock) = &mut self.mock {
            let outcome = mock.edit(edit);
            let snapshot = mock.snapshot();
            let detail = panel.map(|task| (task.id.clone(), live::detail(mock, &task)));
            self.finish(outcome, snapshot, tx);
            if let Some((id, detail)) = detail {
                self.receive_detail(&id, detail);
            }
        } else if !self
            .worker
            .as_ref()
            .is_some_and(|w| w.send(Request::Edit(edit, panel)))
        {
            let message = || ApiError::offline();
            self.finish(Err(message()), Err(message()), tx);
        }
    }

    fn finish(
        &mut self,
        outcome: api::Result<Outcome>,
        snapshot: api::Result<Snapshot>,
        tx: &mut Tx,
    ) {
        let Some(Pending { before, submitted, caption, finish_sound }) = self.pending.take() else {
            return;
        };
        let deferred_undo = std::mem::take(&mut self.projects.undo_move)
            && matches!(
                submitted,
                Submitted::Project(views::projects::Action::Moved)
            )
            && outcome.as_ref().is_ok_and(|o| o.undo.is_some());
        match outcome {
            Ok(outcome) => {
                if let Submitted::BoardDrop(lead) | Submitted::TaskDrop(_, Some(lead)) = submitted && outcome.undo.is_some() {
                    self.lists.board_selected = Some(outcome.changed.first().copied().unwrap_or(lead));
                }
                if let Submitted::ProjectTaskSide(lead, side, focus) = submitted && outcome.undo.is_some() {
                    let num = outcome.changed.first().copied().unwrap_or(lead);
                    self.projects.side = Some(side);
                    if focus && let Some(i) = self.model.tasks().iter().position(|t| t.num == num) {
                        self.model.selected = i;
                        let key = self.model.tasks()[i].row_key();
                        tx.focus_when_shown(key.clone(), true);
                        tx.scroll_into_view(key);
                    }
                }
                if let Some(sound) = finish_sound && (!matches!(submitted, Submitted::ProjectTaskSide(..)) || outcome.undo.is_some()) {
                    self.play_feedback(sound);
                }
                if let Submitted::Request(text) = &submitted {
                    if let Some(receipt) = &mut self.inbox_ui.receipt {
                        receipt.sending = false;
                    }
                    // What the server cannot take back gets a plain notice instead of an undo.
                    if outcome.undo.is_none() {
                        self.notice(text.clone(), false);
                    }
                }
                if let Some(ref warning) = outcome.warning {
                    self.error = Some(warning.one_line());
                }
                if let Some(notice) = outcome.notice.clone() {
                    if let Some(receipt) = &mut self.inbox_ui.receipt {
                        receipt.text.clone_from(&notice);
                    }
                    self.notice(notice, false);
                }
                if let Some(num) = outcome.created {
                    self.voice.created = Some(num);
                    self.voice.created_until = None;
                }
                use views::projects::Action;
                let admin_caption = match &submitted {
                    Submitted::Project(Action::Updated(_) | Action::Moved) => {
                        Some(messages::desktop_app_project_updated().into())
                    }
                    Submitted::Project(Action::Restored(name)) => {
                        Some(messages::desktop_app_restored_project(name))
                    }
                    Submitted::Project(Action::Archive(name)) => {
                        Some(messages::desktop_app_archived_project(name))
                    }
                    Submitted::Project(Action::TimelineRemoved(title)) => {
                        Some(messages::desktop_app_removed_timeline_entry(title))
                    }
                    Submitted::Graph(message, _) => Some(message.clone()),
                    _ => None,
                };
                if !matches!(submitted, Submitted::Undo | Submitted::HistoryRevert(..) | Submitted::PanelRevert(_) | Submitted::Time(_) | Submitted::Asse(_)) {
                    if let Some(undo) = outcome.undo.clone() {
                        self.record_undo(undo, admin_caption.or(caption.clone()).or_else(|| outcome.notice.clone()));
                        let last = self.last_undo();
                        if let (Submitted::Request(_), Some(receipt)) = (&submitted, &mut self.inbox_ui.receipt) {
                            receipt.undo = last;
                        }
                    } else if let Some(caption) = admin_caption {
                        self.notice(caption, false);
                    }
                }
                match submitted {
                    Submitted::Composer { revision, keep } if *revision == composer::Revision::of(self) => {
                        self.discard_voice();
                        self.title.clear();
                        self.compose.clear_text();
                        if keep {
                            if self.composer && self.palette.is_none() && self.picker.is_none() {
                                tx.focus("composer-input", true);
                            }
                        } else {
                            let was_visible = std::mem::take(&mut self.composer);
                            self.compose = composer::Form::default();
                            if was_visible && self.palette.is_none() && self.picker.is_none() { tx.blur(); }
                        }
                    }
                    Submitted::Composer { revision, .. } => {
                        if let Some(attachment) = self.voice.attachment.as_mut()
                            .filter(|file| Some(file.id) == revision.audio) {
                            // The original upload now belongs to the task that was created.
                            attachment.uploaded = None;
                        }
                    }
                    Submitted::Comment { id, text } => {
                        if let Some(panel) = self
                            .panel
                            .as_mut()
                            .filter(|p| p.task.id == id && p.input.text == text)
                        {
                            panel.input.clear();
                        }
                    }
                    Submitted::Close { id } => {
                        if let Some(panel) = self.panel.as_mut().filter(|p| p.task.id == id) {
                            panel.closing = None;
                        }
                    }
                    Submitted::Block { id, text } => {
                        if let Some(panel) = self.panel.as_mut().filter(|p| {
                            p.task.id == id
                                && p.blocking.as_ref().is_some_and(|b| b.text.trim() == text)
                        }) {
                            panel.blocking = None;
                        }
                    }
                    Submitted::Inbox => {},
                    Submitted::Request(_) => {},
                    Submitted::Restored => self.lists.restore = None,
                    Submitted::Undo => {
                        self.finish_undo(outcome.undo);
                        if self.model.screen == Screen::Verlauf { self.refresh_history(); }
                        if self.model.screen == Screen::Ideen { self.refresh_ideas_after_write(); }
                        if self.model.screen == Screen::Asse { self.load_asse_active(); }
                        self.load_heute_routines();
                    }
                    Submitted::Agents(action) => self.agent_edited(action, outcome.fresh_token, outcome.agents, tx),
                    Submitted::Keys(action) => self.keys_edited(action, outcome, tx),
                    Submitted::Meetings(action) => self.meetings_edited(action, outcome, tx),
                    Submitted::StopRequest(_) => self.request_stopped(),
                    Submitted::Profile(_) => self.notice(messages::settings_saved(), false),
                    Submitted::Language(_) => {},
                    Submitted::Project(action) => self.project_edited(action, tx),
                    Submitted::Graph(..) => { self.close_graph_editor(tx); }
                    Submitted::HistoryRevert(id, _) => {
                        self.forget_reverted_event(&id);
                        self.close_history_revert(tx);
                        self.notice(messages::desktop_app_undone(), false);
                        if self.model.screen == Screen::Verlauf { self.refresh_history(); }
                    }
                    Submitted::Transcript(revision) => {
                        if self.capture.form.as_ref().is_some_and(|form| revision.matches(form)) {
                            let was_visible = std::mem::take(&mut self.capture.visible);
                            self.capture.form = None;
                            if was_visible && self.palette.is_none() && self.picker.is_none() { tx.blur(); }
                        }
                        if let Some(id) = outcome.source_id {
                            self.watch_source(id);
                        }
                    }
                    Submitted::SourceRetry { watch } => {
                        if let Some(id) = outcome.source_id {
                            self.voice.sources.remove(&id);
                            if watch { self.watch_source(id); }
                        }
                        if self.capture.form.is_some() { self.load(Page::Sources(false)); }
                    }
                    Submitted::Idea(action) => {
                        self.idea_edited(action, outcome.idea, caption, outcome.undo.is_some(), tx);
                    }
                    Submitted::Asse(action) => self.asse_edited(action, &outcome, tx),
                    Submitted::Time(action) => self.time_finish_ok(action, &outcome, tx),
                    submitted => self.finish_panel_write(submitted, outcome.suggested),
                }
            }
            Err(error) => {
                self.play_feedback(preferences::Sound::Error);
                if matches!(submitted, Submitted::Undo) {
                    self.abandon_undo(None);
                }
                if matches!(submitted, Submitted::Request(_)) {
                    self.inbox_ui.receipt = None;
                }
                if let Submitted::PanelEdit(num, task_detail::Revision::Inline { id, .. }) = submitted {
                    if let Some(inline) = self.panel.as_mut().filter(|p| p.task.num == num)
                        .and_then(|panel| panel.extra.inline.as_mut())
                        .filter(|draft| draft.id == id) {
                        inline.error = Some(error.one_line());
                    } else {
                        self.error = Some(error.one_line());
                    }
                } else if let Submitted::Transcript(ref revision) = submitted {
                    if let Some(form) = self.capture.form.as_mut().filter(|form| revision.matches(form)) {
                        form.error = Some(error.one_line());
                    } else {
                        self.error = Some(error.one_line());
                    }
                } else {
                    let message = error.one_line();
                    let shown_inline = match &submitted {
                        Submitted::PanelEdit(num, task_detail::Revision::Stand(id)) => self.panel.as_mut()
                            .filter(|panel| panel.task.num == *num && panel.extra.stand.as_ref().is_some_and(|draft| draft.id() == *id))
                            .map(|panel| panel.extra.detail_error = Some(message.clone()))
                            .is_some(),
                        Submitted::Profile(id) | Submitted::Language(id) => self.settings.as_mut()
                            .filter(|settings| settings.id == *id)
                            .map(|settings| settings.failed(message.clone()))
                            .is_some(),
                        Submitted::HistoryRevert(_, id) => self.history_revert_failed(*id, &message),
                        Submitted::Graph(_, editor) => self.graph_write_failed(*editor, &message),
                        Submitted::Idea(action) => self.idea_edit_failed(action, &message),
                        Submitted::Asse(action) => self.asse_edit_failed(action, &message),
                        Submitted::Time(action) => self.time_finish_err(action, &error),
                        Submitted::Agents(action) => self.agent_failed(action, &error),
                        Submitted::Keys(action) => self.keys_failed(action, message.clone()),
                        Submitted::Meetings(action) => self.meetings_failed(action, message.clone()),
                        Submitted::StopRequest(id) => self.request_stop_failed(id, message.clone()),
                        _ => false,
                    };
                    if !shown_inline {
                        self.error = Some(message);
                    }
                }
                if matches!(submitted, Submitted::Project(views::projects::Action::TimelineAdded(_))) {
                    self.timeline_error(error.one_line());
                } else if matches!(submitted, Submitted::Project(_)) {
                    self.project_edit_failed(error.one_line());
                }
                self.model.restore(before);
                if let Submitted::ProjectTaskSide(num, side, focus) = submitted {
                    self.project_task_side_failed(num, if side == "sales" { "produkt" } else { "sales" }, focus, tx);
                }
                self.flight = None;
                self.drag.snap([0.0, 0.0]);
            }
        }
        self.snapshot(snapshot);
        if deferred_undo {
            self.undo_last(tx);
        }
    }

    fn follow_link(state: &mut Self, url: &str, tx: &mut Tx) {
        let Some(target) = desktop::parse_link(url) else { return };
        state.cancel_tray_quit();
        desktop::reveal(None);
        state.defer_link(target, tx);
    }

    fn defer_link(&mut self, target: desktop::Target, tx: &mut Tx) {
        self.link = Some(target);
        self.wiki_flush(tx);
        if self.model.data.is_some() && self.has_unsaved_work() {
            self.notice(messages::desktop_app_pending_link(), false);
        }
        self.poll_link(tx);
    }

    fn poll_link(&mut self, tx: &mut Tx) -> bool {
        if self.model.data.is_none() || self.link.is_none() || self.has_unsaved_work() {
            return false;
        }
        // Wiki autosave or its own draft store can settle independently while the link waits.
        let target = self.link.take().unwrap();
        self.go_to(target, tx);
        true
    }

    fn go_to(&mut self, target: desktop::Target, tx: &mut Tx) {
        if self.model.data.is_none() {
            self.link = Some(target);
            return;
        }
        match target {
            desktop::Target::Task(num) => self.open_task(num, tx),
            desktop::Target::InboxTask(num) => {
                self.show(Screen::Inbox, tx);
                self.open_task(num, tx);
            }
            desktop::Target::InboxCard(id, request) => {
                self.show(Screen::Inbox, tx);
                self.open_card(&id, request, tx);
            }
            desktop::Target::InboxRequest(id) => {
                self.show(Screen::Inbox, tx);
                self.open_request(&id, tx);
            }
            desktop::Target::Screen(screen) => self.show(screen, tx),
            desktop::Target::Settings => self.open_settings(tx),
            desktop::Target::Graph => self.show_alle_graph(tx),
            desktop::Target::Project(slug) => self.show_project(&slug, tx),
            desktop::Target::ProjectTab(slug, tab) => {
                self.show_project(&slug, tx);
                self.show_project_tab(tab, tx);
            }
            desktop::Target::Doc(slug) if self.area_on("wiki") => {
                self.close_overlays(tx);
                self.open_doc(&slug, tx);
            }
            desktop::Target::Idea(num) => self.open_idea(num, tx),
            desktop::Target::Asse { tab, asset, win } => {
                self.open_asse_deep(tab, asset, win, tx);
            }
            desktop::Target::Routines => self.show_heute_routines(tx),
            desktop::Target::Zeit(tab, layout, open_settings) => {
                if let Some(l) = layout {
                    self.time.layout = l;
                }
                self.time_open_screen(tab.unwrap_or(time::Tab::MeineZeit), None, None, tx);
                if open_settings {
                    self.time_open_settings(tx);
                }
            }
            desktop::Target::Doc(_) => {}
            desktop::Target::Meeting(id) if self.area_on("meetings") => self.open_meeting(&id, tx),
            desktop::Target::Meeting(_) => {}
        }
    }

    fn poll_tray(&mut self, tx: &mut Tx) {
        use rune::TrayEvent;
        while let Some(event) = self.tray.as_ref().and_then(desktop::Tray::next_event) {
            match event {
                TrayEvent::Activate { token } => {
                    self.cancel_tray_quit();
                    self.tray_hidden = false;
                    desktop::reveal(token);
                }
                TrayEvent::Menu(id) if id == "open" => {
                    self.cancel_tray_quit();
                    self.tray_hidden = false;
                    desktop::reveal(None);
                }
                TrayEvent::Menu(id) if id == "quit" => {
                    self.begin_tray_quit(tx);
                }
                // Restore a window hidden by Close if the desktop removes its tray host.
                TrayEvent::HostChanged(false)
                    if self.tray_hidden && !self.tray.as_ref().is_some_and(desktop::Tray::available) =>
                {
                    self.tray_hidden = false;
                    desktop::reveal(None);
                }
                _ => {}
            }
        }
    }

    fn begin_tray_quit(&mut self, tx: &mut Tx) {
        self.wiki_flush(tx);
        let after = tx.clock() + 0.05;
        self.tray_quit = Some(ExitWait {
            save_deadline: None,
            after,
        });
        tx.wake_at_key(TRAY_QUIT_WAKE, after);
    }

    fn cancel_tray_quit(&mut self) {
        if self.tray_quit.take().is_some() && self.update.status != update::Status::Restarting {
            self.wiki_cancel_exit_wait();
        }
    }

    fn poll_tray_quit(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let Some(mut wait) = self.tray_quit else { return false };
        let already_waiting = self.wiki_exit_waiting_for_uploads();
        let decision = self.poll_exit(&mut wait, clock, TRAY_QUIT_WAKE, tx);
        let Some(ready) = decision else {
            self.tray_quit = Some(wait);
            return already_waiting != self.wiki_exit_waiting_for_uploads();
        };
        self.tray_quit = None;
        if ready {
            tx.quit();
        } else {
            self.tray_hidden = false;
            desktop::reveal(None);
        }
        true
    }

    // A queued exit yields to reopen events and worker replies on the UI thread.
    fn poll_exit(&mut self, wait: &mut ExitWait, clock: f64, wake: WakeKey, tx: &mut Tx) -> Option<bool> {
        if clock < wait.after {
            tx.wake_at_key(wake, wait.after);
            return None;
        }
        if !self.has_exit_draft() {
            if self.wiki_defer_exit_for_uploads() {
                wait.save_deadline = None;
                return None;
            }
            if wait.save_deadline.is_none() {
                self.wiki_flush(tx);
            }
            let deadline = *wait.save_deadline.get_or_insert_with(|| clock + self.wiki_exit_save_timeout());
            if self.wiki_save_in_flight() && clock < deadline {
                tx.wake_at_key(wake, deadline);
                return None;
            }
        }
        Some(self.settle_before_exit(Self::wiki_settle_locally_for_exit))
    }

    fn reopened(state: &mut Self, visible: bool, tx: &mut Tx) -> bool {
        if visible && state.tray_quit.is_some() {
            desktop::reveal(None);
        }
        state.cancel_tray_quit();
        if state.mock.is_none() {
            state.update.resumed(tx.clock(), state.waker.as_ref());
        }
        false
    }

    fn window_focus(state: &mut Self, focused: bool, tx: &mut Tx) {
        state.focused = focused;
        state.sound_engine.sync_gate(state.preferences.sounds, focused);
        if focused {
            // A microphone plugged in or out while away shows or hides the dictation control.
            state.refresh_dictation();
            state.tray_hidden = false;
            if state.mock.is_none() {
                state.update.resumed(tx.clock(), state.waker.as_ref());
            }
        } else {
            state.context = None;
            state.wiki_flush(tx);
            // A shown key value goes the moment the window is left.
            state.hide_key_value();
        }
    }

    fn has_unsaved_work(&self) -> bool {
        self.has_shell_draft() || self.wiki_has_unsaved_text()
    }

    fn has_shell_draft(&self) -> bool {
        self.pending.is_some()
            || !self.finishing.is_empty()
            || !self.title.text.is_empty()
            || !self.compose.is_empty()
            || self.voice.attachment.is_some()
            || self.voice.recording.is_some()
            || self.voice.busy()
            || self.capture.form.as_ref().is_some_and(|form| {
                form.file.is_some() || !form.text.text.is_empty() || !form.title.text.is_empty()
                    || !form.date.text.is_empty() || !form.instruction.text.is_empty()
            })
            || self.panel.as_ref().is_some_and(|panel| {
                !panel.input.text.is_empty() || panel.closing.is_some() || panel.blocking.is_some()
                    || panel.extra.inline.is_some() || panel.extra.answers.is_some() || panel.extra.due.is_some()
            })
            || self.lists.restore.as_ref().is_some_and(|(_, note)| !note.text.is_empty())
            || self.settings_dirty() || self.project_editor_open() || self.timeline_editor_open()
            || self.agent_editor_open() || self.graph_picker_open()
    }

    fn has_exit_draft(&self) -> bool {
        self.has_shell_draft() || self.wiki_has_unsubmitted_title()
    }

    fn settle_before_exit(&mut self, settle: fn(&mut Self) -> bool) -> bool {
        if self.has_exit_draft() {
            self.error =
                Some(messages::desktop_app_save_before_quitting().into());
            return false;
        }
        if !settle(self) {
            if self.wiki_exit_waiting_for_uploads() {
                return false;
            }
            self.error = Some(
                messages::desktop_app_unsaved_wiki()
                    .into(),
            );
            return false;
        }
        true
    }

    fn close_requested(state: &mut Self, tx: &mut Tx) -> rune::CloseResponse {
        // A window that closes or hides keeps nothing typed on a card.
        state.inbox_ui.leave_card();
        if cfg!(target_os = "macos") {
            state.wiki_flush(tx);
            return rune::CloseResponse::Close;
        }
        if state.tray.as_ref().is_some_and(desktop::Tray::available) && desktop::hide_to_tray() {
            state.tray_hidden = true;
            state.wiki_flush(tx);
            state.update.window_closed();
            return rune::CloseResponse::Defer;
        }
        if state.settle_before_exit(Self::wiki_settle_for_exit) {
            rune::CloseResponse::Close
        } else {
            rune::CloseResponse::Defer
        }
    }

    fn quit_requested(state: &mut Self, _: &mut Tx) -> rune::QuitResponse {
        state.inbox_ui.leave_card();
        if state.settle_before_exit(Self::wiki_settle_for_exit) {
            rune::QuitResponse::Quit
        } else {
            rune::QuitResponse::Defer
        }
    }
}

fn capture(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    state.sound_engine.note_interaction();
    if event.mods.primary() && keys::hit(state, event, tx, "find")
        && !state.onboarding() && state.model.data.is_some()
    {
        if !tx.key_repeat() {
            state.context = None;
            if state.palette.is_some() {
                tx.focus("palette-input", true);
            } else {
                state.open_palette(tx);
            }
        }
        return true;
    }
    if views::context::key(state, event, tx) { return true; }
    if keys::hit(state, event, tx, "close") {
        // A gesture has first refusal. Rune dispatches ordinary Escape to the live surface.
        return state.cancel_time_calendar_drag();
    }
    if state.composer && !event.mods.ctrl && !event.mods.cmd && !event.mods.logo
        && !event.mods.alt && state.composer_key(event, tx) {
        return true;
    }
    if state.palette.is_some() {
        if keys::hit(state, event, tx, "palette") {
            state.dismiss_palette(tx);
            return true;
        }
        let count = views::palette_entries(state).len();
        let Some(palette) = state.palette.as_mut() else { return false };
        match event.key {
            Key::Down => palette.selected = (palette.selected + 1).min(count.saturating_sub(1)),
            Key::Up => palette.selected = palette.selected.saturating_sub(1),
            Key::Enter => {
                let index = palette.selected;
                views::run_palette(state, index, tx);
            }
            _ => return false,
        }
        return true;
    }
    if state.ideas.has_dialog() {
        return state.ideas_capture(event, tx);
    }
    if state.settings.is_some() || state.history_revert_open() || state.graph_picker_open()
        || state.project_modal_open() || state.asse_overlay_open() { return false; }
    // Shift+T starts or stops the timer (the time area's one global key, `time.toggle`).
    if keys::hit(state, event, tx, "time.toggle") && state.time_toggle_key_ready(event, tx)
    {
        if !tx.key_repeat() { state.time_toggle_timer(tx); }
        return true;
    }
    if state.time_capture(event, tx) { return true; }
    if state.time_has_modal() { return false; }
    // The shell's help and its capture dialog come before wiki keys; a started G sequence
    // has first refusal of a plain letter, and every other key passes on.
    let shell_first = state.shell.help || state.capture.visible;
    let mods = event.mods;
    if state.shell.navigating() && !shell_first && !state.onboarding() && !state.composer && state.panel.is_none()
        && !tx.text_focused() && !(mods.ctrl || mods.cmd || mods.logo || mods.alt || mods.shift)
        && let Key::Text(text) = &event.key
        && let Some(key) = text.chars().next().filter(|_| text.len() == 1)
        && state.sequence_key(key.to_ascii_lowercase(), tx) {
        return true;
    }
    if state.model.screen == Screen::Wiki && !state.onboarding() && !shell_first && wiki::capture(state, event, tx) {
        return true;
    }
    let hit = |state: &State, tx: &Tx, id: &str| keys::hit(state, event, tx, id);
    let ctrl = event.mods.ctrl || event.mods.cmd || event.mods.logo;
    if state.onboarding() {
        return false;
    }
    if state.shell.help { return false; }
    if ctrl {
        if hit(state, tx, "newTask") {
            state.open_composer(tx);
            return true;
        }
        if hit(state, tx, "palette") {
            state.open_palette(tx);
            return true;
        }
        if let Some(index) = keys::which(state, event, tx, "nav.jump") {
            if let Some(screen) = Screen::NAV.into_iter().chain(Screen::MORE).nth(index).filter(|s| state.screen_visible(*s)) {
                state.show(screen, tx);
            }
            return true;
        }
        if hit(state, tx, "settings.open") {
            if !tx.key_repeat() { state.open_settings(tx); }
            return true;
        }
    }
    if hit(state, tx, "browser.open") {
        state.open_in_browser(tx);
        return true;
    }
    if hit(state, tx, "text.send") && tx.focused() == Some("comment-input") {
        state.comment(tx);
        return true;
    }
    if hit(state, tx, "text.send") && state.composer && state.palette.is_none() && state.picker.is_none() {
        state.create(true, tx);
        return true;
    }
    if let Some(pick) = state.picker.as_ref().map(|p| p.pick.clone()) {
        let count = views::pick_options(state, &pick).len();
        let Some(picker) = state.picker.as_mut() else { return false };
        match event.key {
            Key::Down | Key::Right => picker.selected = (picker.selected + 1).min(count.saturating_sub(1)),
            Key::Up | Key::Left => picker.selected = picker.selected.saturating_sub(1),
            Key::Enter => {
                let index = picker.selected;
                state.pick(index, tx);
            }
            _ => {
                // The picker's own digits, as its rows number them (a widget key, not a shortcut).
                let digit = |c: char| matches!(&event.key, Key::Text(s) if *s == c.to_string());
                if let Some(index) = ('1'..='9').position(digit) {
                    state.pick(index, tx);
                } else {
                    return false;
                }
            }
        }
        return true;
    }
    if tx.focused().is_some_and(|key| key.starts_with("position-memo-") || key == "preview-position")
        && matches!(event.key, Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End) {
        return false;
    }
    if state.ideas_capture(event, tx) {
        return true;
    }
    if state.keys_capture(event, tx) {
        return true;
    }
    if hit(state, tx, "help") {
        state.open_help(tx);
        return true;
    }
    if hit(state, tx, "search") && event.mods.shift {
        state.open_palette(tx);
        return true;
    }
    if !tx.text_focused() && !ctrl && !event.mods.alt && !state.composer
        && !state.capture.visible && state.panel.is_none()
    {
        if hit(state, tx, "project.new") {
            if !tx.key_repeat() { state.new_project(tx); }
            return true;
        }
        if state.model.screen == Screen::Project {
            use views::projects::Tab;
            if let Some(index) = keys::which(state, event, tx, "project.tab") {
                state.show_project_tab([Tab::Tasks, Tab::Timeline, Tab::Graph][index], tx);
                return true;
            }
            if state.projects.tab == Tab::Tasks
                && (hit(state, tx, "task.moveLeft") || hit(state, tx, "task.moveRight"))
            {
                let side = if hit(state, tx, "task.moveLeft") { "sales" } else { "produkt" };
                if !tx.key_repeat() {
                    state.move_selected_project_task(side, tx);
                }
                return true;
            }
            if state.projects.tab == Tab::Timeline {
                if hit(state, tx, "timeline.zoomIn") {
                    state.timeline_zoom(1);
                    return true;
                }
                if hit(state, tx, "timeline.zoomOut") {
                    state.timeline_zoom(-1);
                    return true;
                }
            }
        }
    }
    if (hit(state, tx, "task.moveLeft") || hit(state, tx, "task.moveRight"))
        && state.model.screen == Screen::Alle && state.model.board
        && !state.composer && state.panel.is_none() && !state.capture.visible {
        return state.board_key(event, tx);
    }
    if !state.composer && !state.capture.visible && state.panel.is_none()
        && state.palette.is_none() && state.context.is_none() && state.task_selection_key(event, tx) {
        return true;
    }
    if tx.text_focused() || (ctrl && !hit(state, tx, "undo")) || event.mods.alt || (event.mods.shift && !hit(state, tx, "task.project")) {
        return false;
    }
    if state.capture.visible {
        return false;
    }
    if hit(state, tx, "rail") && !state.composer {
        state.toggle_rail(tx);
        return true;
    }
    if !ctrl && !state.composer && state.panel.is_none() && let Key::Text(text) = &event.key
        && let Some(key) = text.chars().next().filter(|_| text.len() == 1)
        && state.sequence_key(key.to_ascii_lowercase(), tx) {
        return true;
    }
    if hit(state, tx, "transcript") && !state.composer {
        state.open_transcripts(tx);
        return true;
    }
    if hit(state, tx, "newTask") {
        state.open_composer(tx);
        return true;
    }
    if hit(state, tx, "search") {
        state.open_palette(tx);
        return true;
    }
    if state.composer {
        return false;
    }
    if hit(state, tx, "undo") {
        if !tx.key_repeat() { state.undo_last(tx); }
        return true;
    }
    if let Some(panel) = &state.panel {
        if panel.closing.is_some() || panel.blocking.is_some() {
            return false;
        }
        if !panel.has_draft()
            && panel.editors.is_empty()
            && matches!(&event.key, Key::Text(s) if s == "j" || s == "k")
        {
            let delta = if hit(state, tx, "list.down") {
                1
            } else if hit(state, tx, "list.up") {
                -1
            } else {
                0
            };
            let order = state.selection_order();
            if delta != 0
                && let Some(i) = order.iter().position(|num| *num == panel.task.num)
                && let Some(next) = i.checked_add_signed(delta).and_then(|i| order.get(i))
                && let Some(task) = state.selection_rows().into_iter().find(|t| t.num == *next).cloned()
            {
                if let Some(index) = state.model.tasks().iter().position(|t| t.num == task.num) {
                    state.model.selected = index;
                }
                state.lists.board_selected = Some(task.num);
                state.open_panel(task, tx);
                return true;
            }
        }
        let task = panel.task.clone();
        if let Some(index) = keys::which(state, event, tx, "task.answer") {
            let mine = state.model.data.as_ref().is_some_and(|data| data.mine(&task));
            if !matches!(task.status, Status::Done | Status::Trash) && task.answer.is_none()
                && (mine || task.assignee_id.is_none())
                && let Some(answer) = task.options.as_ref().and_then(|options| options.get(index)).cloned() {
                state.submit(Edit::Answer(task, answer), Submitted::None, tx);
                return true;
            }
        }
        if state.task_picker_key(event, &task, tx) { return true; }
        let status = if hit(state, tx, "task.done") {
            Status::Done
        } else if hit(state, tx, "task.start") {
            if task.status == Status::Doing { Status::Todo } else { Status::Doing }
        } else if hit(state, tx, "task.backlog") {
            Status::Backlog
        } else {
            return false;
        };
        state.task_status(task, status, tx);
        return true;
    }
    if state.model.screen == Screen::Projects {
        if hit(state, tx, "list.down") {
            state.move_project_row(1, tx);
            return true;
        }
        if hit(state, tx, "list.up") {
            state.move_project_row(-1, tx);
            return true;
        }
    }
    if state.model.screen == Screen::Project {
        use views::projects::Tab;
        if tx.focused().is_some_and(|key| key.starts_with("project-tab-"))
            && matches!(event.key, Key::Left | Key::Right)
        {
            let current = match state.projects.tab { Tab::Tasks => 0, Tab::Timeline => 1, Tab::Graph => 2 };
            let next = (current + if event.key == Key::Left { 2 } else { 1 }) % 3;
            let (tab, key) = [
                (Tab::Tasks, "project-tab-tasks"),
                (Tab::Timeline, "project-tab-timeline"),
                (Tab::Graph, "project-tab-graph"),
            ][next];
            state.show_project_tab(tab, tx);
            tx.focus(key, true);
            return true;
        }
        if state.projects.tab != Tab::Tasks { return false; }
        if state.model.current_project().and_then(|p| p.tier.as_deref()) == Some("produkt") {
            if hit(state, tx, "list.left") || hit(state, tx, "list.right") {
                state.project_column(if hit(state, tx, "list.left") { "sales" } else { "produkt" }, tx);
                return true;
            }
            if hit(state, tx, "list.up") {
                state.select_project_task(-1, tx);
                return true;
            }
            if hit(state, tx, "list.down") {
                state.select_project_task(1, tx);
                return true;
            }
        }
    }
    if state.model.screen == Screen::Alle && state.model.graph {
        return false;
    }
    if hit(state, tx, "agent.new") {
        if !tx.key_repeat() { state.new_agent(tx); }
        return true;
    }
    if state.model.screen == Screen::Inbox {
        let option = keys::which(state, event, tx, "inbox.option");
        let card_key = keys::which(state, event, tx, "inbox.card");
        let decide = keys::which(state, event, tx, "inbox.decide");
        let step = keys::which(state, event, tx, "inbox.move");
        // Each card action is one deliberate press: a held key must not run on into the next card.
        if tx.key_repeat() && (option.is_some() || card_key.is_some() || decide.is_some() || step.is_some() || hit(state, tx, "undo")) {
            return true;
        }
        if state.inbox_ui.notiert {
            return false;
        }
        if let Some(request) = state.inbox_ui.linked_handoff() {
            if card_key == Some(1) && request.has_link_details() {
                state.inbox_ui.linked_collapsed = !state.inbox_ui.linked_collapsed;
            }
            return card_key.is_some() && card_key != Some(0) || step.is_some() || option.is_some() || decide.is_some();
        }
        // The web's pile keys (`docs/INBOX-CARDS.md`), in the order of its `inbox.card` row:
        // Enter, D, R, O, F.
        match card_key {
            Some(0) => {
                // A focused answer, action or undo button takes Enter itself.
                if tx.focused().is_some_and(|key| key != "zack" && !key.starts_with("card-")) {
                    return false;
                }
                // As on the web: Enter sends a question's recommended answer, and opens the details
                // of every other card (and closes them again).
                return state.inbox_enter(tx);
            }
            Some(1) => return state.toggle_card(tx),
            Some(2) => return state.request_field(None, tx),
            Some(3) => return state.open_card_task(tx),
            // F: the card an agent waits on behind the pile, to the front.
            Some(4) => {
                let Some(id) = state.model.waiting_behind().map(|card| card.id.clone()) else { return false };
                state.bring_card(&id);
                return true;
            }
            _ => {}
        }
        // `inbox.decide`: → yes, ← no or not now, by meaning.
        if let Some(index) = decide {
            state.inbox_direct(if index == 0 { card::Dir::Right } else { card::Dir::Left }, tx);
            return true;
        }
        // `inbox.move`: ↓ and J the next card, ↑ and K the one before.
        if let Some(index) = step {
            return state.inbox_move(if index < 2 { 1 } else { -1 });
        }
        if let Some(index) = option {
            state.inbox_option(index, tx);
            return true;
        }
        return false;
    }
    if !state.model.screen.lists_tasks() {
        return false;
    }
    if state.model.screen == Screen::Alle && state.model.board {
        return state.board_key(event, tx);
    }
    let delta = if hit(state, tx, "list.up") {
        -1
    } else if hit(state, tx, "list.down") {
        1
    } else {
        0
    };
    if delta != 0 {
        state.model.select(delta);
        if let Some(task) = state.model.tasks().get(state.model.selected) {
            let key = task.row_key();
            tx.scroll_into_view(key.clone());
            tx.focus_when_shown(key, true);
        }
        return true;
    }
    let Some(task) = state.model.selected_task() else {
        return false;
    };
    if hit(state, tx, "list.open") {
        if tx
            .focused()
            .is_some_and(|key| !key.starts_with("task-") && key != "zack")
        {
            return false;
        }
        state.open_panel(task, tx);
        return true;
    }
    let screen = state.model.screen;
    if hit(state, tx, "task.extend") {
        state.extend_task(task, tx);
        return true;
    }
    if state.task_picker_key(event, &task, tx) { return true; }
    let status = match screen {
        Screen::Backlog if hit(state, tx, "task.today") => Status::Todo,
        Screen::Backlog if hit(state, tx, "task.drop") => Status::Trash,
        Screen::Backlog | Screen::Pinnwand => return false,
        _ if hit(state, tx, "task.done") => Status::Done,
        _ if hit(state, tx, "task.start") && task.status == Status::Doing => Status::Todo,
        _ if hit(state, tx, "task.start") => Status::Doing,
        _ if hit(state, tx, "task.backlog") => Status::Backlog,
        _ if hit(state, tx, "task.assign") && matches!(task.status, Status::Draft | Status::Review) => {
            if task.status == Status::Draft { Status::Todo } else { Status::Done }
        }
        _ => return false,
    };
    state.task_status(task, status, tx);
    true
}

fn enabled(name: &str) -> bool {
    std::env::var(name).as_deref() == Ok("1")
}

/// macOS draws the window on the system's glass material (NSGlassEffectView on macOS 26,
/// vibrancy before). Needs the GPU path; `ZACK_GLASS=0` opts out.
fn glass() -> bool {
    cfg!(target_os = "macos")
        && !PLAIN.get().copied().unwrap_or(true)
        && std::env::var("ZACK_GLASS").as_deref() != Ok("0")
}

/// Windows 11 draws Mica behind a transparent window. Rune falls back to an opaque clear where
/// DWM refuses, and the view paints its own backdrop whenever Mica is not live.
fn mica() -> bool {
    cfg!(target_os = "windows")
        && !PLAIN.get().copied().unwrap_or(true)
        && std::env::var("ZACK_GLASS").as_deref() != Ok("0")
}

fn tooling() -> bool {
    std::env::args().any(|arg| {
        matches!(arg.as_str(), "--mock" | "--snap" | "--tree" | "--script" | "--scene")
    })
}

fn main() {
    if let Some(success) = update::command() {
        std::process::exit(i32::from(!success));
    }
    // Links on Windows and Linux arrive as launch arguments; a running Zack takes them over.
    rune::url_schemes(["zack"]);
    let tooling = tooling();
    // Builds of an earlier identifier claimed another name. The update helper starts this
    // build only after the old process has exited, so there is no old claim to wait for.
    if !tooling {
        if !rune::single_instance(APP_ID) {
            return;
        }
        // The session is read later, in `State::setup`: only this process carries it over.
        carry_over::CLAIMED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    let _ = rune_notify::register(&rune_notify::Identity::new(APP_ID, "Zack"));
    if !cfg!(target_os = "macos") {
        // The macOS bundle carries its .icns; elsewhere the window and taskbar take this.
        let _ = rune::set_app_icon(theme::ICON_PNG);
    }
    let plain = enabled("ZACK_PLAIN")
        || std::env::var("RUNE_CPU_FIRST").as_deref() == Ok("only");
    let _ = PLAIN.set(plain);
    let look = std::env::var("ZACK_LOOK").ok().map_or_else(
        || if tooling || enabled("ZACK_MOCK") { theme::Appearance::Glut } else { preferences::Preferences::load().look },
        |value| theme::Appearance::parse(&value),
    );
    theme::set_appearance(look);
    let mut spec = AppSpec::new("Zack", (1180.0, 760.0), State::new, views::root);
    spec.min_size = Some((820.0, 560.0));
    spec.setup = Some(State::setup);
    spec.poll = Some(State::poll);
    spec.scenes = views::SCENES;
    spec.fonts = theme::FONTS;
    spec.families = theme::FAMILIES;
    let mut app = App::new(spec)
        .window_options(rune::WindowOptions {
            transparent: glass() || mica(),
            ..Default::default()
        })
        .titlebar(rune::Titlebar::new(views::TITLEBAR))
        .color_scheme(look.color_scheme())
        .on_key_capture(capture)
        .on_focus(State::window_focus)
        .on_close_request(State::close_requested)
        .on_quit_request(State::quit_requested)
        .on_reopen(State::reopened)
        .on_ready(|_| update::mark_ready())
        .on_open_url(State::follow_link)
        .on_placement(desktop::remember)
        .on_window(desktop::attach);
    if cfg!(target_os = "macos") {
        app = app.keep_running().on_close(|state, _| {
            state.inbox_ui.leave_card();
            state.update.window_closed();
            desktop::window_closed();
        });
    }
    if let Some(placement) = desktop::saved_placement() {
        app = app.window_placement(placement);
    }
    if mica() {
        app = app.window_backdrop(rune::WindowBackdrop::Mica);
    }
    app = desktop::menus(app);
    if !tooling {
        app = app.global_shortcut_named(
            "mod+shift+t",
            "zack-timer-toggle",
            messages::desktop_app_timer_shortcut(),
            State::time_global_toggle,
        );
    }
    if cfg!(target_os = "windows") && !tooling {
        // Windows has no bundle to declare the scheme: point the per-user
        // HKCU\Software\Classes\zack entry at this executable, as an installer would. Rune runs
        // it once the loop starts; the answer is not needed (a failure only means links don't open).
        drop(app.handle().register_url_scheme("zack"));
    }
    if plain {
        app.cpu_first(rune::CpuFirst::Only).run();
    } else {
        app.run();
    }
}

#[cfg(test)]
mod capture_draft_tests {
    use super::*;

    fn mock_state() -> State {
        let mut state = State::new();
        let mut mock = mock::Mock::new();
        state.model.data = mock.snapshot().ok();
        state.mock = Some(mock);
        state
    }

    pub(crate) fn escape(state: &mut State, _: &mut Tx) {
        let mut rt = rune::Runtime::new(
            std::mem::replace(state, State::new()), views::root, (1180.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.key(KeyEvent { key: Key::Escape, mods: Default::default() });
        rt.frame(0.1);
        std::mem::swap(state, &mut rt.state);
    }

    #[test]
    fn find_opens_task_search_over_the_current_view_or_dialog() {
        let mut tx = Tx::default();
        for mods in [
            rune::Mods { cmd: true, ctrl: true, ..Default::default() },
            rune::Mods { cmd: true, logo: true, ..Default::default() },
        ] {
            let event = KeyEvent { key: Key::Command('f'), mods };
            for screen in [Screen::Today, Screen::Wiki, Screen::Keys, Screen::Zeit] {
                let mut state = mock_state();
                state.model.show(screen);
                state.open_task(48, &mut tx);
                state.panel.as_mut().unwrap().input.text = "Unsent comment".into();
                assert!(capture(&mut state, &event, &mut tx));
                assert!(state.palette.is_some());
                escape(&mut state, &mut tx);
                assert!(state.palette.is_none());
                assert_eq!(state.model.screen, screen);
                assert_eq!(state.panel.unwrap().input.text, "Unsent comment");
            }
        }
        let mut state = mock_state();
        for mods in [
            rune::Mods::default(),
            rune::Mods { ctrl: true, ..Default::default() },
            rune::Mods { logo: true, ..Default::default() },
        ] {
            let event = KeyEvent { key: Key::Text("f".into()), mods };
            assert!(!capture(&mut state, &event, &mut tx));
            assert!(state.palette.is_none());
        }
    }

    #[test]
    fn escape_keeps_the_composer_comment_and_time_note() {
        let mut state = mock_state();
        let mut tx = Tx::default();
        state.open_composer(&mut tx);
        state.title.text = "Task draft".into();
        state.compose.body.text = "Description draft".into();
        escape(&mut state, &mut tx);
        assert!(state.composer);
        assert_eq!(state.title.text, "Task draft");
        assert_eq!(state.compose.body.text, "Description draft");
        state.close_composer(&mut tx);

        state.open_task(48, &mut tx);
        state.panel.as_mut().unwrap().input.text = "Comment draft".into();
        escape(&mut state, &mut tx);
        escape(&mut state, &mut tx);
        assert_eq!(state.panel.as_ref().unwrap().input.text, "Comment draft");
        state.panel.as_mut().unwrap().input.clear();
        escape(&mut state, &mut tx);
        assert!(state.panel.is_none());

        let mut form = time::EntryFormState::new(time::EntrySeed::default(), None, "UTC", true);
        form.description.text = "Entry draft".into();
        state.time.modal_entry = Some(form);
        escape(&mut state, &mut tx);
        assert_eq!(state.time.modal_entry.as_ref().unwrap().description.text, "Entry draft");
    }

    #[test]
    fn escape_only_reaches_the_timer_above_settings() {
        let mut state = mock_state();
        let mut tx = Tx::default();
        state.open_settings(&mut tx);
        state.time.quick_start = Some(time::QuickStartForm::default());
        escape(&mut state, &mut tx);
        assert!(state.time.quick_start.is_none());
        assert!(state.settings.is_some());
        escape(&mut state, &mut tx);
        assert!(state.settings.is_none());
    }

    #[test]
    fn escape_keeps_each_nested_time_settings_draft() {
        for field in ["client name", "person rate", "project budget"] {
            let mut state = mock_state();
            let mut tx = Tx::default();
            state.time_open_settings(&mut tx);
            assert!(!state.time_modal_draft("time-settings-modal"));
            match field {
                "client name" => {
                    state.time_open_client_form(None, &mut tx);
                    state.time.settings_dialog.as_mut().unwrap().client_form.as_mut().unwrap()
                        .name.insert("Probe");
                }
                "person rate" => {
                    let handle = state.model.data.as_ref().unwrap().me.handle.clone();
                    state.time_select_person_settings(Some(handle));
                    state.time.settings_dialog.as_mut().unwrap().person_form.as_mut().unwrap()
                        .rate.insert("7");
                }
                "project budget" => {
                    let slug = &state.model.data.as_ref().unwrap().projects[0].slug;
                    let form = state.make_project_time_form(slug);
                    state.time.settings_dialog.as_mut().unwrap().project_form = form;
                    state.time.settings_dialog.as_mut().unwrap().project_form.as_mut().unwrap()
                        .budget.insert("7");
                }
                _ => unreachable!(),
            }
            escape(&mut state, &mut tx);
            assert!(state.time_modal_draft("time-settings-modal"), "{field}");
            match field {
                "client name" => state.time_save_client(&mut tx),
                "person rate" => state.time_save_person_settings(&mut tx),
                "project budget" => state.time_save_project_settings(false, &mut tx),
                _ => unreachable!(),
            }
            escape(&mut state, &mut tx);
            assert!(state.time.settings_dialog.is_none(), "saved {field}");
        }
    }

    #[test]
    fn escape_dismisses_only_the_clean_date_editor_above_dirty_answers() {
        let mut state = mock_state();
        let mut tx = Tx::default();
        state.open_task(48, &mut tx);
        let panel = state.panel.as_mut().unwrap();
        panel.activate_editor(PanelEditor::Answers);
        panel.extra.answers = Some(task_detail::Editor::new(vec![TextEdit::new("Antwort aus der Probe")]));
        let task = panel.task.clone();
        state.pick_panel_field(task, "dueOn", Some("__custom".into()), &mut tx);

        escape(&mut state, &mut tx);
        assert!(state.panel.as_ref().unwrap().extra.due.is_none());
        escape(&mut state, &mut tx);
        let answers = state.panel.as_ref().unwrap().extra.answers.as_ref().unwrap();
        assert_eq!(answers.value[0].text, "Antwort aus der Probe");
    }

    #[test]
    fn backdrop_keeps_dirty_time_and_add_keys_drafts() {
        for keys in [false, true] {
            let mut state = mock_state();
            let mut tx = Tx::default();
            if keys {
                state.model.show(Screen::Keys);
                state.open_add_keys(&mut tx);
                state.keys.add.as_mut().unwrap().name.insert("FIXTURE_KEY");
            } else {
                let mut form = time::EntryFormState::new(time::EntrySeed::default(), None, "UTC", true);
                form.description.insert("Notiz aus der Probe");
                state.time.modal_entry = Some(form);
            }
            let mut rt = rune::Runtime::new(state, views::root, (1180.0, 900.0), rune::Env::new(true, 1.0));
            rt.frame(0.0);
            rt.frame(0.35);
            rt.pointer_down(45.0, 65.0);
            rt.pointer_up(45.0, 65.0);
            rt.frame(0.4);
            if keys {
                assert_eq!(rt.state.keys.add.as_ref().unwrap().name.text, "FIXTURE_KEY");
            } else {
                assert_eq!(rt.state.time.modal_entry.as_ref().unwrap().description.text, "Notiz aus der Probe");
            }
        }
    }

    #[test]
    fn clicking_outside_find_preserves_the_time_entry_under_it() {
        let mut state = mock_state();
        let mut tx = Tx::default();
        let mut entry = time::EntryFormState::new(time::EntrySeed::default(), None, "UTC", true);
        entry.description.text = "Unsent time note".into();
        state.time.modal_entry = Some(entry);
        state.open_palette(&mut tx);
        let mut rt = rune::Runtime::new(state, views::root, (1180.0, 900.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(0.35);
        rt.pointer_down(45.0, 65.0);
        rt.pointer_up(45.0, 65.0);
        rt.frame(0.4);
        assert!(rt.state.palette.is_none());
        assert_eq!(rt.state.time.modal_entry.as_ref().unwrap().description.text, "Unsent time note");
    }

    #[test]
    fn escape_keeps_key_and_quick_idea_drafts() {
        let mut tx = Tx::default();
        let mut state = mock_state();
        state.model.show(Screen::Keys);
        state.open_add_keys(&mut tx);
        let form = state.keys.add.as_mut().unwrap();
        form.name.text = "FIXTURE_KEY".into();
        form.value.text = "fixture-only".into();
        escape(&mut state, &mut tx);
        let form = state.keys.add.as_ref().unwrap();
        assert_eq!(form.name.text, "FIXTURE_KEY");
        assert!(!form.value.text.is_empty());

        state.leave_keys();
        state.open_quick_idea(&mut tx);
        let form = state.ideas.quick.as_mut().unwrap();
        form.title.text = "Probe".into();
        form.summary.text = "Notizen".into();
        escape(&mut state, &mut tx);
        let form = state.ideas.quick.as_ref().unwrap();
        assert_eq!(form.title.text, "Probe");
        assert_eq!(form.summary.text, "Notizen");
    }

    #[test]
    fn escape_saves_inline_text_before_closing_the_panel() {
        use task_detail::TextField;
        for field in [TextField::Title, TextField::Body] {
            let mut state = mock_state();
            let mut tx = Tx::default();
            state.open_task(48, &mut tx);
            state.edit_inline(field, &mut tx);
            state.panel.as_mut().unwrap().extra.inline.as_mut().unwrap().value.text = "Edited draft".into();
            escape(&mut state, &mut tx);
            let panel = state.panel.as_ref().unwrap();
            assert!(panel.extra.inline.is_none());
            assert_eq!(if field == TextField::Title {
                panel.task.title.as_str()
            } else {
                panel.task.body.as_deref().unwrap_or_default()
            }, "Edited draft");
            escape(&mut state, &mut tx);
            assert!(state.panel.is_none());
        }
    }

    #[test]
    fn routing_and_palette_preserve_capture_drafts() {
        let mut state = State::new();
        let mut mock = mock::Mock::new();
        state.model.data = mock.snapshot().ok();
        state.mock = Some(mock);
        let mut tx = Tx::default();
        state.open_transcripts(&mut tx);
        state.capture.form.as_mut().unwrap().text.text = "Meeting notes".into();
        state.show(Screen::Pinnwand, &mut tx);
        state.open_composer(&mut tx);
        state.title.text = "Task draft".into();
        state.compose.body.text = "Details".into();
        state.open_palette(&mut tx);
        assert!(state.composer);
        state.show(Screen::Inbox, &mut tx);
        state.open_task(42, &mut tx);
        state.open_composer(&mut tx);
        assert_eq!(state.title.text, "Task draft");
        assert_eq!(state.compose.body.text, "Details");
        assert!(composer::effective(&state).unassigned);
        state.open_transcripts(&mut tx);
        assert_eq!(state.capture.form.as_ref().unwrap().text.text, "Meeting notes");
    }
}

#[cfg(test)]
#[test]
fn create_reply_preserves_a_recording_started_during_the_write() {
    let mut state = State::new();
    let mut mock = mock::Mock::new();
    state.model.data = mock.snapshot().ok();
    state.mock = Some(mock);
    let mut tx = Tx::default();
    state.open_composer(&mut tx);
    state.title.text = "A submitted task".into();
    let submitted = Submitted::Composer {
        revision: Box::new(composer::Revision::of(&state)),
        keep: false,
    };
    state.pending = Some(Pending { before: state.model.data.clone(), submitted, caption: None, finish_sound: None });
    state.record_voice(&mut tx);
    assert!(state.voice.recording.is_some());
    let snapshot = state.mock.as_mut().unwrap().snapshot();
    state.finish(Ok(Outcome::default()), snapshot, &mut tx);
    assert!(state.voice.recording.is_some());
}

#[cfg(test)]
#[test]
fn external_navigation_waits_for_the_open_comment() {
    let mut state = State::new();
    let mut mock = mock::Mock::new();
    state.model.data = mock.snapshot().ok();
    state.mock = Some(mock);
    let mut tx = Tx::default();
    state.open_task(48, &mut tx);
    state.panel.as_mut().unwrap().input.text = "Entwurf".into();

    state.defer_link(desktop::Target::Screen(Screen::Wiki), &mut tx);
    assert!(!state.poll_link(&mut tx));
    assert_eq!(state.panel.as_ref().unwrap().input.text, "Entwurf");

    state.panel.as_mut().unwrap().input.clear();
    assert!(state.poll_link(&mut tx));
    assert_eq!(state.model.screen, Screen::Wiki);
}

#[cfg(test)]
#[test]
fn mock_ui_sound_mapping_and_gates() {
    use preferences::Sound;

    let mut state = State::new();
    let mut mock = mock::Mock::new();
    state.model.data = mock.snapshot().ok();
    state.mock = Some(mock);
    let mut tx = Tx::default();

    // Nothing plays before the first interaction.
    assert!(!state.play_feedback(Sound::Error));
    assert!(state.sound_engine.log.is_empty());

    // Ticking off an open task triggers Complete.
    let task = state
        .model
        .tasks()
        .into_iter()
        .find(|t| t.status != Status::Done && t.weight.as_deref() != Some("big"))
        .cloned()
        .expect("mock has an open task");
    state.task_status(task, Status::Done, &mut tx);
    assert_eq!(state.sound_engine.log.last(), Some(&Sound::Complete));

    // Wait past role/tactile cooldowns by clearing the engine log and simulating time via direct actions.
    std::thread::sleep(preferences::ROLE_COOLDOWN);

    // Answering/clearing an Inbox item triggers Clear.
    let item = state
        .model
        .data
        .as_ref()
        .unwrap()
        .inbox
        .first()
        .cloned()
        .expect("mock has an inbox item");
    state.submit(Edit::Clear(item, "Gelesen".into()), Submitted::Inbox, &mut tx);
    assert_eq!(state.sound_engine.log.last(), Some(&Sound::Clear));

    // dropping a task into Done on the board fires ONLY Complete (never Drop).
    let board_task = state
        .model
        .tasks()
        .into_iter()
        .find(|t| t.status != Status::Done && t.status != Status::Draft && t.weight.as_deref() != Some("big"))
        .cloned()
        .expect("mock has a second open task");
    state.sound_engine.log.clear();
    std::thread::sleep(preferences::ROLE_COOLDOWN);
    state.board_move(board_task.num, Status::Done, &mut tx);
    assert_eq!(state.sound_engine.log, vec![Sound::Complete]);

    // a person finishing a Big task also gets Complete (only agents are sent to review).
    let mut big_task = state
        .model
        .tasks()
        .into_iter()
        .find(|t| t.status != Status::Done && t.status != Status::Trash && t.status != Status::Draft)
        .cloned()
        .expect("mock has another open task");
    big_task.weight = Some("big".into());
    state.sound_engine.log.clear();
    std::thread::sleep(preferences::ROLE_COOLDOWN);
    state.task_status(big_task, Status::Done, &mut tx);
    assert_eq!(state.sound_engine.log, vec![Sound::Complete]);

    // a failed Done status write plays Error and never Complete.
    state.sound_engine.log.clear();
    std::thread::sleep(preferences::ROLE_COOLDOWN);
    state.pending = Some(Pending {
        before: state.model.data.clone(),
        submitted: Submitted::None,
        caption: None,
        finish_sound: Some(Sound::Complete),
    });
    state.finish(
        Err(api::ApiError::local("Simulated write failure")),
        Err(api::ApiError::local("Simulated write failure")),
        &mut tx,
    );
    assert_eq!(state.sound_engine.log, vec![Sound::Error]);

    // wiki copy must wait for clipboard result via copy_then, never cue synchronously before result.
    state.sound_engine.log.clear();
    std::thread::sleep(preferences::ROLE_COOLDOWN);
    state.wiki_copy_link("probe-page", &mut tx);
    assert!(
        state.sound_engine.log.is_empty(),
        "wiki_copy_link cued before clipboard result: {:?}",
        state.sound_engine.log
    );

    // key reveal+copy must NOT cue while SecretCopy is still Pending, and cues once on Holding.
    state.sound_engine.log.clear();
    let mut reveal_out = Outcome::default();
    reveal_out.revealed = Some(crate::requests::Secret::new("demo-secret-value".into()));
    state.keys_edited(
        views::keys::Action::Reveal { bundle: "b".into(), name: "K".into(), copy: true },
        reveal_out,
        &mut tx,
    );
    assert!(
        state.sound_engine.log.is_empty(),
        "keys_edited cued while SecretCopy was still Pending: {:?}",
        state.sound_engine.log
    );
    assert!(state.settle_key_copy(rune::SecretState::Holding, 1.0, &mut tx));
    assert_eq!(state.sound_engine.log, vec![Sound::Copy]);

    // copying an already-revealed key also cues once on Holding (not silent).
    state.sound_engine.log.clear();
    std::thread::sleep(preferences::ROLE_COOLDOWN);
    let mut reveal_only = Outcome::default();
    reveal_only.revealed = Some(crate::requests::Secret::new("demo-secret-value".into()));
    state.keys_edited(
        views::keys::Action::Reveal { bundle: "b".into(), name: "K".into(), copy: false },
        reveal_only,
        &mut tx,
    );
    state.reveal_key("b", "K", true, &mut tx);
    assert!(state.sound_engine.log.is_empty());
    assert!(state.settle_key_copy(rune::SecretState::Holding, 2.0, &mut tx));
    assert_eq!(state.sound_engine.log, vec![Sound::Copy]);

    // dragging a project task between Sales and Product columns plays Drop only after confirmed save.
    state.show_project("farnquadrat", &mut tx);
    let proj_task = state
        .model
        .tasks()
        .into_iter()
        .find(|t| t.status != Status::Trash && t.project.as_deref() == Some("farnquadrat"))
        .cloned()
        .expect("mock has a farnquadrat task");
    let next_side = if proj_task.side.as_deref() == Some("sales") { "produkt" } else { "sales" };
    state.sound_engine.log.clear();
    std::thread::sleep(preferences::ROLE_COOLDOWN);
    state.move_project_task(proj_task.num, next_side, false, &mut tx);
    assert_eq!(state.sound_engine.log, vec![Sound::Drop]);

    // a failed project-column drag plays Error and never Drop.
    state.sound_engine.log.clear();
    std::thread::sleep(preferences::ROLE_COOLDOWN);
    state.pending = Some(Pending {
        before: state.model.data.clone(),
        submitted: Submitted::ProjectTaskSide(proj_task.num, "produkt", false),
        caption: None,
        finish_sound: Some(Sound::Drop),
    });
    state.finish(
        Err(api::ApiError::local("Simulated side move failure")),
        Err(api::ApiError::local("Simulated side move failure")),
        &mut tx,
    );
    assert_eq!(state.sound_engine.log, vec![Sound::Error]);

    // a rejected transcript file is judged by the importer (the drop cue follows that verdict).
    assert_eq!(state.source_file(std::path::Path::new("/nonexistent/zack-probe.txt"), &mut tx), Some(false));

    // views::primary styling must NOT add Sound::Press to arbitrary buttons (e.g. settings-save).
    state.sound_engine.log.clear();
    std::thread::sleep(preferences::ROLE_COOLDOWN);
    let mut rt = rune::Runtime::new(
        state,
        |s: &State, _: &mut rune::Cx<State>| {
            rune::col().size(200.0, 100.0).child(views::primary(
                s,
                "settings-save",
                "Speichern",
                112.0,
                |_, _| {},
            ))
        },
        (200.0, 100.0),
        rune::Env::new(true, 1.0),
    );
    rt.click("settings-save");
    assert!(
        !rt.state.sound_engine.log.contains(&Sound::Press),
        "views::primary fired Sound::Press from styling: {:?}",
        rt.state.sound_engine.log
    );
}
