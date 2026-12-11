pub(crate) mod agents;
mod agents_connect;
mod agents_runner;
mod invites;
pub(crate) mod keys;
pub(crate) mod meetings;
pub(crate) mod handoffs;
pub(crate) mod settings;
pub(super) mod areas;
pub(crate) mod projects;
mod project_placement;
pub(crate) mod timeline;
pub(crate) mod graph;
mod inbox;
pub(crate) mod inbox_cards;
mod lists;
pub(crate) mod task_drag;
mod markdown;
pub(crate) mod pages;
pub(crate) mod history;
mod panel;
mod sheets;
mod capture;
pub(crate) mod file_drop;
mod memo;
mod compose_fields;
mod task_detail;
mod list_tools;
mod shell;
mod wiki;
pub(crate) mod ideas;
mod idea_detail;
mod idea_dialogs;
pub(crate) mod time;
mod time_grid;
mod time_admin;
mod wiki_editor;
mod wiki_memory;
mod update;
pub(crate) mod context;
pub(crate) mod asse;
mod asse_detail;
mod asse_connections;
mod asse_routines;
mod asse_wins;
pub use sheets::due_options;

pub use sheets::{palette_entries, pick_options, run_palette};

use crate::i18n::messages;
use crate::{
    State, i18n, icons,
    state::Screen,
    theme::{self, *},
};
use chrono::{Datelike, NaiveDate};
use context::OpenReference;
use rune::{Color, Cx, El, Icon, TextEdit, Transition, Tx, col, el, row, text_input};

/// The height of the band the window controls sit in.
pub const TITLEBAR: f32 = 52.0;
pub const RAIL: f32 = 240.0;
const COMPACT_RAIL: f32 = 64.0;
pub const COLUMN: f32 = 760.0;

pub fn icon(glyph: &'static Icon, size: f32, color: Color) -> El {
    rune::icon(glyph, size).color(color)
}

/// What the window draws under its glass on this machine, decided once per frame.
#[derive(Clone, Copy)]
pub struct Look {
    /// The OS draws real material behind the window (macOS glass, live Windows Mica).
    pub vibrancy: bool,
    /// In-window blur and shaders are available.
    pub blur: bool,
    pub reduced: bool,
}

impl Look {
    pub fn of(state: &State, cx: &Cx<State>) -> Self {
        let reduced_transparency = cx.system_reduced_transparency();
        let mica = crate::mica()
            && cx.window_backdrop().is_active()
            && state.focused
            && !reduced_transparency;
        let reduced = cx.is_reduced_motion();
        state.sound_engine.set_reduced_motion(reduced);
        Self {
            // The plain looks draw no material: a flat ground, as on the web.
            vibrancy: ((crate::glass() && !reduced_transparency) || mica) && !theme::plain(),
            blur: !cx.renderer_kind().is_cpu() && !reduced_transparency,
            reduced,
        }
    }
}

pub fn label_for(screen: Screen) -> &'static Icon {
    match screen {
        Screen::Today => &icons::TODAY,
        Screen::Pinnwand => &icons::PIN,
        Screen::Inbox => &icons::INBOX,
        Screen::Backlog => &icons::BACKLOG,
        Screen::Project => &icons::FOLDER,
        Screen::Alle => &icons::ALL,
        Screen::Team => &icons::TEAM,
        Screen::Verlauf => &icons::HISTORY,
        Screen::Wiki => &icons::WIKI,
        Screen::Agents => &icons::SPARK,
        Screen::Keys => &icons::KEY,
        Screen::Meetings => &icons::CALENDAR,
        Screen::Projects => &icons::FOLDER,
        Screen::Ideen => &icons::BULB,
        Screen::Asse => &icons::ASSE,
        Screen::Zeit => &icons::CLOCK,
    }
}

/// A quiet capsule button: glass fill, a ring on hover, and a press that gives a little.
pub fn ghost(key: &str, caption: &str, glyph: Option<&'static Icon>, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    ghost_frame(key, caption, press)
        .children(glyph.map(|g| icon(g, 14.0, text_2())))
        .child(label(caption, META_STRONG, text_1()))
}

fn ghost_frame(key: &str, caption: &str, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    row()
        .key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .h(32.0)
        .px(13.0)
        .gap(7.0)
        .center_y()
        .radius(999.0)
        .fill(fill_1())
        .border(1.0, line())
        .hover_fill(fill_2())
        .hover_border(line_strong())
        .press_scale(0.965)
        .motion(rune::tok::motion::SNAPPY)
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .on_press_tx(press)
}

/// A round icon-only button with a tooltip.
pub fn round(key: &str, caption: &str, glyph: &'static Icon, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    el().key(key)
        .role("button")
        .label(caption)
        .help(caption)
        .focusable(true)
        .press_on_return()
        .size(32.0, 32.0)
        .center()
        .radius(999.0)
        .hover_fill(fill_2())
        .press_scale(0.94)
        .motion(rune::tok::motion::SNAPPY)
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .on_press_tx(press)
        .child(icon(glyph, 15.0, text_2()))
}

