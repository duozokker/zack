use crate::i18n::messages;
use crate::{
    DraftId, State, Submitted, draft_changed,
    api::{
        self, ApiError, Edit, Loaded, Page,
        time::*,
    },
    state::Screen,
};
use chrono::{DateTime, Utc};
use rune::{FileDialogOptions, Key, KeyEvent, TextEdit, Tx, WakeKey};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::Ordering,
        mpsc::{self, Receiver},
    },
};

const TIMER_WAKE: WakeKey = WakeKey::new(71);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    MeineZeit,
    Team,
    Abrechnung,
    Auswertung,
}

impl Tab {
    pub fn label(self) -> &'static str {
        match self {
            Self::MeineZeit => messages::desktop_time_my_time(),
            Self::Team => messages::nav_team(),
            Self::Abrechnung => messages::desktop_time_billing(),
            Self::Auswertung => messages::desktop_time_report(),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::MeineZeit => "meine-zeit",
            Self::Team => "team",
            Self::Abrechnung => "abrechnung",
            Self::Auswertung => "auswertung",
        }
    }

    pub fn owner_only(self) -> bool {
        matches!(self, Self::Team | Self::Abrechnung)
    }

    pub fn visible(owner: bool) -> Vec<Self> {
        if owner {
            vec![Self::MeineZeit, Self::Team, Self::Abrechnung, Self::Auswertung]
        } else {
            vec![Self::MeineZeit, Self::Auswertung]
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ZeitLayout {
    #[default]
    Liste,
    Raster,
    Kalender,
}

impl ZeitLayout {
    pub fn label(self) -> &'static str {
        match self {
            Self::Liste => messages::desktop_time_list(),
            Self::Raster => messages::desktop_time_grid(),
            Self::Kalender => messages::desktop_time_calendar(),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Liste => "liste",
            Self::Raster => "raster",
            Self::Kalender => "kalender",
        }
    }

    pub const ALL: [Self; 3] = [Self::Liste, Self::Raster, Self::Kalender];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZeitCapsule {
    pub key: String,
    pub favourite_id: Option<String>,
    pub entry_id: Option<String>,
    pub task: Option<u32>,
    pub project: Option<String>,
    pub description: String,
    pub label: String,
    pub project_name: Option<String>,
    pub client_name: Option<String>,
    pub pinned: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineMatch {
    Task {
        num: u32,
        title: String,
        project_slug: Option<String>,
        project_name: Option<String>,
        client_name: Option<String>,
    },
    Project {
        slug: String,
        name: String,
        client_name: Option<String>,
    },
}

/// A row under the line while typing.
#[derive(Clone, Debug)]
pub enum LineRow {
    /// One of `time.parse`'s `choices`; `input` goes to `time.start` (or `time.add`) unchanged.
    Choice {
        kind: String,
        label: String,
        detail: String,
        input: serde_json::Value,
        add: bool,
    },
    Local(LineMatch),
}

pub struct TooLongDialog {
    pub entry: TimeEntry,
    baseline: String,
    pub end_hm: TextEdit,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BulkPopup {
    Project,
    Description,
}

pub struct CopyDayState {
    pub entry: TimeEntry,
    baseline: String,
    pub date: TextEdit,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct TimerClock {
    pub server_ms: i64,
    pub received_clock: f64,
}

impl TimerClock {
    pub fn now_ms(self, clock: f64) -> i64 {
        self.server_ms + ((clock - self.received_clock) * 1000.0).round() as i64
    }
}

#[derive(Clone, Debug, Default)]
pub struct TaskChoiceValue {
    pub project: Option<String>,
    pub task: Option<u32>,
    pub label: String,
}

#[derive(Default)]
pub struct TaskChoiceState {
    pub value: Option<TaskChoiceValue>,
    pub query: TextEdit,
    pub searched: String,
    pub hits: Vec<api::TaskHit>,
    pub selected: usize,
    pub open: bool,
}

impl TaskChoiceState {
    pub fn clear(&mut self) {
        self.value = None;
        self.query.clear();
        self.searched.clear();
        self.hits.clear();
        self.selected = 0;
        self.open = false;
    }

    pub fn from_task(num: u32, title: String, project: Option<String>) -> Self {
        Self {
            value: Some(TaskChoiceValue {
                project,
                task: Some(num),
                label: title,
            }),
            ..Self::default()
        }
    }
}

#[derive(Default)]
pub struct QuickStartForm {
    pub line: TextEdit,
}

#[derive(Clone, Debug)]
pub enum PendingTimerAction {
    Stop { entry: TimeEntry },
    Switch { entry: TimeEntry, edit: TimeEdit },
}

pub struct StopDescForm {
    pub action: PendingTimerAction,
    pub description: TextEdit,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EntryMode {
    #[default]
    Duration,
    Interval,
}

#[derive(Clone, Debug, Default)]
pub struct EntrySeed {
    pub project: Option<String>,
    pub task: Option<u32>,
    pub task_title: Option<String>,
    pub date: Option<String>,
    pub start: Option<String>,
    pub end: Option<String>,
    pub start_instant: Option<String>,
    pub end_instant: Option<String>,
    pub description: Option<String>,
    pub actor: Option<String>,
    pub billable: Option<bool>,
    pub duration: Option<String>,
}

pub struct EntryFormState {
    pub editing: Option<TimeEntry>,
    #[allow(dead_code)]
    pub modal: bool,
    pub mode: EntryMode,
    pub day: TextEdit,
    pub duration: TextEdit,
    pub start: TextEdit,
    pub end: TextEdit,
    pub project: Option<String>,
    pub task: TaskChoiceState,
    pub description: TextEdit,
    pub billable: Option<bool>,
    pub actor: Option<String>,
    initial_day: String,
    initial_duration: String,
    pub initial_start: String,
    pub initial_end: String,
    pub initial_start_instant: Option<String>,
    pub initial_end_instant: Option<String>,
    pub initial_project: Option<String>,
    pub initial_task: Option<u32>,
    pub initial_description: String,
    pub initial_billable: Option<bool>,
    pub error: Option<String>,
}

impl EntryFormState {
    fn has_draft(&self) -> bool {
        draft_changed(Some(self.description.text.as_str()), self.initial_description.as_str())
            || match self.mode {
                EntryMode::Duration => draft_changed(
                    Some([self.day.text.as_str(), self.duration.text.as_str()]),
                    [self.initial_day.as_str(), self.initial_duration.as_str()],
                ),
                EntryMode::Interval => draft_changed(Some(self.start.text.as_str()), self.initial_start.as_str())
                    || draft_changed(
                        self.editing.as_ref().is_none_or(|entry| entry.ended_at.is_some()).then_some(self.end.text.as_str()),
                        self.initial_end.as_str(),
                    ),
            }
            || draft_changed(self.task.value.is_none().then_some(self.task.query.text.as_str()), "")
    }

    pub fn new(seed: EntrySeed, editing: Option<TimeEntry>, zone: &str, modal: bool) -> Self {
        let initial_day = editing
            .as_ref()
            .map(|e| local_date(&e.started_at, zone))
            .or_else(|| seed.date.clone())
            .unwrap_or_else(|| local_date_utc(Utc::now(), zone));
        let mode = if editing.is_some() || seed.start.is_some() {
            EntryMode::Interval
        } else {
            EntryMode::Duration
        };
        let start_val = editing
            .as_ref()
            .map(|e| local_input(&e.started_at, zone))
            .or_else(|| seed.start.clone())
            .unwrap_or_else(|| format!("{initial_day}T09:00"));
        let end_val = editing
            .as_ref()
            .and_then(|e| e.ended_at.as_deref().map(|t| local_input(t, zone)))
            .or_else(|| seed.end.clone())
            .unwrap_or_else(|| format!("{initial_day}T10:00"));
        let project = editing
            .as_ref()
            .and_then(|e| e.project.as_ref().map(|p| p.slug.clone()))
            .or(seed.project);
        let task_num = editing
            .as_ref()
            .and_then(|e| e.task.as_ref().map(|t| t.num))
            .or(seed.task);
        let task = match task_num {
            Some(num) => {
                let title = editing
                    .as_ref()
                    .and_then(|e| e.task.as_ref().map(|t| t.title.clone()))
                    .or(seed.task_title)
                    .unwrap_or_else(|| format!("Z-{num}"));
                TaskChoiceState::from_task(num, title, project.clone())
            }
            None => TaskChoiceState::default(),
        };
        let desc_val = editing
            .as_ref()
            .map(|e| e.description.clone())
            .or(seed.description)
            .unwrap_or_default();
        let billable = editing.as_ref().map(|e| e.billable).or(seed.billable);
        let mut day = TextEdit::default();
        day.text = initial_day;
        let mut duration = TextEdit::default();
        duration.text = seed.duration.unwrap_or_default();
        let mut start = TextEdit::default();
        start.text = start_val.clone();
        let mut end = TextEdit::default();
        end.text = end_val.clone();
        let mut description = TextEdit::default();
        description.text = desc_val.clone();
        let initial_start_instant = editing
            .as_ref()
            .map(|e| e.started_at.clone())
            .or(seed.start_instant);
        let initial_end_instant = editing
            .as_ref()
            .and_then(|e| e.ended_at.clone())
            .or(seed.end_instant);
        Self {
            editing,
            modal,
            mode,
            initial_day: day.text.clone(),
            initial_duration: duration.text.clone(),
            day,
            duration,
            start,
            end,
            project: project.clone(),
            task,
            description,
            billable,
            actor: seed.actor,
            initial_start: start_val,
            initial_end: end_val,
            initial_start_instant,
            initial_end_instant,
            initial_project: project,
            initial_task: task_num,
            initial_description: desc_val,
            initial_billable: billable,
            error: None,
        }
    }
}

pub struct SplitFormState {
    pub entry: TimeEntry,
    baseline: String,
    pub at: TextEdit,
    pub error: Option<String>,
}

pub struct AddRowFormState {
    pub project: Option<String>,
    pub task: TaskChoiceState,
    pub error: Option<String>,
}

pub struct CellEditState {
    pub row_idx: usize,
    pub col: usize,
    pub row_key: String,
    pub date: String,
    pub project: Option<String>,
    pub task: Option<u32>,
    pub original: String,
    pub input: TextEdit,
    pub error: Option<String>,
}

pub struct WeekReviewState {
    pub actor: String,
    pub week: String,
    pub timesheet: Option<api::Result<Timesheet>>,
    pub audit: Option<api::Result<AuditResult>>,
    pub returning: bool,
    pub note: TextEdit,
}

pub struct FindingDetailState {
    pub finding: Finding,
    pub entries: Option<api::Result<Vec<TimeEntry>>>,
    pub comment: TextEdit,
}

pub struct ReportDrillState {
    pub label: String,
    pub seconds: i64,
    #[allow(dead_code)]
    pub path: Vec<ReportRow>,
    #[allow(dead_code)]
    pub from: String,
    #[allow(dead_code)]
    pub to: String,
    pub entries: Option<api::Result<Vec<TimeEntry>>>,
}

pub struct ReportState {
    pub preset: RangePreset,
    pub custom_from: TextEdit,
    pub custom_to: TextEdit,
    pub groups: Vec<String>,
    pub show_filters: bool,
    pub person: Option<String>,
    pub project: Option<String>,
    pub client: Option<String>,
    pub task: TaskChoiceState,
    pub billable: Option<bool>,
    pub invoiced: Option<bool>,
    pub collapsed: HashSet<String>,
    pub report: Option<api::Result<ReportResult>>,
    pub chart: Option<api::Result<ReportResult>>,
    pub drill: Option<ReportDrillState>,
    pub export_menu: bool,
}

impl Default for ReportState {
    fn default() -> Self {
        Self {
            preset: RangePreset::Week,
            custom_from: TextEdit::default(),
            custom_to: TextEdit::default(),
            groups: vec!["project".into(), "person".into()],
            show_filters: false,
            person: None,
            project: None,
            client: None,
            task: TaskChoiceState::default(),
            billable: None,
            invoiced: None,
            collapsed: HashSet::new(),
            report: None,
            chart: None,
            drill: None,
            export_menu: false,
        }
    }
}

pub struct TeamTimeState {
    pub preset: RangePreset,
    pub custom_from: TextEdit,
    pub custom_to: TextEdit,
    pub overview: Option<api::Result<OverviewResult>>,
    pub audit: Option<api::Result<AuditResult>>,
    pub top_tasks: Option<api::Result<ReportResult>>,
    pub review: Option<WeekReviewState>,
    pub finding: Option<FindingDetailState>,
    pub skipped_approvals: Vec<(String, String)>,
    pub reject_card: Option<TextEdit>,
    pub findings_open: bool,
    /// The week the top approval card shows (`time.week`), keyed by person and week.
    pub card_week: Option<((String, String), Option<api::Result<Timesheet>>)>,
    /// Each pending week's audit: its serious findings and the revision an approval names.
    pub stack_audits: HashMap<(String, String), api::Result<AuditResult>>,
}

impl Default for TeamTimeState {
    fn default() -> Self {
        Self {
            preset: RangePreset::Week,
            custom_from: TextEdit::default(),
            custom_to: TextEdit::default(),
            overview: None,
            audit: None,
            top_tasks: None,
            review: None,
            finding: None,
            skipped_approvals: Vec::new(),
            reject_card: None,
            findings_open: false,
            card_week: None,
            stack_audits: HashMap::new(),
        }
    }
}

/// "Als abgerechnet markieren" for single entries. It names the client and the
/// entries, and the page query they were picked from. Hours and amount come from the
/// server's draft for exactly these ids, never added up here; marking sends that
/// draft's revision, so the server refuses it if anything changed since.
pub struct InvoiceConfirm {
    pub r#ref: String,
    pub ids: Vec<String>,
    pub client: String,
    pub query: ListQuery,
    pub rounded_seconds: i64,
    pub draft: Option<api::Result<InvoiceDraft>>,
}

pub struct BillingState {
    pub preset: RangePreset,
    pub custom_from: TextEdit,
    pub custom_to: TextEdit,
    pub customer: Option<String>,
    pub cursors: Vec<Option<String>>,
    pub selection: HashSet<String>,
    pub amounts: bool,
    pub invoice_ref: TextEdit,
    pub error: Option<String>,
    pub confirmation: Option<InvoiceConfirm>,
    pub checked_entry: Option<String>,
    pub uninvoice_ref: Option<String>,
    pub open_page: Option<api::Result<TimeListPage>>,
    /// The query `open_page` answers (client, range, cursor). A reply for another
    /// query is dropped, so one client's rows never show under another.
    pub open_query: Option<ListQuery>,
    pub invoices: Option<api::Result<Vec<InvoiceSummary>>>,
    pub selected_client: Option<Option<String>>,
    pub show_range: bool,
    pub address_input: TextEdit,
    pub rate_inputs: std::collections::BTreeMap<String, TextEdit>,
    /// `time.invoice_draft` for the opened client, keyed by client id.
    pub draft: Option<(String, api::Result<InvoiceDraft>)>,
    /// What is open per client (`time.report` grouped by client).
    pub open_by_client: Option<api::Result<ReportResult>>,
    /// Picking a client means: bill this. Its open entries get selected once they load.
    pub auto_select: bool,
    /// "Einzelne Leistungen auswählen" is open.
    pub entries_open: bool,
    /// More than one agent: the hand-off button lists them.
    pub agent_menu: bool,
    /// The invoice number typed under the draft.
    pub draft_ref: TextEdit,
    pub draft_error: Option<String>,
    /// The past invoice whose "Aktionen" are open.
    pub invoice_menu: Option<String>,
}

impl Default for BillingState {
    fn default() -> Self {
        Self {
            preset: RangePreset::Custom,
            custom_from: TextEdit::default(),
            custom_to: TextEdit::default(),
            customer: None,
            cursors: vec![None],
            selection: HashSet::new(),
            amounts: true,
            invoice_ref: TextEdit::default(),
            error: None,
            confirmation: None,
            checked_entry: None,
            uninvoice_ref: None,
            open_page: None,
            open_query: None,
            invoices: None,
            selected_client: None,
            show_range: false,
            address_input: TextEdit::default(),
            rate_inputs: std::collections::BTreeMap::new(),
            draft: None,
            open_by_client: None,
            auto_select: false,
            entries_open: false,
            agent_menu: false,
            draft_ref: TextEdit::default(),
            draft_error: None,
            invoice_menu: None,
        }
    }
}

pub struct ClientFormState {
    pub editing: Option<ClientRecord>,
    pub name: TextEdit,
    pub address: TextEdit,
    pub rounding: Option<i64>,
    pub error: Option<String>,
}

pub struct PersonRateForm {
    id: DraftId,
    baseline: [String; 3],
    pub handle: String,
    pub rate: TextEdit,
    pub cost: TextEdit,
    pub capacity: TextEdit,
    pub error: Option<String>,
}

pub struct ProjectTimeForm {
    id: DraftId,
    baseline: [String; 3],
    pub slug: String,
    pub client: Option<String>,
    pub rate: TextEdit,
    pub budget: TextEdit,
    pub budget_cents: TextEdit,
    pub budget_monthly: bool,
    pub billable: bool,
    pub error: Option<String>,
}

pub struct TimeSettingsDialog {
    id: DraftId,
    workspace_baseline: WorkspaceSettingsDraft,
    preferences_baseline: TimePreferencesDraft,
    pub rate: TextEdit,
    pub currency: TextEdit,
    pub capacity: TextEdit,
    pub workdays: Vec<u8>,
    pub rounding: i64,
    pub rounding_mode: String,
    pub locked_until: TextEdit,
    pub require_project: bool,
    pub require_description: bool,
    pub company_name: TextEdit,
    pub company_address: TextEdit,
    pub holiday_state: String,
    // Personal reminder & working-hours preferences (time.preferences_update)
    pub pref_reminder_enabled: bool,
    pub pref_work_start: TextEdit,
    pub pref_work_end: TextEdit,
    pub pref_reminder_after: TextEdit,
    pub pref_reminder_max: TextEdit,
    pub pref_cutoff: TextEdit,
    pub pref_long_run: TextEdit,
    pub pref_holiday_state: Option<String>,
    pub pref_target_hours: TextEdit,
    pub pref_error: Option<String>,
    pub error: Option<String>,
    pub client_form: Option<ClientFormState>,
    pub person_form: Option<PersonRateForm>,
    pub project_form: Option<ProjectTimeForm>,
}

impl ClientFormState {
    fn has_draft(&self) -> bool {
        let client = self.editing.as_ref();
        self.name.text != client.map(|client| client.name.as_str()).unwrap_or_default()
            || self.address.text != client.and_then(|client| client.address.as_deref()).unwrap_or_default()
            || self.rounding != client.and_then(|client| client.rounding_minutes)
    }
}

impl PersonRateForm {
    fn values(&self) -> [&str; 3] {
        [&self.rate.text, &self.cost.text, &self.capacity.text]
    }

    fn has_draft(&self) -> bool {
        draft_changed(Some(self.values()), self.baseline.each_ref().map(String::as_str))
    }
}

impl ProjectTimeForm {
    fn values(&self) -> [&str; 3] {
        [&self.budget.text, &self.rate.text, &self.budget_cents.text]
    }

    fn has_draft(&self, owner: bool) -> bool {
        let [budget, rate, money] = self.values();
        let [saved_budget, saved_rate, saved_money] = self.baseline.each_ref().map(String::as_str);
        draft_changed(Some(budget), saved_budget)
            || draft_changed(owner.then_some([rate, money]), [saved_rate, saved_money])
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceSettingsDraft {
    text: [String; 6],
    workdays: Vec<u8>,
    rounding: i64,
    rounding_mode: String,
    require_project: bool,
    require_description: bool,
    holiday_state: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TimePreferencesDraft {
    text: [String; 6],
    reminder_enabled: bool,
    holiday_state: Option<String>,
}

impl TimeSettingsDialog {
    fn workspace_values(&self) -> WorkspaceSettingsDraft {
        WorkspaceSettingsDraft {
            text: [
                &self.rate, &self.currency, &self.capacity, &self.locked_until,
                &self.company_name, &self.company_address,
            ].map(|field| field.text.clone()),
            workdays: self.workdays.clone(),
            rounding: self.rounding,
            rounding_mode: self.rounding_mode.clone(),
            require_project: self.require_project,
            require_description: self.require_description,
            holiday_state: self.holiday_state.clone(),
        }
    }

    fn preferences_values(&self) -> TimePreferencesDraft {
        TimePreferencesDraft {
            text: [
                &self.pref_work_start, &self.pref_work_end, &self.pref_reminder_after,
                &self.pref_cutoff, &self.pref_long_run, &self.pref_target_hours,
            ].map(|field| field.text.clone()),
            reminder_enabled: self.pref_reminder_enabled,
            holiday_state: self.pref_holiday_state.clone(),
        }
    }

    fn has_draft(&self, owner: bool) -> bool {
        draft_changed(Some(&self.preferences_values()), &self.preferences_baseline)
            || draft_changed(owner.then(|| self.workspace_values()).as_ref(), &self.workspace_baseline)
            || (owner && (self.client_form.as_ref().is_some_and(ClientFormState::has_draft)
                || self.person_form.as_ref().is_some_and(PersonRateForm::has_draft)
                || self.project_form.as_ref().is_some_and(|form| form.has_draft(owner))))
    }
}

/// What has to be reloaded before a write without a reply can be retried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteCheck {
    /// `time.status`: did the timer start, switch or stop?
    Timer,
    /// The day's entries: was the entry added?
    Day,
}

/// Where a batch write to the day stands. A lost reply can leave items booked that
/// the screen does not show yet, so nothing is retried before the day is reloaded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DayBatch {
    #[default]
    Idle,
    Writing,
    Reloading,
}

#[derive(Clone, Debug)]
pub enum TimeSubmitted {
    /// A decision whose notice names what was decided ("KW 49 von Jonas freigegeben").
    Decided(String),
    /// Approvals in one step; the notice names each week and what happened to it.
    ApprovedMany,
    AcceptedMany,
    /// "Wie letzten Dienstag": that day's entries added to the selected day.
    CopiedDay(String),
    InvoiceDraftMark(String),
    /// "Rechnung an … gegeben", with the draft's revision.
    HandOff(String),
    Release,
    Start,
    Switch,
    Stop,
    AddEntry { inline: bool },
    UpdateEntry,
    DeleteEntry,
    SplitEntry,
    SetCell,
    CopyWeek,
    SubmitWeek,
    ApproveWeek,
    RejectWeek,
    ReopenWeek,
    Invoice,
    Uninvoice,
    UpdateSettings(DraftId, Box<WorkspaceSettingsDraft>),
    SaveClient(bool),
    ArchiveClient(bool),
    UpdatePerson(DraftId, [String; 3]),
    UpdateProject { modal: bool, draft: Option<(DraftId, [String; 3])> },
    Export,
    FindingComment,
    FindingFollowUp,
    UpdatePreferences(DraftId, Box<TimePreferencesDraft>),
    ResolveRunaway,
    SaveFavourite,
    DeleteFavourite,
    BulkUpdate,
    BulkDelete,
    AddAbsence,
    DeleteAbsence,
    DismissSuggestion,
    Rerate,
    BillingAddress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalendarDragMode {
    Move,
    Start,
    End,
}

pub struct CalendarDrag {
    pub day: usize,
    pub start_ms: i64,
    pub end_ms: i64,
}

/// The submitted week the Inbox shows as a card, one at a time.
#[derive(Default)]
pub struct InboxWeekState {
    /// Item ids put back with "Später".
    pub later: Vec<String>,
    /// The give-back line, open while typing.
    pub note: Option<TextEdit>,
    /// The card's week as loaded, keyed by (actor, week, submission): a new submission
    /// of the same week is another card and loads again.
    pub sheet: Option<((String, String, String), Option<api::Result<Timesheet>>)>,
    /// An approval or give-back from the card is out; if it fails the week reloads.
    pub deciding: bool,
}

pub struct TimeState {
    pub tab: Tab,
    pub layout: ZeitLayout,
    pub week: String,
    pub selected_day: String,
    pub week_actor: Option<String>,
    pub timer: Option<TimeEntry>,
    pub clock: Option<TimerClock>,
    pub last_tick_sec: i64,
    pub window_title: String,
    pub active: Vec<TimeEntry>,
    pub settings: Option<TimeSettings>,
    pub preferences: Option<TimePreferences>,
    pub runaway: Option<RunawayState>,
    pub favourites: Option<FavouritesResult>,
    pub holidays: Vec<PublicHoliday>,
    pub holiday_state_name: String,
    pub absences: Vec<AbsenceRecord>,
    pub balance: Option<BalanceResult>,
    /// Everyone's balance for the Team range (owner); says who set target hours.
    pub team_balance: Option<BalanceResult>,
    pub budgets: Option<BudgetsResult>,
    pub suggestions: Option<DaySuggestionsResult>,
    /// The server's reading of the line (`time.phrase`), keyed by the text and the day
    /// it was read for: "2h Review" means another date when another day is selected.
    pub parse: Option<(String, String, TimeParse)>,
    pub parse_requested: (String, String),
    /// Enter came before the server's reading of this text and day; it commits when
    /// the reading is here (`.1` = arrived), never from a local guess.
    pub line_waiting: Option<((String, String), bool)>,
    /// A write from the line is out. The line keeps its text until it succeeds.
    pub line_sent: Option<String>,
    /// No reply came to a timer or line write: unknown until reloaded, no retry before.
    pub write_unknown: Option<WriteCheck>,
    /// Highlighted row under the line (server choices or local matches).
    pub match_selected: Option<usize>,
    /// The "nothing running" reminder already notified natively, by last entry id.
    pub reminded_for: Option<String>,
    pub today_entries: Option<Vec<TimeEntry>>,
    pub absence_open: bool,
    pub absence_kind: String,
    pub absence_from: TextEdit,
    pub absence_to: TextEdit,
    pub absence_half_day: bool,
    pub absence_note: TextEdit,
    pub absence_error: Option<String>,
    pub clients: Vec<ClientRecord>,
    pub today_week: Option<Timesheet>,

    // Meine Zeit ("Die Zeile", Zuletzt, pinned, bulk, ran-too-long)
    pub line: TextEdit,
    pub line_open_while_running: bool,
    pub recent_selected: Option<usize>,
    pub pinned: Vec<ZeitCapsule>,
    pub focused_row: Option<String>,
    pub selected_ids: HashSet<String>,
    pub select_mode: bool,
    pub bulk_popup: Option<BulkPopup>,
    pub bulk_text: TextEdit,
    pub copy_day: Option<CopyDayState>,
    pub ran_too_long: Option<TooLongDialog>,
    pub acknowledged_long_timers: HashSet<String>,

    // Day & Calendar shared entries
    pub day_entries: Option<api::Result<TimeListPage>>,
    /// The same weekday last week, for "Wie letzten Dienstag": (selected day, its entries).
    pub last_week_day: Option<(String, Option<api::Result<Vec<TimeEntry>>>)>,
    /// A batch write to the day (suggestions, a copied day) and the reload after it.
    /// Until the day has been reloaded, no batch action can run again.
    pub day_batch: DayBatch,
    /// What the last batch did, item by item, for the notice and tests.
    pub last_batch: Option<BatchReport>,
    pub day_week: Option<api::Result<Timesheet>>,
    pub day_audit: Option<api::Result<AuditResult>>,
    pub entry_menu: Option<String>,
    pub inline_add: Option<EntryFormState>,
    pub inline_edit: Option<EntryFormState>,
    pub modal_entry: Option<EntryFormState>,
    pub split_form: Option<SplitFormState>,

    // Week grid
    pub extras: Vec<WeekRow>,
    pub grid_focus: (usize, usize),
    pub cell_edit: Option<CellEditState>,
    pub add_row: Option<AddRowFormState>,
    pub copy_menu: bool,

    // Calendar
    pub calendar_entry: Option<String>,
    pub calendar_pointer_down: bool,
    pub calendar_bounds: [f32; 4],
    pub calendar_viewport: [f32; 4],
    pub page_viewport: [f32; 4],
    pub calendar_drag: Option<CalendarDrag>,
    pub calendar_hint_dismissed: bool,

    // Report, Team, Billing
    pub report: ReportState,
    pub team: TeamTimeState,
    pub billing: BillingState,
    pub inbox_week: InboxWeekState,
    /// The week "Woche einreichen" offers and its sheet, once loaded.
    pub hand_in: Option<(String, Option<api::Result<Timesheet>>)>,

    // Settings & Project time
    pub settings_dialog: Option<TimeSettingsDialog>,
    pub project_time_form: Option<ProjectTimeForm>,
    pub project_reports: HashMap<String, ReportResult>,
    pub task_entries: HashMap<u32, Vec<TimeEntry>>,

    // Shell timer modals
    pub quick_start: Option<QuickStartForm>,
    pub stop_desc: Option<StopDescForm>,

    // Native notifications deduplication
    pub warned_timers: HashSet<String>,
    pub warned_missing_days: HashSet<String>,

    // Background export download/save job
    pub export_job: Option<Receiver<std::result::Result<String, String>>>,
    pub export_busy: bool,
}

impl Default for TimeState {
    fn default() -> Self {
        let today = local_date_utc(Utc::now(), DEFAULT_ZONE);
        Self {
            tab: Tab::MeineZeit,
            layout: ZeitLayout::Liste,
            week: monday(&today),
            selected_day: today,
            week_actor: None,
            timer: None,
            clock: None,
            last_tick_sec: -1,
            window_title: "Zack".into(),
            active: Vec::new(),
            settings: None,
            preferences: None,
            runaway: None,
            favourites: None,
            holidays: Vec::new(),
            holiday_state_name: String::new(),
            absences: Vec::new(),
            balance: None,
            team_balance: None,
            budgets: None,
            suggestions: None,
            parse: None,
            parse_requested: (String::new(), String::new()),
            line_waiting: None,
            line_sent: None,
            write_unknown: None,
            match_selected: None,
            reminded_for: None,
            today_entries: None,
            absence_open: false,
            absence_kind: "vacation".into(),
            absence_from: TextEdit::default(),
            absence_to: TextEdit::default(),
            absence_half_day: false,
            absence_note: TextEdit::default(),
            absence_error: None,
            clients: Vec::new(),
            today_week: None,
            line: TextEdit::default(),
            line_open_while_running: false,
            recent_selected: None,
            pinned: Vec::new(),
            focused_row: None,
            selected_ids: HashSet::new(),
            select_mode: false,
            bulk_popup: None,
            bulk_text: TextEdit::default(),
            copy_day: None,
            ran_too_long: None,
            acknowledged_long_timers: HashSet::new(),
            day_entries: None,
            last_week_day: None,
            day_batch: DayBatch::Idle,
            last_batch: None,
            day_week: None,
            day_audit: None,
            entry_menu: None,
            inline_add: None,
            inline_edit: None,
            modal_entry: None,
            split_form: None,
            extras: Vec::new(),
            grid_focus: (0, 0),
            cell_edit: None,
            add_row: None,
            copy_menu: false,
            calendar_entry: None,
            calendar_pointer_down: false,
            calendar_bounds: [0.0; 4],
            calendar_viewport: [0.0; 4],
            page_viewport: [0.0; 4],
            calendar_drag: None,
            calendar_hint_dismissed: false,
            report: ReportState::default(),
            team: TeamTimeState::default(),
            billing: BillingState::default(),
            inbox_week: InboxWeekState::default(),
            hand_in: None,
            settings_dialog: None,
            project_time_form: None,
            project_reports: HashMap::new(),
            task_entries: HashMap::new(),
            quick_start: None,
            stop_desc: None,
            warned_timers: HashSet::new(),
            warned_missing_days: HashSet::new(),
            export_job: None,
            export_busy: false,
        }
    }
}

/// Tray integration hook for the `desktop-real-app` branch.
/// Returns the tray menu label and click handler when a timer is running.
#[allow(dead_code)]
pub fn tray_entry(state: &State) -> Option<(String, fn(&mut State, &mut Tx))> {
    let entry = state.time.timer.as_ref()?;
    let label = entry
        .task
        .as_ref()
        .map(|t| t.title.as_str())
        .or_else(|| entry.project.as_ref().map(|p| p.name.as_str()))
        .unwrap_or(messages::desktop_time_timer());
    let secs = state.time_elapsed_seconds();
    Some((
        messages::desktop_time_tray_timer_running(format_duration(secs, false), label),
        State::time_stop_timer,
    ))
}

impl State {
    pub fn time_zone(&self) -> &str {
        self.time
            .settings
            .as_ref()
            .map(|s| s.timezone.as_str())
            .unwrap_or(DEFAULT_ZONE)
    }

    pub fn time_today(&self) -> String {
        if let Some(clock) = self.time.clock {
            let ms = clock.now_ms(self.shell.clock);
            if let Some(dt) = chrono::DateTime::from_timestamp_millis(ms) {
                return local_date_utc(dt, self.time_zone());
            }
        }
        local_date_utc(Utc::now(), self.time_zone())
    }

    pub fn time_now_ms(&self) -> i64 {
        self.time_now_at(self.shell.clock)
    }

    pub fn time_now_at(&self, elapsed: f64) -> i64 {
        self.time
            .clock
            .map(|clock| clock.now_ms(elapsed))
            .unwrap_or_else(|| Utc::now().timestamp_millis())
    }

    /// The selected day's rows: every entry that touches the day, clipped to it.
    pub fn time_day_rows(&self) -> Vec<(TimeEntry, crate::api::time::DayClip)> {
        let Some(Ok(page)) = self.time.day_entries.as_ref() else {
            return Vec::new();
        };
        crate::api::time::day_rows(
            &page.entries,
            &self.time.selected_day,
            self.time_zone(),
            self.time_now_ms(),
        )
    }

    pub fn time_is_owner(&self) -> bool {
        self.model
            .data
            .as_ref()
            .is_some_and(|d| d.me.role == "owner")
    }

    pub fn time_elapsed_seconds(&self) -> i64 {
        let Some(entry) = self.time.timer.as_ref() else {
            return 0;
        };
        let Some(start) = api::parse_time(&entry.started_at) else {
            return entry.seconds.max(0);
        };
        let now_ms = self
            .time
            .clock
            .map(|c| c.now_ms(self.shell.clock))
            .unwrap_or_else(|| Utc::now().timestamp_millis());
        ((now_ms - start.timestamp_millis()) / 1000).max(0)
    }

    pub fn time_connect(&mut self) {
        if !self.time_on() {
            return;
        }
        self.load(Page::Time(TimePage::Settings));
        self.load(Page::Time(TimePage::Preferences));
        self.load(Page::Time(TimePage::Status));
        self.load(Page::Time(TimePage::Active));
        self.load(Page::Time(TimePage::Favourites));
        if self.model.screen == Screen::Zeit {
            self.time_load_current_tab();
        }
    }

    pub fn time_has_personal_target(&self) -> bool {
        if self
            .time
            .preferences
            .as_ref()
            .and_then(|p| p.target_minutes)
            .is_some_and(|m| m > 0)
        {
            return true;
        }
        if self
            .time
            .day_week
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|w| w.target.as_ref())
            .is_some_and(|t| t.iter().any(|&s| s > 0))
        {
            return true;
        }
        false
    }

    pub fn time_snapshot(&mut self) {
        // Off, the server refuses time calls; nothing runs and nothing shows.
        if !self.time_on() {
            self.time.timer = None;
            self.time.runaway = None;
            self.time.active.clear();
            self.time_close_overlays();
            return;
        }
        self.time_load_inbox_week();
        self.load(Page::Time(TimePage::Status));
        self.load(Page::Time(TimePage::Active));
        if self.time.settings.is_none() {
            self.load(Page::Time(TimePage::Settings));
        }
        // Start-up waits for the first snapshot; what `time_connect` skipped loads now.
        if self.time.preferences.is_none() {
            self.load(Page::Time(TimePage::Preferences));
        }
        if let Some(me) = self.model.data.as_ref().map(|d| d.me.handle.clone()) {
            let today = self.time_today();
            let week = monday(&today);
            self.load(Page::Time(TimePage::TodayWeek { actor: me.clone(), week }));
            self.load(Page::Time(TimePage::TodayEntries { actor: me, day: today }));
        }
        if self.model.screen == Screen::Zeit {
            self.time_load_current_tab();
        }
        if self.model.screen == Screen::Project {
            if let Some(slug) = self.model.project.clone() {
                let today = self.time_today();
                self.load(Page::Time(TimePage::ProjectReport(slug, today)));
            }
        }
        if let Some(panel) = &self.panel {
            self.load(Page::Time(TimePage::TaskEntries(panel.task.num)));
        }
    }

    pub fn time_open_screen(&mut self, tab: Tab, week: Option<String>, actor: Option<String>, tx: &mut Tx) {
        if !self.time_on() {
            return;
        }
        let owner = self.time_is_owner();
        self.time.tab = if tab.owner_only() && !owner { Tab::MeineZeit } else { tab };
        if let Some(w) = week {
            self.time.week = monday(&w);
            self.time.selected_day = w;
        }
        self.time.week_actor = actor;
        self.show(Screen::Zeit, tx);
    }

    pub fn time_set_tab(&mut self, tab: Tab) {
        let owner = self.time_is_owner();
        let tab = if tab.owner_only() && !owner { Tab::MeineZeit } else { tab };
        self.time.tab = tab;
        self.time.week_actor = None;
        self.time.entry_menu = None;
        self.time.copy_menu = false;
        self.time.cell_edit = None;
        self.time.report.export_menu = false;
        self.time.team.reject_card = None;
        self.time_load_current_tab();
    }

    pub fn time_set_layout(&mut self, layout: ZeitLayout) {
        self.time.layout = layout;
        self.time.entry_menu = None;
        self.time.copy_menu = false;
        self.time.cell_edit = None;
        self.time_load_current_tab();
    }

    pub fn time_set_week(&mut self, week: String) {
        let mon = monday(&week);
        self.time.week = mon.clone();
        if self.time.selected_day < mon || self.time.selected_day > plus_days(&mon, 6) {
            let today = self.time_today();
            self.time.selected_day = if today >= mon && today <= plus_days(&mon, 6) {
                today
            } else {
                mon
            };
        }
        self.time.extras.clear();
        self.time.cell_edit = None;
        self.time.entry_menu = None;
        self.time.selected_ids.clear();
        self.time_load_current_tab();
    }

    pub fn time_select_day(&mut self, day: String) {
        let mon = monday(&day);
        self.time.selected_day = day.clone();
        self.time.selected_ids.clear();
        self.time.focused_row = None;
        self.time.inline_edit = None;
        self.load(Page::Time(TimePage::SuggestDay(day)));
        self.time_load_last_week_day();
        if mon != self.time.week {
            self.time.week = mon;
            self.time.extras.clear();
            self.time_load_current_tab();
        }
    }

    pub fn time_load_current_tab(&mut self) {
        if self.time.settings.is_none() {
            self.load(Page::Time(TimePage::Settings));
        }
        if self.time.preferences.is_none() {
            self.load(Page::Time(TimePage::Preferences));
        }
        if self.time.clients.is_empty() {
            self.load(Page::Time(TimePage::Clients));
        }
        self.load(Page::Time(TimePage::Favourites));
        let me = self
            .model
            .data
            .as_ref()
            .map(|d| d.me.handle.clone())
            .unwrap_or_default();
        let week = self.time.week.clone();
        let week_end = plus_days(&week, 6);
        let year = week.get(..4).and_then(|y| y.parse::<i32>().ok()).unwrap_or(2026);
        match self.time.tab {
            Tab::MeineZeit => {
                if !me.is_empty() {
                    self.time_load_hand_in();
                    self.load(Page::Time(TimePage::DayEntries {
                        actor: me.clone(),
                        week: week.clone(),
                    }));
                    self.load(Page::Time(TimePage::Week {
                        actor: self.time.week_actor.clone(),
                        week: week.clone(),
                    }));
                    self.load(Page::Time(TimePage::Audit {
                        actor: Some(me.clone()),
                        from: week.clone(),
                        to: week_end.clone(),
                    }));
                    self.load(Page::Time(TimePage::Holidays(year)));
                    self.load(Page::Time(TimePage::Absences {
                        from: week.clone(),
                        to: plus_days(&week_end, 60),
                        actor: Some(me.clone()),
                    }));
                    self.load(Page::Time(TimePage::Balance {
                        from: week.clone(),
                        to: week_end,
                        actor: Some(me),
                    }));
                    self.load(Page::Time(TimePage::SuggestDay(self.time.selected_day.clone())));
                }
            }
            Tab::Auswertung => {
                self.time_load_report();
            }
            Tab::Team => {
                if self.time_is_owner() {
                    self.time_load_team();
                }
            }
            Tab::Abrechnung => {
                if self.time_is_owner() {
                    self.time_load_billing();
                }
            }
        }
    }

    pub fn time_report_range(&self) -> (String, String, bool) {
        let (from, to) = if self.time.report.preset == RangePreset::Custom {
            (
                self.time.report.custom_from.text.trim().to_string(),
                self.time.report.custom_to.text.trim().to_string(),
            )
        } else {
            self.time.report.preset.bounds(&self.time_today())
        };
        let valid = !from.is_empty() && !to.is_empty() && from <= to;
        (from, to, valid)
    }

    pub fn time_load_report(&mut self) {
        let (from, to, valid) = self.time_report_range();
        if !valid {
            return;
        }
        let r = &self.time.report;
        let query = ReportQuery {
            from: from.clone(),
            to: to.clone(),
            group_by: r.groups.clone(),
            person: r.person.clone(),
            project: r.project.clone(),
            client: r.client.clone(),
            task: r.task.value.as_ref().and_then(|v| v.task),
            billable: r.billable,
            invoiced: r.invoiced,
        };
        let chart_groups = if r.groups.first().map(String::as_str) == Some("day") {
            vec!["day".into()]
        } else {
            vec![
                "day".into(),
                r.groups
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "project".into()),
            ]
        };
        let chart_query = ReportQuery {
            group_by: chart_groups,
            ..query.clone()
        };
        self.load(Page::Time(TimePage::Report(query)));
        self.load(Page::Time(TimePage::ReportChart(chart_query)));
    }

    pub fn time_team_range(&self) -> (String, String, bool) {
        let (from, to) = if self.time.team.preset == RangePreset::Custom {
            (
                self.time.team.custom_from.text.trim().to_string(),
                self.time.team.custom_to.text.trim().to_string(),
            )
        } else {
            self.time.team.preset.bounds(&self.time_today())
        };
        let valid = !from.is_empty() && !to.is_empty() && from <= to;
        (from, to, valid)
    }

    pub fn time_load_team(&mut self) {
        // Audits and the card's week are read again: an approval names what was seen.
        self.time.team.stack_audits.clear();
        self.time.team.card_week = None;
        let (from, to, valid) = self.time_team_range();
        if !valid {
            return;
        }
        self.load(Page::Time(TimePage::Overview {
            from: from.clone(),
            to: to.clone(),
        }));
        self.load(Page::Time(TimePage::Audit {
            actor: None,
            from: from.clone(),
            to: to.clone(),
        }));
        self.load(Page::Time(TimePage::Balance {
            from: from.clone(),
            to: to.clone(),
            actor: Some("*".into()),
        }));
        self.load(Page::Time(TimePage::TeamTasks { from, to }));
    }

    /// Seconds of balance for a person who set target hours; None = no target, show plain sums.
    pub fn time_team_target(&self, handle: &str) -> Option<(i64, i64)> {
        self.time
            .team_balance
            .as_ref()?
            .people
            .iter()
            .find(|p| p.handle == handle && p.target == Some(true))
            .map(|p| (p.target_seconds, p.balance_seconds))
    }

    pub fn time_billing_range(&self) -> (String, String, bool) {
        if !self.time.billing.show_range {
            let today = self.time_today();
            return ("2000-01-01".into(), today, true);
        }
        let (from, to) = if self.time.billing.preset == RangePreset::Custom {
            (
                self.time.billing.custom_from.text.trim().to_string(),
                self.time.billing.custom_to.text.trim().to_string(),
            )
        } else {
            self.time.billing.preset.bounds(&self.time_today())
        };
        let valid = !from.is_empty() && !to.is_empty() && from <= to;
        (from, to, valid)
    }

    pub fn time_load_billing(&mut self) {
        let today = self.time_today();
        self.load(Page::Time(TimePage::OpenByClient(ReportQuery {
            from: "2000-01-01".into(),
            to: today,
            group_by: vec!["client".into()],
            person: None,
            project: None,
            client: None,
            task: None,
            billable: Some(true),
            invoiced: Some(false),
        })));
        if let Some(Some(client)) = self.time.billing.selected_client.clone() {
            self.load(Page::Time(TimePage::InvoiceDraft(client)));
        }
        self.load(Page::Time(TimePage::Invoices));
        self.load(Page::Time(TimePage::Budgets));
        let query = self.time_billing_query();
        let b = &mut self.time.billing;
        if b.open_query != query {
            // Another client, range or page: the old rows and what was ticked on them go.
            b.open_page = None;
            b.selection.clear();
            b.confirmation = None;
            b.open_query = query.clone();
        }
        // Single entries are listed for the picked client only.
        if let Some(query) = query {
            self.load(Page::Time(TimePage::BillingOpen(query)));
        }
    }

    /// The single-entries query for the picked client, range and page.
    pub fn time_billing_query(&self) -> Option<ListQuery> {
        let (from, to, valid) = self.time_billing_range();
        let client = self.time.billing.customer.clone()?;
        if !valid {
            return None;
        }
        Some(ListQuery {
            actor: Some("*".into()),
            from: Some(from),
            to: Some(to),
            client: Some(client),
            billable: Some(true),
            invoiced: Some(false),
            finished_only: true,
            limit: 100,
            before: self.time.billing.cursors.last().cloned().flatten(),
            ..Default::default()
        })
    }

    /// The picked client's name, for the confirmation.
    pub fn time_billing_client_name(&self) -> String {
        let Some(id) = self.time.billing.customer.as_deref() else { return String::new() };
        self.time
            .clients
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.name.clone())
            .or_else(|| {
                self.time_open_clients()
                    .into_iter()
                    .find(|row| row.key.as_deref() == Some(id))
                    .map(|row| row.label)
            })
            .unwrap_or_else(|| id.to_string())
    }

    // -----------------------------------------------------------------------
    // Timer & "Die Zeile" / Zuletzt / Runaway / Bulk / Suggestions / Absences
    // -----------------------------------------------------------------------

    pub fn time_is_too_long(&self) -> bool {
        if self.time.timer.is_none() {
            return false;
        }
        if self.time.runaway.is_some() {
            return true;
        }
        let limit_secs = self
            .time
            .preferences
            .as_ref()
            .map(|p| p.long_run_minutes * 60)
            .unwrap_or(10 * 3600);
        self.time_elapsed_seconds() >= limit_secs
    }

    pub fn time_open_too_long(&mut self, tx: &mut Tx) {
        let Some(entry) = self.time.timer.clone() else {
            return;
        };
        let zone = self.time_zone().to_string();
        let default_hm = self
            .time
            .runaway
            .as_ref()
            .filter(|r| !r.suggested_end_at.is_empty())
            .map(|r| local_clock(&r.suggested_end_at, &zone))
            .or_else(|| self.time.preferences.as_ref().map(|p| p.work_end.clone()))
            .unwrap_or_else(|| "18:00".into());
        let mut end_hm = TextEdit::default();
        end_hm.text = default_hm;
        self.time.ran_too_long = Some(TooLongDialog {
            entry,
            baseline: end_hm.text.clone(),
            end_hm,
            error: None,
        });
        tx.focus("too-long-end-hm", true);
    }

    pub fn time_too_long_stop_at(&mut self, tx: &mut Tx) {
        let zone = self.time_zone().to_string();
        let Some(dlg) = self.time.ran_too_long.as_mut() else {
            return;
        };
        let start_day = local_date(&dlg.entry.started_at, &zone);
        let hhmm = dlg.end_hm.text.trim().to_string();
        let at = match iso_time_with_clock(&start_day, &hhmm, &zone) {
            Ok(iso) => iso,
            Err(e) => {
                dlg.error = Some(e);
                return;
            }
        };
        let id = dlg.entry.id.clone();
        self.time.acknowledged_long_timers.insert(id.clone());
        self.time.ran_too_long = None;
        self.time.runaway = None;
        self.submit(
            Edit::Time(TimeEdit::ResolveRunaway {
                id: Some(id),
                decision: "cut".into(),
                end: Some(at),
                description: None,
            }),
            Submitted::Time(TimeSubmitted::ResolveRunaway),
            tx,
        );
    }

    pub fn time_too_long_keep(&mut self, tx: &mut Tx) {
        if let Some(dlg) = self.time.ran_too_long.take() {
            let id = dlg.entry.id;
            self.time.acknowledged_long_timers.insert(id.clone());
            self.time.runaway = None;
            self.submit(
                Edit::Time(TimeEdit::ResolveRunaway {
                    id: Some(id),
                    decision: "keep".into(),
                    end: None,
                    description: None,
                }),
                Submitted::Time(TimeSubmitted::ResolveRunaway),
                tx,
            );
        }
    }

    pub fn time_too_long_discard(&mut self, tx: &mut Tx) {
        let Some(dlg) = self.time.ran_too_long.take() else {
            return;
        };
        let id = dlg.entry.id;
        self.time.acknowledged_long_timers.insert(id.clone());
        self.time.runaway = None;
        self.submit(
            Edit::Time(TimeEdit::ResolveRunaway {
                id: Some(id),
                decision: "discard".into(),
                end: None,
                description: None,
            }),
            Submitted::Time(TimeSubmitted::ResolveRunaway),
            tx,
        );
    }

    pub fn time_toggle_timer(&mut self, tx: &mut Tx) {
        if self.onboarding() || self.model.data.is_none() || !self.time_on() {
            return;
        }
        if self.time_is_too_long() {
            self.time_open_too_long(tx);
        } else if self.time.timer.is_some() {
            self.time_stop_timer(tx);
        } else {
            self.time_open_quick_start(tx);
        }
    }

    pub fn time_global_toggle(&mut self, tx: &mut Tx) {
        if self.onboarding() || self.model.data.is_none() {
            return;
        }
        if self.time_is_too_long() {
            crate::desktop::activate_notification(None);
            self.time_open_too_long(tx);
        } else if self.time.timer.is_some() {
            self.time_stop_timer(tx);
        } else {
            crate::desktop::activate_notification(None);
            self.time_open_quick_start(tx);
        }
    }

    pub fn time_open_quick_start(&mut self, tx: &mut Tx) {
        if self.onboarding() || self.model.data.is_none() || !self.time_on() {
            return;
        }
        self.palette = None;
        self.picker = None;
        self.time.quick_start = Some(QuickStartForm::default());
        tx.focus("quick-line-input", true);
    }

    /// "Zeit nachtragen": the same line, prefilled with the open task's number like the web.
    pub fn time_open_line(&mut self, prefill: Option<String>, tx: &mut Tx) {
        self.time_open_quick_start(tx);
        if let (Some(form), Some(text)) = (self.time.quick_start.as_mut(), prefill) {
            form.line = TextEdit::new(text);
        }
    }

    pub fn time_recent_capsules(&self) -> Vec<ZeitCapsule> {
        let mut out: Vec<ZeitCapsule> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let client_for_project = |slug: Option<&str>| -> Option<String> {
            let slug = slug?;
            self.model
                .data
                .as_ref()?
                .projects
                .iter()
                .find(|p| p.slug == slug)
                .and_then(|p| p.client.as_ref().map(|c| c.name.clone()))
        };

        // 1. Server-backed favourites (`time.favourites`) first
        if let Some(fav_res) = &self.time.favourites {
            for fav in &fav_res.favourites {
                if out.len() >= 6 {
                    break;
                }
                let task = fav.task.as_ref().map(|t| t.num);
                let project = fav.project.as_ref().map(|p| p.slug.clone());
                let key = format!(
                    "{}:{}:{}",
                    task.map(|n| n.to_string()).unwrap_or_default(),
                    project.as_deref().unwrap_or(""),
                    fav.description.trim()
                );
                if !seen.insert(key.clone()) {
                    continue;
                }
                let label = fav
                    .label
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| fav.task.as_ref().map(|t| t.title.clone()))
                    .or_else(|| (!fav.description.trim().is_empty()).then(|| fav.description.clone()))
                    .or_else(|| fav.project.as_ref().map(|p| p.name.clone()))
                    .unwrap_or_else(|| messages::desktop_time_favorite().into());
                out.push(ZeitCapsule {
                    key,
                    favourite_id: Some(fav.id.clone()),
                    entry_id: None,
                    task,
                    client_name: client_for_project(project.as_deref()),
                    project,
                    description: fav.description.clone(),
                    label,
                    project_name: fav.project.as_ref().map(|p| p.name.clone()),
                    pinned: true,
                });
            }
            for rec in &fav_res.recents {
                if out.len() >= 6 {
                    break;
                }
                let task = rec.task.as_ref().map(|t| t.num);
                let project = rec.project.as_ref().map(|p| p.slug.clone());
                let key = format!(
                    "{}:{}:{}",
                    task.map(|n| n.to_string()).unwrap_or_default(),
                    project.as_deref().unwrap_or(""),
                    rec.description.trim()
                );
                if !seen.insert(key.clone()) {
                    continue;
                }
                let label = rec
                    .task
                    .as_ref()
                    .map(|t| t.title.clone())
                    .or_else(|| (!rec.description.trim().is_empty()).then(|| rec.description.clone()))
                    .or_else(|| rec.project.as_ref().map(|p| p.name.clone()))
                    .unwrap_or_else(|| messages::desktop_time_no_project().into());
                out.push(ZeitCapsule {
                    key,
                    favourite_id: None,
                    entry_id: Some(rec.entry_id.clone()),
                    task,
                    client_name: client_for_project(project.as_deref()),
                    project,
                    description: rec.description.clone(),
                    label,
                    project_name: rec.project.as_ref().map(|p| p.name.clone()),
                    pinned: false,
                });
            }
        }

        // Fallback from loaded day entries if `time.favourites` hasn't arrived yet
        if out.len() < 6 {
            let entries: Vec<&TimeEntry> = self
                .time
                .day_entries
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .map(|p| p.entries.iter().collect())
                .unwrap_or_default();
            for entry in entries {
                if out.len() >= 6 {
                    break;
                }
                let task = entry.task.as_ref().map(|t| t.num);
                let project = entry.project.as_ref().map(|p| p.slug.clone());
                let key = format!(
                    "{}:{}:{}",
                    task.map(|n| n.to_string()).unwrap_or_default(),
                    project.as_deref().unwrap_or(""),
                    entry.description.trim()
                );
                if !seen.insert(key.clone()) {
                    continue;
                }
                let label = entry
                    .task
                    .as_ref()
                    .map(|t| t.title.clone())
                    .or_else(|| (!entry.description.trim().is_empty()).then(|| entry.description.clone()))
                    .or_else(|| entry.project.as_ref().map(|p| p.name.clone()))
                    .unwrap_or_else(|| messages::desktop_time_no_project().into());
                out.push(ZeitCapsule {
                    key,
                    favourite_id: None,
                    entry_id: Some(entry.id.clone()),
                    task,
                    client_name: entry.client.as_ref().map(|c| c.name.clone()),
                    project,
                    description: entry.description.clone(),
                    label,
                    project_name: entry.project.as_ref().map(|p| p.name.clone()),
                    pinned: false,
                });
            }
        }
        out.truncate(6);
        out
    }

    pub fn time_recent_projects(&self) -> Vec<(String, String, Option<String>)> {
        let Some(data) = &self.model.data else {
            return Vec::new();
        };
        let mut seen: HashSet<String> = HashSet::new();
        let mut out: Vec<(String, String, Option<String>)> = Vec::new();
        // Server-supplied recent projects first (`time.favourites.projects`)
        if let Some(favs) = &self.time.favourites {
            for p in &favs.projects {
                if out.len() >= 4 {
                    break;
                }
                if seen.insert(p.slug.clone()) {
                    let client_name = p.client.as_ref().map(|c| c.name.clone()).or_else(|| {
                        data.projects
                            .iter()
                            .find(|dp| dp.slug == p.slug)
                            .and_then(|dp| dp.client.as_ref().map(|c| c.name.clone()))
                    });
                    out.push((p.slug.clone(), p.name.clone(), client_name));
                }
            }
        }
        // Fallback: recently used projects from capsules/entries
        for cap in self.time_recent_capsules() {
            if out.len() >= 4 {
                break;
            }
            if let Some(slug) = cap.project {
                if seen.insert(slug.clone()) {
                    if let Some(p) = data.projects.iter().find(|p| p.slug == slug) {
                        out.push((p.slug.clone(), p.name.clone(), p.client.as_ref().map(|c| c.name.clone())));
                    }
                }
            }
        }
        // Fill up to 4 with active client/workspace projects
        for p in &data.projects {
            if out.len() >= 4 {
                break;
            }
            if seen.insert(p.slug.clone()) {
                out.push((p.slug.clone(), p.name.clone(), p.client.as_ref().map(|c| c.name.clone())));
            }
        }
        out.truncate(4);
        out
    }

    /// Plain-word matching for Die Zeile (no `#` needed): matches tasks, projects, and clients by name.
    pub fn time_line_matches(&self, raw: &str) -> Vec<LineMatch> {
        let q = raw.trim().to_lowercase();
        if q.len() < 2 {
            return Vec::new();
        }
        let Some(data) = &self.model.data else {
            return Vec::new();
        };
        let mut out: Vec<LineMatch> = Vec::new();
        let words: Vec<&str> = q.split_whitespace().collect();
        let matches_words = |haystack: &str| {
            let h = haystack.to_lowercase();
            words.iter().all(|w| h.contains(w))
        };

        for p in &data.projects {
            if out.len() >= 4 {
                break;
            }
            let client_name = p.client.as_ref().map(|c| c.name.clone());
            let combined = format!(
                "{} {} {}",
                p.name,
                p.slug,
                client_name.as_deref().unwrap_or("")
            );
            if matches_words(&combined) {
                out.push(LineMatch::Project {
                    slug: p.slug.clone(),
                    name: p.name.clone(),
                    client_name,
                });
            }
        }

        for t in &data.tasks {
            if out.len() >= 8 {
                break;
            }
            let proj = t
                .project
                .as_deref()
                .and_then(|slug| data.projects.iter().find(|p| p.slug == slug));
            let client_name = proj.and_then(|p| p.client.as_ref().map(|c| c.name.clone()));
            let combined = format!(
                "{} {} {} {}",
                t.reference(),
                t.title,
                proj.map(|p| p.name.as_str()).unwrap_or(""),
                client_name.as_deref().unwrap_or("")
            );
            if matches_words(&combined) {
                out.push(LineMatch::Task {
                    num: t.num,
                    title: t.title.clone(),
                    project_slug: t.project.clone(),
                    project_name: proj.map(|p| p.name.clone()),
                    client_name,
                });
            }
        }
        out
    }

    pub fn time_start_project(&mut self, slug: String, tx: &mut Tx) {
        self.time.quick_start = None;
        self.time.line.clear();
        self.time.line_open_while_running = false;
        let edit = TimeEdit::Start {
            task: None,
            project: Some(slug),
            description: None,
            billable: None,
            at: None,
            from: None,
            favourite: None,
            previous_id: Some(self.time.timer.as_ref().map(|e| e.id.clone())),
            stop_description: None,
        };
        self.time_request_timer_change(Some(edit), tx);
    }

    pub fn time_is_pinned(&self, key: &str) -> bool {
        if let Some(fav_res) = &self.time.favourites {
            for fav in &fav_res.favourites {
                let k = format!(
                    "{}:{}:{}",
                    fav.task.as_ref().map(|t| t.num.to_string()).unwrap_or_default(),
                    fav.project.as_ref().map(|p| p.slug.as_str()).unwrap_or(""),
                    fav.description.trim()
                );
                if k == key {
                    return true;
                }
            }
        }
        self.time.pinned.iter().any(|p| p.key == key)
    }

    pub fn time_toggle_pin(&mut self, capsule: ZeitCapsule, tx: &mut Tx) {
        if let Some(fav_id) = capsule.favourite_id.clone().or_else(|| {
            self.time.favourites.as_ref().and_then(|res| {
                res.favourites
                    .iter()
                    .find(|fav| {
                        let k = format!(
                            "{}:{}:{}",
                            fav.task.as_ref().map(|t| t.num.to_string()).unwrap_or_default(),
                            fav.project.as_ref().map(|p| p.slug.as_str()).unwrap_or(""),
                            fav.description.trim()
                        );
                        k == capsule.key
                    })
                    .map(|f| f.id.clone())
            })
        }) {
            self.submit(
                Edit::Time(TimeEdit::DeleteFavourite(fav_id)),
                Submitted::Time(TimeSubmitted::DeleteFavourite),
                tx,
            );
        } else {
            let label = if capsule.task.is_none()
                && capsule.project.is_none()
                && capsule.description.trim().is_empty()
            {
                messages::desktop_time_no_project_in(self.workspace_language()).into()
            } else {
                capsule.label
            };
            self.submit(
                Edit::Time(TimeEdit::SaveFavourite {
                    from: capsule.entry_id.clone(),
                    task: capsule.task,
                    project: if capsule.task.is_some() { None } else { capsule.project.clone() },
                    description: (!capsule.description.trim().is_empty())
                        .then(|| capsule.description.clone()),
                    label: Some(label),
                }),
                Submitted::Time(TimeSubmitted::SaveFavourite),
                tx,
            );
        }
    }

    pub fn time_start_capsule(&mut self, capsule: &ZeitCapsule, tx: &mut Tx) {
        self.time.quick_start = None;
        self.time.line_open_while_running = false;
        self.time.recent_selected = None;
        let edit = if let Some(fav_id) = capsule.favourite_id.clone() {
            TimeEdit::Start {
                task: None,
                project: None,
                description: None,
                billable: None,
                at: None,
                from: None,
                favourite: Some(fav_id),
                previous_id: Some(self.time.timer.as_ref().map(|e| e.id.clone())),
                stop_description: None,
            }
        } else {
            TimeEdit::Start {
                task: capsule.task,
                project: if capsule.task.is_some() {
                    None
                } else {
                    capsule.project.clone()
                },
                description: (!capsule.description.trim().is_empty())
                    .then(|| capsule.description.clone()),
                billable: None,
                at: None,
                from: None,
                favourite: None,
                previous_id: Some(self.time.timer.as_ref().map(|e| e.id.clone())),
                stop_description: None,
            }
        };
        self.time_request_timer_change(Some(edit), tx);
    }

    pub fn time_parse_line(&self, raw: &str) -> Option<ParsedZeitLine> {
        let data = self.model.data.as_ref()?;
        parse_zeit_line(
            raw,
            &data.tasks,
            &data.projects,
            &self.time.clients,
            &self.time_today(),
        )
    }

    pub fn time_submit_line(&mut self, from_modal: bool, tx: &mut Tx) {
        let raw = if from_modal {
            self.time
                .quick_start
                .as_ref()
                .map(|q| q.line.text.clone())
                .unwrap_or_default()
        } else {
            self.time.line.text.clone()
        };
        // One write from the line at a time; the line keeps its text until it is saved.
        if self.time.line_sent.is_some() || self.pending.is_some() {
            return;
        }
        if self.time.write_unknown.is_some() {
            self.error = Some(
                messages::desktop_time_last_entry_no_response().into(),
            );
            return;
        }

        if raw.trim().is_empty() {
            if let Some(idx) = self.time.recent_selected {
                if let Some(cap) = self.time_recent_capsules().into_iter().nth(idx) {
                    self.time_start_capsule(&cap, tx);
                }
            }
            return;
        }

        // A highlighted row under the line wins over the preview.
        if let Some(idx) = self.time.match_selected {
            if let Some(row) = self.time_line_rows().into_iter().nth(idx) {
                self.time_start_line_row(row, tx);
                return;
            }
        }

        // Only the server's reading of exactly this text for this day books anything
        // (`Line.tsx` commits through `time.phrase { text, day }`). Until it is here,
        // Enter waits for it.
        let Some(parse) = self.time_current_parse().cloned() else {
            let key = (self.time_line_text(), self.time_line_day());
            if self.time.line_waiting.as_ref().is_none_or(|(k, _)| *k != key) {
                // Asked again here too, in case an earlier reading failed.
                self.time.line_waiting = Some((key.clone(), false));
                self.time.parse_requested = key.clone();
                self.load(Page::Time(TimePage::Parse { text: key.0, day: key.1, language: crate::i18n::lang() }));
            }
            return;
        };
        self.time.line_waiting = None;
        match parse.action.as_deref() {
            Some("start") => {
                let input = parse.timer.unwrap_or_default();
                self.time_line_write(tx, |s, tx| s.time_start_from_input(&input, tx));
            }
            Some("add") => {
                let input = parse.entry.unwrap_or_default();
                self.time_line_write(tx, |s, tx| {
                    s.submit(
                        Edit::Time(TimeEdit::AddRaw(input)),
                        Submitted::Time(TimeSubmitted::AddEntry { inline: true }),
                        tx,
                    )
                });
            }
            _ => self.error = Some(parse.summary),
        }
    }

    /// Send a write that came from the line. The text stays until the write succeeds
    /// (`time_finish_ok` clears it); a failed or unsent write leaves it for another try.
    fn time_line_write(&mut self, tx: &mut Tx, write: impl FnOnce(&mut Self, &mut Tx)) {
        self.time.line_sent = Some(self.time_line_text());
        write(self, tx);
        if self.pending.is_none() {
            // Nothing went out (a form asked first), or the mock already finished it.
            self.time.line_sent = None;
        }
    }

    /// The day the line reads its text for: the selected day on Meine Zeit, else today.
    pub fn time_line_day(&self) -> String {
        let day = if self.model.screen == Screen::Zeit && self.time.quick_start.is_none() {
            self.time.selected_day.clone()
        } else {
            self.time_today()
        };
        if day.is_empty() { self.time_today() } else { day }
    }

    /// The line's text was saved: clear it, unless the person already typed something new.
    fn time_line_saved(&mut self) {
        if let Some(text) = self.time.line_sent.take()
            && self.time_line_text() == text
        {
            let from_modal = self.time.quick_start.is_some();
            self.time_clear_line(from_modal);
        }
    }

    fn time_clear_line(&mut self, from_modal: bool) {
        if from_modal {
            self.time.quick_start = None;
        } else {
            self.time.line.clear();
            self.time.line_open_while_running = false;
            self.time.recent_selected = None;
        }
        self.time.match_selected = None;
    }

    /// Start (or switch to) a ready `time.start` input as `time.parse` returned it.
    pub fn time_start_from_input(&mut self, input: &serde_json::Value, tx: &mut Tx) {
        let text = |k: &str| input.get(k).and_then(serde_json::Value::as_str).map(str::to_string);
        let edit = TimeEdit::Start {
            task: input.get("task").and_then(serde_json::Value::as_u64).map(|n| n as u32),
            project: text("project"),
            description: text("description"),
            billable: input.get("billable").and_then(serde_json::Value::as_bool),
            at: text("at"),
            from: None,
            favourite: None,
            previous_id: Some(self.time.timer.as_ref().map(|e| e.id.clone())),
            stop_description: None,
        };
        self.time_request_timer_change(Some(edit), tx);
    }

    /// Rows directly under the line while typing: the server's other readings
    /// once they are here, local name matches until then.
    pub fn time_line_rows(&self) -> Vec<LineRow> {
        let text = self.time_line_text();
        if text.is_empty() {
            return Vec::new();
        }
        if let Some(parse) = self.time_current_parse() {
            let add = parse.action.as_deref() == Some("add");
            return parse
                .choices
                .iter()
                .take(5)
                .map(|c| LineRow::Choice {
                    kind: c.kind.clone(),
                    label: c.label.clone(),
                    detail: c.detail.clone(),
                    input: c.input.clone(),
                    add,
                })
                .collect();
        }
        self.time_line_matches(&text)
            .into_iter()
            .take(5)
            .map(LineRow::Local)
            .collect()
    }

    pub fn time_start_line_row(&mut self, row: LineRow, tx: &mut Tx) {
        self.time_line_write(tx, |s, tx| match row {
            LineRow::Choice { input, add: true, .. } => s.submit(
                Edit::Time(TimeEdit::AddRaw(input)),
                Submitted::Time(TimeSubmitted::AddEntry { inline: true }),
                tx,
            ),
            LineRow::Choice { input, .. } => s.time_start_from_input(&input, tx),
            LineRow::Local(LineMatch::Project { slug, .. }) => s.time_start_project(slug, tx),
            LineRow::Local(LineMatch::Task { num, .. }) => s.time_start_on_task(num, tx),
        });
    }

    /// `↑/↓` on the line: walk the rows under it (or the capsules before typing).
    pub fn time_line_arrow(&mut self, down: bool) -> bool {
        let rows = self.time_line_rows().len();
        if rows == 0 {
            return false;
        }
        self.time.match_selected = match (self.time.match_selected, down) {
            (None, true) => Some(0),
            (None, false) => Some(rows - 1),
            (Some(i), true) if i + 1 < rows => Some(i + 1),
            (Some(_), true) => None,
            (Some(0), false) => None,
            (Some(i), false) => Some(i - 1),
        };
        true
    }

    pub fn time_fill_gap_as_before(&mut self, gap: &DayGap, tx: &mut Tx) {
        let prev = self
            .time
            .day_entries
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|p| p.entries.iter().find(|e| e.id == gap.prev_entry_id))
            .cloned();
        let Some(prev) = prev else { return };
        let zone = self.time_zone().to_string();
        let day = self.time.selected_day.clone();
        let Ok(start) = iso_time_with_clock(&day, &gap.start_hm, &zone) else {
            return;
        };
        let Ok(end) = iso_time_with_clock(&day, &gap.end_hm, &zone) else {
            return;
        };
        self.submit(
            Edit::Time(TimeEdit::Add {
                project: if prev.task.is_some() {
                    None
                } else {
                    prev.project.as_ref().map(|p| p.slug.clone())
                },
                task: prev.task.as_ref().map(|t| t.num),
                description: prev.description,
                billable: prev.billable,
                date: None,
                duration: None,
                start: Some(start),
                end: Some(end),
                actor: None,
            }),
            Submitted::Time(TimeSubmitted::AddEntry { inline: true }),
            tx,
        );
    }

    pub fn time_fill_gap_in_line(&mut self, gap: &DayGap, tx: &mut Tx) {
        self.time.line.text = messages::desktop_time_gap_phrase(&gap.end_hm, &gap.start_hm);
        self.time.line_open_while_running = true;
        tx.focus("zeit-line", true);
    }

    /// The same weekday a week earlier, finished entries only, as the web's `lastWeek`.
    pub fn time_load_last_week_day(&mut self) {
        let day = self.time.selected_day.clone();
        if day.is_empty() || day > self.time_today() {
            self.time.last_week_day = None;
            return;
        }
        let Some(me) = self.model.data.as_ref().map(|d| d.me.handle.clone()) else {
            return;
        };
        let source = plus_days(&day, -7);
        self.time.last_week_day = Some((day, None));
        self.load(Page::Time(TimePage::LastWeekDay(ListQuery {
            actor: Some(me),
            from: Some(source.clone()),
            to: Some(source),
            finished_only: true,
            limit: 100,
            ..Default::default()
        })));
    }

    /// Last week's entries on the selected day's weekday, once loaded for this day.
    pub fn time_last_week_entries(&self) -> Option<&[TimeEntry]> {
        match &self.time.last_week_day {
            Some((day, Some(Ok(entries)))) if *day == self.time.selected_day => Some(entries),
            _ => None,
        }
    }

    /// No batch write to the day is running or waiting for the day to reload.
    pub fn time_day_batch_ready(&self) -> bool {
        self.time.day_batch == DayBatch::Idle && self.pending.is_none()
    }

    /// "Wie letzten Dienstag": that one day's entries, at the same clock times, on the
    /// selected day (`Mine.tsx` `copyFrom`). No other day is touched.
    pub fn time_copy_day_from_last_week(&mut self, tx: &mut Tx) {
        if !self.time_day_batch_ready() || !self.time_day_rows().is_empty() {
            return;
        }
        let zone = self.time_zone().to_string();
        let day = self.time.selected_day.clone();
        let Some(source) = self.time_last_week_entries() else { return };
        let mut source: Vec<TimeEntry> = source.to_vec();
        source.sort_by(|a, b| a.started_at.cmp(&b.started_at));
        let items: Vec<(String, serde_json::Value)> = source
            .iter()
            .filter_map(|entry| copy_to_day(entry, &day, &zone))
            .collect();
        if items.is_empty() {
            return;
        }
        let label = messages::desktop_time_copied_weekday(weekday_name_accusative(&day));
        self.time.day_batch = DayBatch::Writing;
        self.submit(
            Edit::Time(TimeEdit::AddMany(items)),
            Submitted::Time(TimeSubmitted::CopiedDay(label)),
            tx,
        );
    }

    pub fn time_open_copy_day(&mut self, entry: TimeEntry, tx: &mut Tx) {
        let mut date = TextEdit::default();
        date.text = self.time_today();
        self.time.entry_menu = None;
        self.time.copy_day = Some(CopyDayState {
            entry,
            baseline: date.text.clone(),
            date,
            error: None,
        });
        tx.focus("copy-day-date", true);
    }

    pub fn time_submit_copy_day(&mut self, tx: &mut Tx) {
        let zone = self.time_zone().to_string();
        let Some(form) = self.time.copy_day.as_mut() else {
            return;
        };
        let target_day = form.date.text.trim().to_string();
        if chrono::NaiveDate::parse_from_str(&target_day, "%Y-%m-%d").is_err() {
            form.error = Some(messages::desktop_time_iso_date_required().into());
            return;
        }
        let start_hm = local_clock(&form.entry.started_at, &zone);
        let end_hm = form
            .entry
            .ended_at
            .as_deref()
            .map(|t| local_clock(t, &zone))
            .unwrap_or_else(|| "10:00".into());
        let Ok(start) = iso_time_with_clock(&target_day, &start_hm, &zone) else {
            form.error = Some(messages::desktop_time_invalid_start_time().into());
            return;
        };
        let Ok(end) = iso_time_with_clock(&target_day, &end_hm, &zone) else {
            form.error = Some(messages::desktop_time_invalid_end_time().into());
            return;
        };
        let entry = form.entry.clone();
        self.time.copy_day = None;
        self.submit(
            Edit::Time(TimeEdit::Add {
                project: if entry.task.is_some() {
                    None
                } else {
                    entry.project.as_ref().map(|p| p.slug.clone())
                },
                task: entry.task.as_ref().map(|t| t.num),
                description: entry.description,
                billable: entry.billable,
                date: None,
                duration: None,
                start: Some(start),
                end: Some(end),
                actor: None,
            }),
            Submitted::Time(TimeSubmitted::AddEntry { inline: true }),
            tx,
        );
    }

    pub fn time_toggle_bulk_select(&mut self, id: String) {
        if !self.time.selected_ids.remove(&id) {
            self.time.selected_ids.insert(id);
        }
        if self.time.selected_ids.is_empty() {
            self.time.bulk_popup = None;
        }
    }

    pub fn time_bulk_delete(&mut self, tx: &mut Tx) {
        let ids: Vec<String> = self.time.selected_ids.drain().collect();
        self.time.bulk_popup = None;
        if ids.is_empty() {
            return;
        }
        self.submit(
            Edit::Time(TimeEdit::BulkDelete(ids)),
            Submitted::Time(TimeSubmitted::BulkDelete),
            tx,
        );
    }

    pub fn time_bulk_set_billable(&mut self, billable: bool, tx: &mut Tx) {
        let ids: Vec<String> = self.time.selected_ids.drain().collect();
        self.time.bulk_popup = None;
        if ids.is_empty() {
            return;
        }
        self.submit(
            Edit::Time(TimeEdit::BulkUpdate {
                ids,
                project: None,
                task: None,
                billable: Some(billable),
                description: None,
            }),
            Submitted::Time(TimeSubmitted::BulkUpdate),
            tx,
        );
    }

    pub fn time_bulk_set_project(&mut self, slug: Option<String>, tx: &mut Tx) {
        let ids: Vec<String> = self.time.selected_ids.drain().collect();
        self.time.bulk_popup = None;
        if ids.is_empty() {
            return;
        }
        self.submit(
            Edit::Time(TimeEdit::BulkUpdate {
                ids,
                project: Some(slug),
                task: Some(None),
                billable: None,
                description: None,
            }),
            Submitted::Time(TimeSubmitted::BulkUpdate),
            tx,
        );
    }

    pub fn time_bulk_set_description(&mut self, tx: &mut Tx) {
        let desc = self.time.bulk_text.text.trim().to_string();
        if desc.is_empty() {
            return;
        }
        let ids: Vec<String> = self.time.selected_ids.drain().collect();
        self.time.bulk_text.clear();
        self.time.bulk_popup = None;
        if ids.is_empty() {
            return;
        }
        self.submit(
            Edit::Time(TimeEdit::BulkUpdate {
                ids,
                project: None,
                task: None,
                billable: None,
                description: Some(desc),
            }),
            Submitted::Time(TimeSubmitted::BulkUpdate),
            tx,
        );
    }

    // Day suggestions (time.suggest_day / time.suggestion_dismiss / time.add)
    pub fn time_accept_suggestion(&mut self, sug: DaySuggestion, tx: &mut Tx) {
        if !self.time_day_batch_ready() {
            return;
        }
        self.submit(
            Edit::Time(TimeEdit::AddRaw(suggestion_body(&sug, self.workspace_language()))),
            Submitted::Time(TimeSubmitted::AddEntry { inline: true }),
            tx,
        );
    }

    /// "Alle N übernehmen": every suggestion that fits, as one write and one undo.
    /// Blocked until the day has been reloaded after the last batch, so what a lost
    /// reply booked is on screen and no longer fits.
    pub fn time_accept_all_suggestions(&mut self, tx: &mut Tx) {
        if !self.time_day_batch_ready() {
            return;
        }
        let zone = self.time_zone().to_string();
        let language = self.workspace_language();
        let bodies: Vec<(String, serde_json::Value)> = self
            .time_fitting_suggestions()
            .into_iter()
            .filter(|sug| sug.project.is_some() || sug.task.is_some())
            .map(|sug| {
                let label = format!(
                    "{}–{} {}",
                    local_clock(&sug.started_at, &zone),
                    local_clock(&sug.ended_at, &zone),
                    if sug.title.is_empty() { &sug.description } else { &sug.title },
                );
                (label, suggestion_body(&sug, language))
            })
            .collect();
        if bodies.is_empty() {
            return;
        }
        self.time.day_batch = DayBatch::Writing;
        self.submit(
            Edit::Time(TimeEdit::AddMany(bodies)),
            Submitted::Time(TimeSubmitted::AcceptedMany),
            tx,
        );
    }

    /// The selected day's suggestions that fit, as on the web: one thing at a time and
    /// never over tracked time, so accepting them never books the same minutes twice.
    pub fn time_fitting_suggestions(&self) -> Vec<DaySuggestion> {
        let day = &self.time.selected_day;
        let mut seen: Vec<DaySuggestion> = self
            .time
            .suggestions
            .as_ref()
            .filter(|s| s.date == *day)
            .map(|s| s.suggestions.iter().filter(|x| !x.dismissed).cloned().collect())
            .unwrap_or_default();
        seen.sort_by(|a, b| a.started_at.cmp(&b.started_at));
        let now = Utc::now();
        let tracked: Vec<(DateTime<Utc>, DateTime<Utc>)> = self
            .time
            .day_entries
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map(|page| {
                page.entries
                    .iter()
                    .filter_map(|e| {
                        let start = crate::api::parse_time(&e.started_at)?;
                        let end = e.ended_at.as_deref().and_then(crate::api::parse_time).unwrap_or(now);
                        Some((start, end))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut free: Option<DateTime<Utc>> = None;
        let mut out = Vec::new();
        for sug in seen {
            let (Some(start), Some(end)) = (crate::api::parse_time(&sug.started_at), crate::api::parse_time(&sug.ended_at)) else {
                continue;
            };
            let over_tracked = tracked.iter().any(|(s, e)| start < *e && end > *s);
            if free.is_some_and(|free| start < free) || over_tracked {
                continue;
            }
            free = Some(end);
            out.push(sug);
        }
        out
    }

    pub fn time_dismiss_suggestion(&mut self, date: String, fingerprint: String, tx: &mut Tx) {
        self.submit(
            Edit::Time(TimeEdit::DismissSuggestion { date, fingerprint }),
            Submitted::Time(TimeSubmitted::DismissSuggestion),
            tx,
        );
    }

    // Absences (time.absence_add / time.absence_delete)
    pub fn time_toggle_absence_panel(&mut self) {
        self.time.absence_open = !self.time.absence_open;
        if self.time.absence_open {
            if self.time.absence_from.text.is_empty() {
                self.time.absence_from.text = self.time.selected_day.clone();
            }
            if self.time.absence_to.text.is_empty() {
                self.time.absence_to.text = self.time.selected_day.clone();
            }
            self.time.absence_error = None;
        }
    }

    pub fn time_submit_absence(&mut self, tx: &mut Tx) {
        let from = self.time.absence_from.text.trim().to_string();
        let to = self.time.absence_to.text.trim().to_string();
        if chrono::NaiveDate::parse_from_str(&from, "%Y-%m-%d").is_err()
            || chrono::NaiveDate::parse_from_str(&to, "%Y-%m-%d").is_err()
        {
            self.time.absence_error = Some(messages::desktop_time_iso_date_required().into());
            return;
        }
        if to < from {
            self.time.absence_error = Some(messages::desktop_time_end_date_before_start().into());
            return;
        }
        if self.time.absence_half_day && from != to {
            self.time.absence_error = Some(messages::desktop_time_half_day_requires_one_date().into());
            return;
        }
        self.time.absence_error = None;
        let note = self.time.absence_note.text.trim().to_string();
        self.submit(
            Edit::Time(TimeEdit::AddAbsence {
                kind: self.time.absence_kind.clone(),
                from,
                to,
                half_day: self.time.absence_half_day,
                note: (!note.is_empty()).then_some(note),
            }),
            Submitted::Time(TimeSubmitted::AddAbsence),
            tx,
        );
    }

    pub fn time_delete_absence(&mut self, id: String, tx: &mut Tx) {
        self.submit(
            Edit::Time(TimeEdit::DeleteAbsence(id)),
            Submitted::Time(TimeSubmitted::DeleteAbsence),
            tx,
        );
    }

    pub fn time_pending_stack(&self) -> Vec<PendingWeek> {
        let Some(Ok(overview)) = &self.time.team.overview else {
            return Vec::new();
        };
        let mut front = Vec::new();
        let mut back = Vec::new();
        for w in &overview.pending_weeks {
            let handle = w.person.clone().unwrap_or_default();
            let key = (handle, w.week.clone());
            if self.time.team.skipped_approvals.contains(&key) {
                back.push(w.clone());
            } else {
                front.push(w.clone());
            }
        }
        front.extend(back);
        front
    }

    /// The week "Woche einreichen" offers, as on the web: the shown week when it is
    /// over, otherwise last week.
    pub fn time_hand_in_week(&self) -> String {
        let current = monday(&self.time_today());
        if self.time.week >= current { plus_days(&current, -7) } else { self.time.week.clone() }
    }

    fn time_load_hand_in(&mut self) {
        let week = self.time_hand_in_week();
        if self.time.hand_in.as_ref().is_none_or(|(k, _)| *k != week) {
            self.time.hand_in = Some((week.clone(), None));
        }
        self.load(Page::Time(TimePage::HandInWeek(week)));
    }

    pub fn time_hand_in_sheet(&self) -> Option<&Timesheet> {
        let week = self.time_hand_in_week();
        self.time
            .hand_in
            .as_ref()
            .filter(|(k, _)| *k == week)
            .and_then(|(_, r)| r.as_ref())
            .and_then(|r| r.as_ref().ok())
    }

    /// "Woche einreichen": hand in the offered week in one click.
    pub fn time_hand_in(&mut self, tx: &mut Tx) {
        let week = self.time_hand_in_week();
        let label = messages::desktop_time_submitted_week_number(week_number(&week));
        self.submit(
            Edit::Time(TimeEdit::SubmitWeek(week)),
            Submitted::Time(TimeSubmitted::Decided(label)),
            tx,
        );
    }

    pub fn time_skip_top_approval(&mut self) {
        if let Some(top) = self.time_pending_stack().first() {
            let key = (top.person.clone().unwrap_or_default(), top.week.clone());
            self.time.team.skipped_approvals.retain(|k| k != &key);
            self.time.team.skipped_approvals.push(key);
            self.time.team.reject_card = None;
        }
    }

    pub fn time_start_on_task(&mut self, task_num: u32, tx: &mut Tx) {
        let edit = TimeEdit::Start {
            task: Some(task_num),
            project: None,
            description: None,
            billable: None,
            at: None,
            from: None,
            favourite: None,
            previous_id: Some(self.time.timer.as_ref().map(|e| e.id.clone())),
            stop_description: None,
        };
        self.time_request_timer_change(Some(edit), tx);
    }

    pub fn time_continue_entry(&mut self, entry_id: String, tx: &mut Tx) {
        let edit = TimeEdit::Start {
            task: None,
            project: None,
            description: None,
            billable: None,
            at: None,
            from: Some(entry_id),
            favourite: None,
            previous_id: Some(self.time.timer.as_ref().map(|e| e.id.clone())),
            stop_description: None,
        };
        self.time_request_timer_change(Some(edit), tx);
    }

    pub fn time_stop_timer(&mut self, tx: &mut Tx) {
        if self.time.timer.is_none() {
            return;
        }
        self.time_request_timer_change(None, tx);
    }

    fn time_request_timer_change(&mut self, start_edit: Option<TimeEdit>, tx: &mut Tx) {
        if self.time.write_unknown == Some(WriteCheck::Timer) {
            self.error = Some(messages::desktop_time_checking_timer().into());
            return;
        }
        if let Some(running) = self.time.timer.clone() {
            if let Some(reason) = freeze_reason(&running, self.time.settings.as_ref(), self.time_zone(), &[]) {
                self.error = Some(reason);
                return;
            }
            let require_desc = self
                .time
                .settings
                .as_ref()
                .is_some_and(|s| s.require_description);
            if require_desc && running.description.trim().is_empty() {
                let action = match start_edit {
                    Some(edit) => PendingTimerAction::Switch { entry: running, edit },
                    None => PendingTimerAction::Stop { entry: running },
                };
                self.time.stop_desc = Some(StopDescForm {
                    action,
                    description: TextEdit::default(),
                    error: None,
                });
                tx.focus("stop-desc-input", true);
                return;
            }
            match start_edit {
                Some(edit) => self.submit(Edit::Time(edit), Submitted::Time(TimeSubmitted::Switch), tx),
                None => self.submit(
                    Edit::Time(TimeEdit::Stop {
                        id: Some(running.id),
                        at: None,
                        description: None,
                    }),
                    Submitted::Time(TimeSubmitted::Stop),
                    tx,
                ),
            }
        } else if let Some(edit) = start_edit {
            self.submit(Edit::Time(edit), Submitted::Time(TimeSubmitted::Start), tx);
        }
    }

    pub fn time_submit_stop_desc(&mut self, tx: &mut Tx) {
        let Some(form) = self.time.stop_desc.as_mut() else {
            return;
        };
        let text = form.description.text.trim().to_string();
        if text.is_empty() {
            form.error = Some(messages::desktop_time_description_required().into());
            return;
        }
        let action = form.action.clone();
        self.time.stop_desc = None;
        match action {
            PendingTimerAction::Stop { entry } => {
                self.submit(
                    Edit::Time(TimeEdit::Stop {
                        id: Some(entry.id),
                        at: None,
                        description: Some(text),
                    }),
                    Submitted::Time(TimeSubmitted::Stop),
                    tx,
                );
            }
            PendingTimerAction::Switch { mut edit, .. } => {
                if let TimeEdit::Start { ref mut stop_description, .. } = edit {
                    *stop_description = Some(text);
                }
                self.submit(Edit::Time(edit), Submitted::Time(TimeSubmitted::Switch), tx);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Entry add / edit / split / delete
    // -----------------------------------------------------------------------

    pub fn time_open_log_modal(&mut self, seed: EntrySeed, tx: &mut Tx) {
        let zone = self.time_zone().to_string();
        self.time.modal_entry = Some(EntryFormState::new(seed, None, &zone, true));
        tx.focus("entry-form-duration", true);
    }

    #[allow(dead_code)]
    pub fn time_toggle_inline_add(&mut self, tx: &mut Tx) {
        if self.time.inline_add.is_some() {
            self.time.inline_add = None;
            return;
        }
        let today = self.time_today();
        let week = self.time.week.clone();
        let end = plus_days(&week, 6);
        let date = if today >= week && today <= end { today } else { week };
        let zone = self.time_zone().to_string();
        self.time.inline_add = Some(EntryFormState::new(
            EntrySeed {
                date: Some(date),
                ..Default::default()
            },
            None,
            &zone,
            false,
        ));
        tx.focus("entry-form-duration", true);
    }

    pub fn time_open_inline_edit(&mut self, entry: TimeEntry, tx: &mut Tx) {
        let zone = self.time_zone().to_string();
        self.time.entry_menu = None;
        self.time.inline_edit = Some(EntryFormState::new(EntrySeed::default(), Some(entry), &zone, false));
        tx.focus("entry-form-desc", true);
    }

    pub fn time_open_modal_edit(&mut self, entry: TimeEntry, tx: &mut Tx) {
        let zone = self.time_zone().to_string();
        self.time.entry_menu = None;
        self.time.calendar_entry = None;
        self.time.modal_entry = Some(EntryFormState::new(EntrySeed::default(), Some(entry), &zone, true));
        tx.focus("entry-form-desc", true);
    }

    pub fn time_submit_entry_form(&mut self, which: u8, tx: &mut Tx) {
        // which: 0 = inline_add, 1 = inline_edit, 2 = modal_entry
        let zone = self.time_zone().to_string();
        let default_billable_for = |slug: Option<&str>| -> bool {
            slug.and_then(|s| {
                self.model
                    .data
                    .as_ref()?
                    .projects
                    .iter()
                    .find(|p| p.slug == s)
                    .map(|p| p.billable)
            })
            .unwrap_or(false)
        };
        let req_project = self.time.settings.as_ref().is_some_and(|s| s.require_project);
        let req_desc = self.time.settings.as_ref().is_some_and(|s| s.require_description);
        let form = match which {
            0 => self.time.inline_add.as_mut(),
            1 => self.time.inline_edit.as_mut(),
            _ => self.time.modal_entry.as_mut(),
        };
        let Some(form) = form else { return };
        form.error = None;
        let running = form.editing.as_ref().is_some_and(|e| e.ended_at.is_none());
        let project = form.project.clone().filter(|s| !s.is_empty());
        let task = form.task.value.as_ref().and_then(|v| v.task);
        let desc = form.description.text.clone();
        let billable = form
            .billable
            .unwrap_or_else(|| default_billable_for(project.as_deref()));

        if req_project && project.is_none() && task.is_none() {
            form.error = Some(messages::desktop_time_project_required().into());
            return;
        }
        if req_desc && !running && desc.trim().is_empty() {
            form.error = Some(messages::desktop_time_description_required().into());
            return;
        }

        if let Some(editing) = form.editing.clone() {
            let start_iso = if form.start.text == form.initial_start {
                form.initial_start_instant.clone()
            } else {
                match date_time_iso(&form.start.text, &zone, false, false) {
                    Ok(iso) => Some(iso),
                    Err(err) => {
                        form.error = Some(err);
                        return;
                    }
                }
            };
            let end_iso = if running {
                None
            } else if form.end.text == form.initial_end {
                form.initial_end_instant.clone()
            } else {
                match date_time_iso(&form.end.text, &zone, false, false) {
                    Ok(iso) => Some(iso),
                    Err(err) => {
                        form.error = Some(err);
                        return;
                    }
                }
            };
            if let (Some(s), Some(e)) = (&start_iso, &end_iso) {
                if api::parse_time(e) <= api::parse_time(s) {
                    form.error = Some(messages::desktop_time_end_before_start().into());
                    return;
                }
            }
            let patch = TimeEdit::Update {
                id: editing.id,
                project: (project != form.initial_project).then_some(project.clone()),
                task: (task != form.initial_task || project != form.initial_project).then_some(task),
                description: (desc != form.initial_description).then_some(desc),
                billable: form
                    .billable
                    .filter(|_| form.billable != form.initial_billable || project != form.initial_project),
                start: (form.start.text != form.initial_start).then(|| start_iso.unwrap_or_default()),
                end: (!running && form.end.text != form.initial_end)
                    .then(|| end_iso.unwrap_or_default()),
            };
            self.submit(
                Edit::Time(patch),
                Submitted::Time(TimeSubmitted::UpdateEntry),
                tx,
            );
        } else {
            let (date, duration, start, end) = match form.mode {
                EntryMode::Duration => {
                    let d = form.day.text.trim().to_string();
                    let dur = normalize_duration_input(&form.duration.text);
                    if d.len() != 10 {
                        form.error = Some(messages::desktop_time_valid_iso_date_required().into());
                        return;
                    }
                    if dur.is_empty() || preview_duration(&dur).unwrap_or(0) <= 0 {
                        form.error = Some(messages::desktop_time_duration_required().into());
                        return;
                    }
                    (Some(d), Some(dur), None, None)
                }
                EntryMode::Interval => {
                    let s = if form.start.text == form.initial_start && form.initial_start_instant.is_some() {
                        form.initial_start_instant.clone().unwrap()
                    } else {
                        match date_time_iso(&form.start.text, &zone, false, false) {
                            Ok(iso) => iso,
                            Err(err) => {
                                form.error = Some(err);
                                return;
                            }
                        }
                    };
                    let e = if form.end.text == form.initial_end && form.initial_end_instant.is_some() {
                        form.initial_end_instant.clone().unwrap()
                    } else {
                        match date_time_iso(&form.end.text, &zone, false, false) {
                            Ok(iso) => iso,
                            Err(err) => {
                                form.error = Some(err);
                                return;
                            }
                        }
                    };
                    if api::parse_time(&e) <= api::parse_time(&s) {
                        form.error = Some(messages::desktop_time_end_before_start().into());
                        return;
                    }
                    (None, None, Some(s), Some(e))
                }
            };
            let edit = TimeEdit::Add {
                project,
                task,
                description: desc,
                billable,
                date,
                duration,
                start,
                end,
                actor: form.actor.clone(),
            };
            self.submit(
                Edit::Time(edit),
                Submitted::Time(TimeSubmitted::AddEntry { inline: which == 0 }),
                tx,
            );
        }
    }

    pub fn time_open_split(&mut self, entry: TimeEntry, tx: &mut Tx) {
        let zone = self.time_zone().to_string();
        let mid_iso = match (
            api::parse_time(&entry.started_at),
            entry.ended_at.as_deref().and_then(api::parse_time),
        ) {
            (Some(s), Some(e)) => {
                let mid = s.timestamp_millis() + (e.timestamp_millis() - s.timestamp_millis()) / 2;
                local_input(&ms_to_iso(mid), &zone)
            }
            _ => local_input(&entry.started_at, &zone),
        };
        let mut at = TextEdit::default();
        at.text = mid_iso;
        self.time.entry_menu = None;
        self.time.split_form = Some(SplitFormState { entry, baseline: at.text.clone(), at, error: None });
        tx.focus("split-at-input", true);
    }

    pub fn time_submit_split(&mut self, tx: &mut Tx) {
        let zone = self.time_zone().to_string();
        let Some(form) = self.time.split_form.as_mut() else { return };
        let at_iso = match date_time_iso(&form.at.text, &zone, false, false) {
            Ok(iso) => iso,
            Err(err) => {
                form.error = Some(err);
                return;
            }
        };
        let id = form.entry.id.clone();
        self.submit(
            Edit::Time(TimeEdit::Split { id, at: at_iso }),
            Submitted::Time(TimeSubmitted::SplitEntry),
            tx,
        );
    }

    pub fn time_delete_entry(&mut self, id: String, tx: &mut Tx) {
        self.time.entry_menu = None;
        self.time.calendar_entry = None;
        self.submit(
            Edit::Time(TimeEdit::Delete(id)),
            Submitted::Time(TimeSubmitted::DeleteEntry),
            tx,
        );
    }

    // -----------------------------------------------------------------------
    // Week grid actions
    // -----------------------------------------------------------------------

    pub fn time_week_rows(&self) -> Vec<WeekRow> {
        let mut rows = self
            .time
            .day_week
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map(|w| w.rows.clone())
            .unwrap_or_default();
        for extra in &self.time.extras {
            if !rows.iter().any(|r| {
                r.project.as_ref().map(|p| p.slug.as_str())
                    == extra.project.as_ref().map(|p| p.slug.as_str())
                    && r.task.as_ref().map(|t| t.num) == extra.task.as_ref().map(|t| t.num)
            }) {
                rows.push(extra.clone());
            }
        }
        rows
    }

    pub fn time_open_cell(&mut self, row_idx: usize, col: usize, tx: &mut Tx) {
        let Some(Ok(sheet)) = self.time.day_week.as_ref() else { return };
        let rows = self.time_week_rows();
        let Some(row) = rows.get(row_idx) else { return };
        let Some(day) = sheet.days.get(col) else { return };
        let today = self.time_today();
        let locked = self
            .time
            .settings
            .as_ref()
            .and_then(|s| s.locked_until.as_deref())
            .is_some_and(|l| day.as_str() <= l);
        let me = self.model.data.as_ref().map(|d| d.me.handle.as_str()).unwrap_or("");
        let may_edit = (self.time.week_actor.is_none()
            || self.time.week_actor.as_deref() == Some(me)
            || self.time_is_owner())
            && sheet.state != "approved";
        if !may_edit || locked || day.as_str() > today.as_str() {
            return;
        }
        let secs = row.seconds.get(col).copied().unwrap_or(0);
        let orig = if secs > 0 {
            format_duration(secs, false)
        } else {
            String::new()
        };
        let mut input = TextEdit::default();
        input.text = orig.clone();
        self.time.grid_focus = (row_idx, col);
        self.time.cell_edit = Some(CellEditState {
            row_idx,
            col,
            row_key: row.row_key(),
            date: day.clone(),
            project: row.project.as_ref().map(|p| p.slug.clone()),
            task: row.task.as_ref().map(|t| t.num),
            original: orig,
            input,
            error: None,
        });
        tx.focus("week-cell-input", true);
    }

    pub fn time_commit_cell(&mut self, advance: bool, tx: &mut Tx) {
        let Some(cell) = self.time.cell_edit.as_mut() else { return };
        let raw = cell.input.text.trim().to_string();
        if raw == cell.original {
            let (r, c) = (cell.row_idx, cell.col);
            self.time.cell_edit = None;
            if advance {
                self.time_move_grid(r, c, 0, 1, tx);
            }
            return;
        }
        if preview_duration(&raw).is_none() {
            cell.error = Some(messages::desktop_time_duration_required().into());
            return;
        }
        let duration = if raw.is_empty() {
            "0".into()
        } else {
            normalize_duration_input(&raw)
        };
        let edit = TimeEdit::SetCell {
            actor: self.time.week_actor.clone(),
            date: cell.date.clone(),
            project: cell.project.clone(),
            task: cell.task,
            duration,
        };
        let (r, c) = (cell.row_idx, cell.col);
        self.time.cell_edit = None;
        self.submit(Edit::Time(edit), Submitted::Time(TimeSubmitted::SetCell), tx);
        if advance {
            self.time_move_grid(r, c, 0, 1, tx);
        }
    }

    fn time_move_grid(&mut self, row: usize, col: usize, dr: isize, dc: isize, tx: &mut Tx) {
        let rows = self.time_week_rows().len();
        if rows == 0 {
            return;
        }
        let next_row = (row as isize + dr).clamp(0, rows as isize - 1) as usize;
        let next_col = (col as isize + dc).clamp(0, 6) as usize;
        self.time.grid_focus = (next_row, next_col);
        tx.focus(&format!("week-cell-{next_row}-{next_col}"), true);
    }

    pub fn time_add_week_row(&mut self, tx: &mut Tx) {
        let Some(form) = self.time.add_row.as_mut() else { return };
        let Some(slug) = form.project.clone().filter(|s| !s.is_empty()) else {
            form.error = Some(messages::desktop_time_project_required().into());
            return;
        };
        let project = self
            .model
            .data
            .as_ref()
            .and_then(|d| d.projects.iter().find(|p| p.slug == slug))
            .cloned();
        let Some(project) = project else { return };
        let task = form.task.value.as_ref().and_then(|v| {
            v.task.map(|num| WeekTask {
                id: format!("task-{num}"),
                num,
                title: v.label.clone(),
            })
        });
        let row = WeekRow {
            project_id: Some(project.id.clone()),
            task_id: task.as_ref().map(|t| t.id.clone()),
            project: Some(WeekProject {
                id: project.id,
                slug: project.slug,
                name: project.name,
            }),
            task,
            seconds: vec![0; 7],
        };
        if !self.time.extras.iter().any(|r| r.row_key() == row.row_key()) {
            self.time.extras.push(row);
        }
        self.time.add_row = None;
        tx.blur();
    }

    pub fn time_copy_last_week(&mut self, with_time: bool, tx: &mut Tx) {
        self.time.copy_menu = false;
        let to = self.time.week.clone();
        let from = plus_days(&to, -7);
        self.submit(
            Edit::Time(TimeEdit::CopyWeek { from, to, with_time }),
            Submitted::Time(TimeSubmitted::CopyWeek),
            tx,
        );
    }

    pub fn time_submit_week(&mut self, tx: &mut Tx) {
        let week = self.time.week.clone();
        self.submit(
            Edit::Time(TimeEdit::SubmitWeek(week)),
            Submitted::Time(TimeSubmitted::SubmitWeek),
            tx,
        );
    }

    pub fn time_reopen_week(&mut self, actor: String, week: String, tx: &mut Tx) {
        self.submit(
            Edit::Time(TimeEdit::ReopenWeek { actor, week }),
            Submitted::Time(TimeSubmitted::ReopenWeek),
            tx,
        );
    }

    // -----------------------------------------------------------------------
    // Team review & findings
    // -----------------------------------------------------------------------

    pub fn time_open_review(&mut self, actor: String, week: String) {
        self.time.team.review = Some(WeekReviewState {
            actor: actor.clone(),
            week: week.clone(),
            timesheet: None,
            audit: None,
            returning: false,
            note: TextEdit::default(),
        });
        self.load(Page::Time(TimePage::ReviewWeek {
            actor: actor.clone(),
            week: week.clone(),
        }));
        self.load(Page::Time(TimePage::ReviewAudit { actor, week }));
    }

    pub fn time_approve_review(&mut self, tx: &mut Tx) {
        let Some(review) = &self.time.team.review else { return };
        let (actor, week) = (review.actor.clone(), review.week.clone());
        // Approve what the review shows: the server refuses a week changed since.
        let Some(Ok(sheet)) = &review.timesheet else { return };
        let revision = sheet.revision.clone();
        self.submit(
            Edit::Time(TimeEdit::ApproveWeek { actor, week, revision }),
            Submitted::Time(TimeSubmitted::ApproveWeek),
            tx,
        );
    }

    pub fn time_reject_review(&mut self, tx: &mut Tx) {
        let Some(review) = self.time.team.review.as_mut() else { return };
        if !review.returning {
            review.returning = true;
            tx.focus("review-reject-note", true);
            return;
        }
        let note = review.note.text.trim().to_string();
        if note.is_empty() {
            return;
        }
        let (actor, week) = (review.actor.clone(), review.week.clone());
        self.submit(
            Edit::Time(TimeEdit::RejectWeek { actor, week, note }),
            Submitted::Time(TimeSubmitted::RejectWeek),
            tx,
        );
    }

    pub fn time_open_finding(&mut self, finding: Finding) {
        let ids: Vec<String> = finding.entries.iter().take(500).cloned().collect();
        self.time.team.finding = Some(FindingDetailState {
            finding,
            entries: if ids.is_empty() { Some(Ok(Vec::new())) } else { None },
            comment: TextEdit::default(),
        });
        if !ids.is_empty() {
            self.load(Page::Time(TimePage::FindingEntries(ids)));
        }
    }

    pub fn time_comment_finding(&mut self, tx: &mut Tx) {
        let Some(detail) = &self.time.team.finding else { return };
        let Some(&num) = detail.finding.tasks.first() else { return };
        let body = detail.comment.text.trim().to_string();
        if body.is_empty() {
            return;
        }
        let task = self
            .model
            .data
            .as_ref()
            .and_then(|d| d.tasks.iter().chain(&d.done).find(|t| t.num == num))
            .cloned()
            .unwrap_or(api::Task {
                id: num.to_string(),
                num,
                ..Default::default()
            });
        self.submit(
            Edit::Comment(task, body),
            Submitted::Time(TimeSubmitted::FindingComment),
            tx,
        );
    }

    pub fn time_followup_finding(&mut self, tx: &mut Tx) {
        let language = self.workspace_language();
        let Some(detail) = &self.time.team.finding else { return };
        let Some(person) = detail.finding.people.first().cloned() else { return };
        let project = detail
            .entries
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|rows| rows.first())
            .and_then(|e| e.project.as_ref().map(|p| p.slug.clone()));
        let task_suffix = detail
            .finding
            .tasks
            .first()
            .map(|n| format!(" · Z-{n}"))
            .unwrap_or_default();
        let body = format!("{}{task_suffix}", crate::api::time::finding_text_in(language, &detail.finding));
        self.submit(
            Edit::Create(api::NewTask {
                title: messages::desktop_time_review_time_entry_in(language).into(),
                body: Some(body),
                assignee: Some(person),
                project,
                status: api::Status::Todo,
                ..Default::default()
            }),
            Submitted::Time(TimeSubmitted::FindingFollowUp),
            tx,
        );
    }

    // -----------------------------------------------------------------------
    // Report drill-down & native export
    // -----------------------------------------------------------------------

    pub fn time_open_drill(&mut self, row: ReportRow, path: Vec<ReportRow>) {
        let (base_from, base_to, _) = self.time_report_range();
        let find_dim = |dim: &str| -> Option<Option<String>> {
            path.iter()
                .find(|r| r.group_by.as_deref() == Some(dim))
                .map(|r| r.key.clone())
        };
        let person = find_dim("person")
            .and_then(|k| k)
            .or_else(|| self.time.report.person.clone());
        let project = find_dim("project")
            .and_then(|k| k)
            .or_else(|| self.time.report.project.clone());
        let client = find_dim("client")
            .and_then(|k| k)
            .or_else(|| self.time.report.client.clone());
        let task = find_dim("task")
            .and_then(|k| k)
            .and_then(|k| k.trim_start_matches("Z-").parse::<u32>().ok())
            .or_else(|| self.time.report.task.value.as_ref().and_then(|v| v.task));
        let day = find_dim("day").and_then(|k| k);
        let week = find_dim("week").and_then(|k| k);
        let month = find_dim("month").and_then(|k| k);
        let from = [
            Some(base_from),
            day.clone(),
            week.clone(),
            month.as_ref().map(|m| format!("{m}-01")),
        ]
        .into_iter()
        .flatten()
        .max()
        .unwrap_or_default();
        let to = [
            Some(base_to),
            day,
            week.map(|w| plus_days(&w, 6)),
            month.as_deref().and_then(end_of_month),
        ]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or_default();
        let billable = find_dim("billable")
            .and_then(|k| k)
            .map(|k| k == "true")
            .or(self.time.report.billable);
        let tag = find_dim("tag").and_then(|k| k);
        let query = ListQuery {
            actor: Some(person.unwrap_or_else(|| "*".into())),
            from: Some(from.clone()),
            to: Some(to.clone()),
            project,
            client,
            task,
            billable,
            invoiced: self.time.report.invoiced,
            finished_only: true,
            tag,
            limit: 500,
            ..Default::default()
        };
        self.time.report.drill = Some(ReportDrillState {
            label: row.label,
            seconds: row.seconds,
            path,
            from,
            to,
            entries: None,
        });
        self.load(Page::Time(TimePage::ReportDrill(query)));
    }

    pub fn time_export_report(&mut self, format: &str, tx: &mut Tx) {
        self.time.report.export_menu = false;
        let (from, to, valid) = self.time_report_range();
        if !valid {
            return;
        }
        let r = &self.time.report;
        let mut payload = report_payload(&ReportQuery {
            from,
            to,
            group_by: r.groups.clone(),
            person: r.person.clone(),
            project: r.project.clone(),
            client: r.client.clone(),
            task: r.task.value.as_ref().and_then(|v| v.task),
            billable: r.billable,
            invoiced: r.invoiced,
        });
        payload["kind"] = json!("summary");
        payload["format"] = json!(format);
        payload["showAmounts"] = json!(self.time_is_owner());
        payload.as_object_mut().map(|m| m.remove("finishedOnly"));
        self.submit(
            Edit::Time(TimeEdit::Export(payload)),
            Submitted::Time(TimeSubmitted::Export),
            tx,
        );
    }

    pub fn time_export_billing(&mut self, format: &str, invoice_ref: Option<String>, tx: &mut Tx) {
        let mut payload = json!({
            "kind": "leistungsnachweis",
            "format": format,
            "showAmounts": self.time.billing.amounts,
        });
        if let Some(inv) = invoice_ref {
            payload["invoiceRef"] = json!(inv);
        } else {
            let ids: Vec<String> = self
                .time
                .billing
                .open_page
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .map(|p| {
                    p.entries
                        .iter()
                        .filter(|e| self.time.billing.selection.contains(&e.id))
                        .map(|e| e.id.clone())
                        .collect()
                })
                .unwrap_or_default();
            if ids.is_empty() {
                return;
            }
            payload["ids"] = json!(ids);
            let r = self.time.billing.invoice_ref.text.trim();
            if !r.is_empty() {
                payload["ref"] = json!(r);
            }
        }
        self.submit(
            Edit::Time(TimeEdit::Export(payload)),
            Submitted::Time(TimeSubmitted::Export),
            tx,
        );
    }

    fn time_save_exported_file(&mut self, file: ExportFile, tx: &mut Tx) {
        let ext = file
            .name
            .rsplit('.')
            .next()
            .unwrap_or("csv")
            .to_ascii_lowercase();
        let filter_label = match ext.as_str() { // File-type names are brands and formats.
            "pdf" => "PDF",
            "xlsx" => "Excel", // i18n-ignore: brand
            _ => "CSV",
        };
        let options = FileDialogOptions {
            title: messages::desktop_time_save_export().into(),
            file_name: Some(file.name.clone()),
            ..Default::default()
        }
        .filter(filter_label, &[ext.as_str()]);
        tx.save_file(options, move |state: &mut State, result, _| match result {
            Ok(Some(path)) => state.time_write_export_to_path(file, path),
            Ok(None) => {}
            Err(err) => state.error = Some(messages::desktop_time_save_dialog_error(err)),
        });
    }

    fn time_write_export_to_path(&mut self, file: ExportFile, path: PathBuf) {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&file.name)
            .to_string();
        if let Some(text) = file.text {
            match std::fs::write(&path, text.as_bytes()) {
                Ok(()) => self.notice(messages::desktop_time_export_saved(file_name), false),
                Err(_) => self.error = Some(messages::desktop_time_export_write_failed().into()),
            }
            return;
        }
        let Some(config) = self.config.clone() else {
            self.error = Some(messages::desktop_time_export_offline().into());
            return;
        };
        let Some(waker) = self.waker.clone() else { return };
        let (tx_ch, rx) = mpsc::channel();
        self.time.export_job = Some(rx);
        self.time.export_busy = true;
        let _ = rune::task::spawn("zack-time-export", move || {
            let outcome = download_export(&config, &file).and_then(|bytes| {
                std::fs::write(&path, &bytes)
                    .map(|()| messages::desktop_time_export_saved(file_name))
                    .map_err(|_| messages::desktop_time_export_write_failed().into())
            });
            let _ = tx_ch.send(outcome);
            waker();
        });
    }

    // -----------------------------------------------------------------------
    // Billing actions
    // -----------------------------------------------------------------------

    pub fn time_billing_request_mark(&mut self) {
        let r = self.time.billing.invoice_ref.text.trim().to_string();
        if r.is_empty() {
            self.time.billing.error = Some(messages::desktop_time_invoice_ref_required().into());
            return;
        }
        // Only rows of the page that answers the current query can be marked.
        let Some(query) = self.time_billing_query().filter(|q| self.time.billing.open_query.as_ref() == Some(q)) else {
            return;
        };
        let entries = self
            .time
            .billing
            .open_page
            .as_ref()
            .and_then(|res| res.as_ref().ok())
            .map(|p| &p.entries[..])
            .unwrap_or(&[]);
        let mut ids = Vec::new();
        let mut rounded_seconds = 0;
        for e in entries {
            if self.time.billing.selection.contains(&e.id) {
                ids.push(e.id.clone());
                rounded_seconds += e.rounded_seconds;
            }
        }
        if ids.is_empty() {
            return;
        }
        self.time.billing.error = None;
        self.time.billing.confirmation = Some(InvoiceConfirm {
            r#ref: r,
            ids: ids.clone(),
            client: self.time_billing_client_name(),
            query,
            rounded_seconds,
            draft: None,
        });
        self.load(Page::Time(TimePage::SelectionDraft(ids)));
    }

    pub fn time_billing_confirm_mark(&mut self, tx: &mut Tx) {
        let Some(conf) = self.time.billing.confirmation.as_ref() else { return };
        if self.time_billing_query().as_ref() != Some(&conf.query) {
            self.time.billing.confirmation = None;
            self.time.billing.error = Some(messages::desktop_time_invoice_selection_changed().into());
            return;
        }
        // Only once the server has figured exactly these entries: its revision goes along.
        let Some(Ok(draft)) = conf.draft.as_ref() else { return };
        let edit = TimeEdit::Invoice {
            r#ref: conf.r#ref.clone(),
            ids: conf.ids.clone(),
            revision: draft.revision.clone(),
        };
        self.submit(Edit::Time(edit), Submitted::Time(TimeSubmitted::Invoice), tx);
    }

    pub fn time_billing_confirm_uninvoice(&mut self, tx: &mut Tx) {
        let Some(r) = self.time.billing.uninvoice_ref.clone() else { return };
        self.submit(
            Edit::Time(TimeEdit::Uninvoice(r)),
            Submitted::Time(TimeSubmitted::Uninvoice),
            tx,
        );
    }

    pub fn time_billing_save_address(&mut self, client_id: String, tx: &mut Tx) {
        let addr = self.time.billing.address_input.text.trim().to_string();
        if addr.is_empty() {
            self.time.billing.error = Some(messages::desktop_time_billing_address_required().into());
            return;
        }
        let Some(client) = self.time.clients.iter().find(|c| c.id == client_id).cloned() else {
            return;
        };
        self.time.billing.error = None;
        self.submit(
            Edit::Time(TimeEdit::UpdateClient {
                client: client.id,
                name: client.name,
                address: Some(addr),
                rounding_minutes: client.rounding_minutes,
            }),
            Submitted::Time(TimeSubmitted::BillingAddress),
            tx,
        );
    }

    pub fn time_billing_save_project_rate(
        &mut self,
        slug: String,
        from: String,
        to: String,
        tx: &mut Tx,
    ) {
        let raw = self
            .time
            .billing
            .rate_inputs
            .get(&slug)
            .map(|e| e.text.clone())
            .unwrap_or_default();
        let cents = match parse_cents(&raw) {
            Ok(Some(c)) if c > 0 => c,
            Ok(_) => {
                self.time.billing.error = Some(messages::desktop_time_euro_rate_required().into());
                return;
            }
            Err(err) => {
                self.time.billing.error = Some(err);
                return;
            }
        };
        let Some(proj) = self
            .model
            .data
            .as_ref()
            .and_then(|d| d.projects.iter().find(|p| p.slug == slug))
            .cloned()
        else {
            return;
        };
        self.time.billing.error = None;
        self.submit(
            Edit::Time(TimeEdit::UpdateProjectTime {
                slug: proj.slug.clone(),
                client: proj.client.map(|c| c.id),
                billable: true,
                hourly_rate_cents: Some(Some(cents)),
                budget_minutes: proj.budget_minutes,
                budget_cents: Some(proj.budget_cents),
                budget_monthly: Some(proj.budget_monthly),
            }),
            Submitted::Time(TimeSubmitted::UpdateProject { modal: false, draft: None }),
            tx,
        );
        // Trigger rerate for open entries in range
        self.submit(
            Edit::Time(TimeEdit::Rerate {
                from,
                to,
                project: Some(slug),
            }),
            Submitted::Time(TimeSubmitted::Rerate),
            tx,
        );
    }

    // -----------------------------------------------------------------------
    // TimeSettings & ProjectTime forms
    // -----------------------------------------------------------------------

    pub fn time_open_settings(&mut self, tx: &mut Tx) {
        self.load(Page::Time(TimePage::Settings));
        if self.time_is_owner() {
            self.load(Page::Time(TimePage::Clients));
        }
        self.load(Page::Time(TimePage::Preferences));
        let cfg = self.time.settings.clone().unwrap_or_default();
        let pref = self.time.preferences.clone().unwrap_or_default();
        let mut rate = TextEdit::default();
        rate.text = format_euro_input(cfg.default_rate_cents);
        let mut currency = TextEdit::default();
        currency.text = cfg.currency;
        let mut capacity = TextEdit::default();
        capacity.text = cfg.daily_capacity_minutes.to_string();
        let mut locked_until = TextEdit::default();
        locked_until.text = cfg.locked_until.unwrap_or_default();
        let mut company_name = TextEdit::default();
        company_name.text = cfg.company_name.unwrap_or_default();
        let mut company_address = TextEdit::default();
        company_address.text = cfg.company_address.unwrap_or_default();
        let holiday_state = cfg.holiday_state.unwrap_or_else(|| "BE".into()); // i18n-ignore: state code
        let mut pref_work_start = TextEdit::default();
        pref_work_start.text = if pref.work_start.is_empty() { "09:00".into() } else { pref.work_start };
        let mut pref_work_end = TextEdit::default();
        pref_work_end.text = if pref.work_end.is_empty() { "18:00".into() } else { pref.work_end };
        let mut pref_reminder_after = TextEdit::default();
        pref_reminder_after.text = if pref.reminder_after_minutes > 0 { pref.reminder_after_minutes.to_string() } else { "45".into() };
        let mut pref_reminder_max = TextEdit::default();
        pref_reminder_max.text = pref.reminder_max_per_day.to_string();
        let mut pref_cutoff = TextEdit::default();
        pref_cutoff.text = pref.cutoff_time.unwrap_or_default();
        let mut pref_long_run = TextEdit::default();
        pref_long_run.text = if pref.long_run_minutes > 0 { pref.long_run_minutes.to_string() } else { "600".into() };
        let mut pref_target_hours = TextEdit::default();
        if let Some(m) = pref.target_minutes.filter(|m| *m > 0) {
            if m % 60 == 0 {
                pref_target_hours.text = format!("{}", m / 60);
            } else {
                pref_target_hours.text = format_hours_input(m, crate::i18n::lang());
            }
        }
        let mut dialog = TimeSettingsDialog {
            id: DraftId::default(),
            workspace_baseline: WorkspaceSettingsDraft::default(),
            preferences_baseline: TimePreferencesDraft::default(),
            rate,
            currency,
            capacity,
            workdays: cfg.workdays,
            rounding: cfg.rounding_minutes,
            rounding_mode: cfg.rounding_mode,
            locked_until,
            require_project: cfg.require_project,
            require_description: cfg.require_description,
            company_name,
            company_address,
            holiday_state,
            pref_reminder_enabled: pref.reminder_enabled,
            pref_work_start,
            pref_work_end,
            pref_reminder_after,
            pref_reminder_max,
            pref_cutoff,
            pref_long_run,
            pref_holiday_state: pref.holiday_state,
            pref_target_hours,
            pref_error: None,
            error: None,
            client_form: None,
            person_form: None,
            project_form: None,
        };
        dialog.workspace_baseline = dialog.workspace_values();
        dialog.preferences_baseline = dialog.preferences_values();
        self.time.settings_dialog = Some(dialog);
        tx.focus("time-settings-modal-close", true);
    }

    pub fn time_save_preferences(&mut self, tx: &mut Tx) {
        let Some(dlg) = self.time.settings_dialog.as_mut() else { return };
        dlg.pref_error = None;
        let work_start = dlg.pref_work_start.text.trim().to_string();
        let work_end = dlg.pref_work_end.text.trim().to_string();
        if work_start.len() != 5 || work_end.len() != 5 || work_end <= work_start {
            dlg.pref_error = Some(messages::desktop_time_work_hours_required().into());
            return;
        }
        let after_min: i64 = match dlg.pref_reminder_after.text.trim().parse::<i64>() {
            Ok(n) if (5..=480).contains(&n) => n,
            _ => {
                dlg.pref_error = Some(messages::desktop_time_reminder_interval_bounds().into());
                return;
            }
        };
        let max_day: i64 = match dlg.pref_reminder_max.text.trim().parse::<i64>() {
            Ok(n) if (0..=20).contains(&n) => n,
            _ => {
                dlg.pref_error = Some(messages::desktop_time_reminder_limit_bounds().into());
                return;
            }
        };
        let long_run: i64 = match dlg.pref_long_run.text.trim().parse::<i64>() {
            Ok(n) if (60..=1440).contains(&n) => n,
            _ => {
                dlg.pref_error = Some(messages::desktop_time_runaway_limit_bounds().into());
                return;
            }
        };
        let target_raw = dlg.pref_target_hours.text.trim();
        let target_minutes: Option<i64> = if target_raw.is_empty() {
            None
        } else {
            match parse_hours_input(target_raw) {
                Some(hours) if hours > 0.0 && hours <= 16.0 => Some((hours * 60.0).round() as i64),
                _ => {
                    dlg.pref_error = Some(messages::desktop_time_target_bounds().into());
                    return;
                }
            }
        };
        let prev_target = self.time.preferences.as_ref().and_then(|p| p.target_minutes);
        let cutoff = dlg.pref_cutoff.text.trim().to_string();
        let mut payload = json!({
            "reminderEnabled": dlg.pref_reminder_enabled,
            "workStart": work_start,
            "workEnd": work_end,
            "reminderAfterMinutes": after_min,
            "reminderMaxPerDay": max_day,
            "cutoffTime": if cutoff.is_empty() { None } else { Some(cutoff) },
            "longRunMinutes": long_run,
            "holidayState": dlg.pref_holiday_state,
        });
        if target_minutes != prev_target {
            payload["targetMinutes"] = json!(target_minutes);
        }
        let submitted = TimeSubmitted::UpdatePreferences(dlg.id, Box::new(dlg.preferences_values()));
        self.submit(
            Edit::Time(TimeEdit::UpdatePreferences(payload)),
            Submitted::Time(submitted),
            tx,
        );
    }

    pub fn time_save_workspace_settings(&mut self, tx: &mut Tx) {
        let Some(dlg) = self.time.settings_dialog.as_mut() else { return };
        dlg.error = None;
        let default_rate_cents = match parse_cents(&dlg.rate.text) {
            Ok(c) => c,
            Err(err) => {
                dlg.error = Some(err);
                return;
            }
        };
        let currency = dlg.currency.text.trim().to_ascii_uppercase();
        if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
            dlg.error = Some(messages::desktop_time_currency_invalid().into());
            return;
        }
        let capacity: i64 = match dlg.capacity.text.trim().parse::<i64>() {
            Ok(n) if (0..=1440).contains(&n) => n,
            _ => {
                dlg.error = Some(messages::desktop_time_capacity_bounds().into());
                return;
            }
        };
        let locked = dlg.locked_until.text.trim().to_string();
        let company_name = dlg.company_name.text.trim().to_string();
        let company_address = dlg.company_address.text.trim().to_string();
        let payload = json!({
            "currency": currency,
            "defaultRateCents": default_rate_cents,
            "dailyCapacityMinutes": capacity,
            "workdays": dlg.workdays,
            "roundingMinutes": dlg.rounding,
            "roundingMode": dlg.rounding_mode,
            "lockedUntil": if locked.is_empty() { None } else { Some(locked) },
            "requireProject": dlg.require_project,
            "requireDescription": dlg.require_description,
            "companyName": if company_name.is_empty() { None } else { Some(company_name) },
            "companyAddress": if company_address.is_empty() { None } else { Some(company_address) },
            "holidayState": dlg.holiday_state,
        });
        let submitted = TimeSubmitted::UpdateSettings(dlg.id, Box::new(dlg.workspace_values()));
        self.submit(
            Edit::Time(TimeEdit::UpdateSettings(payload)),
            Submitted::Time(submitted),
            tx,
        );
    }

    pub fn time_open_client_form(&mut self, editing: Option<ClientRecord>, tx: &mut Tx) {
        let Some(dlg) = self.time.settings_dialog.as_mut() else { return };
        let mut name = TextEdit::default();
        let mut address = TextEdit::default();
        let rounding = editing.as_ref().and_then(|c| c.rounding_minutes);
        if let Some(c) = &editing {
            name.text = c.name.clone();
            address.text = c.address.clone().unwrap_or_default();
        }
        dlg.client_form = Some(ClientFormState {
            editing,
            name,
            address,
            rounding,
            error: None,
        });
        tx.focus("client-name-input", true);
    }

    pub fn time_save_client(&mut self, tx: &mut Tx) {
        let Some(form) = self
            .time
            .settings_dialog
            .as_mut()
            .and_then(|d| d.client_form.as_mut())
        else {
            return;
        };
        let name = form.name.text.trim().to_string();
        if name.is_empty() {
            form.error = Some(messages::desktop_time_client_name_required().into());
            return;
        }
        let addr = form.address.text.trim().to_string();
        let address = (!addr.is_empty()).then_some(addr);
        let rounding_minutes = form.rounding;
        let is_update = form.editing.is_some();
        let edit = match &form.editing {
            Some(c) => TimeEdit::UpdateClient {
                client: c.id.clone(),
                name,
                address,
                rounding_minutes,
            },
            None => TimeEdit::CreateClient {
                name,
                address,
                rounding_minutes,
            },
        };
        self.submit(
            Edit::Time(edit),
            Submitted::Time(TimeSubmitted::SaveClient(is_update)),
            tx,
        );
    }

    pub fn time_archive_client(&mut self, tx: &mut Tx) {
        let Some(c) = self
            .time
            .settings_dialog
            .as_ref()
            .and_then(|d| d.client_form.as_ref())
            .and_then(|f| f.editing.clone())
        else {
            return;
        };
        let archived = c.archived_at.is_none();
        self.submit(
            Edit::Time(TimeEdit::ArchiveClient {
                client: c.id,
                archived,
            }),
            Submitted::Time(TimeSubmitted::ArchiveClient(archived)),
            tx,
        );
    }

    pub fn time_select_person_settings(&mut self, handle: Option<String>) {
        let actor = handle.as_deref().and_then(|h| {
            self.model
                .data
                .as_ref()?
                .actors
                .iter()
                .find(|a| a.handle == h)
                .cloned()
        });
        let Some(dlg) = self.time.settings_dialog.as_mut() else { return };
        dlg.person_form = actor.map(|a| {
            let mut rate = TextEdit::default();
            rate.text = format_euro_input(a.hourly_rate_cents);
            let mut cost = TextEdit::default();
            cost.text = format_euro_input(a.cost_rate_cents);
            let mut capacity = TextEdit::default();
            capacity.text = a
                .daily_capacity_minutes
                .map(|m| m.to_string())
                .unwrap_or_default();
            PersonRateForm {
                id: DraftId::default(),
                baseline: [&rate, &cost, &capacity].map(|field| field.text.clone()),
                handle: a.handle,
                rate,
                cost,
                capacity,
                error: None,
            }
        });
    }

    pub fn time_save_person_settings(&mut self, tx: &mut Tx) {
        let Some(form) = self
            .time
            .settings_dialog
            .as_mut()
            .and_then(|d| d.person_form.as_mut())
        else {
            return;
        };
        form.error = None;
        let hourly_rate_cents = match parse_cents(&form.rate.text) {
            Ok(c) => c,
            Err(err) => {
                form.error = Some(err);
                return;
            }
        };
        let cost_rate_cents = match parse_cents(&form.cost.text) {
            Ok(c) => c,
            Err(err) => {
                form.error = Some(err);
                return;
            }
        };
        let cap_text = form.capacity.text.trim();
        let daily_capacity_minutes = if cap_text.is_empty() {
            None
        } else {
            match cap_text.parse::<i64>() {
                Ok(n) if (0..=1440).contains(&n) => Some(n),
                _ => {
                    form.error = Some(messages::desktop_time_capacity_bounds().into());
                    return;
                }
            }
        };
        let handle = form.handle.clone();
        let submitted = TimeSubmitted::UpdatePerson(form.id, form.values().map(str::to_owned));
        self.submit(
            Edit::Time(TimeEdit::UpdatePersonTime {
                handle,
                hourly_rate_cents,
                cost_rate_cents,
                daily_capacity_minutes,
            }),
            Submitted::Time(submitted),
            tx,
        );
    }

    pub fn make_project_time_form(&self, slug: &str) -> Option<ProjectTimeForm> {
        let p = self
            .model
            .data
            .as_ref()?
            .projects
            .iter()
            .find(|p| p.slug == slug)?;
        let mut rate = TextEdit::default();
        rate.text = format_euro_input(p.hourly_rate_cents);
        let mut budget = TextEdit::default();
        budget.text = p
            .budget_minutes
            .map(|m| format_hours_input(m, crate::i18n::lang()))
            .unwrap_or_default();
        let mut budget_cents = TextEdit::default();
        budget_cents.text = format_euro_input(p.budget_cents);
        Some(ProjectTimeForm {
            id: DraftId::default(),
            baseline: [&budget, &rate, &budget_cents].map(|field| field.text.clone()),
            slug: p.slug.clone(),
            client: p.client_id.clone(),
            rate,
            budget,
            budget_cents,
            budget_monthly: p.budget_monthly,
            billable: p.billable,
            error: None,
        })
    }

    pub fn time_open_project_modal(&mut self, slug: &str, tx: &mut Tx) {
        if self.time.clients.is_empty() {
            self.load(Page::Time(TimePage::Clients));
        }
        self.time.project_time_form = self.make_project_time_form(slug);
        tx.focus("proj-time-budget", true);
    }

    pub fn time_save_project_settings(&mut self, modal: bool, tx: &mut Tx) {
        let owner = self.time_is_owner();
        let form = if modal {
            self.time.project_time_form.as_mut()
        } else {
            self.time
                .settings_dialog
                .as_mut()
                .and_then(|d| d.project_form.as_mut())
        };
        let Some(form) = form else { return };
        form.error = None;
        let hourly_rate_cents = if owner {
            match parse_cents(&form.rate.text) {
                Ok(c) => Some(c),
                Err(err) => {
                    form.error = Some(err);
                    return;
                }
            }
        } else {
            None
        };
        let budget_cents = if owner {
            match parse_cents(&form.budget_cents.text) {
                Ok(c) => Some(c),
                Err(err) => {
                    form.error = Some(err);
                    return;
                }
            }
        } else {
            None
        };
        let budget_str = form.budget.text.trim();
        let budget_minutes = if budget_str.is_empty() {
            None
        } else {
            match parse_hours_input(budget_str) {
                Some(hours) => Some((hours * 60.0).round() as i64),
                None => {
                    form.error = Some(messages::desktop_time_budget_required().into());
                    return;
                }
            }
        };
        let edit = TimeEdit::UpdateProjectTime {
            slug: form.slug.clone(),
            client: form.client.clone().filter(|s| !s.is_empty()),
            billable: form.billable,
            hourly_rate_cents,
            budget_minutes,
            budget_cents,
            budget_monthly: Some(form.budget_monthly),
        };
        let draft = Some((form.id, form.values().map(str::to_owned)));
        self.submit(
            Edit::Time(edit),
            Submitted::Time(TimeSubmitted::UpdateProject { modal, draft }),
            tx,
        );
    }

    // -----------------------------------------------------------------------
    // Lifecycle hooks called from `main.rs`
    // -----------------------------------------------------------------------

    pub fn time_poll(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        if !self.time_on() {
            // Switched off while a timer showed: the title must not keep it.
            if self.time.window_title != "Zack" {
                self.time.window_title = "Zack".into();
                tx.set_title("Zack");
                changed = true;
            }
            return changed;
        }

        // Poll background export download job
        if let Some(rx) = &self.time.export_job {
            match rx.try_recv() {
                Ok(Ok(message)) => {
                    self.time.export_job = None;
                    self.time.export_busy = false;
                    self.notice(message, false);
                    changed = true;
                }
                Ok(Err(err)) => {
                    self.time.export_job = None;
                    self.time.export_busy = false;
                    self.error = Some(err);
                    changed = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.time.export_job = None;
                    self.time.export_busy = false;
                    changed = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        // Poll live TaskChoice search queries
        self.time_poll_task_choices();
        self.time_poll_line_parse();
        // Enter that waited for the server's reading: commit it now, if the line still
        // shows that text for that day.
        if let Some((key, true)) = self.time.line_waiting.clone() {
            self.time.line_waiting = None;
            if key == (self.time_line_text(), self.time_line_day()) {
                let from_modal = self.time.quick_start.is_some();
                self.time_submit_line(from_modal, tx);
                changed = true;
            }
        }
        changed |= self.time_poll_reminder(tx);

        // Live 1-second timer tick + window title + long-timer native notification
        if let Some(entry) = self.time.timer.clone() {
            let secs = self.time_elapsed_seconds();
            if secs != self.time.last_tick_sec {
                self.time.last_tick_sec = secs;
                changed = true;
            }
            let label = entry
                .task
                .as_ref()
                .map(|t| t.title.as_str())
                .or_else(|| entry.project.as_ref().map(|p| p.name.as_str()))
                .unwrap_or(messages::desktop_time_timer_running());
            let desired_title = messages::desktop_time_title_timer(format_duration(secs, true), label);
            if self.time.window_title != desired_title {
                self.time.window_title = desired_title.clone();
                tx.set_title(desired_title);
            }
            // Ask once when a timer ran too long (server's runaway, or the
            // person's long-run limit) and notify natively; never stop silently.
            if self.time_is_too_long()
                && self.time.ran_too_long.is_none()
                && !self.time.acknowledged_long_timers.contains(&entry.id)
                && self.time.warned_timers.insert(entry.id.clone())
            {
                self.time_notify(
                    &format!("zack-long-timer-{}", entry.id),
                    &messages::desktop_time_runaway_notification(format_duration(secs, false), label, self.time
                            .runaway
                            .as_ref()
                            .filter(|r| !r.suggested_end_at.is_empty())
                            .map(|r| local_clock(&r.suggested_end_at, self.time_zone()))
                            .or_else(|| self.time.preferences.as_ref().map(|p| p.work_end.clone()))
                            .unwrap_or_else(|| "18:00".into())),
                );
            }
            tx.wake_at_key(TIMER_WAKE, clock + 1.0);
        } else {
            if self.time.last_tick_sec != -1 {
                self.time.last_tick_sec = -1;
                changed = true;
            }
            if self.time.window_title != "Zack" {
                self.time.window_title = "Zack".into();
                tx.set_title("Zack");
            }
        }
        changed
    }

    fn time_notify(&self, id: &str, body: &str) {
        if self.mock.is_some() || !self.notifications_enabled.load(Ordering::Relaxed) {
            return;
        }
        let session = self
            .config
            .as_ref()
            .map(|c| c.id.clone())
            .unwrap_or_default();
        let id = id.to_string();
        let body = body.to_string();
        let _ = rune::task::spawn("zack-time-notify", move || {
            let n = rune_notify::Notification::new(id, messages::desktop_time_notification_title())
                .body(body)
                .info("session", &session)
                .info("target", "zack://zeit");
            let _ = rune_notify::post(&n);
        });
    }

    /// The text the line currently holds (the page line, or the Shift+T dialog).
    pub fn time_line_text(&self) -> String {
        match &self.time.quick_start {
            Some(q) => q.line.text.trim().to_string(),
            None => self.time.line.text.trim().to_string(),
        }
    }

    /// The server's reading for exactly the current text, if it has arrived.
    pub fn time_current_parse(&self) -> Option<&TimeParse> {
        let text = self.time_line_text();
        let day = self.time_line_day();
        self.time
            .parse
            .as_ref()
            .filter(|(t, d, _)| !text.is_empty() && *t == text && *d == day)
            .map(|(_, _, p)| p)
    }

    /// Ask `time.parse` whenever the line's text changes; the answer is keyed by text.
    fn time_poll_line_parse(&mut self) {
        if self.model.data.is_none() {
            return;
        }
        let key = (self.time_line_text(), self.time_line_day());
        if key == self.time.parse_requested {
            return;
        }
        self.time.parse_requested = key.clone();
        self.time.match_selected = None;
        if !key.0.is_empty() {
            self.load(Page::Time(TimePage::Parse { text: key.0, day: key.1, language: crate::i18n::lang() }));
        }
    }

    /// "Seit 10:40 läuft nichts": a weekday between 8 and 18, nothing running,
    /// and the last entry today ended more than 20 minutes ago (as the web app).
    pub fn time_idle_since(&self) -> Option<(String, TimeEntry)> {
        if self.time.timer.is_some() {
            return None;
        }
        let prefs = self.time.preferences.as_ref();
        if prefs.is_some_and(|p| !p.reminder_enabled) {
            return None;
        }
        let zone = self.time_zone();
        let today = self.time_today();
        let entries = self.time.today_entries.as_ref()?;
        let last = entries
            .iter()
            .filter(|e| e.ended_at.is_some() && local_date(&e.started_at, zone) == today)
            .max_by(|a, b| a.ended_at.cmp(&b.ended_at))?;
        let ended = api::parse_time(last.ended_at.as_deref()?)?;
        let now_ms = self
            .time
            .clock
            .map(|c| c.now_ms(self.shell.clock))
            .unwrap_or_else(|| Utc::now().timestamp_millis());
        let now = chrono::DateTime::from_timestamp_millis(now_ms)?;
        let clock = local_clock(&now.to_rfc3339(), zone);
        let hour: u32 = clock.get(0..2)?.parse().ok()?;
        let weekday = chrono::Datelike::weekday(&chrono::NaiveDate::parse_from_str(&today, "%Y-%m-%d").ok()?);
        if matches!(weekday, chrono::Weekday::Sat | chrono::Weekday::Sun) || !(8..18).contains(&hour) {
            return None;
        }
        if now_ms - ended.timestamp_millis() <= 20 * 60_000 {
            return None;
        }
        Some((local_clock(last.ended_at.as_deref()?, zone), last.clone()))
    }

    /// Posts the reminder once per idle stretch as a native notification with
    /// "Timer starten" on the last thing tracked.
    fn time_poll_reminder(&mut self, tx: &mut Tx) -> bool {
        let Some((since, last)) = self.time_idle_since() else {
            return false;
        };
        if self.time.reminded_for.as_deref() == Some(last.id.as_str()) {
            return false;
        }
        self.time.reminded_for = Some(last.id.clone());
        let what = entry_label(&last).to_string();
        self.time_notify(
            &format!("zack-time-idle-{}", last.id),
            &messages::desktop_time_idle_notification(what, since),
        );
        let _ = tx;
        true
    }

    fn time_poll_task_choices(&mut self) {
        let mut to_search: Option<String> = None;
        let check = |tc: &mut TaskChoiceState, slot: &mut Option<String>| {
            let q = tc.query.text.trim().to_string();
            if q != tc.searched {
                tc.searched = q.clone();
                tc.selected = 0;
                if !q.is_empty() && !q.starts_with('#') {
                    *slot = Some(q);
                } else {
                    tc.hits.clear();
                }
            }
        };
        if let Some(f) = &mut self.time.inline_add {
            check(&mut f.task, &mut to_search);
        }
        if let Some(f) = &mut self.time.inline_edit {
            check(&mut f.task, &mut to_search);
        }
        if let Some(f) = &mut self.time.modal_entry {
            check(&mut f.task, &mut to_search);
        }
        if let Some(f) = &mut self.time.add_row {
            check(&mut f.task, &mut to_search);
        }
        check(&mut self.time.report.task, &mut to_search);
        if let Some(q) = to_search {
            self.load(Page::Time(TimePage::TaskSearch(q)));
        }
    }

    pub fn time_loaded(&mut self, page: TimePage, result: api::Result<Loaded>) {
        let loaded = match result {
            Ok(Loaded::Time(data)) => Ok(data),
            Err(err) => Err(err),
            _ => return,
        };
        match (page, loaded) {
            (TimePage::Status, Ok(TimeLoaded::Status(status))) => {
                if self.time.write_unknown == Some(WriteCheck::Timer) {
                    self.time.write_unknown = None;
                }
                let server_ms = api::parse_time(&status.server_now)
                    .map(|dt| dt.timestamp_millis())
                    .unwrap_or_else(|| Utc::now().timestamp_millis());
                self.time.timer = status.entry;
                self.time.runaway = status.runaway;
                self.time.clock = Some(TimerClock {
                    server_ms,
                    received_clock: self.shell.clock,
                });
            }
            (TimePage::Preferences, Ok(TimeLoaded::Preferences(pref))) => {
                self.time.preferences = Some(pref);
            }
            (TimePage::Favourites, Ok(TimeLoaded::Favourites(favs))) => {
                self.time.favourites = Some(favs);
            }
            (TimePage::Holidays(_), Ok(TimeLoaded::Holidays(res))) => {
                self.time.holidays = res.holidays;
                self.time.holiday_state_name = res.state_name;
            }
            (TimePage::Absences { .. }, Ok(TimeLoaded::Absences(list))) => {
                self.time.absences = list;
            }
            (TimePage::Balance { actor: Some(a), .. }, Ok(TimeLoaded::Balance(bal))) if a == "*" => {
                self.time.team_balance = Some(bal);
            }
            (TimePage::Balance { .. }, Ok(TimeLoaded::Balance(bal))) => {
                self.time.balance = Some(bal);
            }
            (TimePage::Budgets, Ok(TimeLoaded::Budgets(b))) => {
                self.time.budgets = Some(b);
            }
            (TimePage::SuggestDay(_), Ok(TimeLoaded::Suggestions(s))) => {
                self.time.suggestions = Some(s);
            }
            (TimePage::Parse { text, day, language }, Ok(TimeLoaded::Parse(parse))) if language == crate::i18n::lang() => {
                let key = (text, day);
                if let Some((waiting, arrived)) = self.time.line_waiting.as_mut()
                    && *waiting == key
                {
                    *arrived = true;
                }
                self.time.parse = Some((key.0, key.1, parse));
            }
            (TimePage::Parse { text, day, language }, Err(error)) if language == crate::i18n::lang() => {
                if self.time.line_waiting.as_ref().is_some_and(|(k, _)| *k == (text.clone(), day.clone())) {
                    self.time.line_waiting = None;
                    self.error = Some(messages::desktop_time_parse_line_failed(error.one_line()));
                }
            }
            (TimePage::LastWeekDay(query), res) => {
                let target = query.from.as_deref().map(|d| plus_days(d, 7));
                if let Some((day, slot)) = self.time.last_week_day.as_mut()
                    && target.as_deref() == Some(day.as_str())
                {
                    *slot = Some(res.map(|l| match l {
                        TimeLoaded::Entries(p) => p.entries,
                        _ => Vec::new(),
                    }));
                }
            }
            (TimePage::TodayEntries { .. }, Ok(TimeLoaded::Entries(page))) => {
                if self.time.write_unknown == Some(WriteCheck::Day) {
                    self.time.write_unknown = None;
                }
                self.time.today_entries = Some(page.entries);
            }
            (TimePage::SelectionDraft(ids), res) => {
                // Only for the selection still being confirmed; a late reply for another is dropped.
                if let Some(conf) = self.time.billing.confirmation.as_mut().filter(|c| c.ids == ids) {
                    conf.draft = Some(res.and_then(|l| match l {
                        TimeLoaded::InvoiceDraft(d) => Ok(d),
                        _ => Err(ApiError::local(messages::desktop_time_invalid_response())),
                    }));
                }
            }
            (TimePage::InvoiceDraft(client), res) => {
                self.time.billing.draft = Some((
                    client,
                    res.map(|l| match l {
                        TimeLoaded::InvoiceDraft(d) => d,
                        _ => InvoiceDraft::default(),
                    }),
                ));
            }
            (TimePage::Active, Ok(TimeLoaded::Active(active))) => {
                self.time.active = active;
            }
            (TimePage::Settings, Ok(TimeLoaded::Settings(settings))) => {
                self.time.settings = Some(settings);
            }
            (TimePage::Clients, Ok(TimeLoaded::Clients(clients))) => {
                self.time.clients = clients;
            }
            (TimePage::DayEntries { .. }, res) => {
                // Asked for after the batch's reply (one worker, in order): it shows the batch.
                if self.time.day_batch == DayBatch::Reloading {
                    self.time.day_batch = DayBatch::Idle;
                }
                if res.is_ok() && self.time.write_unknown == Some(WriteCheck::Day) {
                    self.time.write_unknown = None;
                }
                self.time.day_entries = Some(res.map(|l| match l {
                    TimeLoaded::Entries(p) => p,
                    _ => TimeListPage::default(),
                }));
            }
            (TimePage::Week { .. }, res) => {
                self.time.day_week = Some(res.map(|l| match l {
                    TimeLoaded::Week(w) => w,
                    _ => Timesheet::default(),
                }));
            }
            (TimePage::TodayWeek { .. }, Ok(TimeLoaded::Week(w))) => {
                self.time.today_week = Some(w);
            }
            (TimePage::Audit { actor, .. }, res) => {
                let mapped = res.map(|l| match l {
                    TimeLoaded::Audit(a) => a,
                    _ => AuditResult::default(),
                });
                if actor.is_some() {
                    if let Ok(audit) = &mapped {
                        let me = self
                            .model
                            .data
                            .as_ref()
                            .map(|d| d.me.handle.as_str())
                            .unwrap_or("");
                        for f in &audit.findings {
                            if f.kind == "missing_day"
                                && f.people.iter().any(|p| p == me)
                                && let Some(day) = &f.date
                                && self.time.warned_missing_days.insert(day.clone())
                            {
                                self.time_notify(
                                    &format!("zack-missing-day-{day}"),
                                    &finding_text(f),
                                );
                            }
                        }
                    }
                    self.time.day_audit = Some(mapped);
                } else {
                    self.time.team.audit = Some(mapped);
                }
            }
            (TimePage::Report(_), res) => {
                self.time.report.report = Some(res.map(|l| match l {
                    TimeLoaded::Report(r) => r,
                    _ => ReportResult::default(),
                }));
            }
            (TimePage::ReportChart(_), res) => {
                self.time.report.chart = Some(res.map(|l| match l {
                    TimeLoaded::Report(r) => r,
                    _ => ReportResult::default(),
                }));
            }
            (TimePage::ReportDrill(_), res) => {
                if let Some(drill) = self.time.report.drill.as_mut() {
                    drill.entries = Some(res.map(|l| match l {
                        TimeLoaded::Entries(p) => p.entries,
                        _ => Vec::new(),
                    }));
                }
            }
            (TimePage::Overview { .. }, res) => {
                self.time.team.overview = Some(res.map(|l| match l {
                    TimeLoaded::Overview(o) => o,
                    _ => OverviewResult::default(),
                }));
                self.time_load_stack();
            }
            (TimePage::TeamTasks { .. }, res) => {
                self.time.team.top_tasks = Some(res.map(|l| match l {
                    TimeLoaded::Report(r) => r,
                    _ => ReportResult::default(),
                }));
            }
            (TimePage::CardWeek { actor, week }, res) => {
                if self.time.team.card_week.as_ref().is_some_and(|(k, _)| k.0 == actor && k.1 == week) {
                    let sheet = res.map(|l| match l {
                        TimeLoaded::Week(w) => w,
                        _ => Timesheet::default(),
                    });
                    self.time.team.card_week = Some(((actor, week), Some(sheet)));
                }
            }
            (TimePage::HandInWeek(week), res) => {
                if self.time.hand_in.as_ref().is_some_and(|(k, _)| *k == week) {
                    let sheet = res.map(|l| match l {
                        TimeLoaded::Week(w) => w,
                        _ => Timesheet::default(),
                    });
                    self.time.hand_in = Some((week, Some(sheet)));
                }
            }
            (TimePage::InboxWeek { actor, week }, res) => {
                if let Some((key, slot)) = self.time.inbox_week.sheet.as_mut()
                    && key.0 == actor
                    && key.1 == week
                {
                    *slot = Some(res.map(|l| match l {
                        TimeLoaded::Week(w) => w,
                        _ => Timesheet::default(),
                    }));
                }
            }
            (TimePage::StackAudit { actor, week }, res) => {
                let audit = res.map(|l| match l {
                    TimeLoaded::Audit(a) => a,
                    _ => AuditResult::default(),
                });
                self.time.team.stack_audits.insert((actor, week), audit);
            }
            (TimePage::OpenByClient(_), res) => {
                self.time.billing.open_by_client = Some(res.map(|l| match l {
                    TimeLoaded::Report(r) => r,
                    _ => ReportResult::default(),
                }));
            }
            (TimePage::ReviewWeek { .. }, res) => {
                if let Some(review) = self.time.team.review.as_mut() {
                    review.timesheet = Some(res.map(|l| match l {
                        TimeLoaded::Week(w) => w,
                        _ => Timesheet::default(),
                    }));
                }
            }
            (TimePage::ReviewAudit { .. }, res) => {
                if let Some(review) = self.time.team.review.as_mut() {
                    review.audit = Some(res.map(|l| match l {
                        TimeLoaded::Audit(a) => a,
                        _ => AuditResult::default(),
                    }));
                }
            }
            (TimePage::FindingEntries(_), res) => {
                if let Some(detail) = self.time.team.finding.as_mut() {
                    detail.entries = Some(res.map(|l| match l {
                        TimeLoaded::Entries(p) => p.entries,
                        _ => Vec::new(),
                    }));
                }
            }
            (TimePage::BillingOpen(query), _) if self.time.billing.open_query.as_ref() != Some(&query) => {
                // A late reply for a client, range or page no longer shown.
            }
            (TimePage::BillingOpen(_), res) => {
                self.time.billing.open_page = Some(res.map(|l| match l {
                    TimeLoaded::Entries(p) => p,
                    _ => TimeListPage::default(),
                }));
                // Picking a client from the overview means: bill this. Select it all.
                if std::mem::take(&mut self.time.billing.auto_select)
                    && let Some(Ok(page)) = &self.time.billing.open_page
                {
                    self.time.billing.selection = page.entries.iter().map(|e| e.id.clone()).collect();
                }
                // Guard confirmation if selection total changed under us
                if let Some(conf) = &self.time.billing.confirmation {
                    let entries = self
                        .time
                        .billing
                        .open_page
                        .as_ref()
                        .and_then(|r| r.as_ref().ok())
                        .map(|p| &p.entries[..])
                        .unwrap_or(&[]);
                    let selected: Vec<&TimeEntry> = entries
                        .iter()
                        .filter(|e| self.time.billing.selection.contains(&e.id))
                        .collect();
                    if conf.ids.len() != selected.len()
                        || selected.iter().any(|e| !conf.ids.contains(&e.id))
                    {
                        self.time.billing.confirmation = None;
                        self.time.billing.error = Some(
                            messages::desktop_time_confirm_new_selection().into(),
                        );
                    }
                }
            }
            (TimePage::Invoices, res) => {
                self.time.billing.invoices = Some(res.map(|l| match l {
                    TimeLoaded::Invoices(i) => i,
                    _ => Vec::new(),
                }));
            }
            (TimePage::TaskEntries(num), Ok(TimeLoaded::Entries(page))) => {
                self.time.task_entries.insert(num, page.entries);
            }
            (TimePage::ProjectReport(slug, _), Ok(TimeLoaded::Report(report))) => {
                self.time.project_reports.insert(slug, report);
            }
            (TimePage::TaskSearch(q), Ok(TimeLoaded::TaskHits(hits))) => {
                let apply = |tc: &mut TaskChoiceState| {
                    if tc.searched == q {
                        tc.hits = hits.clone();
                    }
                };
                if let Some(f) = &mut self.time.inline_add { apply(&mut f.task); }
                if let Some(f) = &mut self.time.inline_edit { apply(&mut f.task); }
                if let Some(f) = &mut self.time.modal_entry { apply(&mut f.task); }
                if let Some(f) = &mut self.time.add_row { apply(&mut f.task); }
                apply(&mut self.time.report.task);
            }
            _ => {}
        }
    }

    pub fn time_finish_ok(&mut self, submitted: TimeSubmitted, outcome: &api::Outcome, tx: &mut Tx) {
        let decided = |state: &mut Self, label: String| {
            match outcome.undo.clone() {
                Some(undo) => state.record_undo(undo, Some(label)),
                None => state.notice(label, false),
            }
        };
        let caption = match submitted {
            TimeSubmitted::Decided(label) => {
                self.time.team.reject_card = None;
                self.time.inbox_week.note = None;
                self.time.inbox_week.deciding = false;
                decided(self, label);
                None
            }
            TimeSubmitted::ApprovedMany => {
                let report = outcome.time_batch.clone().unwrap_or_default();
                let label = batch_notice(&report, messages::desktop_time_approved_lower(), messages::desktop_time_week_approved());
                self.time_batch_notice(report, label, outcome);
                None
            }
            TimeSubmitted::AcceptedMany => {
                let report = outcome.time_batch.clone().unwrap_or_default();
                let label = batch_notice(&report, messages::desktop_time_accepted_lower(), messages::desktop_time_accepted_result());
                self.time_batch_notice(report, label, outcome);
                self.time_day_batch_done();
                None
            }
            TimeSubmitted::CopiedDay(done_label) => {
                let report = outcome.time_batch.clone().unwrap_or_default();
                let label = if report.complete() {
                    done_label
                } else {
                    batch_notice(&report, messages::desktop_time_logged_lower(), messages::desktop_time_logged_result())
                };
                self.time_batch_notice(report, label, outcome);
                self.time_day_batch_done();
                None
            }
            TimeSubmitted::InvoiceDraftMark(label) => {
                self.time.billing.draft_ref.clear();
                decided(self, label);
                None
            }
            TimeSubmitted::HandOff(label) => {
                decided(self, label);
                None
            }
            TimeSubmitted::Release => Some(messages::desktop_time_entries_reclaimed()),
            TimeSubmitted::Start => {
                self.time_line_saved();
                Some(messages::desktop_time_timer_started())
            }
            TimeSubmitted::Switch => {
                self.time_line_saved();
                Some(messages::desktop_time_timer_switched())
            }
            TimeSubmitted::Stop => Some(messages::desktop_time_timer_stopped_toast()),
            TimeSubmitted::AddEntry { inline } => {
                self.time_line_saved();
                if inline {
                    self.time.inline_add = None;
                } else {
                    self.time.modal_entry = None;
                }
                Some(messages::desktop_time_time_logged())
            }
            TimeSubmitted::UpdateEntry => {
                self.time.inline_edit = None;
                self.time.modal_entry = None;
                Some(messages::desktop_time_time_updated())
            }
            TimeSubmitted::DeleteEntry => Some(messages::desktop_time_time_deleted()),
            TimeSubmitted::SplitEntry => {
                self.time.split_form = None;
                Some(messages::desktop_time_time_split())
            }
            TimeSubmitted::SetCell => Some(messages::desktop_time_timesheet_updated()),
            TimeSubmitted::CopyWeek => Some(messages::desktop_time_week_copied()),
            TimeSubmitted::SubmitWeek => Some(messages::desktop_time_week_submitted_toast()),
            TimeSubmitted::ApproveWeek => {
                self.time.team.review = None;
                Some(messages::desktop_time_week_approved_toast())
            }
            TimeSubmitted::RejectWeek => {
                self.time.team.review = None;
                Some(messages::desktop_time_week_rejected_toast())
            }
            TimeSubmitted::ReopenWeek => {
                self.time.team.review = None;
                Some(messages::desktop_time_week_reopened())
            }
            TimeSubmitted::Invoice => {
                let label = self.time.billing.confirmation.take().map(|c| {
                    let n = c.ids.len();
                    messages::desktop_time_invoice_marked_count(c.client, n as i64, c.r#ref)
                });
                self.time.billing.selection.clear();
                self.time.billing.invoice_ref.clear();
                let label = label.unwrap_or_else(|| messages::desktop_time_invoice_marked().into());
                match outcome.undo.clone() {
                    Some(undo) => self.record_undo(undo, Some(label)),
                    None => self.notice(label, false),
                }
                None
            }
            TimeSubmitted::Uninvoice => {
                self.time.billing.uninvoice_ref = None;
                Some(messages::desktop_time_invoice_undone())
            }
            TimeSubmitted::UpdateSettings(id, saved) => {
                if let Some(dialog) = self.time.settings_dialog.as_mut().filter(|dialog| dialog.id == id) {
                    dialog.workspace_baseline = *saved;
                }
                self.load(Page::Time(TimePage::Settings));
                Some(messages::desktop_time_settings_saved())
            }
            TimeSubmitted::SaveClient(updated) => {
                if let Some(dlg) = self.time.settings_dialog.as_mut() {
                    dlg.client_form = None;
                }
                self.load(Page::Time(TimePage::Clients));
                Some(if updated { messages::desktop_time_client_updated() } else { messages::desktop_time_client_added() })
            }
            TimeSubmitted::ArchiveClient(archived) => {
                if let Some(dlg) = self.time.settings_dialog.as_mut() {
                    dlg.client_form = None;
                }
                self.load(Page::Time(TimePage::Clients));
                Some(if archived { messages::desktop_time_client_archived() } else { messages::desktop_time_client_restored() })
            }
            TimeSubmitted::UpdatePerson(id, saved) => {
                if let Some(form) = self.time.settings_dialog.as_mut()
                    .and_then(|dialog| dialog.person_form.as_mut()).filter(|form| form.id == id)
                {
                    form.baseline = saved;
                }
                Some(messages::desktop_time_person_updated())
            }
            TimeSubmitted::UpdateProject { modal, draft } => {
                if let Some((id, saved)) = draft {
                    let owner = self.time_is_owner();
                    let target = if modal {
                        Some(&mut self.time.project_time_form)
                    } else {
                        self.time.settings_dialog.as_mut().map(|dialog| &mut dialog.project_form)
                    };
                    if let Some(target) = target {
                        if let Some(form) = target.as_mut().filter(|form| form.id == id) {
                            form.baseline = saved;
                            if modal && !form.has_draft(owner) {
                                *target = None;
                            }
                        }
                    }
                }
                Some(messages::desktop_time_project_time_updated())
            }
            TimeSubmitted::Export => {
                if let Some(file) = outcome.time_export.clone() {
                    self.time_save_exported_file(file, tx);
                }
                None
            }
            TimeSubmitted::FindingComment => {
                if let Some(f) = self.time.team.finding.as_mut() {
                    f.comment.clear();
                }
                Some(messages::desktop_time_comment_added())
            }
            TimeSubmitted::FindingFollowUp => Some(messages::desktop_time_question_created()),
            TimeSubmitted::UpdatePreferences(id, saved) => {
                if let Some(dialog) = self.time.settings_dialog.as_mut().filter(|dialog| dialog.id == id) {
                    dialog.preferences_baseline = *saved;
                }
                self.load(Page::Time(TimePage::Preferences));
                Some(messages::desktop_time_reminders_saved())
            }
            TimeSubmitted::ResolveRunaway => Some(messages::desktop_time_timer_resolved()),
            TimeSubmitted::SaveFavourite => {
                self.load(Page::Time(TimePage::Favourites));
                Some(messages::desktop_time_pinned_to_recent())
            }
            TimeSubmitted::DeleteFavourite => {
                self.load(Page::Time(TimePage::Favourites));
                Some(messages::desktop_time_unpinned_from_recent())
            }
            TimeSubmitted::BulkUpdate => Some(messages::desktop_time_entries_updated()),
            TimeSubmitted::BulkDelete => Some(messages::desktop_time_entries_deleted()),
            TimeSubmitted::AddAbsence => {
                self.time.absence_note.clear();
                self.time.absence_open = false;
                Some(messages::desktop_time_absence_saved())
            }
            TimeSubmitted::DeleteAbsence => Some(messages::desktop_time_absence_removed()),
            TimeSubmitted::DismissSuggestion => Some(messages::desktop_time_suggestion_discarded()),
            TimeSubmitted::Rerate => Some(messages::desktop_time_rates_recalculated()),
            TimeSubmitted::BillingAddress => {
                self.time.billing.address_input.clear();
                self.load(Page::Time(TimePage::Clients));
                Some(messages::desktop_time_billing_address_saved())
            }
        };
        if let Some(label) = caption {
            if let Some(undo) = outcome.undo.clone() {
                self.record_undo(undo, Some(label.into()));
            } else {
                self.notice(label, false);
            }
        }
        // Refresh time caches after any time mutation
        if let Some(me) = self.model.data.as_ref().map(|d| d.me.handle.clone()) {
            let day = self.time_today();
            self.load(Page::Time(TimePage::TodayEntries { actor: me, day }));
        }
        self.load(Page::Time(TimePage::Status));
        self.load(Page::Time(TimePage::Active));
        self.load(Page::Time(TimePage::Favourites));
        if self.model.screen == Screen::Zeit {
            self.time_load_current_tab();
        }
    }

    fn time_reload_after_unknown(&mut self) {
        self.load(Page::Time(TimePage::Status));
        if let Some(me) = self.model.data.as_ref().map(|d| d.me.handle.clone()) {
            self.load(Page::Time(TimePage::DayEntries { actor: me.clone(), week: self.time.week.clone() }));
            self.load(Page::Time(TimePage::TodayEntries { actor: me, day: self.time_today() }));
        }
    }

    /// A batch is back: reload the day; batch actions open again once it is here.
    fn time_day_batch_done(&mut self) {
        self.time.day_batch = DayBatch::Reloading;
        if let Some(me) = self.model.data.as_ref().map(|d| d.me.handle.clone()) {
            self.load(Page::Time(TimePage::DayEntries { actor: me, week: self.time.week.clone() }));
        }
        self.load(Page::Time(TimePage::SuggestDay(self.time.selected_day.clone())));
    }

    fn time_batch_notice(&mut self, report: BatchReport, label: String, outcome: &api::Outcome) {
        self.time.team.reject_card = None;
        match outcome.undo.clone().filter(|_| !report.saved.is_empty()) {
            Some(undo) => self.record_undo(undo, Some(label)),
            None => self.notice(label, false),
        }
        self.time.last_batch = Some(report);
    }

    pub fn time_finish_err(&mut self, submitted: &TimeSubmitted, error: &ApiError) -> bool {
        let after_now = error.hint.as_deref().is_some_and(|hint| {
            hint.starts_with("Choose a start and end at or before the current time") // i18n-ignore: legacy API hint discriminator
        });
        let msg = if after_now {
            messages::desktop_time_start_and_end_until_now().into()
        } else {
            error.one_line()
        };
        // The line keeps its text; nothing is out any more.
        let from_line = self.time.line_sent.take().is_some();
        if error.outcome_unknown() {
            let check = match submitted {
                TimeSubmitted::Start | TimeSubmitted::Switch | TimeSubmitted::Stop => Some(WriteCheck::Timer),
                TimeSubmitted::AddEntry { .. } if from_line => Some(WriteCheck::Day),
                _ => None,
            };
            if let Some(check) = check {
                // It may have gone through. Show that, reload, and only then allow a retry.
                self.time.write_unknown = Some(check);
                self.time_reload_after_unknown();
                self.error = Some(match check {
                    WriteCheck::Timer => messages::desktop_time_timer_switch_unknown().into(),
                    WriteCheck::Day => messages::desktop_time_time_save_unknown().into(),
                });
                return true;
            }
        }
        if self.time.inbox_week.deciding {
            // The week changed (stale revision) or could not be reached: load it again and
            // let the person look and decide again; nothing is decided on the old sheet.
            self.time.inbox_week.deciding = false;
            self.time.inbox_week.sheet = None;
            self.time_load_inbox_week();
            self.error = Some(if error.code == "conflict" {
                messages::desktop_time_sheet_refreshed(msg)
            } else {
                messages::desktop_time_sheet_refreshing(msg)
            });
            return true;
        }
        match submitted {
            TimeSubmitted::AcceptedMany | TimeSubmitted::CopiedDay(_) => {
                self.time_day_batch_done();
                if error.outcome_unknown() {
                    self.notice(messages::desktop_time_day_save_unknown(), false);
                    return true;
                }
            }
            TimeSubmitted::AddEntry { inline: true } => {
                if let Some(f) = self.time.inline_add.as_mut() {
                    f.error = Some(msg);
                    return true;
                }
            }
            TimeSubmitted::AddEntry { inline: false } => {
                if let Some(f) = self.time.modal_entry.as_mut() {
                    f.error = Some(msg);
                    return true;
                }
            }
            TimeSubmitted::UpdateEntry => {
                if let Some(f) = self.time.inline_edit.as_mut() {
                    f.error = Some(msg);
                    return true;
                }
                if let Some(f) = self.time.modal_entry.as_mut() {
                    f.error = Some(msg);
                    return true;
                }
            }
            TimeSubmitted::SplitEntry => {
                if let Some(f) = self.time.split_form.as_mut() {
                    f.error = Some(msg);
                    return true;
                }
            }
            TimeSubmitted::Invoice => {
                // The selection changed since its figures were shown: read them again and
                // let the person confirm what is there now.
                if error.code == "conflict" {
                    if let Some(conf) = self.time.billing.confirmation.as_mut() {
                        conf.draft = None;
                        let ids = conf.ids.clone();
                        self.load(Page::Time(TimePage::SelectionDraft(ids)));
                    }
                    self.time.billing.error =
                        Some(messages::desktop_time_billing_entries_changed().into());
                } else {
                    self.time.billing.error = Some(msg);
                }
                return true;
            }
            TimeSubmitted::HandOff(_) | TimeSubmitted::InvoiceDraftMark(_) if error.code == "conflict" => {
                // The client's open time changed since the draft was shown: show the new one.
                if let Some(client) = self.time.billing.customer.clone() {
                    self.load(Page::Time(TimePage::InvoiceDraft(client)));
                }
                self.time.billing.draft_error = Some(
                    messages::desktop_time_billing_draft_changed()
                        .into(),
                );
                return true;
            }
            TimeSubmitted::UpdateSettings(..) => {
                if let Some(d) = self.time.settings_dialog.as_mut() {
                    d.error = Some(msg);
                    return true;
                }
            }
            TimeSubmitted::SaveClient(_) | TimeSubmitted::ArchiveClient(_) => {
                if let Some(f) = self
                    .time
                    .settings_dialog
                    .as_mut()
                    .and_then(|d| d.client_form.as_mut())
                {
                    f.error = Some(msg);
                    return true;
                }
            }
            TimeSubmitted::UpdatePerson(..) => {
                if let Some(f) = self
                    .time
                    .settings_dialog
                    .as_mut()
                    .and_then(|d| d.person_form.as_mut())
                {
                    f.error = Some(msg);
                    return true;
                }
            }
            TimeSubmitted::UpdateProject { modal, .. } => {
                let target = if *modal {
                    self.time.project_time_form.as_mut()
                } else {
                    self.time
                        .settings_dialog
                        .as_mut()
                        .and_then(|d| d.project_form.as_mut())
                };
                if let Some(f) = target {
                    f.error = Some(msg);
                    return true;
                }
            }
            _ => {}
        }
        if after_now {
            self.error = Some(msg);
            return true;
        }
        false
    }

    pub fn time_close_overlays(&mut self) {
        self.time.quick_start = None;
        self.time.stop_desc = None;
        self.time.ran_too_long = None;
        self.time.copy_day = None;
        self.time.bulk_popup = None;
        self.time.modal_entry = None;
        self.time.split_form = None;
        self.time.add_row = None;
        self.time.cell_edit = None;
        self.time.entry_menu = None;
        self.time.copy_menu = false;
        self.time.calendar_entry = None;
        self.time.calendar_pointer_down = false;
        self.time.calendar_drag = None;
        self.time.report.drill = None;
        self.time.report.export_menu = false;
        self.time.team.review = None;
        self.time.team.finding = None;
        self.time.team.reject_card = None;
        self.time.billing.confirmation = None;
        self.time.billing.checked_entry = None;
        self.time.billing.uninvoice_ref = None;
        self.time.settings_dialog = None;
        self.time.project_time_form = None;
    }

    pub fn time_has_modal(&self) -> bool {
        self.time.quick_start.is_some()
            || self.time.stop_desc.is_some()
            || self.time.ran_too_long.is_some()
            || self.time.copy_day.is_some()
            || self.time.modal_entry.is_some()
            || self.time.split_form.is_some()
            || self.time.add_row.is_some()
            || self.time.calendar_entry.is_some()
            || self.time.report.drill.is_some()
            || self.time.team.review.is_some()
            || self.time.team.finding.is_some()
            || self.time.billing.confirmation.is_some()
            || self.time.billing.checked_entry.is_some()
            || self.time.billing.uninvoice_ref.is_some()
            || self.time.settings_dialog.is_some()
            || self.time.project_time_form.is_some()
    }

    pub fn cancel_time_calendar_drag(&mut self) -> bool {
        if !std::mem::take(&mut self.time.calendar_pointer_down) {
            return false;
        }
        self.time.calendar_drag = None;
        true
    }

    pub fn time_modal_draft(&self, key: &str) -> bool {
        let owner = self.time_is_owner();
        match key {
            "quick-start" => self.time.quick_start.as_ref().is_some_and(|form| !form.line.text.is_empty()),
            "stop-desc" => self.time.stop_desc.as_ref().is_some_and(|form| !form.description.text.is_empty()),
            "time-entry-modal" => self.time.modal_entry.as_ref().is_some_and(EntryFormState::has_draft),
            "split-entry" => self.time.split_form.as_ref().is_some_and(|form| draft_changed(Some(form.at.text.as_str()), form.baseline.as_str())),
            "copy-day-modal" => self.time.copy_day.as_ref().is_some_and(|form| draft_changed(Some(form.date.text.as_str()), form.baseline.as_str())),
            "too-long-dialog" => self.time.ran_too_long.as_ref().is_some_and(|form| draft_changed(Some(form.end_hm.text.as_str()), form.baseline.as_str())),
            "add-row-modal" => self.time.add_row.as_ref().is_some_and(|form|
                draft_changed(form.task.value.is_none().then_some(form.task.query.text.as_str()), "")),
            "week-review" => self.time.team.review.as_ref().is_some_and(|form| !form.note.text.is_empty()),
            "finding-detail" => self.time.team.finding.as_ref().is_some_and(|form| !form.comment.text.is_empty()),
            "project-time-modal" => self.time.project_time_form.as_ref().is_some_and(|form| form.has_draft(owner)),
            "time-settings-modal" =>
                self.time.settings_dialog.as_ref().is_some_and(|form| form.has_draft(owner)),
            _ => false,
        }
    }

    pub fn time_page_escape(&mut self, tx: &mut Tx) {
        let time = &mut self.time;
        match time.tab {
            Tab::Team if time.team.reject_card.is_some() => {
                time.team.reject_card.take_if(|note| note.text.is_empty());
            }
            Tab::Auswertung => { time.report.export_menu = false; }
            Tab::MeineZeit if time.bulk_popup.is_some() && !time.selected_ids.is_empty() => {
                if !draft_changed(
                    (time.bulk_popup == Some(BulkPopup::Description)).then_some(time.bulk_text.text.as_str()),
                    "",
                ) {
                    time.bulk_popup = None;
                }
            }
            Tab::MeineZeit if time.layout == ZeitLayout::Raster && time.copy_menu => {
                time.copy_menu = false;
            }
            Tab::MeineZeit if time.layout == ZeitLayout::Raster && time.cell_edit.is_some() => {
                time.cell_edit.take_if(|cell| cell.input.text == cell.original);
            }
            Tab::MeineZeit if time.entry_menu.take().is_some() => {}
            Tab::MeineZeit if time.layout == ZeitLayout::Liste && time.inline_edit.is_some() => {
                time.inline_edit.take_if(|form| !form.has_draft());
            }
            Tab::MeineZeit if time.layout == ZeitLayout::Liste && time.inline_add.is_some() => {
                time.inline_add.take_if(|form| !form.has_draft());
            }
            Tab::MeineZeit if time.line_open_while_running => {
                if time.line.text.is_empty() {
                    time.line_open_while_running = false;
                }
            }
            Tab::MeineZeit if !time.selected_ids.is_empty() => {
                time.selected_ids.clear();
                time.select_mode = false;
            }
            _ if !tx.text_focused() => return,
            _ => {}
        }
        tx.blur();
    }

    /// Shift+T toggles the timer here: outside text fields, sheets and dialogs, with the area on.
    pub fn time_toggle_key_ready(&self, event: &KeyEvent, tx: &Tx) -> bool {
        let ctrl = event.mods.ctrl || event.mods.cmd || event.mods.logo;
        self.time_on()
            && !self.onboarding()
            && self.model.data.is_some()
            && !tx.text_focused()
            && !ctrl
            && !event.mods.alt
            && !self.composer
            && !self.capture.visible
            && self.palette.is_none()
            && self.picker.is_none()
            && self.settings.is_none()
            && !self.time_has_modal()
    }

    pub fn time_capture(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.onboarding() || self.model.data.is_none() || !self.time_on() {
            return false;
        }
        let ctrl = event.mods.ctrl || event.mods.cmd || event.mods.logo;
        let is_text = |ch: &str| matches!(&event.key, Key::Text(s) if s.eq_ignore_ascii_case(ch));


        // While "Die Zeile" is focused and empty, ↓/↑ walks Zuletzt capsules
        if self.model.screen == Screen::Zeit
            && self.time.tab == Tab::MeineZeit
            && tx.focused() == Some("zeit-line")
            && self.time.line.text.trim().is_empty()
        {
            let count = self.time_recent_capsules().len();
            if count > 0 {
                if event.key == Key::Down {
                    self.time.recent_selected = Some(match self.time.recent_selected {
                        None => 0,
                        Some(i) => (i + 1) % count,
                    });
                    return true;
                }
                if event.key == Key::Up {
                    self.time.recent_selected = Some(match self.time.recent_selected {
                        None | Some(0) => count - 1,
                        Some(i) => i - 1,
                    });
                    return true;
                }
            }
        }

        // While typing in the line (page or Shift+T dialog), ↓/↑ walk the rows under it
        if matches!(tx.focused(), Some("zeit-line" | "quick-line-input"))
            && !self.time_line_text().is_empty()
            && matches!(event.key, Key::Down | Key::Up)
            && self.time_line_arrow(event.key == Key::Down)
        {
            return true;
        }

        // Raster cell editor keys (Tab saves and advances, Enter saves)
        if self.model.screen == Screen::Zeit
            && self.time.tab == Tab::MeineZeit
            && self.time.layout == ZeitLayout::Raster
        {
            if self.time.cell_edit.is_some() {
                if event.key == Key::Tab {
                    self.time_commit_cell(!event.mods.shift, tx);
                    return true;
                }
                if event.key == Key::Enter {
                    self.time_commit_cell(false, tx);
                    return true;
                }
                return false;
            }
            if !tx.text_focused() && !self.time_has_modal() && !ctrl && !event.mods.alt {
                let (r, c) = self.time.grid_focus;
                match event.key {
                    Key::Right if !event.mods.shift => {
                        self.time_move_grid(r, c, 0, 1, tx);
                        return true;
                    }
                    Key::Left if !event.mods.shift => {
                        self.time_move_grid(r, c, 0, -1, tx);
                        return true;
                    }
                    Key::Down => {
                        self.time_move_grid(r, c, 1, 0, tx);
                        return true;
                    }
                    Key::Up => {
                        self.time_move_grid(r, c, -1, 0, tx);
                        return true;
                    }
                    Key::Enter if tx.focused().is_some_and(|k| k.starts_with("week-cell-")) => {
                        self.time_open_cell(r, c, tx);
                        return true;
                    }
                    _ => {}
                }
            }
        }

        // Meine Zeit keys, as on the web (time/Mine.tsx): ←/→ change the day and
        // Shift+←/→ the week, only in the list layout
        if self.model.screen == Screen::Zeit
            && self.time.tab == Tab::MeineZeit
            && !tx.text_focused()
            && !self.time_has_modal()
            && !ctrl
            && !event.mods.alt
        {
            if self.time.layout == ZeitLayout::Liste && matches!(event.key, Key::Left | Key::Right) {
                let step = if event.key == Key::Left { -1 } else { 1 };
                let day = plus_days(&self.time.selected_day, if event.mods.shift { step * 7 } else { step });
                self.time_select_day(day);
                return true;
            }
            if self.time.layout == ZeitLayout::Liste {
                let rows: Vec<TimeEntry> = self.time_day_rows().into_iter().map(|(e, _)| e).collect();
                if !rows.is_empty() {
                    let current_idx = self
                        .time
                        .focused_row
                        .as_deref()
                        .and_then(|id| rows.iter().position(|e| e.id == id));
                    // Rows: ↓/↑ (and j/k from anywhere) move, Enter edits, Space selects,
                    // s continues an ended entry, ⌫/Entf deletes
                    let step = match &event.key {
                        Key::Down if current_idx.is_some() => Some(1),
                        Key::Up if current_idx.is_some() => Some(-1),
                        _ if !event.mods.shift && is_text("j") => Some(1),
                        _ if !event.mods.shift && is_text("k") => Some(-1),
                        _ => None,
                    };
                    if let Some(step) = step {
                        let next = match current_idx {
                            None => 0,
                            Some(i) => (i as isize + step).clamp(0, rows.len() as isize - 1) as usize,
                        };
                        self.time.focused_row = Some(rows[next].id.clone());
                        return true;
                    }
                    if let Some(entry) = current_idx.and_then(|i| rows.get(i)).cloned() {
                        let frozen = freeze_reason(&entry, self.time.settings.as_ref(), self.time_zone(), &[]).is_some();
                        if event.key == Key::Enter {
                            if !frozen {
                                self.time_open_inline_edit(entry, tx);
                            }
                            return true;
                        }
                        if !event.mods.shift && is_text("s") {
                            if entry.ended_at.is_some() {
                                self.time_continue_entry(entry.id, tx);
                            }
                            return true;
                        }
                        if matches!(&event.key, Key::Text(text) if text == " ") {
                            if !frozen {
                                self.time_toggle_bulk_select(entry.id);
                            }
                            return true;
                        }
                        if matches!(event.key, Key::Backspace | Key::Delete) {
                            if !frozen {
                                self.time_delete_entry(entry.id, tx);
                            }
                            return true;
                        }
                    }
                }
            }
        }

        // Team › Freigaben stack shortcuts: →/Enter freigeben, ← zurückgeben, ↓ später
        if self.model.screen == Screen::Zeit
            && self.time.tab == Tab::Team
            && !tx.text_focused()
            && !self.time_has_modal()
            && !ctrl
            && !event.mods.alt
            && !event.mods.shift
        {
            if !self.time_pending_stack().is_empty() {
                match event.key {
                    Key::Right | Key::Enter => {
                        self.time_approve_card(tx);
                        return true;
                    }
                    Key::Left => {
                        self.time.team.reject_card = Some(TextEdit::default());
                        tx.focus("team-reject-card-input", true);
                        return true;
                    }
                    Key::Down => {
                        self.time_later_card();
                        return true;
                    }
                    _ => {}
                }
            }
        }

        // Prevent background shortcuts from firing while a time modal is open
        if self.time_has_modal() {
            return false;
        }
        false
    }
}

// ---------------------------------------------------------------------------
// The merged web time area: area switch, Freigaben with revisions, the Inbox
// week card, and billing from the invoice draft (apps/web/src/time)
// ---------------------------------------------------------------------------

impl State {
    /// The time area is on (Einstellungen → Bereiche). Off, nothing calls `time.*`
    /// and its rail entry, commands and controls are gone.
    /// Zeit is on only once a snapshot says so. Before the first snapshot, or with an
    /// area list that does not enable it, the desktop makes no time call at all.
    /// (An empty list is an older server with a fixed, enabled surface.)
    pub fn time_on(&self) -> bool {
        self.model.data.as_ref().is_some_and(|data| {
            data.areas.is_empty() || data.areas.iter().any(|a| a.id == "time" && a.enabled)
        })
    }

    fn time_actor_name(&self, handle: &str) -> String {
        self.model
            .data
            .as_ref()
            .and_then(|d| d.actor(None, Some(handle)))
            .map(|a| a.name.clone())
            .unwrap_or_else(|| handle.to_string())
    }

    fn time_stack_audit(&self, actor: &str, week: &str) -> Option<&AuditResult> {
        self.time
            .team
            .stack_audits
            .get(&(actor.to_string(), week.to_string()))
            .and_then(|r| r.as_ref().ok())
    }

    /// A pending week's findings worth a look (all but `info`); `None` while its audit loads.
    pub fn time_stack_findings(&self, actor: &str, week: &str) -> Option<Vec<Finding>> {
        self.time_stack_audit(actor, week)
            .map(|a| a.findings.iter().filter(|f| f.severity != "info").cloned().collect())
    }

    /// Weeks without findings, each with the revision its audit read.
    pub fn time_clean_weeks(&self) -> Vec<BatchWeek> {
        self.time_pending_stack()
            .into_iter()
            .filter_map(|w| {
                let actor = w.person?;
                let audit = self.time_stack_audit(&actor, &w.week)?;
                let revision = audit.revision.clone()?;
                audit.findings.iter().all(|f| f.severity == "info").then(|| BatchWeek {
                    label: messages::desktop_time_actor_week_number(self.time_actor_name(&actor), week_number(&w.week)),
                    actor,
                    week: w.week,
                    revision: Some(revision),
                })
            })
            .collect()
    }

    /// Each pending week's audit, and the week the top card shows.
    pub fn time_load_stack(&mut self) {
        for w in self.time_pending_stack() {
            let Some(actor) = w.person else { continue };
            if !self.time.team.stack_audits.contains_key(&(actor.clone(), w.week.clone())) {
                self.load(Page::Time(TimePage::StackAudit { actor, week: w.week }));
            }
        }
        if let Some(top) = self.time_pending_stack().into_iter().find(|w| w.person.is_some()) {
            let key = (top.person.unwrap_or_default(), top.week);
            if self.time.team.card_week.as_ref().is_none_or(|(k, _)| *k != key) {
                self.time.team.card_week = Some((key.clone(), None));
                self.load(Page::Time(TimePage::CardWeek { actor: key.0, week: key.1 }));
            }
        }
    }

    /// The top card's week, once loaded.
    pub fn time_card_sheet(&self, actor: &str, week: &str) -> Option<&Timesheet> {
        self.time
            .team
            .card_week
            .as_ref()
            .filter(|(k, _)| k.0 == actor && k.1 == week)
            .and_then(|(_, r)| r.as_ref())
            .and_then(|r| r.as_ref().ok())
    }

    /// Approve what the card shows: the server refuses a week changed since.
    pub fn time_approve_card(&mut self, tx: &mut Tx) {
        let Some(top) = self.time_pending_stack().into_iter().find(|w| w.person.is_some()) else {
            return;
        };
        let actor = top.person.unwrap_or_default();
        let Some(revision) = self.time_card_sheet(&actor, &top.week).map(|s| s.revision.clone()) else {
            return;
        };
        let label = messages::desktop_time_approve_actor_week(self.time_actor_name(&actor), week_number(&top.week));
        self.submit(
            Edit::Time(TimeEdit::ApproveWeek { actor, week: top.week, revision }),
            Submitted::Time(TimeSubmitted::Decided(label)),
            tx,
        );
    }

    /// Give the top card back with the line typed under it.
    pub fn time_reject_card(&mut self, tx: &mut Tx) {
        let Some(top) = self.time_pending_stack().into_iter().find(|w| w.person.is_some()) else {
            return;
        };
        let note = self
            .time
            .team
            .reject_card
            .as_ref()
            .map(|n| n.text.trim().to_string())
            .unwrap_or_default();
        if note.is_empty() {
            return;
        }
        let actor = top.person.unwrap_or_default();
        let label = messages::desktop_time_reject_actor_week(self.time_actor_name(&actor), week_number(&top.week));
        self.submit(
            Edit::Time(TimeEdit::RejectWeek { actor, week: top.week, note }),
            Submitted::Time(TimeSubmitted::Decided(label)),
            tx,
        );
    }

    /// "Später": the top card goes to the back.
    pub fn time_later_card(&mut self) {
        self.time_skip_top_approval();
        self.time_load_stack();
    }

    pub fn time_approve_clean(&mut self, tx: &mut Tx) {
        let weeks = self.time_clean_weeks();
        if weeks.is_empty() {
            return;
        }
        self.submit(
            Edit::Time(TimeEdit::ApproveMany(weeks)),
            Submitted::Time(TimeSubmitted::ApprovedMany),
            tx,
        );
    }

    // ----- Inbox: one submitted week at a time ------------------------------

    /// Submitted weeks in the Inbox, the ones put back with "Später" last.
    pub fn time_inbox_weeks(&self) -> Vec<&crate::api::InboxItem> {
        let Some(data) = self.model.data.as_ref() else { return Vec::new() };
        let later = &self.time.inbox_week.later;
        let weeks = data.inbox.iter().filter(|i| i.kind == crate::api::InboxKind::TimeSubmitted);
        weeks
            .clone()
            .filter(|i| !later.contains(&i.id))
            .chain(weeks.filter(|i| later.contains(&i.id)))
            .collect()
    }

    fn time_inbox_week_key(&self) -> Option<(String, String)> {
        self.time_inbox_week_card().map(|(actor, week, _)| (actor, week))
    }

    /// The top week card: actor, week and which submission it is.
    fn time_inbox_week_card(&self) -> Option<(String, String, String)> {
        let item = self.time_inbox_weeks().into_iter().next()?;
        let actor = item.week_actor.clone().filter(|a| !a.is_empty())?;
        let week = item.week.clone().filter(|w| !w.is_empty())?;
        let submission = format!("{}|{}", item.id, item.created_at.as_deref().unwrap_or(""));
        Some((actor, week, submission))
    }

    /// Load the card's week unless it is loading or loaded for this very submission.
    /// A failed load is tried again (each snapshot), never kept.
    pub fn time_load_inbox_week(&mut self) {
        if !self.time_on() {
            return;
        }
        let Some(key) = self.time_inbox_week_card() else { return };
        if self
            .time
            .inbox_week
            .sheet
            .as_ref()
            .is_some_and(|(k, r)| *k == key && !matches!(r, Some(Err(_))))
        {
            return;
        }
        self.time.inbox_week.sheet = Some((key.clone(), None));
        self.load(Page::Time(TimePage::InboxWeek { actor: key.0, week: key.1 }));
    }

    /// The Inbox card's week, once loaded.
    pub fn time_inbox_sheet(&self) -> Option<&Timesheet> {
        let key = self.time_inbox_week_card()?;
        self.time
            .inbox_week
            .sheet
            .as_ref()
            .filter(|(k, _)| *k == key)
            .and_then(|(_, r)| r.as_ref())
            .and_then(|r| r.as_ref().ok())
    }

    pub fn time_inbox_week_later(&mut self) {
        let Some(id) = self.time_inbox_weeks().first().map(|i| i.id.clone()) else { return };
        self.time.inbox_week.later.retain(|l| *l != id);
        self.time.inbox_week.later.push(id);
        self.time.inbox_week.note = None;
        self.time_load_inbox_week();
    }

    pub fn time_inbox_week_approve(&mut self, tx: &mut Tx) {
        let Some((actor, week)) = self.time_inbox_week_key() else { return };
        let Some(revision) = self.time_inbox_sheet().map(|s| s.revision.clone()) else { return };
        let label = messages::desktop_time_week_approved_toast().to_string();
        if self.pending.is_some() {
            return;
        }
        self.time.inbox_week.deciding = true;
        self.submit(
            Edit::Time(TimeEdit::ApproveWeek { actor, week, revision }),
            Submitted::Time(TimeSubmitted::Decided(label)),
            tx,
        );
    }

    pub fn time_inbox_week_reject(&mut self, tx: &mut Tx) {
        let Some((actor, week)) = self.time_inbox_week_key() else { return };
        let note = self
            .time
            .inbox_week
            .note
            .as_ref()
            .map(|n| n.text.trim().to_string())
            .unwrap_or_default();
        if note.is_empty() {
            return;
        }
        let label = messages::desktop_time_week_denied().to_string();
        if self.pending.is_some() {
            return;
        }
        self.time.inbox_week.deciding = true;
        self.submit(
            Edit::Time(TimeEdit::RejectWeek { actor, week, note }),
            Submitted::Time(TimeSubmitted::Decided(label)),
            tx,
        );
    }

    /// A runaway record: end it when it really ended, keep it, or drop it.
    pub fn time_resolve_record(&mut self, id: Option<String>, decision: &str, end: Option<String>, label: String, tx: &mut Tx) {
        self.submit(
            Edit::Time(TimeEdit::ResolveRunaway {
                id,
                decision: decision.into(),
                end,
                description: None,
            }),
            Submitted::Time(TimeSubmitted::Decided(label)),
            tx,
        );
    }

    // ----- Abrechnung: the number first, the picked client opens in place -----

    /// The client rows of "Offen zur Abrechnung", most money first.
    pub fn time_open_clients(&self) -> Vec<ReportRow> {
        let mut rows: Vec<ReportRow> = self
            .time
            .billing
            .open_by_client
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map(|r| r.rows.iter().filter(|row| row.key.is_some()).cloned().collect())
            .unwrap_or_default();
        rows.sort_by_key(|row| std::cmp::Reverse(row.amount_cents.unwrap_or(0)));
        rows
    }

    /// Picking a client means: bill this. Its draft loads, and its open entries get selected.
    pub fn time_pick_client(&mut self, client: String) {
        let b = &mut self.time.billing;
        if b.customer.as_deref() == Some(client.as_str()) {
            b.customer = None;
            b.selected_client = None;
            b.auto_select = false;
            return;
        }
        b.customer = Some(client.clone());
        b.selected_client = Some(Some(client));
        b.show_range = false;
        b.cursors = vec![None];
        b.selection.clear();
        b.confirmation = None;
        b.checked_entry = None;
        b.agent_menu = false;
        b.draft_ref.clear();
        b.draft_error = None;
        b.error = None;
        b.auto_select = true;
        self.time_load_billing();
    }

    /// The owners' agents: the figures are for owners, so only they write the invoice.
    pub fn time_owner_agents(&self) -> Vec<(String, String)> {
        let Some(d) = self.model.data.as_ref() else { return Vec::new() };
        d.actors
            .iter()
            .filter(|a| a.kind == "agent" && a.disabled_at.is_none())
            .filter(|a| {
                a.owner_id
                    .as_deref()
                    .and_then(|id| d.actors.iter().find(|o| o.id == id))
                    .is_some_and(|o| o.role == "owner")
            })
            .map(|a| (a.handle.clone(), a.name.clone()))
            .collect()
    }

    fn time_open_draft(&self) -> Option<&InvoiceDraft> {
        let client = self.time.billing.customer.as_deref()?;
        self.time
            .billing
            .draft
            .as_ref()
            .filter(|(c, _)| c == client)
            .and_then(|(_, d)| d.as_ref().ok())
    }

    /// "Rechnung an Agent geben": the server holds the entries and writes the agent's task.
    pub fn time_hand_off(&mut self, agent: String, tx: &mut Tx) {
        let Some((client, revision)) = self.time_open_draft().map(|d| (d.client.id.clone(), d.revision.clone())) else {
            return;
        };
        let name = self
            .time_owner_agents()
            .into_iter()
            .find(|(h, _)| *h == agent)
            .map(|(_, n)| n)
            .unwrap_or_else(|| agent.clone());
        self.time.billing.agent_menu = false;
        self.time.billing.draft_error = None;
        self.submit(
            Edit::Time(TimeEdit::InvoiceToAgent { client_id: client, agent_handle: agent, revision }),
            Submitted::Time(TimeSubmitted::HandOff(messages::desktop_time_invoice_handed_off(name))),
            tx,
        );
    }

    /// "Zurückholen": the hand-off lets go of its entries.
    pub fn time_release_claim(&mut self, tx: &mut Tx) {
        let Some(claim) = self.time_open_draft().and_then(|d| d.claim.as_ref()) else { return };
        let claim = claim.task.as_ref().map(|t| format!("Z-{}", t.num)).unwrap_or_else(|| claim.id.clone());
        self.submit(Edit::Time(TimeEdit::Release(claim)), Submitted::Time(TimeSubmitted::Release), tx);
    }

    /// The Leistungsnachweis of exactly the draft's entries.
    pub fn time_draft_proof(&mut self, tx: &mut Tx) {
        let Some(mut input) = self.time_open_draft().map(|d| d.export.input.clone()) else { return };
        input["showAmounts"] = json!(true);
        self.submit(Edit::Time(TimeEdit::Export(input)), Submitted::Time(TimeSubmitted::Export), tx);
    }

    /// "Rechnung geschrieben?": the invoice number marks exactly the draft's entries.
    pub fn time_mark_draft(&mut self, tx: &mut Tx) {
        let r = self.time.billing.draft_ref.text.trim().to_string();
        let Some(draft) = self.time_open_draft() else { return };
        if r.is_empty() {
            return;
        }
        let mut input = draft.afterwards.input.clone();
        input["ref"] = json!(r);
        // Marks only what this draft showed: the server refuses a changed set.
        input["revision"] = json!(draft.revision);
        let label = messages::desktop_time_invoice_recorded(r, &draft.client.name);
        self.submit(
            Edit::Time(TimeEdit::InvoiceDraft(input)),
            Submitted::Time(TimeSubmitted::InvoiceDraftMark(label)),
            tx,
        );
    }
}

/// The "time.add" input that accepts a suggestion. Its fingerprint makes the write
/// idempotent on the server: a repeat after a lost reply returns the entry already
/// booked, and time tracked over the interval meanwhile is refused.
fn suggestion_body(sug: &DaySuggestion, language: crate::i18n::Lang) -> serde_json::Value {
    let mut body = json!({
        "start": sug.started_at,
        "end": sug.ended_at,
        "description": sug.saved_description(language),
        "billable": sug.billable,
        "suggestion": sug.fingerprint,
    });
    match (&sug.task, &sug.project) {
        (Some(task), _) => body["task"] = json!(task.num),
        (None, Some(project)) => body["project"] = json!(project.slug),
        _ => {}
    }
    body
}

/// One of last week's entries as a `time.add` input on `day`, at the same clock times
/// (`Mine.tsx` `copyFrom`), with the label the batch report names it by.
fn copy_to_day(entry: &TimeEntry, day: &str, zone: &str) -> Option<(String, serde_json::Value)> {
    let ended = entry.ended_at.as_deref()?;
    let start_hm = local_clock(&entry.started_at, zone);
    let end_hm = local_clock(ended, zone);
    let start = iso_time_with_clock(day, &start_hm, zone).ok()?;
    // An entry that ran past midnight ends on the next day here too.
    let end_day = if end_hm <= start_hm { plus_days(day, 1) } else { day.to_string() };
    let end = iso_time_with_clock(&end_day, &end_hm, zone).ok()?;
    let label = format!("{start_hm}–{end_hm} {}", entry_label(entry));
    Some((
        label,
        json!({
            "project": entry.project.as_ref().map(|p| p.slug.clone()),
            "task": entry.task.as_ref().map(|t| t.num),
            "description": entry.description,
            "billable": entry.billable,
            "start": start,
            "end": end,
        }),
    ))
}

/// The notice after a batch: which items went through and which did not, and why.
fn batch_notice(report: &BatchReport, verb: &str, verb_head: &str) -> String {
    let mut parts = Vec::new();
    if !report.saved.is_empty() {
        parts.push(format!("{verb_head}: {}", report.saved.join(", ")));
    }
    for (label, reason) in &report.refused {
        parts.push(messages::desktop_time_batch_refused(label, reason, verb));
    }
    for label in &report.unknown {
        parts.push(messages::desktop_time_batch_unknown(label, verb));
    }
    if !report.not_sent.is_empty() {
        parts.push(messages::desktop_time_batch_not_sent(report.not_sent.join(", ")));
    }
    if parts.is_empty() {
        parts.push(messages::desktop_time_batch_empty(verb));
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Api;
    use crate::mock::Mock;
    use crate::mock::time::MockTime;

    fn owner_mock() -> (crate::api::Snapshot, MockTime) {
        let mut snap = Mock::new().snapshot().unwrap();
        let mt = MockTime::seed(&mut snap);
        (snap, mt)
    }

    fn member_mock() -> (crate::api::Snapshot, MockTime) {
        let mut snap = Mock::new().snapshot().unwrap();
        let mt = MockTime::seed(&mut snap);
        snap.me.role = "member".into();
        snap.me.handle = "jonas".into();
        snap.me.name = "Jonas Weber".into();
        (snap, mt)
    }

    #[test]
    fn suggestion_saves_workspace_copy_and_keeps_stored_descriptions() {
        use crate::i18n::Lang;
        let mut suggestion = DaySuggestion {
            source_kind: "agent_run".into(),
            description: "Existing source text".into(),
            task: Some(FavTask { num: 23, title: "Test checklist".into(), ..Default::default() }),
            ..Default::default()
        };
        assert_eq!(suggestion_body(&suggestion, Lang::De)["description"], "Review/Steuerung: Test checklist");
        assert_eq!(suggestion_body(&suggestion, Lang::En)["description"], "Review and guidance: Test checklist");
        assert_eq!(suggestion_body(&suggestion, Lang::En)["task"], 23);
        suggestion.source_kind = "task_event".into();
        assert_eq!(suggestion_body(&suggestion, Lang::En)["description"], "Existing source text");
    }

    #[test]
    fn pinning_uses_workspace_copy_only_for_a_missing_label() {
        let (mut state, mut tx) = zeit_state(&[]);
        state.model.data.as_mut().unwrap().me.workspace_language = Some("de".into());
        let fallback = messages::desktop_time_no_project_in(crate::i18n::Lang::En);
        let capsule = ZeitCapsule {
            key: "::".into(),
            favourite_id: None,
            entry_id: None,
            task: None,
            project: None,
            description: String::new(),
            label: fallback.into(),
            project_name: None,
            client_name: None,
            pinned: false,
        };
        state.time_toggle_pin(capsule.clone(), &mut tx);
        let mock = state.mock.as_ref().unwrap();
        assert_eq!(mock.time.favourites.last().unwrap().label.as_deref(), Some("Ohne Projekt"));

        state.time_toggle_pin(
            ZeitCapsule {
                key: format!("::{fallback}"),
                description: fallback.into(),
                ..capsule
            },
            &mut tx,
        );
        let mock = state.mock.as_ref().unwrap();
        assert_eq!(mock.time.favourites.last().unwrap().label.as_deref(), Some(fallback));
    }

    #[test]
    fn mock_timer_start_switch_stop_backdate_and_undo() {
        let (mut snap, mut mt) = owner_mock();

        let TimeLoaded::Status(status) = mt.load(&snap, &TimePage::Status).unwrap() else {
            panic!("expected status");
        };
        assert!(status.entry.is_none());

        let TimeLoaded::Active(active) = mt.load(&snap, &TimePage::Active).unwrap() else {
            panic!("expected active");
        };
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].person.handle, "mara");

        mt.edit(
            &mut snap,
            TimeEdit::Start {
                task: Some(55),
                project: None,
                description: Some("Angebot prüfen".into()),
                billable: None,
                at: None,
                from: None,
                favourite: None,
                previous_id: Some(None),
                stop_description: None,
            },
        )
        .unwrap();

        let TimeLoaded::Status(status) = mt.load(&snap, &TimePage::Status).unwrap() else {
            panic!("expected status");
        };
        let running = status.entry.expect("timer should run");
        assert_eq!(running.task.as_ref().map(|t| t.num), Some(55));
        assert_eq!(running.description, "Angebot prüfen");

        mt.edit(
            &mut snap,
            TimeEdit::Start {
                task: None,
                project: Some("farnquadrat".into()),
                description: Some("Abstimmung".into()),
                billable: Some(true),
                at: None,
                from: None,
                favourite: None,
                previous_id: Some(Some(running.id.clone())),
                stop_description: None,
            },
        )
        .unwrap();
        let TimeLoaded::Status(status2) = mt.load(&snap, &TimePage::Status).unwrap() else {
            panic!("expected status");
        };
        let running2 = status2.entry.expect("second timer should run");
        assert_ne!(running2.id, running.id);
        assert_eq!(running2.project.as_ref().map(|p| p.slug.as_str()), Some("farnquadrat"));

        let stop_at = (Utc::now() + chrono::TimeDelta::minutes(5)).to_rfc3339();
        mt.edit(
            &mut snap,
            TimeEdit::Stop {
                id: Some(running2.id.clone()),
                at: Some(stop_at),
                description: None,
            },
        )
        .unwrap();
        let TimeLoaded::Status(status3) = mt.load(&snap, &TimePage::Status).unwrap() else {
            panic!("expected status");
        };
        assert!(status3.entry.is_none());

        mt.undo(&mut snap).unwrap();
        let TimeLoaded::Status(status4) = mt.load(&snap, &TimePage::Status).unwrap() else {
            panic!("expected status");
        };
        assert_eq!(status4.entry.as_ref().map(|e| e.id.as_str()), Some(running2.id.as_str()));
    }

    #[test]
    fn mock_roles_strip_money_and_block_owner_writes_for_members() {
        let (mut snap, mut mt) = member_mock();

        let TimeLoaded::Entries(list) = mt
            .load(
                &snap,
                &TimePage::BillingOpen(ListQuery {
                    actor: Some("jonas".into()),
                    ..Default::default()
                }),
            )
            .unwrap()
        else {
            panic!("expected entries");
        };
        assert!(!list.entries.is_empty());
        assert!(list.entries.iter().all(|e| e.amount_cents.is_none() && e.rate_cents.is_none() && e.cost_rate_cents.is_none()));

        assert!(mt
            .edit(
                &mut snap,
                TimeEdit::ApproveWeek {
                    actor: "jonas".into(),
                    week: monday(&local_date_utc(Utc::now(), DEFAULT_ZONE)),
                    revision: None,
                }
            )
            .is_err());
        assert!(mt
            .edit(
                &mut snap,
                TimeEdit::CreateClient {
                    name: "Unbefugt GmbH".into(),
                    address: None,
                    rounding_minutes: None,
                }
            )
            .is_err());
        assert!(mt
            .edit(
                &mut snap,
                TimeEdit::Invoice {
                    r#ref: "RE-999".into(),
                    ids: vec!["te-5".into()],
                    revision: String::new(),
                }
            )
            .is_err());
    }

    #[test]
    fn mock_week_grid_approvals_billing_and_clients() {
        let (mut snap, mut mt) = owner_mock();
        let today = local_date_utc(Utc::now(), DEFAULT_ZONE);
        let this_week = monday(&today);
        let prev_week = plus_days(&this_week, -7);

        mt.edit(
            &mut snap,
            TimeEdit::SetCell {
                actor: None,
                date: this_week.clone(),
                project: Some("flockentakt".into()),
                task: None,
                duration: "2h".into(),
            },
        )
        .unwrap();

        let TimeLoaded::Week(sheet) = mt
            .load(
                &snap,
                &TimePage::Week {
                    actor: None,
                    week: this_week.clone(),
                },
            )
            .unwrap()
        else {
            panic!("expected week");
        };
        assert!(sheet.total_seconds >= 7200);

        mt.edit(
            &mut snap,
            TimeEdit::RejectWeek {
                actor: "jonas".into(),
                week: prev_week.clone(),
                note: "Bitte Beschreibung ergänzen".into(),
            },
        )
        .unwrap();
        let TimeLoaded::Week(jonas_sheet) = mt
            .load(
                &snap,
                &TimePage::ReviewWeek {
                    actor: "jonas".into(),
                    week: prev_week.clone(),
                },
            )
            .unwrap()
        else {
            panic!("expected week");
        };
        assert_eq!(jonas_sheet.approval.as_ref().map(|a| a.state.as_str()), Some("rejected"));

        mt.edit(
            &mut snap,
            TimeEdit::ApproveWeek {
                actor: "jonas".into(),
                week: prev_week.clone(),
                revision: None,
            },
        )
        .unwrap();
        let TimeLoaded::Week(jonas_sheet2) = mt
            .load(
                &snap,
                &TimePage::ReviewWeek {
                    actor: "jonas".into(),
                    week: prev_week.clone(),
                },
            )
            .unwrap()
        else {
            panic!("expected week");
        };
        assert_eq!(jonas_sheet2.approval.as_ref().map(|a| a.state.as_str()), Some("approved"));

        let TimeLoaded::InvoiceDraft(sel) = mt.load(&snap, &TimePage::SelectionDraft(vec!["te-4".into()])).unwrap() else {
            panic!("expected a selection draft");
        };
        mt.edit(
            &mut snap,
            TimeEdit::Invoice {
                r#ref: "RE-2026-099".into(),
                ids: vec!["te-4".into()],
                revision: sel.revision,
            },
        )
        .unwrap();
        let TimeLoaded::Invoices(invoices) = mt.load(&snap, &TimePage::Invoices).unwrap() else {
            panic!("expected invoices");
        };
        assert!(invoices.iter().any(|inv| inv.r#ref == "RE-2026-099"));

        mt.edit(&mut snap, TimeEdit::Uninvoice("RE-2026-099".into()))
            .unwrap();
        let TimeLoaded::Invoices(invoices2) = mt.load(&snap, &TimePage::Invoices).unwrap() else {
            panic!("expected invoices");
        };
        assert!(!invoices2.iter().any(|inv| inv.r#ref == "RE-2026-099"));

        mt.edit(
            &mut snap,
            TimeEdit::CreateClient {
                name: "Atelier Nordstern".into(),
                address: Some("Hamburg".into()),
                rounding_minutes: Some(15),
            },
        )
        .unwrap();
        let TimeLoaded::Clients(clients) = mt.load(&snap, &TimePage::Clients).unwrap() else {
            panic!("expected clients");
        };
        assert!(clients.iter().any(|c| c.name == "Atelier Nordstern"));
    }

    /// A State on the Zeit screen over the mock, with my entries for `days` removed.
    fn zeit_state(clear: &[&str]) -> (State, Tx) {
        let mut state = State::new();
        let mut mock = Mock::new();
        let zone = mock.time.settings.timezone.clone();
        mock.time
            .entries
            .retain(|e| !clear.contains(&local_date(&e.started_at, &zone).as_str()));
        state.model.replace(mock.snapshot().unwrap());
        state.mock = Some(mock);
        state.model.show(Screen::Zeit);
        (state, Tx::default())
    }

    fn add(state: &mut State, day: &str, from: &str, to: &str, what: &str) {
        let zone = state.time_zone().to_string();
        let body = json!({
            "project": "farnquadrat",
            "description": what,
            "billable": true,
            "start": iso_time_with_clock(day, from, &zone).unwrap(),
            "end": iso_time_with_clock(day, to, &zone).unwrap(),
        });
        state
            .mock
            .as_mut()
            .unwrap()
            .edit(Edit::Time(TimeEdit::AddRaw(body)))
            .unwrap();
    }

    fn my_days(state: &State) -> std::collections::BTreeMap<String, Vec<(String, String)>> {
        let mock = state.mock.as_ref().unwrap();
        let me = state.model.data.as_ref().unwrap().me.handle.clone();
        let zone = mock.time.settings.timezone.clone();
        let mut days = std::collections::BTreeMap::<String, Vec<(String, String)>>::new();
        for e in mock.time.entries.iter().filter(|e| e.person.handle == me) {
            days.entry(local_date(&e.started_at, &zone)).or_default().push((
                local_clock(&e.started_at, &zone),
                e.description.clone(),
            ));
        }
        for list in days.values_mut() {
            list.sort();
        }
        days
    }

    #[test]
    fn wie_letzten_dienstag_copies_that_one_day_only() {
        let today = local_date_utc(Utc::now(), DEFAULT_ZONE);
        // A Tuesday two weeks back, and the Tuesday before it as the source.
        let target = plus_days(&monday(&today), -13);
        let source = plus_days(&target, -7);
        let (mut state, mut tx) = zeit_state(&[&target, &source]);
        add(&mut state, &source, "09:00", "11:30", "Angebot");
        add(&mut state, &source, "13:00", "14:00", "Abstimmung");
        let before = my_days(&state);

        state.time_select_day(target.clone());
        assert!(state.time_last_week_entries().is_some_and(|e| e.len() == 2));
        state.time_copy_day_from_last_week(&mut tx);

        let after = my_days(&state);
        assert_eq!(
            after.get(&target),
            Some(&vec![
                ("09:00".to_string(), "Angebot".to_string()),
                ("13:00".to_string(), "Abstimmung".to_string()),
            ]),
            "the empty Tuesday gets last Tuesday's entries at the same times"
        );
        for (day, entries) in &before {
            assert_eq!(after.get(day), Some(entries), "{day} is untouched");
        }
        assert_eq!(after.len(), before.len() + 1, "no other day gets entries");
    }

    fn suggestion(day: &str, zone: &str, from: &str, to: &str, what: &str) -> DaySuggestion {
        DaySuggestion {
            fingerprint: format!("fp-{from}"),
            title: what.into(),
            description: what.into(),
            started_at: iso_time_with_clock(day, from, zone).unwrap(),
            ended_at: iso_time_with_clock(day, to, zone).unwrap(),
            project: Some(FavProject {
                slug: "farnquadrat".into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn offer(state: &mut State, day: &str, items: Vec<DaySuggestion>) {
        state.time.suggestions = Some(DaySuggestionsResult {
            date: day.into(),
            suggestions: items,
            ..Default::default()
        });
    }

    #[test]
    fn accept_all_reports_each_item_and_never_books_twice_after_a_lost_reply() {
        let today = local_date_utc(Utc::now(), DEFAULT_ZONE);
        let day = plus_days(&monday(&today), -12);
        let (mut state, mut tx) = zeit_state(&[&day]);
        let zone = state.time_zone().to_string();
        state.time_select_day(day.clone());
        let items = vec![
            suggestion(&day, &zone, "09:00", "10:00", "Mails"),
            suggestion(&day, &zone, "10:00", "11:00", "Review"),
        ];
        offer(&mut state, &day, items.clone());
        // The first add commits, but its reply never arrives.
        state.mock.as_mut().unwrap().time.lose_add_reply = Some(1);
        state.time_accept_all_suggestions(&mut tx);

        let report = state.time.last_batch.clone().expect("a per-item report");
        assert_eq!(report.saved, Vec::<String>::new());
        assert_eq!(report.unknown, vec!["09:00–10:00 Mails".to_string()]);
        assert_eq!(report.not_sent, vec!["10:00–11:00 Review".to_string()]);
        let notice = state.activity.notice.clone().unwrap().0;
        assert!(notice.contains("Unklar, ob übernommen: 09:00–10:00 Mails"), "{notice}");
        assert!(notice.contains("Nicht gesendet: 10:00–11:00 Review"), "{notice}");
        assert!(!notice.contains("geändert"), "a lost reply is not a changed week: {notice}");

        // Blocked while the day reloads.
        state.time.day_batch = DayBatch::Reloading;
        offer(&mut state, &day, items.clone());
        state.time_accept_all_suggestions(&mut tx);
        assert_eq!(my_days(&state).get(&day).map(Vec::len), Some(1), "nothing sent while reloading");

        // After the reload the booked one no longer fits; a retry adds only the other.
        state.time.day_batch = DayBatch::Idle;
        state.time_load_current_tab();
        offer(&mut state, &day, items);
        state.mock.as_mut().unwrap().time.lose_add_reply = None;
        let fitting: Vec<String> = state.time_fitting_suggestions().into_iter().map(|s| s.title).collect();
        assert_eq!(fitting, vec!["Review".to_string()]);
        state.time_accept_all_suggestions(&mut tx);
        assert_eq!(
            my_days(&state).get(&day),
            Some(&vec![
                ("09:00".to_string(), "Mails".to_string()),
                ("10:00".to_string(), "Review".to_string()),
            ]),
            "each suggestion booked once"
        );
    }

    #[test]
    fn approve_many_names_each_refused_week_with_its_reason() {
        let ok = BatchWeek { label: "KW 48 von Jo".into(), actor: "jo".into(), week: "2026-11-23".into(), revision: None };
        let bad = BatchWeek { label: "KW 49 von Jo".into(), ..ok.clone() };
        let (report, _) = run_batch(vec![(ok.label.clone(), 1), (bad.label.clone(), 2)], |n| {
            if n == 2 {
                Err(ApiError { code: "conflict".into(), message: "Die Woche hat sich seitdem geändert.".into(), hint: None })
            } else {
                Ok(Vec::new())
            }
        });
        assert_eq!(report.saved, vec!["KW 48 von Jo".to_string()]);
        assert_eq!(
            report.refused,
            vec![("KW 49 von Jo".to_string(), "Die Woche hat sich seitdem geändert.".to_string())]
        );
        // A network failure is reported as unknown, not as a changed week.
        let (report, _) = run_batch(vec![("a".to_string(), ()), ("b".to_string(), ())], |_| {
            Err(ApiError::offline())
        });
        assert_eq!(report.unknown, vec!["a".to_string()]);
        assert_eq!(report.not_sent, vec!["b".to_string()]);
        assert!(batch_notice(&report, "freigegeben", "Freigegeben").contains("keine Antwort"));
    }

    fn project_word(state: &State) -> String {
        let data = state.model.data.as_ref().unwrap();
        let project = data.projects.iter().find(|p| p.client.is_some()).expect("client project");
        project.name.split_whitespace().next().unwrap().to_string()
    }

    #[test]
    fn enter_books_on_the_selected_day_from_the_servers_reading() {
        let today = local_date_utc(Utc::now(), DEFAULT_ZONE);
        let past = plus_days(&monday(&today), -11);
        let other = plus_days(&past, 1);
        let (mut state, mut tx) = zeit_state(&[&past, &other, &today]);
        let word = project_word(&state);
        let before_today = my_days(&state).get(&today).cloned();
        state.time_select_day(past.clone());

        // Type and press Enter at once, before `time.phrase` has answered.
        state.time.line.text = format!("2h {word}");
        state.time_submit_line(false, &mut tx);
        assert_eq!(my_days(&state).get(&today).cloned(), before_today, "nothing booked on today");
        assert!(!my_days(&state).contains_key(&past), "nothing booked before the reading");
        assert_eq!(state.time.line.text, format!("2h {word}"), "the line keeps its text");

        // The reading for this text and this day arrives; the Enter is carried out.
        state.time_poll(state.shell.clock, &mut tx);
        assert_eq!(my_days(&state).get(&past).map(Vec::len), Some(1), "booked on the selected day");
        assert_eq!(my_days(&state).get(&today).cloned(), before_today);
        assert!(state.time.line.text.is_empty(), "cleared once saved");

        // Same text, another day: the earlier reading is not reused.
        state.time.line.text = format!("2h {word}");
        state.time_poll(state.shell.clock, &mut tx);
        state.time_select_day(other.clone());
        state.time_submit_line(false, &mut tx);
        state.time_poll(state.shell.clock, &mut tx);
        assert_eq!(my_days(&state).get(&other).map(Vec::len), Some(1), "booked on the newly selected day");
        assert_eq!(my_days(&state).get(&past).map(Vec::len), Some(1));
    }

    #[test]
    fn a_write_without_reply_keeps_the_line_and_waits_for_the_reload() {
        let mut state = State::new();
        state.time.line.text = "2h Review".into();
        state.time.line_sent = Some("2h Review".into());
        let lost = ApiError::offline();
        assert!(state.time_finish_err(&TimeSubmitted::AddEntry { inline: true }, &lost));
        assert_eq!(state.time.line.text, "2h Review", "the input stays");
        assert_eq!(state.time.write_unknown, Some(WriteCheck::Day));
        // No retry before the day is reloaded.
        let mut tx = Tx::default();
        state.time_submit_line(false, &mut tx);
        assert!(state.time.line_waiting.is_none() && state.time.line_sent.is_none());
        assert!(state.error.as_deref().is_some_and(|e| e.contains("Keine Antwort")));
        // A refused write keeps the line too, without the unknown state.
        let mut state = State::new();
        state.time.line.text = "Review".into();
        state.time.line_sent = Some("Review".into());
        let refused = ApiError { code: "validation".into(), message: "Projekt fehlt.".into(), hint: None };
        state.time_finish_err(&TimeSubmitted::Start, &refused);
        assert_eq!(state.time.line.text, "Review");
        assert_eq!(state.time.write_unknown, None);
    }

    #[test]
    fn billing_drops_a_late_page_for_the_previous_client() {
        let (mut state, mut tx) = zeit_state(&[]);
        state.time.tab = Tab::Abrechnung;
        state.time_load_billing();
        let clients: Vec<String> = state
            .time_open_clients()
            .into_iter()
            .filter_map(|row| row.key)
            .collect();
        assert!(clients.len() >= 2, "the mock has two clients with open time");
        let (a, b) = (clients[0].clone(), clients[1].clone());

        // Pick A, keep its query, then pick B before A's page is "back".
        state.time_pick_client(a.clone());
        let query_a = state.time_billing_query().unwrap();
        let page_a = state.time.billing.open_page.as_ref().unwrap().as_ref().unwrap().clone();
        assert!(!page_a.entries.is_empty());
        state.mock = None; // From here on, replies come only when the test delivers them.
        state.time_pick_client(b.clone());
        assert!(state.time.billing.open_page.is_none(), "A's rows are gone under B");
        assert!(state.time.billing.selection.is_empty());

        // A's late reply arrives: it must neither show nor take B's auto-select.
        state.time_loaded(
            TimePage::BillingOpen(query_a),
            Ok(Loaded::Time(TimeLoaded::Entries(page_a.clone()))),
        );
        assert!(state.time.billing.open_page.is_none(), "a page for A is not shown under B");
        assert!(
            page_a.entries.iter().all(|e| !state.time.billing.selection.contains(&e.id)),
            "none of A's rows get selected"
        );
        assert!(state.time.billing.auto_select, "B still selects its own rows when they come");

        // B's own page arrives and is selected; the confirmation names B and carries
        // no money figure added up on the desktop.
        let query_b = state.time_billing_query().unwrap();
        let page_b = TimeListPage {
            entries: page_a
                .entries
                .iter()
                .map(|e| TimeEntry { id: format!("b-{}", e.id), ..e.clone() })
                .collect(),
            before: None,
        };
        state.time_loaded(TimePage::BillingOpen(query_b), Ok(Loaded::Time(TimeLoaded::Entries(page_b))));
        assert!(state.time.billing.selection.iter().all(|id| id.starts_with("b-")));
        state.time.billing.invoice_ref.text = "RE-1".into();
        state.time_billing_request_mark();
        let conf = state.time.billing.confirmation.as_ref().expect("confirmation");
        assert_eq!(conf.client, state.time_billing_client_name());
        assert!(conf.ids.iter().all(|id| id.starts_with("b-")));
        let _ = &mut tx;
    }

    #[test]
    fn marking_a_selection_shows_zacks_amount_and_refuses_changed_figures() {
        let (mut state, mut tx) = zeit_state(&[]);
        state.time.tab = Tab::Abrechnung;
        state.time_load_billing();
        let client = state.time_open_clients().into_iter().find_map(|row| row.key).expect("a client");
        state.time_pick_client(client);
        assert!(!state.time.billing.selection.is_empty());
        state.time.billing.invoice_ref.text = "RE-7".into();
        state.time_billing_request_mark();

        // The confirmation shows what Zack figures for exactly these ids.
        let conf = state.time.billing.confirmation.as_ref().expect("confirmation");
        let ids = conf.ids.clone();
        let Some(Ok(shown)) = conf.draft.as_ref() else { panic!("the selection's draft is read") };
        let (shown_revision, shown_cents) = (shown.revision.clone(), shown.totals.amount_cents);
        let entries = |state: &State| state.mock.as_ref().unwrap().time.entries.clone();
        let server_cents: i64 = entries(&state)
            .iter()
            .filter(|e| ids.contains(&e.id))
            .map(|e| e.amount_cents.unwrap_or(0))
            .sum();
        assert_eq!(shown_cents, server_cents);

        // A rate changes after the confirmation showed its figures: marking is refused,
        // nothing is marked, and the new figures are read for another look.
        let first = ids[0].clone();
        for e in state.mock.as_mut().unwrap().time.entries.iter_mut().filter(|e| e.id == first) {
            e.rate_cents = Some(e.rate_cents.unwrap_or(0) + 1_000);
            e.amount_cents = Some(e.amount_cents.unwrap_or(0) + 500);
        }
        state.time_billing_confirm_mark(&mut tx);
        assert!(entries(&state).iter().filter(|e| ids.contains(&e.id)).all(|e| e.invoice_ref.is_none()));
        let error = state.time.billing.error.clone().unwrap_or_default();
        assert!(error.contains("geändert"), "{error}");
        let conf = state.time.billing.confirmation.as_ref().expect("still confirming");
        let Some(Ok(fresh)) = conf.draft.as_ref() else { panic!("the draft is read again") };
        assert_ne!(fresh.revision, shown_revision);
        assert_eq!(fresh.totals.amount_cents, shown_cents + 500);

        // Confirmed on the new figures, the entries are marked.
        state.time_billing_confirm_mark(&mut tx);
        assert!(entries(&state)
            .iter()
            .filter(|e| ids.contains(&e.id))
            .all(|e| e.invoice_ref.as_deref() == Some("RE-7")));
    }

    #[test]
    fn a_repeated_accept_books_a_suggestion_once() {
        let today = local_date_utc(Utc::now(), DEFAULT_ZONE);
        let day = plus_days(&monday(&today), -12);
        let (mut state, mut tx) = zeit_state(&[&day]);
        let zone = state.time_zone().to_string();
        state.time_select_day(day.clone());
        let sug = suggestion(&day, &zone, "09:00", "10:00", "Mails");
        state.time_accept_suggestion(sug.clone(), &mut tx);
        // The same accept again, as after a lost reply: the fingerprint books it once.
        state.time.day_batch = DayBatch::Idle;
        state.time_accept_suggestion(sug, &mut tx);
        assert_eq!(my_days(&state).get(&day).map(Vec::len), Some(1));
    }

    #[test]
    fn zeit_off_makes_no_time_call_and_drops_late_replies() {
        // Before the first snapshot nothing about time is known: no call.
        let state = State::new();
        assert!(!state.time_on());

        let (mut state, mut tx) = zeit_state(&[]);
        let data = state.model.data.as_mut().unwrap();
        data.areas = vec![crate::api::AreaSetting {
            id: "time".into(),
            name: "Zeit".into(),
            description: String::new(),
            hides: String::new(),
            enabled: false,
        }];
        assert!(!state.time_on());
        let num = state.model.data.as_ref().unwrap().tasks[0].num;
        state.open_task(num, &mut tx);
        assert!(state.time.task_entries.is_empty(), "opening a task reads no time");
        state.time_load_current_tab();
        assert!(state.time.day_entries.is_none());

        // A reply that was on its way when Zeit went off is dropped.
        let running = TimeEntry { id: "te-late".into(), started_at: Utc::now().to_rfc3339(), ..Default::default() };
        state.loaded(
            Page::Time(TimePage::Status),
            Ok(Loaded::Time(TimeLoaded::Status(TimerStatus { entry: Some(running), ..Default::default() }))),
        );
        assert!(state.time.timer.is_none(), "a late timer reply does not show");
        // The title loses a timer it showed.
        state.time.window_title = "0:10:00 · Review · Zack".into();
        state.time_poll(state.shell.clock, &mut tx);
        assert_eq!(state.time.window_title, "Zack");
    }

    #[test]
    fn inbox_week_reloads_after_an_error_and_a_stale_revision() {
        let (mut state, mut tx) = zeit_state(&[]);
        crate::views::time::scene_inbox(&mut state);
        // The mock keeps the card too, so the snapshot after a refused write still has it.
        let card_item = state.model.data.as_ref().unwrap().inbox[0].clone();
        state.mock.as_mut().unwrap().data_mut().inbox.insert(0, card_item);
        let (actor, week) = state.time_inbox_week_key().expect("a submitted week card");
        let card = state.time_inbox_week_card().unwrap();

        // A failed load is not kept: the next snapshot asks again.
        state.time.inbox_week.sheet = Some((card.clone(), Some(Err(ApiError::offline()))));
        state.time_load_inbox_week();
        assert!(state.time_inbox_sheet().is_some(), "loaded again after the error");

        // Approving on an old revision fails; the week loads again and nothing is decided.
        if let Some((_, Some(Ok(sheet)))) = state.time.inbox_week.sheet.as_mut() {
            sheet.revision = Some("stale".into());
        }
        state.time_inbox_week_approve(&mut tx);
        assert!(state.error.is_some(), "the person is told");
        let fresh = state.time_inbox_sheet().expect("reloaded").revision.clone();
        assert_ne!(fresh.as_deref(), Some("stale"), "the card shows the current revision");
        assert_eq!(state.time_inbox_week_key(), Some((actor, week)), "the week is still to decide");

        // A new submission of the same week is a new card and loads again.
        let data = state.model.data.as_mut().unwrap();
        let top = data.inbox.iter_mut().find(|i| i.week_actor.is_some()).unwrap();
        top.id = "inbox-tw-jonas-2".into();
        assert!(state.time_inbox_sheet().is_none(), "the old sheet does not answer the new submission");
        state.time_load_inbox_week();
        assert!(state.time_inbox_sheet().is_some());
    }

    #[test]
    fn entry_across_midnight_counts_on_both_days() {
        // Sunday 23:30 to Monday 00:30 in Berlin (UTC+1 in December).
        let entry = TimeEntry {
            id: "te-night".into(),
            started_at: "2026-12-06T22:30:00.000Z".into(),
            ended_at: Some("2026-12-06T23:30:00.000Z".into()),
            seconds: 3600,
            ..Default::default()
        };
        let mut state = State::new();
        state.time.day_entries = Some(Ok(TimeListPage {
            entries: vec![entry.clone()],
            before: None,
        }));
        state.time.selected_day = "2026-12-06".into();
        let sunday = state.time_day_rows();
        assert_eq!(sunday.len(), 1);
        assert_eq!(sunday[0].1.seconds, 1800, "Sunday gets 23:30–24:00");
        assert_eq!(clock_time(sunday[0].1.end.as_deref().unwrap(), "Europe/Berlin"), "00:00");
        state.time.selected_day = "2026-12-07".into();
        let monday = state.time_day_rows();
        assert_eq!(monday.len(), 1, "Monday shows the entry that started Sunday night");
        assert_eq!(monday[0].1.seconds, 1800, "Monday gets 00:00–00:30");
        assert!(monday[0].1.started_before);
        assert_eq!(
            (monday[0].0.started_at.as_str(), monday[0].0.seconds),
            (entry.started_at.as_str(), 3600),
            "edits get the whole entry"
        );

        // The mock lists by overlap like the server, so Monday's week includes it.
        let (snap, mut mt) = owner_mock();
        mt.entries.push(TimeEntry {
            person: mt.entries[0].person.clone(),
            ..entry.clone()
        });
        let TimeLoaded::Entries(page) = mt
            .load(
                &snap,
                &TimePage::DayEntries {
                    actor: mt.entries[0].person.handle.clone(),
                    week: "2026-12-07".into(),
                },
            )
            .unwrap()
        else {
            panic!("expected entries");
        };
        assert!(page.entries.iter().any(|e| e.id == "te-night"));
    }

    #[test]
    fn timer_clock_elapsed_and_tray_label() {
        let mut state = State::new();
        assert!(tray_entry(&state).is_none());

        let start = Utc::now() - chrono::TimeDelta::seconds(4980);
        state.time.timer = Some(TimeEntry {
            id: "te-live".into(),
            started_at: start.to_rfc3339(),
            ended_at: None,
            task: Some(EntryTask {
                id: "t1".into(),
                num: 55,
                title: "Angebot senden".into(),
                ..Default::default()
            }),
            ..Default::default()
        });
        state.time.clock = Some(TimerClock {
            server_ms: Utc::now().timestamp_millis(),
            received_clock: state.shell.clock,
        });

        let secs = state.time_elapsed_seconds();
        assert!((4978..=4982).contains(&secs));
        let (label, _) = tray_entry(&state).expect("tray entry when running");
        assert_eq!(label, "läuft: Angebot senden 1:23 · Stoppen");
    }

    #[test]
    fn mock_zeit_plus_all_seven_features() {
        let (mut snap, mut mt) = owner_mock();
        let today = local_date_utc(Utc::now(), DEFAULT_ZONE);

        // 1. Preferences / reminders
        mt.edit(
            &mut snap,
            TimeEdit::UpdatePreferences(json!({
                "reminderEnabled": true,
                "workStart": "08:30",
                "workEnd": "17:30",
                "reminderAfterMinutes": 30,
                "holidayState": "BY",
            })),
        )
        .unwrap();
        let TimeLoaded::Preferences(pref) = mt.load(&snap, &TimePage::Preferences).unwrap() else {
            panic!("expected preferences");
        };
        assert_eq!(pref.work_start, "08:30");
        assert_eq!(pref.effective_holiday_state, "BY");

        // 2. Favourites + start({ favourite })
        mt.edit(
            &mut snap,
            TimeEdit::SaveFavourite {
                from: None,
                task: Some(48),
                project: None,
                description: Some("Pilot".into()),
                label: Some("Pilot-Fav".into()),
            },
        )
        .unwrap();
        let TimeLoaded::Favourites(favs) = mt.load(&snap, &TimePage::Favourites).unwrap() else {
            panic!("expected favourites");
        };
        let fav_id = favs
            .favourites
            .iter()
            .find(|f| f.label.as_deref() == Some("Pilot-Fav"))
            .expect("saved favourite")
            .id
            .clone();
        mt.edit(
            &mut snap,
            TimeEdit::Start {
                task: None,
                project: None,
                description: None,
                billable: None,
                at: None,
                from: None,
                favourite: Some(fav_id.clone()),
                previous_id: None,
                stop_description: None,
            },
        )
        .unwrap();
        let TimeLoaded::Status(st) = mt.load(&snap, &TimePage::Status).unwrap() else {
            panic!("expected status");
        };
        assert_eq!(st.entry.as_ref().and_then(|e| e.task.as_ref().map(|t| t.num)), Some(48));

        // 3. Runaway resolve (discard)
        mt.edit(
            &mut snap,
            TimeEdit::ResolveRunaway {
                id: st.entry.map(|e| e.id),
                decision: "discard".into(),
                end: None,
                description: None,
            },
        )
        .unwrap();
        let TimeLoaded::Status(st2) = mt.load(&snap, &TimePage::Status).unwrap() else {
            panic!("expected status");
        };
        assert!(st2.entry.is_none());

        mt.edit(&mut snap, TimeEdit::DeleteFavourite(fav_id)).unwrap();

        // 4. Bulk update + bulk delete with single undo
        mt.edit(
            &mut snap,
            TimeEdit::BulkUpdate {
                ids: vec!["te-3".into(), "te-4".into()],
                project: None,
                task: None,
                billable: Some(true),
                description: Some("Sammeltext".into()),
            },
        )
        .unwrap();
        assert!(mt.entries.iter().find(|e| e.id == "te-3").unwrap().description == "Sammeltext");
        mt.undo(&mut snap).unwrap();
        assert!(mt.entries.iter().find(|e| e.id == "te-3").unwrap().description != "Sammeltext");

        // 5. Holidays, absences & balance
        let TimeLoaded::Holidays(hol) = mt.load(&snap, &TimePage::Holidays(2026)).unwrap() else {
            panic!("expected holidays");
        };
        assert!(!hol.holidays.is_empty());
        mt.edit(
            &mut snap,
            TimeEdit::AddAbsence {
                kind: "vacation".into(),
                from: today.clone(),
                to: today.clone(),
                half_day: false,
                note: Some("Erholung".into()),
            },
        )
        .unwrap();
        let TimeLoaded::Absences(abs) = mt
            .load(
                &snap,
                &TimePage::Absences {
                    from: today.clone(),
                    to: today.clone(),
                    actor: None,
                },
            )
            .unwrap()
        else {
            panic!("expected absences");
        };
        assert_eq!(abs.len(), 1);
        mt.edit(&mut snap, TimeEdit::DeleteAbsence(abs[0].id.clone())).unwrap();
        let TimeLoaded::Balance(bal) = mt
            .load(
                &snap,
                &TimePage::Balance {
                    from: monday(&today),
                    to: plus_days(&monday(&today), 6),
                    actor: None,
                },
            )
            .unwrap()
        else {
            panic!("expected balance");
        };
        assert_eq!(bal.people.len(), 1);

        // 6. Budgets (hours & money, monthly)
        let TimeLoaded::Budgets(budgets) = mt.load(&snap, &TimePage::Budgets).unwrap() else {
            panic!("expected budgets");
        };
        assert!(budgets.projects.iter().any(|p| p.slug == "farnquadrat" && p.budget_cents == Some(400_000) && p.monthly));

        // 7. Day suggestions + dismiss
        let TimeLoaded::Suggestions(sugs) = mt.load(&snap, &TimePage::SuggestDay(today.clone())).unwrap() else {
            panic!("expected suggestions");
        };
        assert!(!sugs.suggestions.is_empty());
        let fp = sugs.suggestions[0].fingerprint.clone();
        mt.edit(
            &mut snap,
            TimeEdit::DismissSuggestion {
                date: today.clone(),
                fingerprint: fp,
            },
        )
        .unwrap();
        let TimeLoaded::Suggestions(sugs2) = mt.load(&snap, &TimePage::SuggestDay(today)).unwrap() else {
            panic!("expected suggestions");
        };
        assert!(sugs2.suggestions.is_empty());
    }

    #[test]
    fn mock_line_parse_reads_start_add_and_offers_choices() {
        let (snap, mt) = owner_mock();
        let today = local_date_utc(Utc::now(), DEFAULT_ZONE);
        let project = snap.projects.iter().find(|p| p.client.is_some()).expect("client project");
        let first_word = project.name.split_whitespace().next().unwrap().to_string();

        let TimeLoaded::Parse(start) = mt
            .load(&snap, &TimePage::Parse { text: first_word.clone(), day: today.clone(), language: crate::i18n::Lang::De })
            .unwrap()
        else {
            panic!("expected parse");
        };
        assert_eq!(start.action.as_deref(), Some("start"));
        assert!(start.timer.is_some() && start.entry.is_none());

        let TimeLoaded::Parse(add) = mt
            .load(&snap, &TimePage::Parse { text: format!("2h gestern {first_word}"), day: today.clone(), language: crate::i18n::Lang::De })
            .unwrap()
        else {
            panic!("expected parse");
        };
        assert_eq!(add.action.as_deref(), Some("add"));
        let entry = add.entry.expect("add input");
        assert!(entry.get("duration").is_some() || entry.get("start").is_some());
        assert!(add.choices.len() <= 5);
    }

    #[test]
    fn mock_invoice_draft_asks_for_missing_data_then_hands_to_agent() {
        let (mut snap, mut mt) = owner_mock();
        let client = mt
            .entries
            .iter()
            .filter(|e| e.ended_at.is_some() && e.billable && e.invoiced_at.is_none())
            .find_map(|e| e.client.clone())
            .expect("a client with open billable time");
        let agent = snap.actors.iter().find(|a| a.kind == "agent").expect("an agent").handle.clone();

        // Missing address blocks the handoff with a plain German reason.
        for c in mt.clients.iter_mut().filter(|c| c.id == client.id) {
            c.address = None;
        }
        let TimeLoaded::InvoiceDraft(draft) = mt.load(&snap, &TimePage::InvoiceDraft(client.id.clone())).unwrap() else {
            panic!("expected draft");
        };
        assert!(draft.missing.iter().any(|m| m == "address"));
        assert!(!draft.entry_ids.is_empty());
        assert_eq!(
            draft.totals.amount_cents,
            draft.positions.iter().map(|p| p.amount_cents).sum::<i64>()
        );
        let Err(err) = mt.edit(
            &mut snap,
            TimeEdit::InvoiceToAgent {
                client_id: client.id.clone(),
                agent_handle: agent.clone(),
                revision: draft.revision.clone(),
            },
        ) else {
            panic!("handoff must wait for the address");
        };
        assert!(err.one_line().contains("Rechnungsadresse"));

        // With address and rates, the agent gets a task with the invoice data.
        for c in mt.clients.iter_mut().filter(|c| c.id == client.id) {
            c.address = Some("Faltbogenplatz A, DEMO-03 Kulissendorf".into());
        }
        for e in mt.entries.iter_mut().filter(|e| e.client.as_ref().is_some_and(|c| c.id == client.id)) {
            e.rate_cents.get_or_insert(12_000);
        }
        // A figure changes after that draft was read.
        if let Some(e) = mt.entries.iter_mut().find(|e| draft.entry_ids.contains(&e.id)) {
            e.amount_cents = Some(e.amount_cents.unwrap_or(0) + 100);
        }
        let before = snap.tasks.len();
        // The figures changed since that draft: its revision no longer holds anything.
        let Err(stale) = mt.edit(
            &mut snap,
            TimeEdit::InvoiceToAgent {
                client_id: client.id.clone(),
                agent_handle: agent.clone(),
                revision: draft.revision.clone(),
            },
        ) else {
            panic!("a hand-off of figures nobody saw must be refused");
        };
        assert_eq!(stale.code, "conflict");
        assert_eq!(snap.tasks.len(), before);
        let TimeLoaded::InvoiceDraft(seen) = mt.load(&snap, &TimePage::InvoiceDraft(client.id.clone())).unwrap() else {
            panic!("expected draft");
        };
        let out = mt
            .edit(
                &mut snap,
                TimeEdit::InvoiceToAgent {
                    client_id: client.id.clone(),
                    agent_handle: agent.clone(),
                    revision: seen.revision,
                },
            )
            .unwrap();
        assert_eq!(snap.tasks.len(), before + 1);
        let task = snap.tasks.last().unwrap();
        assert_eq!(task.assignee.as_deref(), Some(agent.as_str()));
        assert!(task.title.starts_with(&format!("Rechnung für {}", client.name)));
        assert_eq!(out.created, Some(task.num));
        // The entries are held for the agent: the draft shows its task, and releasing frees them.
        let TimeLoaded::InvoiceDraft(held) = mt.load(&snap, &TimePage::InvoiceDraft(client.id.clone())).unwrap() else {
            panic!("expected draft");
        };
        let claim = held.claim.expect("held for the agent");
        assert_eq!(claim.task.as_ref().map(|t| t.num), Some(task.num));
        mt.edit(&mut snap, TimeEdit::Release(claim.id)).unwrap();
        let TimeLoaded::InvoiceDraft(free) = mt.load(&snap, &TimePage::InvoiceDraft(client.id.clone())).unwrap() else {
            panic!("expected draft");
        };
        assert!(free.claim.is_none());

        // Members cannot draft invoices.
        let (msnap, mmt) = member_mock();
        assert!(mmt.load(&msnap, &TimePage::InvoiceDraft(client.id)).is_err());
    }

    #[test]
    fn mock_targets_only_when_set() {
        let (snap, mut mt) = owner_mock();
        let week = monday(&local_date_utc(Utc::now(), DEFAULT_ZONE));
        let me = snap.me.handle.clone();
        let TimeLoaded::Week(sheet) = mt.load(&snap, &TimePage::Week { actor: Some(me.clone()), week: week.clone() }).unwrap() else {
            panic!("expected week");
        };
        assert!(sheet.target.is_none(), "no target by default");
        let TimeLoaded::Balance(bal) = mt
            .load(&snap, &TimePage::Balance { from: week.clone(), to: plus_days(&week, 6), actor: Some("*".into()) })
            .unwrap()
        else {
            panic!("expected balance");
        };
        assert!(bal.people.iter().all(|p| p.target == Some(false)));

        mt.preferences.target_minutes = Some(480);
        let TimeLoaded::Week(sheet) = mt.load(&snap, &TimePage::Week { actor: Some(me), week }).unwrap() else {
            panic!("expected week");
        };
        assert!(sheet.target.is_some_and(|t| t.iter().any(|s| *s > 0)));
    }
}