/// The dictation microphone beside a text field (the web's `DictateButton`): the same size in
/// every state, a red stop square while listening. Absent where the computer has no microphone.
pub fn mic(state: &State, spot: crate::dictate::Spot) -> Option<El> {
    use crate::dictate::Phase;
    if !state.dictation_offered(spot) {
        return None;
    }
    let active = state.dictate.active.as_ref().filter(|d| d.spot == spot);
    let busy = state.dictate.active.is_some() && active.is_none() || state.voice.recording.is_some();
    let (caption, inside, live) = match active.map(|d| &d.phase) {
        Some(Phase::Listening { seconds, level }) => (
            messages::desktop_app_stop_dictation(seconds),
            el().size(10.0, 10.0).radius(2.0).fill(glut()).scale(1.0 + level * 0.25),
            true,
        ),
        Some(Phase::Writing) => (messages::desktop_app_transcribing().to_string(), label("…", META, text_2()), false),
        None => (messages::desktop_app_dictate().to_string(), icon(&icons::MIC, 15.0, text_3()), false),
    };
    let mut button = el().key(spot.key())
        .role("button")
        .label(&caption)
        .help(&caption)
        .focusable(!busy)
        .press_on_return()
        .size(32.0, 32.0)
        .center()
        .radius(999.0)
        .hover_fill(fill_2())
        .press_scale(0.94)
        .motion(rune::tok::motion::SNAPPY)
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .checked(live)
        // The field keeps focus and its caret: the words go where the person was typing.
        .preserve_focus_on_press(true)
        .on_press_tx(move |s: &mut State, tx| s.dictate(spot, tx))
        .child(inside);
    if live {
        button = button.fill(glut_deep()).border(1.5, glut());
    }
    if busy {
        button = button.opacity(0.45).disabled(true);
    }
    Some(button)
}

/// The chrome primary button: the one action that matters on a surface.
pub fn primary(state: &State, key: &str, caption: &str, width: f32, press: fn(&mut State, &mut Tx)) -> El {
    let height = 40.0;
    theme::chrome_face(state.art.as_ref(), width, height)
        .key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .press_scale(0.965)
        .motion(rune::tok::motion::SNAPPY)
        .focus_ring(2.0, 3.0, strom().alpha(0.8))
        .on_press_tx(press)
        .child(label(caption, STRONG, on_chrome()))
}

pub fn input(value: &TextEdit, key: &str, caption: &str, hint: &str) -> El {
    well(
        text_input(value, BODY)
            .key(key)
            .label(caption)
            .single_line()
            .w_full()
            .h(44.0)
            .px(14.0)
            .py(11.0)
            .radius(12.0)
            .color(text_1()),
    )
    .placeholder(hint, text_3())
}

pub fn chip(content: El) -> El {
    row()
        .h(30.0)
        .px(11.0)
        .gap(7.0)
        .center_y()
        .radius(999.0)
        .fill(fill_1())
        .border(1.0, line())
        .child(content)
}

pub fn section(title: &str, count: Option<usize>) -> El {
    row()
        .w_full()
        .h(34.0)
        .px(16.0)
        .gap(8.0)
        .items_end()
        .pb(6.0)
        .child(label(title, META_STRONG, text_2()))
        .children(count.map(|n| label(n.to_string(), META, text_3())))
}

pub fn empty(caption: &str, key: &str) -> El {
    col()
        .key(key)
        .w_full()
        .py(56.0)
        .gap(10.0)
        .items_center()
        .child(
            el().size(44.0, 44.0)
                .radius(999.0)
                .center()
                .apply(|e| theme::chrome_drop(e, "#aeb8cc", 18.0, 0.55))
                .child(icon(&icons::CHECK, 20.0, on_chrome())),
        )
        .child(label(caption, LEDE, text_2()))
}

pub fn long_date(date: NaiveDate) -> String {
    i18n::messages::desktop_dates_long_date(
        date.day(),
        i18n::month_name(date.month()),
        i18n::full_weekday(date.weekday()),
    )
}

pub fn today_date() -> NaiveDate {
    chrono::Local::now().date_naive()
}

/// "Heute", "Morgen", a weekday within the week, otherwise the date.
pub fn due_label(due: &str) -> Option<(String, bool)> {
    let date = NaiveDate::parse_from_str(due.get(..10)?, "%Y-%m-%d").ok()?;
    let days = (date - today_date()).num_days();
    Some(match days {
        ..0 => (formatted_due_date(date), true),
        0 => (i18n::messages::dates_today().into(), true),
        1 => (i18n::messages::dates_tomorrow().into(), false),
        2..=6 => (i18n::short_weekday(date.weekday().num_days_from_monday() as usize).into(), false),
        _ => (formatted_due_date(date), false),
    })
}

fn formatted_due_date(date: NaiveDate) -> String {
    match i18n::lang() {
        i18n::Lang::En => date.format("%-d/%-m").to_string(),
        i18n::Lang::De => date.format("%-d.%-m.").to_string(),
    }
}

/// "vor 3 Minuten" style ages for comments and cards.
pub fn ago(at: Option<&str>) -> Option<String> {
    let at = crate::api::parse_time(at?)?;
    let minutes = (chrono::Utc::now() - at).num_minutes().max(0);
    Some(match minutes {
        0 => i18n::messages::dates_just_now().into(),
        1..=59 => i18n::messages::desktop_dates_minutes_ago(minutes),
        60..=1439 => i18n::messages::desktop_dates_hours_ago(minutes / 60),
        1440..=2879 => i18n::messages::desktop_dates_yesterday_lower().into(),
        _ => i18n::messages::desktop_dates_days_ago(minutes / 1440),
    })
}

fn today(state: &mut State) {
    state.model.show(Screen::Today);
}
fn inbox_scene(state: &mut State) {
    state.model.show(Screen::Inbox);
}
fn backlog(state: &mut State) {
    state.model.show(Screen::Backlog);
}
fn pinnwand(state: &mut State) {
    state.model.show(Screen::Pinnwand);
}
fn project(state: &mut State) {
    state.model.show_project("farnquadrat");
}
fn alle(state: &mut State) {
    state.model.show(Screen::Alle);
}
fn board(state: &mut State) {
    state.model.show(Screen::Alle);
    state.model.board = true;
}
fn team(state: &mut State) {
    state.model.show(Screen::Team);
}
fn verlauf(state: &mut State) {
    state.show(Screen::Verlauf, &mut Tx::default());
}
fn wiki(state: &mut State) {
    state.show(Screen::Wiki, &mut Tx::default());
}
fn composer(state: &mut State) {
    state.composer = true;
}
fn palette(state: &mut State) {
    state.open_palette(&mut Tx::default());
    if let Some(palette) = &mut state.palette {
        palette.query.text = "pilot".into();
    }
    state.search();
}
/// The made-up team of the Inbox scenes (`mock::inbox::fragen`), for screenshots that leave
/// the repository: every name on screen is invented.
fn team_scene(state: &mut State) {
    use crate::api::Api;
    if let Some(mock) = &mut state.mock {
        crate::mock::inbox::fragen(mock);
        if let Ok(snapshot) = mock.snapshot() {
            state.model.replace(snapshot);
        }
    }
}
fn detail(state: &mut State) {
    if let Some(task) = state.model.tasks().first().map(|t| (*t).clone()) {
        state.open_panel(task, &mut Tx::default());
    }
}
fn picker(state: &mut State) {
    state.model.show(Screen::Inbox);
    state.assume_presented();
    // The first card that can be handed on, on top.
    let pass = crate::card::Run::Task(crate::api::InboxAction::Pass(None));
    let card = state.model.inbox().into_iter().find(|card| state.card_options(card).iter().any(|o| o.run == pass)).map(|c| c.id.clone());
    if let Some(id) = card {
        state.bring_card(&id);
        state.assume_presented();
    }
    let index = state.card().and_then(|card| state.card_options(card).iter().position(|o| o.run == pass));
    if let Some(index) = index {
        state.inbox_option(index, &mut Tx::default());
    }
}
fn open_num(state: &mut State, num: u32) {
    if let Some(task) = state.model.data.as_ref().and_then(|d| d.tasks.iter().find(|t| t.num == num)).cloned() {
        state.open_panel(task, &mut Tx::default());
    }
}
fn setup(state: &mut State) {
    state.mock = None;
    state.config = None;
    state.model.data = None;
}

fn empty_workspace(state: &mut State) {
    use crate::api::{Api, Snapshot};
    if let Some(mock) = &mut state.mock {
        let data = &mut mock.data;
        let mut me = data.me.clone();
        me.workspace_language = Some("en".into());
        *data = Snapshot { actors: vec![me.clone()], me, ..Snapshot::default() };
        let snapshot = mock.snapshot();
        state.snapshot(snapshot);
    }
}

pub const SCENES: &[(&str, fn(&mut State))] = &[
    ("today", today),
    ("empty-workspace", empty_workspace),
    ("inbox", inbox_scene),
    ("backlog", backlog),
    ("pinnwand", pinnwand),
    ("project", project),
    ("alle", alle),
    ("board", board),
    ("team", team),
    ("verlauf", verlauf),
    ("wiki", wiki),
    ("composer", composer),
    ("palette", palette),
    ("detail", detail),
    ("detail-short-link", |state| {
        use crate::api::Api;
        if let Some(mock) = &mut state.mock {
            if let Some(task) = mock.data.tasks.iter_mut().find(|task| task.num == 51) {
                task.title = messages::desktop_app_handoff().into();
            }
            if let Ok(snapshot) = mock.snapshot() {
                state.model.replace(snapshot);
            }
        }
        open_num(state, 48);
    }),
    ("picker", picker),
    ("setup", setup),
    ("agents", |s| s.show(Screen::Agents, &mut Tx::default())),
    ("team-invites", |s| s.show(Screen::Team, &mut Tx::default())),
    ("detail-runner", |s| open_num(s, 51)),
    ("detail-waiting", |s| open_num(s, 47)),
    ("settings", |s| s.open_settings(&mut Tx::default())),
    ("projects", |s| s.show(Screen::Projects, &mut Tx::default())),
    ("graph", |s| s.show_alle_graph(&mut Tx::default())),
    ("timeline", |s| {
        let tx = &mut Tx::default();
        s.show_project("farnquadrat", tx);
        s.show_project_tab(projects::Tab::Timeline, tx);
    }),
    ("transcript", capture::scene),
    ("transcript-paste", capture::paste_scene),
    ("table", list_tools::table_scene),
    ("trash", list_tools::trash_scene),
    ("help", shell::help_scene),
    ("update-ready", |s| {
        s.update.version = Some("1.0.0".into());
        s.update.status = crate::update::Status::Ready;
    }),
    ("update-restarting", |s| {
        s.show(Screen::Projects, &mut Tx::default());
        s.update.version = Some("1.0.0".into());
        s.update.status = crate::update::Status::Restarting;
    }),
    ("detail-team", |s| { team_scene(s); detail(s) }),
    ("composer-team", |s| { team_scene(s); composer(s) }),
    ("schluessel", keys::scenes::page),
    ("schluessel-pending", keys::scenes::pending_write),
    ("schluessel-key", keys::scenes::key),
    ("schluessel-sammlung", keys::scenes::bundle),
    ("schluessel-neu", keys::scenes::add),
    ("schluessel-env", keys::scenes::env),
    ("schluessel-viele", keys::scenes::many),
    ("wiki-page", wiki::scenes::page),
    ("wiki-formatting", wiki::scenes::formatting),
    ("wiki-memory-long", wiki::scenes::memory_long),
    ("wiki-edit", wiki::scenes::editing),
    ("wiki-slash", wiki::scenes::slash),
    ("wiki-versions", wiki::scenes::versions),
    ("wiki-conflict", wiki::scenes::conflict),
    ("wiki-empty", wiki::scenes::empty),
    ("ideas", ideas::scenes::wand),
    ("ideas-pipeline", ideas::scenes::pipeline),
    ("ideas-matrix", ideas::scenes::matrix),
    ("ideas-experiments", ideas::scenes::experiments),
    ("ideas-archive", ideas::scenes::archive),
    ("ideas-playbooks", ideas::scenes::playbooks),
    ("ideas-detail", ideas::scenes::detail),
    ("ideas-empty", ideas::scenes::empty),
    ("ideas-error", ideas::scenes::error),
    ("ideas-quick", ideas::scenes::quick),
    ("ideas-decision", ideas::scenes::decision),
    ("ideas-inbox", ideas::scenes::inbox),
    ("ideas-off", ideas::scenes::off),
    ("ideas-start", ideas::scenes::start),
    ("ideas-prototype-start", ideas::scenes::prototype_start),
    ("asse", asse::scene_overview),
    ("asse-produkte", asse::scene_produkte),
    ("asse-kontakte", asse::scene_kontakte),
    ("asse-hebel", asse::scene_hebel),
    ("asse-matrix", asse::scene_matrix),
    ("asse-erfolge", asse::scene_erfolge),
    ("heute-routinen", asse::scene_routinen),
    ("asse-detail", asse::scene_detail),
    ("asse-empty", asse::scene_empty),
    ("asse-error", asse::scene_error),
    ("wiki-memory", wiki::scenes::memory),
    ("wiki-playbook", wiki::scenes::playbook),
    ("wiki-agent-draft", wiki::scenes::agent_draft),
    ("wiki-archive-view", wiki::scenes::archive),
    ("wiki-archived", wiki::scenes::archived),
    ("wiki-import-view", wiki::scenes::import),
    ("zeit-day", time::scene_day),
    ("zeit-week", time::scene_week),
    ("zeit-calendar", time::scene_calendar),
    ("zeit-report", time::scene_report),
    ("zeit-team", time::scene_team),
    ("zeit-billing", time::scene_billing),
    ("zeit-settings", time::scene_settings),
    ("zeit-timer", time::scene_timer),
    ("zeit-empty", time::scene_empty),
    ("zeit-error", time::scene_error),
    ("zeit-member", time::scene_member),
    ("zeit-inbox", time::scene_inbox),
    ("zeit-off", time::scene_off),
    ("inbox-fragen", inbox_cards::scenes::question),
    ("inbox-shared-handoff", inbox_cards::scenes::shared_handoff),
    ("inbox-open", inbox_cards::scenes::opened),
    ("inbox-antwort", inbox_cards::scenes::answered),
    ("inbox-notiert", inbox_cards::scenes::notiert),
    ("inbox-klaeren", inbox_cards::scenes::clarify),
    ("inbox-unvollstaendig", inbox_cards::scenes::incomplete),
    ("inbox-zugang", inbox_cards::scenes::credential),
    ("inbox-absender", inbox_cards::scenes::senders),
    ("inbox-stapel", inbox_cards::scenes::stapel),
    ("inbox-burst", inbox_cards::scenes::burst),
    ("inbox-schluessel", inbox_cards::scenes::keys),
    ("inbox-digest", inbox_cards::scenes::digest),
    ("inbox-stapel-notiert", inbox_cards::scenes::stapel_notiert),
    ("inbox-morgen", inbox_cards::scenes::morgen),
    ("inbox-morgen-notiert", inbox_cards::scenes::morgen_notiert),
    ("inbox-annahme", inbox_cards::scenes::annahme),
    ("inbox-annahme-notiert", inbox_cards::scenes::annahme_notiert),
    ("inbox-annahme-link", inbox_cards::scenes::annahme_link),
    ("inbox-annahme-erledigt", inbox_cards::scenes::annahme_settled),
    ("inbox-annahme-schluessel", inbox_cards::scenes::annahme_key_link),
    ("inbox-annahme-offen", inbox_cards::scenes::annahme_unloaded),
    ("inbox-annahme-abgelaufen", inbox_cards::scenes::annahme_expired),
    ("inbox-annahme-fremd", inbox_cards::scenes::annahme_read_only),
    ("meetings", meetings::scenes::list),
    ("meeting", meetings::scenes::one),
    ("meeting-fragen", meetings::scenes::asking),
    ("inbox-meeting", meetings::scenes::card),
    ("inbox-meeting-offen", meetings::scenes::card_opened),
    ("inbox-meeting-fragen", meetings::scenes::card_asking),
    ("settings-meetings", meetings::scenes::settings),
    ("transcript-meeting", meetings::scenes::transcript),
    ("agents-uebergaben", meetings::scenes::handoffs),
];

/// The window's backdrop: system material where the OS draws one, otherwise painted light.
pub fn window(state: &State, look: Look, root: El) -> El {
    let art = state.art.as_ref();
    let root = if crate::glass() && look.vibrancy {
        root.fill(ink()).system_material(rune::SystemMaterial::Glass)
    } else if look.vibrancy {
        root.fill(hex("#05060d").alpha(0.5))
    } else {
        root.fill(ink())
    };
    root.children(theme::backdrop(art, !look.vibrancy))
}

pub fn root(state: &State, cx: &mut Cx<State>) -> El {
    let look = Look::of(state, cx);
    let insets = cx.chrome_insets();
    if state.onboarding() {
        return file_drop::Place::Refuse.target(sheets::sign_in(state, look, insets)).children(
            update::notice(state).map(|notice| notice.pin(None, Some(56.0), Some(18.0), None).max_w(320.0)),
        ).children(state.error.as_deref().map(|message| toast(message, look)));
    }
    let body = if state.model.data.is_none() {
        let status = match state.sync_error.as_ref() {
            Some(error) if error.code == "invalid_response" => {
                messages::desktop_app_snapshot_unreadable()
            }
            Some(_) => messages::desktop_app_connection_failed(),
            None => messages::desktop_app_connecting(),
        };
        col()
            .key("connecting")
            .grow(1.0)
            .w_full()
            .justify_center()
            .items_center()
            .gap(12.0)
            .child(theme::wordmark(state.art.as_ref(), 180.0))
            .child(label(
                status,
                LEDE,
                text_2(),
            ))
    } else {
        match state.model.screen {
            Screen::Inbox => inbox::view(state, look, cx.window_size()),
            Screen::Team => pages::team(state, look),
            Screen::Verlauf => history::verlauf(state, look),
            Screen::Wiki => wiki::view(state, look, cx),
            Screen::Agents => agents::view(state, look),
            Screen::Keys => keys::view(state, look),
            Screen::Meetings => meetings::view(state, look, cx.window_size()),
            Screen::Projects => projects::index(state, look),
            Screen::Project => projects::view(state, look, cx.window_size().0),
            Screen::Ideen => ideas::view(state, look, cx.window_size().0),
            Screen::Asse => asse::view(state, look, cx),
            Screen::Zeit => time::view(state, look),
            _ => lists::view(state, look, cx.window_size().0),
        }
    };
    let top = insets.height.max(18.0);
    let mut main = smoke(
        col()
            .key("main")
            .grow(1.0)
            .min_w(0.0)
            .h_full(),
        look.vibrancy,
    )
    .child(
        el().pin(Some(0.0), Some(0.0), Some(insets.trailing), None)
            .h(top)
            .window_drag(),
    )
    .child(el().h(top).w_full())
    .children(if state.settings.is_none() {
        update::notice(state).map(|notice| row().w_full().justify_end().px(28.0).pb(8.0)
            .child(notice.max_w(320.0).items_end()))
    } else { None })
    .child(match state.model.screen {
        Screen::Today | Screen::Meetings if state.model.data.is_some() => file_drop::Place::Transcript.target(body),
        Screen::Keys if state.model.data.is_some() => file_drop::Place::Keys.target(body),
        _ => body,
    });
    // The pill floats over task lists only; the board, Wiki, Team and Verlauf use the rail's entry.
    if state.model.data.is_some() && state.model.floats_pill() && !state.graph_active()
        && (state.model.screen != Screen::Project || state.projects.tab == projects::Tab::Tasks)
    {
        main = main.child(pill(state, look));
    }
    if (state.model.screen.lists_tasks() || state.model.screen == Screen::Team)
        && state.panel.is_none()
        && !state.lists.selection.ids.is_empty()
        && !state.heute_routines_shown()
        && !state.graph_active()
        && (state.model.screen != Screen::Project || state.projects.tab == projects::Tab::Tasks)
    {
        main = main.children(context::selection_bar(state));
    }
    let mut root = window(state, look, el().key("zack").w_full().h_full()).child(
        row()
            .w_full()
            .h_full()
            .child(rail(state, look, insets))
            .child(main),
    );
    let mut overlays = Vec::new();
    if state.model.screen == Screen::Wiki && state.model.data.is_some() {
        overlays.extend(wiki::overlays(state, look, cx));
    }
    if state.model.data.is_some() {
        overlays.extend(asse::overlays(state, look, cx));
    }
    if let Some(panel) = &state.panel {
        overlays.push(panel::view(state, panel, look, insets, cx.window_size().0));
        overlays.extend(panel::discard_dialog(panel, look));
    }
    if state.composer {
        overlays.push(sheets::composer(state, look));
    }
    if let Some(form) = state.capture.form.as_ref().filter(|_| state.capture.visible) {
        overlays.push(capture::dialog(state, form, look, cx));
    }
    if state.model.data.is_some() {
        overlays.extend(asse::modal_overlays(state, look));
    }
    if let Some(picker) = &state.picker {
        overlays.push(sheets::picker(state, picker, look));
    }
    if let Some(settings) = &state.settings {
        overlays.push(settings::view(state, settings, look, cx.window_size().1));
    }
    overlays.extend(projects::editor(state, look));
    overlays.extend(history::revert_dialog(state, look));
    overlays.extend(graph::editor(state, look));
    overlays.extend(idea_dialogs::overlays(state, look, cx.window_size()));
    overlays.extend(time::overlays(state, look));
    overlays.extend(keys::overlays(state, look));
    if state.shell.help {
        overlays.push(shell::help(state, look, cx.window_size()));
    }
    if let Some(palette) = &state.palette {
        overlays.push(sheets::palette(state, palette, look, cx.window_size().0));
    }
    let top_toasts = col().key("capture-toasts").transition(Transition::none()).pin(None, Some(18.0), Some(18.0), None)
        .items_end().gap(6.0).children(memo::created(state)).child(capture::toasts(state));
    let sync_error = state.sync_error.as_ref().map(crate::api::ApiError::one_line);
    let error = state.error.as_ref().or(sync_error.as_ref());
    let error = if state.wiki_exit_waiting_for_uploads() {
        Some(error_toast(messages::desktop_app_adding_file_links(), look, true))
    } else {
        error.map(|message| toast(message, look))
    };
    let toasts = [Some(top_toasts), activity_toast(state, cx), error]
        .into_iter().flatten();
    if let Some(top) = overlays.last_mut().filter(|top| top.key_ref().is_none()) {
        top.set_key("context-modal-scope");
    }
    let scope = overlays.last().and_then(El::key_ref);
    *state.menu_scope.borrow_mut() = scope.map(str::to_owned);
    let menu = context::view(state, cx, scope);
    if let Some(top) = overlays.pop() {
        root = root.children(overlays).child(top.children(toasts));
    } else {
        root = root.children(toasts);
    }
    file_drop::Place::Refuse.target(root)
        .on_escape(State::page_escape)
        .children(file_drop::hint(state, look))
        .children(menu)
}

/// The floating "Neue Aufgabe" pill at the bottom of the work surface.
fn pill(state: &State, look: Look) -> El {
    let mut pill = float(
        row()
            .key("new-task")
            .role("button")
            .label(messages::desktop_app_new_task())
            .focusable(true)
            .press_on_return()
            .h(52.0)
            .pl(8.0)
            .pr(12.0)
            .gap(14.0)
            .center_y()
            .radius(999.0)
            .press_scale(0.97)
            .motion(rune::tok::motion::SNAPPY)
            .focus_ring(2.0, 3.0, strom().alpha(0.8))
            .on_press_tx(|state: &mut State, tx: &mut Tx| {
                state.play_user_sound(crate::preferences::Sound::Press);
                state.open_composer(tx);
            }),
        look.blur,
    )
    .child(theme::orb(state.art.as_ref(), 36.0).child(icon(&icons::PLUS, 18.0, on_chrome())))
    .w(420.0)
    .child(label(messages::desktop_app_new_task(), LEDE, text_1()).grow(1.0))
    .child(keycap("C"));
    if !look.reduced && !state.composer {
        pill = pill.transition(Transition::offset(0.0, 16.0).combined(Transition::opacity()));
    }
    row()
        .pin(Some(0.0), None, Some(0.0), Some(18.0))
        .justify_center()
        .child(pill)
}

fn toast(message: &str, look: Look) -> El {
    error_toast(message, look, false)
}

fn error_toast(message: &str, look: Look, upload_exit: bool) -> El {
    let mut toast = floating_overlay(
        row()
            .key("error")
            .role("status")
            .max_w(560.0)
            .min_h(40.0)
            .px(16.0)
            .py(10.0)
            .gap(10.0)
            .center_y()
            .radius(16.0),
    )
    .child(bead(glut(), 8.0))
    .child(label(message, META, text_1()).wrap().min_w(0.0).shrink())
    .children(upload_exit.then(|| ghost(
        "wiki-exit-without-links", messages::desktop_app_continue_without_links(), None, State::wiki_allow_exit_without_uploads,
    )));
    if !look.reduced {
        toast = sheets::overlay_motion(toast, look, Transition::offset(0.0, 10.0));
    }
    overlay_fade(row())
        .pin(Some(0.0), None, Some(0.0), Some(84.0))
        .justify_center()
        .child(toast)
}

fn nav_item(state: &State, screen: Screen, active: bool, badge: Option<usize>) -> El {
    let caption = screen.label();
    let mut item = row()
        .key(format!("nav-{}", screen.key()))
        .role("button")
        .label(caption)
        .a11y_selected(active)
        .focusable(true)
        .press_on_return()
        .w_full()
        .h(32.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(12.0)
        .hover_fill(fill_1())
        .press_scale(0.98)
        .motion(rune::tok::motion::SNAPPY)
        .focus_ring(2.0, 1.0, strom().alpha(0.7))
        .on_press_tx(move |state: &mut State, tx| state.show(screen, tx))
        .child(icon(label_for(screen), 16.0, if active { text_1() } else { text_2() }))
        .child(label(caption, if active { STRONG } else { BODY }, text_1()).grow(1.0));
    if active {
        item = lit(item.fill(contrast().alpha(0.06)));
    }
    if let Some(count) = badge.filter(|n| *n > 0) {
        item = item.child(
            el().min_w(20.0)
                .h(20.0)
                .px(6.0)
                .center()
                .radius(999.0)
                .apply(|e| theme::chrome_drop(e, "#c3ccdc", 8.0, 0.45))
                .child(label(count.to_string(), TextStyle::new(11.5, 650.0).mono(), on_chrome())),
        );
    }
    if let Some(id) = crate::keys::nav_id(screen) {
        item = item.help(crate::keys::hint(id));
    }
    task_drag::nav_target(item, state, screen)
}

use rune::TextStyle;

fn rail(state: &State, look: Look, insets: rune::ChromeInsets) -> El {
    if state.shell.compact {
        return shell::compact_rail(state, look, insets);
    }
    let art = state.art.as_ref();
    let band = insets.height.max(0.0);
    let lead = (insets.leading + 10.0).max(18.0);
    let top = if band > 0.0 {
        row()
            .w_full()
            .h(band.max(TITLEBAR))
            .pl(lead)
            .pr(12.0)
            .center_y()
            .window_drag()
            .child(theme::wordmark(art, if insets.leading > 0.0 { 104.0 } else { 124.0 }))
    } else {
        row()
            .w_full()
            .h(64.0)
            .px(18.0)
            .center_y()
            .child(theme::wordmark(art, 124.0))
    };
    let top = top.child(el().grow(1.0)).child(round(
        "rail-toggle", crate::i18n::messages::rail_collapse(), &icons::SIDEBAR, State::toggle_rail,
    ));
    let search = row()
        .key("search")
        .role("button")
        .label(crate::i18n::messages::shell_search())
        .focusable(true)
        .press_on_return()
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(9.0)
        .center_y()
        .radius(12.0)
        .fill(shade(0.28))
        .border(1.0, line())
        .hover_border(line_strong())
        .focus_ring(2.0, 1.0, strom().alpha(0.7))
        .on_press_tx(State::open_palette)
        .child(icon(&icons::SEARCH, 15.0, text_3()))
        .child(label(crate::i18n::messages::shell_search(), BODY, text_3()).grow(1.0))
        .child(shortcut_keys());
    let data = state.model.data.as_ref();
    let screen = state.model.screen;
    // "Neue Aufgabe" lives in the rail on every screen, as on the web; list screens add the
    // floating pill over their rows.
    let new_task = row()
        .key("rail-new-task")
        .role("button")
        .label(crate::i18n::messages::shell_new_task())
        .focusable(true)
        .press_on_return()
        .w_full()
        .h(32.0)
        .pl(5.0)
        .pr(8.0)
        .gap(10.0)
        .center_y()
        .radius(12.0)
        .hover_fill(fill_1())
        .press_scale(0.98)
        .motion(rune::tok::motion::SNAPPY)
        .focus_ring(2.0, 1.0, strom().alpha(0.7))
        .on_press_tx(|state: &mut State, tx: &mut Tx| {
            state.play_user_sound(crate::preferences::Sound::Press);
            state.open_composer(tx);
        })
        .child(theme::orb(art, 22.0).child(icon(&icons::PLUS, 12.0, on_chrome())))
        .child(label(crate::i18n::messages::shell_new_task(), BODY, text_1()).grow(1.0))
        .child(keycap("C"));
    let mut nav = col().w_full().gap(2.0).child(new_task);
    for item in Screen::NAV.into_iter().filter(|item| state.screen_visible(*item)) {
        let badge = (item == Screen::Inbox).then(|| state.model.waiting());
        nav = nav.child(nav_item(state, item, screen == item, badge));
    }
    nav = nav.child(row().w_full().center_y()
        .child(nav_item(state, Screen::Projects, screen == Screen::Projects, None).grow(1.0).min_w(0.0))
        .children(data.map(|_| round("rail-new-project", crate::i18n::messages::shell_new_project(), &icons::PLUS, State::new_project_from_rail))));
    let mut projects = col().w_full().gap(1.0);
    if let Some(data) = data {
        for (tier, title) in [("firma", crate::i18n::messages::labels_tier_company()), ("produkt", crate::i18n::messages::labels_tier_products()), ("beratung", crate::i18n::messages::labels_tier_consulting())] {
            let roots: Vec<_> = data
                .projects
                .iter()
                .filter(|p| projects::is_root(data, p) && p.tier.as_deref().unwrap_or("produkt") == tier)
                .collect();
            if roots.is_empty() {
                continue;
            }
            projects = projects.child(
                label(title, EYEBROW, text_3())
                    .pl(10.0)
                    .pt(12.0)
                    .pb(4.0),
            );
            for project in roots {
                projects = projects.child(project_item(state, project, false));
                for child in data
                    .projects
                    .iter()
                    .filter(|p| p.parent_id.as_deref() == Some(project.id.as_str()))
                {
                    projects = projects.child(project_item(state, child, true));
                }
            }
        }
    }
    let mut more = col()
        .w_full().min_h(0.0).shrink()
        .px(12.0).pt(6.0).pb(6.0).gap(2.0)
        .scroll(rune::ScrollSpec { stick_bottom: false });
    for item in Screen::MORE.into_iter().filter(|item| *item != Screen::Projects && state.screen_visible(*item)) {
        more = more.child(nav_item(state, item, screen == item, None));
    }
    // The project tree scrolls between the nav groups. In a short window the lower group can
    // also scroll, keeping the timer and account controls within reach.
    let tree = col()
        .key("rail-projects")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .shrink()
        .px(12.0)
        .pb(6.0)
        .scroll(rune::ScrollSpec { stick_bottom: false })
        .scroll_edge_fade(24.0)
        .child(projects);
    let mut rail = clear(
        col().key("rail").w(RAIL).min_w(RAIL).h_full(),
        look.vibrancy,
    )
    .child(top.key("rail-top"))
    .child(col().key("rail-search").w_full().px(12.0).pb(10.0).child(search))
    .child(col().key("rail-nav").w_full().px(12.0).child(nav))
    .child(tree)
    .child(more.key("rail-more"))
    .children(state.time_on().then(|| col().key("rail-timer").w_full().px(12.0).pb(6.0).child(time::shell_timer(state))));
    if let Some(user) = data.map(|d| &d.me) {
        let account = row().key("settings-open").role("button").label(crate::i18n::messages::shell_settings())
            .help(crate::i18n::messages::shell_settings()).focusable(true).press_on_return()
            .grow(1.0).min_w(0.0).gap(8.0).center_y().radius(10.0)
            .hover_fill(fill_1()).focus_ring(2.0, 3.0, strom().alpha(0.7))
            .on_press_tx(State::open_settings)
            .child(theme::avatar(Some(user), 34.0))
            .child(col().grow(1.0).min_w(0.0)
                .child(label(&user.name, STRONG, text_1()).truncate())
                .child(label(format!("@{}", user.handle), META, text_2()).truncate()))
            .child(icon(&icons::SETTINGS, 15.0, text_2()));
        let mut footer = row().key("rail-account").w_full().h(60.0).px(16.0).gap(8.0)
            .center_y().child(account);
        if state.config.is_some() {
            footer = if state.auth_busy() {
                footer.child(label("…", META, text_3()).role("status"))
            } else {
                footer.child(round("sign-out", crate::i18n::messages::shell_sign_out(), &icons::LOGOUT, |s: &mut State, tx| s.sign_out(tx)))
            };
        }
        rail = rail.child(footer);
        if state.config.is_some() && state.sign_in.local_sign_out_available {
            rail = rail.child(
                col()
                    .w_full()
                    .px(16.0)
                    .pb(12.0)
                    .gap(6.0)
                    .child(
                        label(
                            crate::i18n::messages::shell_revoke_failed(),
                            META,
                            text_2(),
                        )
                        .wrap(),
                    )
                    .child(ghost("sign-out-local", crate::i18n::messages::shell_sign_out_locally(), None, |s: &mut State, tx| {
                        s.sign_out_locally(tx)
                    })),
            );
        }
    }
    rail
}

pub fn shortcut_keys() -> El {
    row()
        .gap(3.0)
        .child(keycap(theme::mod_key()))
        .child(keycap("K"))
}

fn project_item(state: &State, project: &crate::api::Project, child: bool) -> El {
    let active = state.model.screen == Screen::Project
        && state.model.project.as_deref() == Some(project.slug.as_str());
    let slug = project.slug.clone();
    let hue = project_hue(state.model.data.as_ref(), project);
    let mut item = row()
        .key(format!("project-{}", project.slug))
        .role("button")
        .label(&project.name)
        .a11y_selected(active)
        .focusable(true)
        .press_on_return()
        .w_full()
        .h(30.0)
        .pl(if child { 34.0 } else { 14.0 })
        .pr(10.0)
        .gap(11.0)
        .center_y()
        .radius(12.0)
        .hover_fill(fill_1())
        .press_scale(0.98)
        .motion(rune::tok::motion::SNAPPY)
        .focus_ring(2.0, 1.0, strom().alpha(0.7))
        .on_press_tx(move |state: &mut State, tx| state.show_project(&slug, tx));
    if !child {
        item = item.child(bead(hue, 7.0));
    }
    item = item.child(
        label(&project.name, if child { META } else { BODY }, if child { text_2() } else { text_1() })
            .grow(1.0)
            .truncate(),
    );
    if active {
        item = lit(item.fill(contrast().alpha(0.06)));
    }
    let item = task_drag::target(item, state, task_drag::Target::project(project));
    projects::context_menu(item, project)
}

/// The header every page shares: a large title, a line under it and what sits on the right.
pub fn header(title: &str, lede: Option<String>, right: Option<El>) -> El {
    let mut left = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(label(title, PAGE, text_1()).truncate());
    if let Some(lede) = lede {
        left = left.child(label(lede, LEDE, text_2()).w_full().wrap());
    }
    row()
        .w_full()
        .px(16.0)
        .pb(18.0)
        .gap(16.0)
        .items_end()
        .child(left)
        .children(right)
}

pub fn browser_button() -> El {
    round("open-browser", messages::desktop_app_open_in_browser(), &icons::EXTERNAL, State::open_in_browser)
}

/// Anchor action feedback at the lower right, clear of page headings and their actions.
fn activity_toast(state: &State, cx: &Cx<State>) -> Option<El> {
    let (caption, undo) = state.activity.notice.as_ref()?;
    let mut bottom = 18.0_f32;
    let toast_left = cx.layout_with("activity-toast", |[x, _, _, _]| x);
    for control in ["new-task", "selection-bar"] {
        if let Some([right, top]) = cx.layout_with(control, |[x, y, w, _]| [x + w, y])
            && toast_left.is_none_or(|left| left < right + 8.0)
        {
            bottom = bottom.max(cx.window_size().1 - top + 8.0);
        }
    }
    Some(
        row()
            .pin(None, None, Some(18.0), Some(bottom))
            .child(floating_overlay(
                row().key("activity-toast").role("status").max_w(440.0)
                    .padding(10.0).gap(8.0).center_y().radius(16.0)
                    .child(label(caption, META_STRONG, text_1()).wrap())
                    .children((*undo).then(|| ghost("activity-undo", messages::desktop_app_undo(), None, State::undo_last))),
            )),
    )
}
