#![allow(dead_code)]

use crate::i18n::{Lang, full_weekday, messages, short_month};
use super::*;
use chrono::{Datelike, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, TimeZone, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

// ---------------------------------------------------------------------------
// Data shapes returned by the Zack REST API (`time.*`, `client.*`)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskTimeSummary {
    #[serde(default)]
    pub seconds: i64,
    #[serde(default)]
    pub by_actor: HashMap<String, i64>,
    #[serde(default)]
    pub running: Vec<TaskRunningTimer>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRunningTimer {
    #[serde(default)]
    pub actor: String,
    #[serde(default)]
    pub started_at: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectClient {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryPerson {
    pub id: String,
    pub handle: String,
    pub name: String,
    #[serde(default)]
    pub removed_at: Option<String>,
    #[serde(default)]
    pub daily_capacity_minutes: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryProject {
    pub id: String,
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub archived_at: Option<String>,
    #[serde(default)]
    pub budget_minutes: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryClient {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub address: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryTask {
    pub id: String,
    pub num: u32,
    pub title: String,
    #[serde(default)]
    pub weight: Option<String>,
    #[serde(default)]
    pub done_at: Option<String>,
    #[serde(default)]
    pub trashed_at: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryWeek {
    pub id: String,
    pub week: String,
    pub state: String,
    #[serde(default)]
    pub decided_at: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeEntry {
    pub id: String,
    pub started_at: String,
    #[serde(default)]
    pub ended_at: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub billable: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub invoice_ref: Option<String>,
    #[serde(default)]
    pub invoiced_at: Option<String>,
    #[serde(default)]
    pub person: EntryPerson,
    #[serde(default)]
    pub project: Option<EntryProject>,
    #[serde(default)]
    pub client: Option<EntryClient>,
    #[serde(default)]
    pub task: Option<EntryTask>,
    #[serde(default)]
    pub week: Option<EntryWeek>,
    #[serde(default)]
    pub seconds: i64,
    #[serde(default)]
    pub rounded_seconds: i64,
    #[serde(default)]
    pub rate_cents: Option<i64>,
    #[serde(default)]
    pub cost_rate_cents: Option<i64>,
    #[serde(default)]
    pub amount_cents: Option<i64>,
    #[serde(default)]
    pub cost_cents: Option<i64>,
    #[serde(default)]
    pub currency: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunawayState {
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub cutoff_at: Option<String>,
    #[serde(default)]
    pub suggested_end_at: String,
    #[serde(default)]
    pub elapsed_minutes: i64,
    #[serde(default)]
    pub long_run_minutes: i64,
    #[serde(default)]
    pub cutoff_time: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimerStatus {
    #[serde(default)]
    pub entry: Option<TimeEntry>,
    pub server_now: String,
    #[serde(default)]
    pub runaway: Option<RunawayState>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimePreferences {
    #[serde(default)]
    pub actor: String,
    #[serde(default)]
    pub workspace_holiday_state: Option<String>,
    #[serde(default)]
    pub reminder_enabled: bool,
    #[serde(default = "default_work_start")]
    pub work_start: String,
    #[serde(default = "default_work_end")]
    pub work_end: String,
    #[serde(default = "default_reminder_after")]
    pub reminder_after_minutes: i64,
    #[serde(default = "default_reminder_max")]
    pub reminder_max_per_day: i64,
    #[serde(default)]
    pub cutoff_time: Option<String>,
    #[serde(default = "default_long_run")]
    pub long_run_minutes: i64,
    #[serde(default)]
    pub holiday_state: Option<String>,
    #[serde(default)]
    pub effective_holiday_state: String,
    #[serde(default)]
    pub target_minutes: Option<i64>,
}

fn default_work_start() -> String { "09:00".into() }
fn default_work_end() -> String { "18:00".into() }
fn default_reminder_after() -> i64 { 45 }
fn default_reminder_max() -> i64 { 3 }
fn default_long_run() -> i64 { 600 }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavProject {
    pub id: String,
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub billable: bool,
    #[serde(default)]
    pub tier: Option<String>,
    #[serde(default)]
    pub client: Option<EntryClient>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavTask {
    pub id: String,
    pub num: u32,
    pub title: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavouriteRecord {
    pub id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub billable: Option<bool>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub sort: i64,
    #[serde(default)]
    pub project: Option<FavProject>,
    #[serde(default)]
    pub task: Option<FavTask>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentRecord {
    pub entry_id: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub billable: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub last_used_at: String,
    #[serde(default)]
    pub project: Option<FavProject>,
    #[serde(default)]
    pub task: Option<FavTask>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavouritesResult {
    #[serde(default)]
    pub actor: String,
    #[serde(default)]
    pub favourites: Vec<FavouriteRecord>,
    #[serde(default)]
    pub recents: Vec<RecentRecord>,
    #[serde(default)]
    pub projects: Vec<FavProject>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicHoliday {
    pub date: String,
    pub name: String,
}

impl PublicHoliday {
    pub fn display_name(&self, language: Lang) -> &str {
        // The API currently sends the canonical German name without an ID.
        const NAMES: &[fn(Lang) -> &'static str] = &[
            messages::desktop_time_holidays_all_saints_in,
            messages::desktop_time_holidays_ascension_in,
            messages::desktop_time_holidays_assumption_in,
            messages::desktop_time_holidays_boxing_day_in,
            messages::desktop_time_holidays_childrens_day_in,
            messages::desktop_time_holidays_christmas_in,
            messages::desktop_time_holidays_corpus_christi_in,
            messages::desktop_time_holidays_easter_monday_in,
            messages::desktop_time_holidays_easter_sunday_in,
            messages::desktop_time_holidays_epiphany_in,
            messages::desktop_time_holidays_good_friday_in,
            messages::desktop_time_holidays_labour_day_in,
            messages::desktop_time_holidays_liberation_anniversary_in,
            messages::desktop_time_holidays_new_year_in,
            messages::desktop_time_holidays_pentecost_monday_in,
            messages::desktop_time_holidays_pentecost_sunday_in,
            messages::desktop_time_holidays_reformation_in,
            messages::desktop_time_holidays_repentance_in,
            messages::desktop_time_holidays_unity_day_in,
            messages::desktop_time_holidays_womens_day_in,
        ];
        NAMES.iter()
            .find(|name| name(Lang::De) == self.name)
            .map_or(self.name.as_str(), |name| name(language))
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HolidayResult {
    pub year: i32,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub state_name: String,
    #[serde(default)]
    pub holidays: Vec<PublicHoliday>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AbsencePerson {
    pub id: String,
    pub handle: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AbsenceRecord {
    pub id: String,
    pub kind: String,
    pub from_date: String,
    pub to_date: String,
    #[serde(default)]
    pub half_day: bool,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub person: AbsencePerson,
    #[serde(default)]
    pub working_days: f64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonBalance {
    pub id: String,
    pub handle: String,
    pub name: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub state_name: String,
    #[serde(default)]
    pub daily_capacity_minutes: i64,
    #[serde(default)]
    pub workdays: f64,
    #[serde(default)]
    pub holiday_days: f64,
    #[serde(default)]
    pub vacation_days: f64,
    #[serde(default)]
    pub sick_days: f64,
    #[serde(default)]
    pub other_absence_days: f64,
    #[serde(default)]
    pub target_seconds: i64,
    #[serde(default)]
    pub tracked_seconds: i64,
    #[serde(default)]
    pub balance_seconds: i64,
    #[serde(default)]
    pub target: Option<bool>,
    #[serde(default)]
    pub holidays: Vec<PublicHoliday>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BalanceResult {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub timezone: String,
    #[serde(default)]
    pub people: Vec<PersonBalance>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetAlert {
    pub unit: String,
    pub threshold: i64,
    #[serde(default)]
    pub triggered_at: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectBudget {
    pub id: String,
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub client_name: Option<String>,
    #[serde(default)]
    pub monthly: bool,
    #[serde(default)]
    pub period: String,
    #[serde(default)]
    pub budget_minutes: Option<i64>,
    #[serde(default)]
    pub used_seconds: i64,
    #[serde(default)]
    pub hours_percent: Option<f64>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub alerts: Vec<BudgetAlert>,
    #[serde(default)]
    pub budget_cents: Option<i64>,
    #[serde(default)]
    pub used_cents: Option<i64>,
    #[serde(default)]
    pub money_percent: Option<f64>,
    #[serde(default)]
    pub currency: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetsResult {
    #[serde(default)]
    pub month: String,
    #[serde(default)]
    pub projects: Vec<ProjectBudget>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaySuggestion {
    pub fingerprint: String,
    #[serde(default)]
    pub source_kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub evidence: String,
    pub started_at: String,
    pub ended_at: String,
    #[serde(default)]
    pub seconds: i64,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub billable: bool,
    #[serde(default)]
    pub project: Option<FavProject>,
    #[serde(default)]
    pub task: Option<FavTask>,
    #[serde(default)]
    pub dismissed: bool,
}

impl DaySuggestion {
    pub fn saved_description(&self, language: crate::i18n::Lang) -> std::borrow::Cow<'_, str> {
        if self.source_kind == "agent_run" && let Some(task) = &self.task {
            return messages::web_time_signal_agent_description_in(language, &task.title).into();
        }
        let text = if self.description.is_empty() { &self.title } else { &self.description };
        text.as_str().into()
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaySuggestionsResult {
    pub date: String,
    #[serde(default)]
    pub actor: String,
    #[serde(default)]
    pub providers: Vec<String>,
    #[serde(default)]
    pub suggestions: Vec<DaySuggestion>,
}

pub fn german_states() -> [(&'static str, &'static str); 16] {
    [
        ("BW", messages::desktop_time_baden_wuerttemberg()), // i18n-ignore: state code
        ("BY", messages::desktop_time_bavaria()), // i18n-ignore: state code
        ("BE", messages::desktop_time_berlin()), // i18n-ignore: state code
        ("BB", messages::desktop_time_brandenburg()), // i18n-ignore: state code
        ("HB", messages::desktop_time_bremen()), // i18n-ignore: state code
        ("HH", messages::desktop_time_hamburg()), // i18n-ignore: state code
        ("HE", messages::desktop_time_hesse()), // i18n-ignore: state code
        ("MV", messages::desktop_time_mecklenburg()), // i18n-ignore: state code
        ("NI", messages::desktop_time_lower_saxony()), // i18n-ignore: state code
        ("NW", messages::desktop_time_north_rhine_westphalia()), // i18n-ignore: state code
        ("RP", messages::desktop_time_rhineland_palatinate()), // i18n-ignore: state code
        ("SL", messages::desktop_time_saarland()), // i18n-ignore: state code
        ("SN", messages::desktop_time_saxony()), // i18n-ignore: state code
        ("ST", messages::desktop_time_saxony_anhalt()), // i18n-ignore: state code
        ("SH", messages::desktop_time_schleswig_holstein()), // i18n-ignore: state code
        ("TH", messages::desktop_time_thuringia()), // i18n-ignore: state code
    ]
}

pub fn german_state_name(code: &str) -> &'static str {
    german_states()
        .into_iter()
        .find(|(state, _)| *state == code)
        .map(|(_, name)| name)
        .unwrap_or_else(messages::desktop_time_berlin)
}

pub fn absence_kind_label(kind: &str) -> &'static str {
    match kind {
        "vacation" => messages::desktop_time_holiday(),
        "sick" => messages::desktop_time_sick(),
        _ => messages::desktop_time_absent(),
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeListPage {
    #[serde(default)]
    pub entries: Vec<TimeEntry>,
    #[serde(default)]
    pub before: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeSettings {
    #[serde(default = "default_currency")]
    pub currency: String,
    #[serde(default)]
    pub default_rate_cents: Option<i64>,
    #[serde(default)]
    pub rounding_minutes: i64,
    #[serde(default = "default_rounding_mode")]
    pub rounding_mode: String,
    #[serde(default = "default_capacity")]
    pub daily_capacity_minutes: i64,
    #[serde(default = "default_workdays")]
    pub workdays: Vec<u8>,
    #[serde(default = "default_week_start")]
    pub week_start: u8,
    #[serde(default)]
    pub require_project: bool,
    #[serde(default)]
    pub require_description: bool,
    #[serde(default)]
    pub locked_until: Option<String>,
    #[serde(default)]
    pub company_name: Option<String>,
    #[serde(default)]
    pub company_address: Option<String>,
    #[serde(default = "default_timezone")]
    pub timezone: String,
    #[serde(default)]
    pub holiday_state: Option<String>,
}

fn default_currency() -> String { "EUR".into() } // i18n-ignore: ISO currency code
fn default_rounding_mode() -> String { "up".into() }
fn default_capacity() -> i64 { 480 }
fn default_workdays() -> Vec<u8> { vec![1, 2, 3, 4, 5] }
fn default_week_start() -> u8 { 1 }
fn default_timezone() -> String { DEFAULT_ZONE.into() }

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientRecord {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub rounding_minutes: Option<i64>,
    #[serde(default)]
    pub archived_at: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeekApproval {
    pub id: String,
    pub week: String,
    pub state: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub submitted_at: Option<String>,
    #[serde(default)]
    pub decided_at: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeekProject {
    pub id: String,
    pub slug: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeekTask {
    pub id: String,
    pub num: u32,
    pub title: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeekRow {
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub project: Option<WeekProject>,
    #[serde(default)]
    pub task: Option<WeekTask>,
    #[serde(default)]
    pub seconds: Vec<i64>,
}

impl WeekRow {
    pub fn row_key(&self) -> String {
        format!(
            "{}:{}",
            self.project_id.as_deref().unwrap_or("none"),
            self.task_id.as_deref().unwrap_or("none"),
        )
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Timesheet {
    pub actor: String,
    pub week: String,
    pub state: String,
    #[serde(default)]
    pub approval: Option<WeekApproval>,
    #[serde(default)]
    pub days: Vec<String>,
    #[serde(default)]
    pub rows: Vec<WeekRow>,
    #[serde(default)]
    pub day_totals: Vec<i64>,
    #[serde(default)]
    pub capacity_seconds: Vec<i64>,
    #[serde(default)]
    pub target: Option<Vec<i64>>,
    #[serde(default)]
    pub total_seconds: i64,
    /// What an approval names: the server refuses a week changed since.
    #[serde(default)]
    pub revision: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub kind: String,
    pub severity: String,
    #[serde(default)]
    pub people: Vec<String>,
    #[serde(default)]
    pub entries: Vec<String>,
    #[serde(default)]
    pub tasks: Vec<u32>,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub numbers: HashMap<String, Value>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditResult {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub timezone: String,
    #[serde(default)]
    pub findings: Vec<Finding>,
    #[serde(default)]
    pub revision: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportTotals {
    #[serde(default)]
    pub seconds: i64,
    #[serde(default)]
    pub billable_seconds: i64,
    #[serde(default)]
    pub rounded_seconds: i64,
    #[serde(default)]
    pub entry_count: usize,
    #[serde(default)]
    pub amount_cents: Option<i64>,
    #[serde(default)]
    pub cost_cents: Option<i64>,
    #[serde(default)]
    pub currency: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportRow {
    #[serde(default)]
    pub group_by: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub seconds: i64,
    #[serde(default)]
    pub billable_seconds: i64,
    #[serde(default)]
    pub rounded_seconds: i64,
    #[serde(default)]
    pub entry_count: usize,
    #[serde(default)]
    pub amount_cents: Option<i64>,
    #[serde(default)]
    pub cost_cents: Option<i64>,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub rows: Vec<ReportRow>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportResult {
    #[serde(default)]
    pub group_by: Vec<String>,
    #[serde(default)]
    pub rows: Vec<ReportRow>,
    #[serde(default)]
    pub totals: ReportTotals,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewPerson {
    pub id: String,
    pub handle: String,
    pub name: String,
    #[serde(default)]
    pub seconds: i64,
    #[serde(default)]
    pub billable_seconds: i64,
    #[serde(default)]
    pub amount_cents: i64,
    #[serde(default)]
    pub billable_share: f64,
    #[serde(default)]
    pub capacity_seconds: i64,
    #[serde(default)]
    pub days_without_time: Vec<Option<String>>,
    #[serde(default)]
    pub current_timer: Option<TimeEntry>,
    #[serde(default)]
    pub last_activity: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingWeek {
    pub id: String,
    pub week: String,
    #[serde(default)]
    pub submitted_at: Option<String>,
    #[serde(default)]
    pub person: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewResult {
    pub from: String,
    pub to: String,
    #[serde(default = "default_currency")]
    pub currency: String,
    #[serde(default)]
    pub people: Vec<OverviewPerson>,
    #[serde(default)]
    pub open_findings: usize,
    #[serde(default)]
    pub weeks_awaiting_approval: usize,
    #[serde(default)]
    pub pending_weeks: Vec<PendingWeek>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvoiceSummary {
    pub r#ref: String,
    pub invoiced_at: String,
    #[serde(default)]
    pub amount_cents: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportFile {
    pub file_id: String,
    pub name: String,
    pub mime: String,
    #[serde(default)]
    pub size: usize,
    pub path: String,
    #[serde(default)]
    pub text: Option<String>,
}

/// `time.parse`: what Enter on the line does, read by the server.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeParse {
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub missing: Vec<String>,
    #[serde(default)]
    pub timer: Option<Value>,
    #[serde(default)]
    pub entry: Option<Value>,
    #[serde(default)]
    pub choices: Vec<ParseChoice>,
}

/// One other reading of the words; `input` goes to `time.start` or `time.add` unchanged.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParseChoice {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub input: Value,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftClient {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub address: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftPosition {
    #[serde(default)]
    pub project: Option<DraftProject>,
    #[serde(default)]
    pub rate_cents: Option<i64>,
    /// Billed hours as the invoice computes them.
    #[serde(default)]
    pub hours: f64,
    #[serde(default)]
    pub rounded_seconds: i64,
    #[serde(default)]
    pub amount_cents: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct DraftProject {
    pub slug: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftTotals {
    #[serde(default)]
    pub hours: f64,
    #[serde(default)]
    pub rounded_seconds: i64,
    #[serde(default)]
    pub amount_cents: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct DraftCall {
    #[serde(default)]
    pub input: Value,
}

/// The hand-off that holds a client's entries for an invoice task.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct DraftClaim {
    pub id: String,
    #[serde(default)]
    pub task: Option<ClaimTask>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ClaimTask {
    pub num: u32,
    #[serde(default)]
    pub title: String,
}

/// `time.invoice_draft`: everything one client's invoice needs.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvoiceDraft {
    pub client: DraftClient,
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub currency: String,
    #[serde(default)]
    pub positions: Vec<DraftPosition>,
    #[serde(default)]
    pub totals: DraftTotals,
    #[serde(default)]
    pub entry_ids: Vec<String>,
    #[serde(default)]
    pub missing: Vec<String>,
    #[serde(default)]
    pub export: DraftCall,
    /// The `time.invoice` input that marks exactly these entries, with a placeholder ref.
    #[serde(default)]
    pub afterwards: DraftCall,
    /// Open entries beyond this invoice's limit; they go on the next one.
    #[serde(default)]
    pub remaining: i64,
    #[serde(default)]
    pub claim: Option<DraftClaim>,
    #[serde(default)]
    pub title: String,
    /// Names exactly these entries and figures. Hand-off and marking send it back;
    /// the server refuses them when anything changed since.
    #[serde(default)]
    pub revision: String,
}

// ---------------------------------------------------------------------------
// Queries and mutations carried through `Page::Time` / `Loaded::Time` / `Edit::Time`
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportQuery {
    pub from: String,
    pub to: String,
    pub group_by: Vec<String>,
    pub person: Option<String>,
    pub project: Option<String>,
    pub client: Option<String>,
    pub task: Option<u32>,
    pub billable: Option<bool>,
    pub invoiced: Option<bool>,
}

/// One week of a bulk approval, with the label the report names it by ("KW 49 von Jo").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchWeek {
    pub label: String,
    pub actor: String,
    pub week: String,
    pub revision: Option<String>,
}

/// What a batch of time writes did, item by item.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BatchReport {
    pub saved: Vec<String>,
    /// Refused by the server, with its reason.
    pub refused: Vec<(String, String)>,
    /// Sent, but no readable reply came back: it may or may not be saved.
    pub unknown: Vec<String>,
    /// Not sent, because an earlier item's outcome is unknown.
    pub not_sent: Vec<String>,
}

impl BatchReport {
    pub fn complete(&self) -> bool {
        self.refused.is_empty() && self.unknown.is_empty() && self.not_sent.is_empty()
    }
}

/// Send items one by one. A refusal is reported and the rest go on; a lost reply stops
/// the batch, since without an idempotency key a retry could book twice.
pub fn run_batch<T>(
    items: Vec<(String, T)>,
    mut send: impl FnMut(T) -> Result<Vec<String>>,
) -> (BatchReport, Vec<String>) {
    let mut report = BatchReport::default();
    let mut events = Vec::new();
    let mut stopped = false;
    for (label, item) in items {
        if stopped {
            report.not_sent.push(label);
            continue;
        }
        match send(item) {
            Ok(mut done) => {
                events.append(&mut done);
                report.saved.push(label);
            }
            Err(error) if error.outcome_unknown() => {
                report.unknown.push(label);
                stopped = true;
            }
            Err(error) => report.refused.push((label, error.one_line())),
        }
    }
    (report, events)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListQuery {
    pub actor: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub project: Option<String>,
    pub client: Option<String>,
    pub task: Option<u32>,
    pub billable: Option<bool>,
    pub invoiced: Option<bool>,
    pub finished_only: bool,
    pub tag: Option<String>,
    pub ids: Option<Vec<String>>,
    pub before: Option<String>,
    pub limit: u32,
}

impl Default for ListQuery {
    fn default() -> Self {
        Self {
            actor: None,
            from: None,
            to: None,
            project: None,
            client: None,
            task: None,
            billable: None,
            invoiced: None,
            finished_only: false,
            tag: None,
            ids: None,
            before: None,
            limit: 100,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TimePage {
    Status,
    Active,
    Settings,
    Clients,
    DayEntries { actor: String, week: String },
    Week { actor: Option<String>, week: String },
    TodayWeek { actor: String, week: String },
    Audit { actor: Option<String>, from: String, to: String },
    Report(ReportQuery),
    ReportChart(ReportQuery),
    ReportDrill(ListQuery),
    Overview { from: String, to: String },
    TeamTasks { from: String, to: String },
    ReviewWeek { actor: String, week: String },
    ReviewAudit { actor: String, week: String },
    /// The week an approval card shows; its revision is what the approval names.
    CardWeek { actor: String, week: String },
    /// One pending week's audit, for its findings and revision.
    StackAudit { actor: String, week: String },
    /// The submitted week the Inbox card shows.
    InboxWeek { actor: String, week: String },
    /// My last open week with time, which "Woche einreichen" offers.
    HandInWeek(String),
    /// What is open to bill, per client (`time.report` grouped by client).
    OpenByClient(ReportQuery),
    FindingEntries(Vec<String>),
    BillingOpen(ListQuery),
    /// The selected weekday one week earlier, for "Wie letzten Dienstag".
    LastWeekDay(ListQuery),
    Invoices,
    TaskEntries(u32),
    ProjectReport(String, String),
    TaskSearch(String),
    Preferences,
    Favourites,
    Holidays(i32),
    Absences { from: String, to: String, actor: Option<String> },
    Balance { from: String, to: String, actor: Option<String> },
    Budgets,
    SuggestDay(String),
    Parse { text: String, day: String, language: crate::i18n::Lang },
    InvoiceDraft(String),
    /// The server's figures for exactly these entries ("Als abgerechnet markieren").
    SelectionDraft(Vec<String>),
    /// Today's own entries, for the "nothing running" reminder.
    TodayEntries { actor: String, day: String },
}

#[derive(Clone, Debug)]
pub enum TimeLoaded {
    Status(TimerStatus),
    Active(Vec<TimeEntry>),
    Settings(TimeSettings),
    Clients(Vec<ClientRecord>),
    Entries(TimeListPage),
    Week(Timesheet),
    Audit(AuditResult),
    Report(ReportResult),
    Overview(OverviewResult),
    Invoices(Vec<InvoiceSummary>),
    TaskHits(Vec<TaskHit>),
    Preferences(TimePreferences),
    Favourites(FavouritesResult),
    Holidays(HolidayResult),
    Absences(Vec<AbsenceRecord>),
    Balance(BalanceResult),
    Budgets(BudgetsResult),
    Suggestions(DaySuggestionsResult),
    Parse(TimeParse),
    InvoiceDraft(InvoiceDraft),
}

#[derive(Clone, Debug)]
pub enum TimeEdit {
    Start {
        task: Option<u32>,
        project: Option<String>,
        description: Option<String>,
        billable: Option<bool>,
        at: Option<String>,
        from: Option<String>,
        favourite: Option<String>,
        previous_id: Option<Option<String>>,
        stop_description: Option<String>,
    },
    Stop {
        id: Option<String>,
        at: Option<String>,
        description: Option<String>,
    },
    Add {
        project: Option<String>,
        task: Option<u32>,
        description: String,
        billable: bool,
        date: Option<String>,
        duration: Option<String>,
        start: Option<String>,
        end: Option<String>,
        actor: Option<String>,
    },
    Update {
        id: String,
        project: Option<Option<String>>,
        task: Option<Option<u32>>,
        description: Option<String>,
        billable: Option<bool>,
        start: Option<String>,
        end: Option<String>,
    },
    Delete(String),
    Split {
        id: String,
        at: String,
    },
    SetCell {
        actor: Option<String>,
        date: String,
        project: Option<String>,
        task: Option<u32>,
        duration: String,
    },
    CopyWeek {
        from: String,
        to: String,
        with_time: bool,
    },
    SubmitWeek(String),
    ApproveWeek {
        actor: String,
        week: String,
        /// The revision the approver saw (`time.week` / `time.audit`).
        revision: Option<String>,
    },
    /// Several approvals as one step: one notice naming each week, one undo.
    ApproveMany(Vec<BatchWeek>),
    /// Several ready `time.add` inputs as one step (accepted suggestions, a copied day):
    /// one notice naming each item, one undo. Each input carries the label it is reported by.
    AddMany(Vec<(String, Value)>),
    RejectWeek {
        actor: String,
        week: String,
        note: String,
    },
    ReopenWeek {
        actor: String,
        week: String,
    },
    Invoice {
        r#ref: String,
        ids: Vec<String>,
        /// The revision of the selection draft the confirmation showed.
        revision: String,
    },
    Uninvoice(String),
    /// Mark the draft's entries with an invoice number: its `afterwards` input with `ref` set.
    InvoiceDraft(Value),
    /// Release the entries a hand-off holds (`Z-…` or the claim id).
    Release(String),
    UpdateSettings(Value),
    CreateClient {
        name: String,
        address: Option<String>,
        rounding_minutes: Option<i64>,
    },
    UpdateClient {
        client: String,
        name: String,
        address: Option<String>,
        rounding_minutes: Option<i64>,
    },
    ArchiveClient {
        client: String,
        archived: bool,
    },
    UpdatePersonTime {
        handle: String,
        hourly_rate_cents: Option<i64>,
        cost_rate_cents: Option<i64>,
        daily_capacity_minutes: Option<i64>,
    },
    UpdateProjectTime {
        slug: String,
        client: Option<String>,
        billable: bool,
        hourly_rate_cents: Option<Option<i64>>,
        budget_minutes: Option<i64>,
        budget_cents: Option<Option<i64>>,
        budget_monthly: Option<bool>,
    },
    ClearInbox(String),
    Export(Value),
    UpdatePreferences(Value),
    ResolveRunaway {
        id: Option<String>,
        decision: String,
        end: Option<String>,
        description: Option<String>,
    },
    SaveFavourite {
        from: Option<String>,
        task: Option<u32>,
        project: Option<String>,
        description: Option<String>,
        label: Option<String>,
    },
    DeleteFavourite(String),
    BulkUpdate {
        ids: Vec<String>,
        project: Option<Option<String>>,
        task: Option<Option<u32>>,
        billable: Option<bool>,
        description: Option<String>,
    },
    BulkDelete(Vec<String>),
    AddAbsence {
        kind: String,
        from: String,
        to: String,
        half_day: bool,
        note: Option<String>,
    },
    DeleteAbsence(String),
    DismissSuggestion {
        date: String,
        fingerprint: String,
    },
    Rerate {
        from: String,
        to: String,
        project: Option<String>,
    },
    InvoiceToAgent {
        client_id: String,
        agent_handle: String,
        /// The revision of the client's draft on screen.
        revision: String,
    },
    /// A ready `time.add` input, as `time.phrase` returned it.
    AddRaw(Value),
}

// ---------------------------------------------------------------------------
// HTTP implementation of all time.* and client.* operations
// ---------------------------------------------------------------------------

impl Http {
    pub(super) fn load_time(&self, page: &TimePage) -> Result<TimeLoaded> {
        Ok(match page {
            TimePage::Status => TimeLoaded::Status(self.call("time.status", json!({}))?),
            TimePage::Active => TimeLoaded::Active(self.call("time.active", json!({}))?),
            TimePage::Settings => TimeLoaded::Settings(self.call("time.settings", json!({}))?),
            TimePage::Clients => TimeLoaded::Clients(self.call("client.list", json!({ "archived": true }))?),
            TimePage::DayEntries { actor, week } => {
                let to = plus_days(week, 6);
                TimeLoaded::Entries(self.call(
                    "time.list",
                    json!({ "actor": actor, "from": week, "to": to, "limit": 500 }),
                )?)
            }
            TimePage::Week { actor, week } => {
                let mut body = json!({ "week": week });
                if let Some(actor) = actor {
                    body["actor"] = json!(actor);
                }
                TimeLoaded::Week(self.call("time.week", body)?)
            }
            TimePage::ReviewWeek { actor, week }
            | TimePage::CardWeek { actor, week }
            | TimePage::InboxWeek { actor, week } => {
                TimeLoaded::Week(self.call("time.week", json!({ "actor": actor, "week": week }))?)
            }
            TimePage::TodayWeek { actor, week } => {
                TimeLoaded::Week(self.call("time.week", json!({ "actor": actor, "week": week }))?)
            }
            TimePage::HandInWeek(week) => TimeLoaded::Week(self.call("time.week", json!({ "week": week }))?),
            TimePage::Audit { actor, from, to } => {
                let mut body = json!({ "from": from, "to": to });
                if let Some(actor) = actor {
                    body["actor"] = json!(actor);
                }
                TimeLoaded::Audit(self.call("time.audit", body)?)
            }
            TimePage::ReviewAudit { actor, week } | TimePage::StackAudit { actor, week } => {
                let to = plus_days(week, 6);
                TimeLoaded::Audit(self.call(
                    "time.audit",
                    json!({ "actor": actor, "from": week, "to": to }),
                )?)
            }
            TimePage::Report(query) | TimePage::ReportChart(query) | TimePage::OpenByClient(query) => {
                TimeLoaded::Report(self.call("time.report", report_payload(query))?)
            }
            TimePage::ReportDrill(query) | TimePage::BillingOpen(query) | TimePage::LastWeekDay(query) => {
                TimeLoaded::Entries(self.call("time.list", list_payload(query))?)
            }
            TimePage::Overview { from, to } => {
                TimeLoaded::Overview(self.call("time.overview", json!({ "from": from, "to": to }))?)
            }
            TimePage::TeamTasks { from, to } => TimeLoaded::Report(self.call(
                "time.report",
                json!({ "from": from, "to": to, "groupBy": ["task"], "finishedOnly": true }),
            )?),
            TimePage::FindingEntries(ids) => TimeLoaded::Entries(self.call(
                "time.list",
                json!({ "actor": "*", "ids": ids, "limit": 500 }),
            )?),
            TimePage::Invoices => TimeLoaded::Invoices(self.call("time.invoices", json!({}))?),
            TimePage::TaskEntries(num) => TimeLoaded::Entries(self.call(
                "time.list",
                json!({ "actor": "*", "task": num, "limit": 25 }),
            )?),
            TimePage::ProjectReport(slug, today) => TimeLoaded::Report(self.call(
                "time.report",
                json!({
                    "from": "2000-01-01",
                    "to": today,
                    "projects": [slug],
                    "groupBy": ["project"],
                    "finishedOnly": true,
                }),
            )?),
            TimePage::TaskSearch(query) => {
                let hits: Hits = self.call("search", json!({ "query": query, "limit": 6 }))?;
                TimeLoaded::TaskHits(hits.tasks)
            }
            TimePage::Preferences => {
                TimeLoaded::Preferences(self.call("time.preferences", json!({}))?)
            }
            TimePage::Favourites => {
                TimeLoaded::Favourites(self.call("time.favourites", json!({}))?)
            }
            TimePage::Holidays(year) => {
                TimeLoaded::Holidays(self.call("time.holidays", json!({ "year": year }))?)
            }
            TimePage::Absences { from, to, actor } => {
                let mut body = json!({ "from": from, "to": to });
                if let Some(a) = actor {
                    body["actor"] = json!(a);
                }
                TimeLoaded::Absences(self.call("time.absence_list", body)?)
            }
            TimePage::Balance { from, to, actor } => {
                let mut body = json!({ "from": from, "to": to });
                if let Some(a) = actor {
                    body["actor"] = json!(a);
                }
                TimeLoaded::Balance(self.call("time.balance", body)?)
            }
            TimePage::Budgets => TimeLoaded::Budgets(self.call("time.budgets", json!({}))?),
            TimePage::SuggestDay(date) => {
                TimeLoaded::Suggestions(self.call("time.suggest_day", json!({ "date": date, "language": crate::i18n::lang().code() }))?)
            }
            TimePage::Parse { text, day, language } => {
                TimeLoaded::Parse(self.call("time.phrase", json!({ "text": text, "day": day, "language": language.code() }))?)
            }
            TimePage::TodayEntries { actor, day } => TimeLoaded::Entries(self.call(
                "time.list",
                json!({ "actor": actor, "from": day, "to": day, "limit": 200 }),
            )?),
            TimePage::InvoiceDraft(client) => {
                TimeLoaded::InvoiceDraft(self.call("time.invoice_draft", json!({ "client": client }))?)
            }
            TimePage::SelectionDraft(ids) => {
                TimeLoaded::InvoiceDraft(self.call("time.invoice_draft", json!({ "ids": ids }))?)
            }
        })
    }

    pub(super) fn edit_time(&self, edit: TimeEdit) -> Result<Outcome> {
        let events = match edit {
            TimeEdit::Start {
                task,
                project,
                description,
                billable,
                at,
                from,
                favourite,
                previous_id,
                stop_description,
            } => {
                let mut body = serde_json::Map::new();
                if let Some(task) = task {
                    body.insert("task".into(), json!(task));
                } else if let Some(project) = project {
                    body.insert("project".into(), json!(project));
                }
                if let Some(description) = description.filter(|d| !d.is_empty()) {
                    body.insert("description".into(), json!(description));
                }
                if let Some(billable) = billable {
                    body.insert("billable".into(), json!(billable));
                }
                if let Some(at) = at {
                    body.insert("at".into(), json!(at));
                }
                if let Some(from) = from {
                    body.insert("from".into(), json!(from));
                }
                if let Some(favourite) = favourite {
                    body.insert("favourite".into(), json!(favourite));
                }
                if let Some(previous_id) = previous_id {
                    body.insert("previousId".into(), json!(previous_id));
                }
                if let Some(stop_description) = stop_description.filter(|d| !d.is_empty()) {
                    body.insert("stopDescription".into(), json!(stop_description));
                }
                self.audited("time.start", Value::Object(body))?
            }
            TimeEdit::Stop { id, at, description } => {
                let mut body = serde_json::Map::new();
                if let Some(id) = id {
                    body.insert("id".into(), json!(id));
                }
                if let Some(at) = at {
                    body.insert("at".into(), json!(at));
                }
                if let Some(description) = description.filter(|d| !d.is_empty()) {
                    body.insert("description".into(), json!(description));
                }
                self.audited("time.stop", Value::Object(body))?
            }
            TimeEdit::Add {
                project,
                task,
                description,
                billable,
                date,
                duration,
                start,
                end,
                actor,
            } => {
                let mut body = json!({
                    "project": project,
                    "task": task,
                    "description": description,
                    "billable": billable,
                });
                if let Some(date) = date {
                    body["date"] = json!(date);
                }
                if let Some(duration) = duration {
                    body["duration"] = json!(duration);
                }
                if let Some(start) = start {
                    body["start"] = json!(start);
                }
                if let Some(end) = end {
                    body["end"] = json!(end);
                }
                if let Some(actor) = actor {
                    body["actor"] = json!(actor);
                }
                self.audited("time.add", body)?
            }
            TimeEdit::Update {
                id,
                project,
                task,
                description,
                billable,
                start,
                end,
            } => {
                let mut body = json!({ "id": id });
                if let Some(project) = project {
                    body["project"] = json!(project);
                }
                if let Some(task) = task {
                    body["task"] = json!(task);
                }
                if let Some(description) = description {
                    body["description"] = json!(description);
                }
                if let Some(billable) = billable {
                    body["billable"] = json!(billable);
                }
                if let Some(start) = start {
                    body["start"] = json!(start);
                }
                if let Some(end) = end {
                    body["end"] = json!(end);
                }
                self.audited("time.update", body)?
            }
            TimeEdit::Delete(id) => self.audited("time.delete", json!({ "id": id }))?,
            TimeEdit::Split { id, at } => self.audited("time.split", json!({ "id": id, "at": at }))?,
            TimeEdit::SetCell {
                actor,
                date,
                project,
                task,
                duration,
            } => {
                let mut body = json!({
                    "date": date,
                    "project": project,
                    "duration": duration,
                });
                if let Some(actor) = actor {
                    body["actor"] = json!(actor);
                }
                if let Some(task) = task {
                    body["task"] = json!(task);
                }
                self.audited("time.set", body)?
            }
            TimeEdit::CopyWeek { from, to, with_time } => self.audited(
                "time.copy_week",
                json!({ "from": from, "to": to, "withTime": with_time }),
            )?,
            TimeEdit::SubmitWeek(week) => self.audited("time.submit", json!({ "week": week }))?,
            TimeEdit::ApproveWeek { actor, week, revision } => {
                let mut body = json!({ "actor": actor, "week": week });
                if let Some(revision) = revision {
                    body["revision"] = json!(revision);
                }
                self.audited("time.approve", body)?
            }
            TimeEdit::ApproveMany(weeks) => {
                // Each week on its own: a week changed since is refused and named, not fatal.
                let items = weeks
                    .into_iter()
                    .map(|w| {
                        let mut body = json!({ "actor": w.actor, "week": w.week });
                        if let Some(revision) = w.revision {
                            body["revision"] = json!(revision);
                        }
                        (w.label, body)
                    })
                    .collect();
                let (report, events) = run_batch(items, |body| self.audited("time.approve", body));
                return Ok(Outcome {
                    undo: Undo::events(events),
                    time_batch: Some(report),
                    ..Outcome::default()
                });
            }
            TimeEdit::AddMany(items) => {
                // `time.add` takes no idempotency key yet, so a lost reply stops the batch:
                // nothing more is sent until the day has been reloaded.
                let (report, events) = run_batch(items, |body| self.audited("time.add", body));
                return Ok(Outcome {
                    undo: Undo::events(events),
                    time_batch: Some(report),
                    ..Outcome::default()
                });
            }
            TimeEdit::RejectWeek { actor, week, note } => self.audited(
                "time.reject",
                json!({ "actor": actor, "week": week, "note": note }),
            )?,
            TimeEdit::ReopenWeek { actor, week } => {
                self.audited("time.reopen", json!({ "actor": actor, "week": week }))?
            }
            TimeEdit::Invoice { r#ref, ids, revision } => self.audited(
                "time.invoice",
                json!({ "ref": r#ref, "ids": ids, "revision": revision }),
            )?,
            TimeEdit::Uninvoice(r#ref) => self.audited("time.uninvoice", json!({ "ref": r#ref }))?,
            TimeEdit::InvoiceDraft(body) => self.audited("time.invoice", body)?,
            TimeEdit::Release(claim) => self.audited("time.uninvoice", json!({ "claim": claim }))?,
            TimeEdit::UpdateSettings(payload) => self.audited("time.settings_update", payload)?,
            TimeEdit::CreateClient {
                name,
                address,
                rounding_minutes,
            } => self.audited(
                "client.create",
                json!({
                    "name": name,
                    "address": address,
                    "roundingMinutes": rounding_minutes,
                }),
            )?,
            TimeEdit::UpdateClient {
                client,
                name,
                address,
                rounding_minutes,
            } => self.audited(
                "client.update",
                json!({
                    "client": client,
                    "name": name,
                    "address": address,
                    "roundingMinutes": rounding_minutes,
                }),
            )?,
            TimeEdit::ArchiveClient { client, archived } => self.audited(
                "client.archive",
                json!({ "client": client, "archived": archived }),
            )?,
            TimeEdit::UpdatePersonTime {
                handle,
                hourly_rate_cents,
                cost_rate_cents,
                daily_capacity_minutes,
            } => self.audited(
                "actor.update",
                json!({
                    "handle": handle,
                    "hourlyRateCents": hourly_rate_cents,
                    "costRateCents": cost_rate_cents,
                    "dailyCapacityMinutes": daily_capacity_minutes,
                }),
            )?,
            TimeEdit::UpdateProjectTime {
                slug,
                client,
                billable,
                hourly_rate_cents,
                budget_minutes,
                budget_cents,
                budget_monthly,
            } => {
                let mut body = json!({
                    "slug": slug,
                    "client": client,
                    "billable": billable,
                    "budgetMinutes": budget_minutes,
                });
                if let Some(rate) = hourly_rate_cents {
                    body["hourlyRateCents"] = json!(rate);
                }
                if let Some(cents) = budget_cents {
                    body["budgetCents"] = json!(cents);
                }
                if let Some(monthly) = budget_monthly {
                    body["budgetMonthly"] = json!(monthly);
                }
                self.audited("project.update", body)?
            }
            TimeEdit::ClearInbox(id) => {
                self.audited("inbox.clear", json!({ "id": id, "action": "read" }))?
            }
            TimeEdit::Export(payload) => {
                let file: ExportFile = self.call("time.export", payload)?;
                return Ok(Outcome {
                    time_export: Some(file),
                    ..Outcome::default()
                });
            }
            TimeEdit::UpdatePreferences(payload) => {
                self.audited("time.preferences_update", payload)?
            }
            TimeEdit::ResolveRunaway {
                id,
                decision,
                end,
                description,
            } => {
                let mut body = json!({ "decision": decision });
                if let Some(id) = id {
                    body["id"] = json!(id);
                }
                if let Some(end) = end {
                    body["end"] = json!(end);
                }
                if let Some(description) = description.filter(|d| !d.is_empty()) {
                    body["description"] = json!(description);
                }
                self.audited("time.resolve_runaway", body)?
            }
            TimeEdit::SaveFavourite {
                from,
                task,
                project,
                description,
                label,
            } => {
                let mut body = serde_json::Map::new();
                if let Some(from) = from {
                    body.insert("from".into(), json!(from));
                }
                if let Some(task) = task {
                    body.insert("task".into(), json!(task));
                } else if let Some(project) = project {
                    body.insert("project".into(), json!(project));
                }
                if let Some(description) = description {
                    body.insert("description".into(), json!(description));
                }
                if let Some(label) = label {
                    body.insert("label".into(), json!(label));
                }
                self.audited("time.favourite_save", Value::Object(body))?
            }
            TimeEdit::DeleteFavourite(id) => {
                self.audited("time.favourite_delete", json!({ "id": id }))?
            }
            TimeEdit::BulkUpdate {
                ids,
                project,
                task,
                billable,
                description,
            } => {
                let mut body = json!({ "ids": ids });
                if let Some(project) = project {
                    body["project"] = json!(project);
                }
                if let Some(task) = task {
                    body["task"] = json!(task);
                }
                if let Some(billable) = billable {
                    body["billable"] = json!(billable);
                }
                if let Some(description) = description {
                    body["description"] = json!(description);
                }
                self.audited("time.bulk_update", body)?
            }
            TimeEdit::BulkDelete(ids) => {
                self.audited("time.bulk_delete", json!({ "ids": ids }))?
            }
            TimeEdit::AddAbsence {
                kind,
                from,
                to,
                half_day,
                note,
            } => {
                let mut body = json!({
                    "kind": kind,
                    "from": from,
                    "to": to,
                    "halfDay": half_day,
                });
                if let Some(note) = note.filter(|n| !n.is_empty()) {
                    body["note"] = json!(note);
                }
                self.audited("time.absence_add", body)?
            }
            TimeEdit::DeleteAbsence(id) => {
                self.audited("time.absence_delete", json!({ "id": id }))?
            }
            TimeEdit::DismissSuggestion { date, fingerprint } => self.audited(
                "time.suggestion_dismiss",
                json!({ "date": date, "fingerprint": fingerprint }),
            )?,
            TimeEdit::Rerate { from, to, project } => {
                let mut body = json!({ "from": from, "to": to });
                if let Some(p) = project {
                    body["project"] = json!(p);
                }
                self.audited("time.rerate", body)?
            }
            TimeEdit::AddRaw(body) => self.audited("time.add", body)?,
            // The server holds the entries at the draft's figures and writes the agent's task.
            TimeEdit::InvoiceToAgent {
                client_id,
                agent_handle,
                revision,
            } => {
                let (data, mut events) = self.send::<Value>(
                    "time.invoice_handoff",
                    json!({ "client": client_id, "agent": agent_handle, "revision": revision }),
                )?;
                events.reverse();
                // The invoice task the agent got (or the earlier one a repeat finds).
                let created = data["claim"]["num"].as_u64().and_then(|n| u32::try_from(n).ok());
                return Ok(Outcome {
                    undo: Undo::events(events),
                    created,
                    ..Outcome::default()
                });
            }
        };
        Ok(Outcome {
            undo: Undo::events(events),
            ..Outcome::default()
        })
    }
}

pub fn report_payload(query: &ReportQuery) -> Value {
    let mut body = json!({
        "from": query.from,
        "to": query.to,
        "groupBy": query.group_by,
        "finishedOnly": true,
    });
    if let Some(person) = &query.person {
        body["actors"] = json!([person]);
    }
    if let Some(project) = &query.project {
        body["projects"] = json!([project]);
    }
    if let Some(client) = &query.client {
        body["clients"] = json!([client]);
    }
    if let Some(task) = query.task {
        body["tasks"] = json!([task]);
    }
    if let Some(billable) = query.billable {
        body["billable"] = json!(billable);
    }
    if let Some(invoiced) = query.invoiced {
        body["invoiced"] = json!(invoiced);
    }
    body
}

pub fn list_payload(query: &ListQuery) -> Value {
    let mut body = json!({ "limit": query.limit });
    if let Some(actor) = &query.actor {
        body["actor"] = json!(actor);
    }
    if let Some(from) = &query.from {
        body["from"] = json!(from);
    }
    if let Some(to) = &query.to {
        body["to"] = json!(to);
    }
    if let Some(project) = &query.project {
        body["project"] = json!(project);
    }
    if let Some(client) = &query.client {
        body["client"] = json!(client);
    }
    if let Some(task) = query.task {
        body["task"] = json!(task);
    }
    if let Some(billable) = query.billable {
        body["billable"] = json!(billable);
    }
    if let Some(invoiced) = query.invoiced {
        body["invoiced"] = json!(invoiced);
    }
    if query.finished_only {
        body["finishedOnly"] = json!(true);
    }
    if let Some(tag) = &query.tag {
        body["tag"] = json!(tag);
    }
    if let Some(ids) = &query.ids {
        body["ids"] = json!(ids);
    }
    if let Some(before) = &query.before {
        body["before"] = json!(before);
    }
    body
}

/// Download an exported file from the Zack server with the desktop bearer token.
pub fn download_export(config: &Config, file: &ExportFile) -> std::result::Result<Vec<u8>, String> {
    if let Some(text) = &file.text {
        return Ok(text.as_bytes().to_vec());
    }
    let client = client_builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|_| messages::desktop_api_http_startup().to_string())?;
    let url = if file.path.starts_with("http://") || file.path.starts_with("https://") {
        file.path.clone()
    } else {
        format!("{}{}", config.url, file.path)
    };
    let response = client
        .get(url)
        .bearer_auth(&config.token)
        .send()
        .map_err(|_| messages::desktop_time_download_unavailable().to_string())?;
    if !response.status().is_success() {
        return Err(messages::desktop_time_download_failed(response.status()));
    }
    response
        .bytes()
        .map(|bytes| bytes.to_vec())
        .map_err(|_| messages::desktop_time_download_unreadable().to_string())
}

// ---------------------------------------------------------------------------
// Formatting, calendar, timezone, duration, money, freeze & finding helpers
// matching `apps/web/src/time/model.ts` and `calendar.ts`
// ---------------------------------------------------------------------------

pub const DEFAULT_ZONE: &str = "Europe/Berlin"; // i18n-ignore: IANA time zone

fn last_sunday(year: i32, month: u32) -> NaiveDate {
    let next_month = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1).unwrap()
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1).unwrap()
    };
    let last = next_month - TimeDelta::days(1);
    let back = last.weekday().num_days_from_sunday() as i64;
    last - TimeDelta::days(back)
}

fn berlin_offset_utc(utc: DateTime<Utc>) -> FixedOffset {
    let year = utc.year();
    // EU DST: 01:00 UTC on last Sunday of March to 01:00 UTC on last Sunday of October.
    let dst_start = last_sunday(year, 3)
        .and_hms_opt(1, 0, 0)
        .unwrap()
        .and_utc();
    let dst_end = last_sunday(year, 10)
        .and_hms_opt(1, 0, 0)
        .unwrap()
        .and_utc();
    if utc >= dst_start && utc < dst_end {
        FixedOffset::east_opt(2 * 3600).unwrap()
    } else {
        FixedOffset::east_opt(3600).unwrap()
    }
}

fn is_cet_zone(zone: &str) -> bool {
    matches!(
        zone,
        "Europe/Berlin"
            | "Europe/Vienna"
            | "Europe/Zurich"
            | "Europe/Paris"
            | "Europe/Amsterdam"
            | "Europe/Brussels"
            | "Europe/Madrid"
            | "Europe/Rome"
            | "Europe/Warsaw"
            | "Europe/Prague"
    )
}

pub fn in_zone(utc: DateTime<Utc>, zone: &str) -> DateTime<FixedOffset> {
    if zone == "UTC" || zone == "Etc/UTC" { // i18n-ignore: IANA time-zone IDs
        utc.with_timezone(&FixedOffset::east_opt(0).unwrap())
    } else if is_cet_zone(zone) {
        utc.with_timezone(&berlin_offset_utc(utc))
    } else {
        utc.with_timezone(&chrono::Local).fixed_offset()
    }
}

pub fn local_date_utc(utc: DateTime<Utc>, zone: &str) -> String {
    in_zone(utc, zone).format("%Y-%m-%d").to_string()
}

pub fn local_date(at: &str, zone: &str) -> String {
    parse_time(at)
        .map(|dt| local_date_utc(dt, zone))
        .unwrap_or_else(|| at.get(..10).unwrap_or("").to_string())
}

pub fn local_input(at: &str, zone: &str) -> String {
    parse_time(at)
        .map(|dt| in_zone(dt, zone).format("%Y-%m-%dT%H:%M").to_string())
        .unwrap_or_default()
}

pub fn clock_time(at: &str, zone: &str) -> String {
    parse_time(at)
        .map(|dt| in_zone(dt, zone).format("%H:%M").to_string())
        .unwrap_or_default()
}

/// Convert `YYYY-MM-DDTHH:MM` (or with `:SS`) in `zone` to an ISO 8601 UTC timestamp.
/// Matches `dateTime()` in `apps/web/src/time/model.ts`.
pub fn date_time_iso(local: &str, zone: &str, later: bool, shift_past_gap: bool) -> std::result::Result<String, String> {
    let trimmed = local.trim();
    let naive = NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M"))
        .or_else(|_| NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S"))
        .or_else(|_| NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M"))
        .map_err(|_| messages::desktop_time_date_and_time_required().to_string())?;
    let utc_guess = naive.and_utc();
    let probe_offsets = [
        in_zone(utc_guess - TimeDelta::days(1), zone).offset().local_minus_utc(),
        in_zone(utc_guess, zone).offset().local_minus_utc(),
        in_zone(utc_guess + TimeDelta::days(1), zone).offset().local_minus_utc(),
    ];
    let mut candidates = Vec::new();
    for secs in probe_offsets {
        let candidate = utc_guess - TimeDelta::seconds(i64::from(secs));
        if in_zone(candidate, zone).naive_local() == naive && !candidates.contains(&candidate) {
            candidates.push(candidate);
        }
    }
    if candidates.is_empty() && shift_past_gap {
        for secs in probe_offsets {
            let candidate = utc_guess - TimeDelta::seconds(i64::from(secs));
            if in_zone(candidate, zone).naive_local() > naive && !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
    }
    if candidates.is_empty() {
        return Err(messages::desktop_time_daylight_saving_time_unavailable().into());
    }
    let chosen = if later {
        candidates.into_iter().max().unwrap()
    } else {
        candidates.into_iter().min().unwrap()
    };
    Ok(chosen.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

pub fn midnight_ms(date: &str, zone: &str) -> i64 {
    date_time_iso(&format!("{date}T00:00"), zone, false, true)
        .ok()
        .and_then(|iso| parse_time(&iso))
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(0)
}

pub fn plus_days(date: &str, days: i64) -> String {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map(|d| (d + TimeDelta::days(days)).format("%Y-%m-%d").to_string())
        .unwrap_or_else(|_| date.to_string())
}

pub fn weekday(date: &str) -> u8 {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map(|d| d.weekday().number_from_monday() as u8)
        .unwrap_or(1)
}

pub fn monday(date: &str) -> String {
    let wd = weekday(date) as i64;
    plus_days(date, 1 - wd)
}

pub fn week_number(date: &str) -> u32 {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map(|d| d.iso_week().week())
        .unwrap_or(1)
}

pub fn day_label(day: &str, full: bool) -> String {
    let Ok(d) = NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
        return day.to_string();
    };
    let month = short_month(d.month());
    if full {
        messages::desktop_time_date_with_weekday(d.day(), month, full_weekday(d.weekday()))
    } else {
        messages::desktop_time_date_with_year(d.day(), month, d.year())
    }
}

pub fn short_ddmm(day: &str) -> String {
    if let Ok(date) = NaiveDate::parse_from_str(day, "%Y-%m-%d") {
        match crate::i18n::lang() {
            crate::i18n::Lang::En => date.format("%d/%m").to_string(),
            crate::i18n::Lang::De => date.format("%d.%m.").to_string(),
        }
    } else {
        day.to_string()
    }
}

/// Format seconds as `H:MM` or `H:MM:SS` (`live = true`), matching `duration()` in `model.ts`.
pub fn format_duration(seconds: i64, live: bool) -> String {
    let value = seconds.max(0);
    let hours = value / 3600;
    let mins = (value / 60) % 60;
    if live {
        let secs = value % 60;
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{hours}:{mins:02}")
    }
}

/// Normalize bare decimal duration inputs (`1,5` -> `1,5h`), matching `durationInput()` in `model.ts`.
pub fn normalize_duration_input(value: &str) -> String {
    let clean = value.trim();
    if is_bare_decimal(clean) {
        format!("{clean}h")
    } else {
        clean.to_string()
    }
}

fn is_bare_decimal(s: &str) -> bool {
    let mut parts = s.split(|c| c == ',' || c == '.');
    let Some(a) = parts.next() else { return false };
    let Some(b) = parts.next() else { return false };
    parts.next().is_none()
        && !a.is_empty()
        && !b.is_empty()
        && a.bytes().all(|b| b.is_ascii_digit())
        && b.bytes().all(|b| b.is_ascii_digit())
}

/// Parse human-readable duration to seconds, matching `packages/core/src/time/duration.ts`.
pub fn parse_duration_seconds(input: &str) -> Option<i64> {
    let max_seconds: f64 = 366.0 * 86400.0;
    let value = input.trim();
    if value.is_empty() {
        return None;
    }
    let seconds: f64 = if value.contains(':') {
        let parts: Vec<&str> = value.split(':').collect();
        if !(parts.len() == 2 || parts.len() == 3) {
            return None;
        }
        let h: u64 = parts[0].parse().ok()?;
        if parts[1].len() != 2 {
            return None;
        }
        let m: u64 = parts[1].parse().ok()?;
        if m >= 60 {
            return None;
        }
        let s: u64 = if parts.len() == 3 {
            if parts[2].len() != 2 {
                return None;
            }
            let s: u64 = parts[2].parse().ok()?;
            if s >= 60 {
                return None;
            }
            s
        } else {
            0
        };
        (h * 3600 + m * 60 + s) as f64
    } else {
        // Compound `<h>h <m>m`
        let lower = value.to_ascii_lowercase();
        if let Some((left, right)) = lower.split_once('h') {
            let right = right.trim();
            if let Some(mins_str) = right.strip_suffix('m') {
                let h: u64 = left.trim().parse().ok()?;
                let m: u64 = mins_str.trim().parse().ok()?;
                (h * 3600 + m * 60) as f64
            } else if right.is_empty() {
                let num: f64 = left.trim().replace(',', ".").parse().ok()?;
                num * 3600.0
            } else {
                return None;
            }
        } else if let Some(mins_str) = lower.strip_suffix('m') {
            let num: f64 = mins_str.trim().replace(',', ".").parse().ok()?;
            num * 60.0
        } else {
            let num: f64 = lower.replace(',', ".").parse().ok()?;
            num * 60.0
        }
    };
    if seconds.is_finite() && seconds >= 0.0 && seconds <= max_seconds {
        Some(seconds.round() as i64)
    } else {
        None
    }
}

pub fn preview_duration(value: &str) -> Option<i64> {
    let clean = normalize_duration_input(value);
    if clean.is_empty() {
        Some(0)
    } else {
        parse_duration_seconds(&clean)
    }
}

/// Format seconds as decimal hours (1.50 in English, 1,50 in German).
pub fn format_decimal_hours(seconds: i64) -> String {
    format_decimal((seconds as f64) / 3600.0, true, crate::i18n::lang())
}

/// Editable hours keep their decimal separator and omit grouping.
pub fn format_hours_input(minutes: i64, language: crate::i18n::Lang) -> String {
    format_decimal(minutes as f64 / 60.0, false, language)
}

/// Editable decimal examples use the locale’s decimal separator without grouping.
pub fn format_decimal_input(whole: i64) -> String {
    format_decimal(whole as f64, false, crate::i18n::lang())
}

fn format_decimal(value: f64, group: bool, lang: crate::i18n::Lang) -> String {
    let sign = if value < 0.0 { "-" } else { "" };
    let rounded = (value.abs() * 100.0).round() as u64;
    let whole = rounded / 100;
    let whole = if group { crate::i18n::int(lang, whole as i64) } else { whole.to_string() };
    let separator = if lang == crate::i18n::Lang::De { ',' } else { '.' };
    format!("{sign}{whole}{separator}{:02}", rounded % 100)
}

/// Format integer cents in the current locale.
pub fn format_money(cents: i64, currency: Option<&str>) -> String {
    // i18n-ignore: ISO currency codes
    let currency = currency.unwrap_or("EUR");
    let sign = if cents < 0 { "-" } else { "" };
    let abs = cents.unsigned_abs();
    let fraction = abs % 100;
    let lang = crate::i18n::lang();
    let grouped = crate::i18n::int(lang, (abs / 100) as i64);
    // i18n-ignore: ISO currency codes
    let symbol = match currency { "EUR" => "€", "USD" => "$", "GBP" if lang == crate::i18n::Lang::En => "£", other => other };
    match lang {
        crate::i18n::Lang::De => format!("{sign}{grouped},{fraction:02}\u{00a0}{symbol}"),
        crate::i18n::Lang::En if symbol.len() == 3 && symbol.is_ascii() => {
            format!("{sign}{symbol}\u{00a0}{grouped}.{fraction:02}")
        }
        crate::i18n::Lang::En => format!("{sign}{symbol}{grouped}.{fraction:02}"),
    }
}

pub fn format_euro_input(cents: Option<i64>) -> String {
    format_euro_input_in(cents, crate::i18n::lang())
}

fn format_euro_input_in(cents: Option<i64>, language: crate::i18n::Lang) -> String {
    match cents {
        Some(c) => {
            let separator = if language == crate::i18n::Lang::De { ',' } else { '.' };
            format!("{}{separator}{:02}", c / 100, (c % 100).abs())
        },
        None => String::new(),
    }
}

/// Typed hours, as the money fields: either decimal sign, at most two decimals, so a
/// pasted `1,234` is refused in both languages instead of saved as 74 minutes.
pub fn parse_hours_input(input: &str) -> Option<f64> {
    let input = input.trim().replace(',', ".");
    let decimals = input.split_once('.').map_or(0, |(_, fraction)| fraction.len());
    let plain = input.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    let hours: f64 = (plain && decimals <= 2).then(|| input.parse().ok())??;
    hours.is_finite().then_some(hours)
}

/// Parse an editable euro field to cents (`"125,50"` -> `Ok(Some(12550))`), matching `asCents()` in `TimeSettings.tsx`.
pub fn parse_cents(input: &str) -> std::result::Result<Option<i64>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let normalized = trimmed.replace(',', ".");
    let parts: Vec<&str> = normalized.split('.').collect();
    let valid = match parts.as_slice() {
        [whole] => !whole.is_empty() && whole.bytes().all(|b| b.is_ascii_digit()),
        [whole, frac] => {
            !whole.is_empty()
                && !frac.is_empty()
                && frac.len() <= 2
                && whole.bytes().all(|b| b.is_ascii_digit())
                && frac.bytes().all(|b| b.is_ascii_digit())
        }
        _ => false,
    };
    if !valid {
        return Err(messages::desktop_time_hourly_rate_precision().into());
    }
    let val: f64 = normalized
        .parse()
        .map_err(|_| messages::desktop_time_hourly_rate_precision().to_string())?;
    Ok(Some((val * 100.0).round() as i64))
}

pub fn entry_label(entry: &TimeEntry) -> &str {
    if !entry.description.is_empty() {
        &entry.description
    } else if let Some(task) = &entry.task {
        &task.title
    } else if let Some(project) = &entry.project {
        &project.name
    } else {
        messages::desktop_time_no_project()
    }
}

pub fn week_state_label(state: &str) -> &'static str {
    match state {
        "submitted" => messages::desktop_time_week_submitted(),
        "approved" => messages::desktop_time_week_approved(),
        "rejected" => messages::desktop_time_week_rejected(),
        _ => messages::desktop_time_week_open(),
    }
}

/// Matches `freezeReason()` in `apps/web/src/time/model.ts`.
pub fn freeze_reason(
    entry: &TimeEntry,
    config: Option<&TimeSettings>,
    zone: &str,
    approved_weeks: &[String],
) -> Option<String> {
    if let Some(ref inv) = entry.invoice_ref {
        return Some(messages::desktop_time_frozen_invoiced(inv));
    }
    let first = local_date(&entry.started_at, zone);
    if let Some(locked) = config.and_then(|c| c.locked_until.as_deref()) {
        if first.as_str() <= locked {
            return Some(messages::desktop_time_frozen_through(day_label(locked, false)));
        }
    }
    let last = match entry.ended_at.as_deref().and_then(parse_time) {
        Some(end) => local_date_utc(end - TimeDelta::milliseconds(1), zone),
        None => local_date_utc(Utc::now(), zone),
    };
    let approved_week = if entry.week.as_ref().is_some_and(|w| w.state == "approved") {
        entry.week.as_ref().map(|w| w.week.as_str())
    } else {
        approved_weeks
            .iter()
            .find(|w| first.as_str() <= plus_days(w, 6).as_str() && last.as_str() >= w.as_str())
            .map(String::as_str)
    };
    approved_week.map(|week| {
        messages::desktop_time_frozen_approved(week_number(week))
    })
}

/// Matches `findingText()` in `apps/web/src/time/model.ts`.
pub fn finding_text(finding: &Finding) -> String {
    finding_text_in(crate::i18n::lang(), finding)
}

pub fn finding_text_in(lang: crate::i18n::Lang, finding: &Finding) -> String {
    let num = |key: &str| -> i64 {
        finding
            .numbers
            .get(key)
            .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64)))
            .unwrap_or(0)
    };
    let number = |n: i64| match lang {
        crate::i18n::Lang::En => crate::i18n::int(lang, n),
        crate::i18n::Lang::De => n.to_string(),
    };
    let secs = num("seconds");
    let time = format_duration(secs, false);
    match finding.kind.as_str() {
        "overlap" => {
            if secs < 60 {
                messages::desktop_time_finding_overlap_seconds_in(lang, number(secs))
            } else {
                messages::desktop_time_finding_overlap_hours_in(lang, time)
            }
        }
        "long_entry" => messages::desktop_time_finding_long_entry_in(lang, time),
        "long_timer" => messages::desktop_time_finding_long_timer_in(lang, time),
        "missing_day" => messages::desktop_time_finding_missing_day_in(lang, finding.date.as_deref().unwrap_or(messages::desktop_time_workday_in(lang))),
        "long_day" => messages::desktop_time_finding_long_day_in(lang, time),
        "low_capacity" => messages::desktop_time_finding_low_capacity_in(lang, format_duration(num("capacitySeconds"), false), time),
        "billable_without_description" => messages::desktop_time_finding_billable_no_description_in(lang).into(),
        "archived_project" => messages::desktop_time_finding_archived_project_in(lang).into(),
        "trashed_task" => messages::desktop_time_finding_trashed_task_in(lang).into(),
        "late_change" => {
            let days = num("lateDays");
            messages::desktop_time_finding_late_change_in(lang, days, number(days))
        }
        "changed_after_approval" => messages::desktop_time_finding_changed_after_approval_in(lang).into(),
        "changed_after_invoice" => {
            let inv = finding
                .numbers
                .get("invoiceRef")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            messages::desktop_time_finding_changed_after_invoice_in(lang, inv)
        }
        "duplicate" => {
            let count = num("count");
            messages::desktop_time_finding_duplicate_in(lang, count, number(count))
        }
        "weekend" => messages::desktop_time_finding_weekend_in(lang, time),
        "task_over_weight" => messages::desktop_time_finding_over_weight_in(lang, format_duration(num("thresholdSeconds"), false), time),
        "after_done" => messages::desktop_time_finding_after_done_in(lang, time),
        "agent_written" => messages::desktop_time_finding_agent_written_in(lang).into(),
        other => other.to_string(),
    }
}

pub fn severity_rank(severity: &str) -> u8 {
    match severity {
        "error" => 0,
        "warning" => 1,
        _ => 2,
    }
}

// ---------------------------------------------------------------------------
// Calendar layout algorithm (`apps/web/src/time/calendar.ts`)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct CalendarBlock {
    pub entry: TimeEntry,
    pub start_ms: i64,
    pub end_ms: i64,
    pub lane: usize,
    pub lanes: usize,
}

#[derive(Clone, Debug)]
pub struct CalendarDay {
    pub date: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub blocks: Vec<CalendarBlock>,
}

pub const QUARTER_MS: i64 = 15 * 60_000;

pub fn snap_calendar(at_ms: i64) -> i64 {
    ((at_ms as f64) / (QUARTER_MS as f64)).round() as i64 * QUARTER_MS
}

pub fn calendar_layout(entries: &[TimeEntry], dates: &[String], zone: &str, now_ms: i64) -> Vec<CalendarDay> {
    dates
        .iter()
        .map(|date| {
            let start_ms = midnight_ms(date, zone);
            let end_ms = midnight_ms(&plus_days(date, 1), zone);
            let mut blocks: Vec<CalendarBlock> = entries
                .iter()
                .filter_map(|entry| {
                    let s = parse_time(&entry.started_at)?.timestamp_millis();
                    let e = entry
                        .ended_at
                        .as_deref()
                        .and_then(parse_time)
                        .map(|dt| dt.timestamp_millis())
                        .unwrap_or(now_ms);
                    let first = start_ms.max(s);
                    let last = end_ms.min(e);
                    (first < last).then(|| CalendarBlock {
                        entry: entry.clone(),
                        start_ms: first,
                        end_ms: last,
                        lane: 0,
                        lanes: 1,
                    })
                })
                .collect();
            blocks.sort_by(|a, b| {
                a.start_ms
                    .cmp(&b.start_ms)
                    .then_with(|| b.end_ms.cmp(&a.end_ms))
                    .then_with(|| a.entry.id.cmp(&b.entry.id))
            });
            let mut cluster: Vec<usize> = Vec::new();
            let mut ends: Vec<i64> = Vec::new();
            let mut furthest = i64::MIN;
            for idx in 0..blocks.len() {
                if blocks[idx].start_ms >= furthest {
                    let count = ends.len().max(1);
                    for &c in &cluster {
                        blocks[c].lanes = count;
                    }
                    cluster.clear();
                    ends.clear();
                    furthest = i64::MIN;
                }
                let start = blocks[idx].start_ms;
                let end = blocks[idx].end_ms;
                let lane = match ends.iter().position(|&e| e <= start) {
                    Some(free) => {
                        ends[free] = end;
                        free
                    }
                    None => {
                        ends.push(end);
                        ends.len() - 1
                    }
                };
                blocks[idx].lane = lane;
                cluster.push(idx);
                furthest = furthest.max(end);
            }
            let count = ends.len().max(1);
            for &c in &cluster {
                blocks[c].lanes = count;
            }
            CalendarDay {
                date: date.clone(),
                start_ms,
                end_ms,
                blocks,
            }
        })
        .collect()
}

pub fn ms_to_iso(ms: i64) -> String {
    Utc.timestamp_millis_opt(ms)
        .single()
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .unwrap_or_default()
}

/// Range presets matching `apps/web/src/time/Report.tsx`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RangePreset {
    #[default]
    Week,
    LastWeek,
    Month,
    LastMonth,
    Custom,
}

impl RangePreset {
    pub const ALL: [Self; 5] = [
        Self::Week,
        Self::LastWeek,
        Self::Month,
        Self::LastMonth,
        Self::Custom,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Week => "this-week",
            Self::LastWeek => "last-week",
            Self::Month => "this-month",
            Self::LastMonth => "last-month",
            Self::Custom => "custom",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Week => messages::desktop_time_this_week(),
            Self::LastWeek => messages::desktop_time_last_week(),
            Self::Month => messages::desktop_time_this_month(),
            Self::LastMonth => messages::desktop_time_last_month(),
            Self::Custom => messages::desktop_time_custom_range(),
        }
    }

    pub fn bounds(self, today: &str) -> (String, String) {
        let start_of_week = monday(today);
        let start_of_month = format!("{}-01", today.get(..7).unwrap_or("2026-01"));
        match self {
            Self::LastWeek => (plus_days(&start_of_week, -7), plus_days(&start_of_week, -1)),
            Self::Month => (start_of_month, today.to_string()),
            Self::LastMonth => {
                let last = plus_days(&start_of_month, -1);
                let first = format!("{}-01", last.get(..7).unwrap_or("2026-01"));
                (first, last)
            }
            Self::Week | Self::Custom => (start_of_week.clone(), plus_days(&start_of_week, 6)),
        }
    }
}

pub fn report_dimensions() -> [(&'static str, &'static str); 10] {
    [
    ("client", messages::desktop_time_client()),
    ("project", messages::labels_field_project()),
    ("person", messages::desktop_time_person()),
    ("task", messages::desktop_time_task()),
    ("day", messages::desktop_time_day()),
    ("week", messages::desktop_time_week()),
    ("month", messages::desktop_time_month()),
    ("tag", messages::desktop_time_tag()),
    ("billable", messages::desktop_time_billable()),
    ("description", messages::errors_field_timeline_body()),
    ]
}

pub fn dimension_label(dim: &str) -> &'static str {
    report_dimensions()
        .into_iter()
        .find(|(key, _)| *key == dim)
        .map(|(_, label)| label)
        .unwrap_or(messages::labels_field_project())
}

pub fn end_of_month(ym: &str) -> Option<String> {
    let year: i32 = ym.get(0..4)?.parse().ok()?;
    let month: u32 = ym.get(5..7)?.parse().ok()?;
    let next = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)?
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)?
    };
    Some((next - TimeDelta::days(1)).format("%Y-%m-%d").to_string())
}

pub fn round_seconds(actual: i64, step_minutes: i64, mode: &str) -> i64 {
    let step = step_minutes * 60;
    if step <= 0 {
        return actual;
    }
    if mode == "nearest" {
        ((actual as f64 / step as f64).round() as i64) * step
    } else {
        ((actual + step - 1) / step) * step
    }
}

pub fn iso_time_with_clock(date: &str, hhmm: &str, zone: &str) -> std::result::Result<String, String> {
    NaiveTime::parse_from_str(hhmm, "%H:%M")
        .or_else(|_| NaiveTime::parse_from_str(hhmm, "%H:%M:%S"))
        .map_err(|_| messages::desktop_time_clock_required().to_string())?;
    date_time_iso(&format!("{date}T{hhmm}"), zone, false, false)
}

// ---------------------------------------------------------------------------
// Natural-language German line parser ("Die Zeile") & day gap detector
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParsedAction {
    Start {
        at_hm: Option<(u32, u32)>,
        date: String,
    },
    AddInterval {
        date: String,
        start_hm: (u32, u32),
        end_hm: (u32, u32),
        seconds: i64,
    },
    AddDuration {
        date: String,
        duration_text: String,
        seconds: i64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedZeitLine {
    pub action: ParsedAction,
    pub task: Option<u32>,
    pub project: Option<String>,
    pub project_label: Option<String>,
    pub task_label: Option<String>,
    pub description: String,
    pub summary: String,
}

fn parse_hm_token(token: &str) -> Option<(u32, u32)> {
    let clean = token.trim_end_matches("uhr").trim_end_matches("Uhr"); // i18n-ignore: accepted input token
    if let Some((h, m)) = clean.split_once(':') {
        let hh: u32 = h.parse().ok()?;
        let mm: u32 = m.parse().ok()?;
        if hh <= 23 && mm <= 59 {
            return Some((hh, mm));
        }
    } else if clean.chars().all(|c| c.is_ascii_digit()) && !clean.is_empty() && clean.len() <= 2 {
        let hh: u32 = clean.parse().ok()?;
        if hh <= 23 {
            return Some((hh, 0));
        }
    }
    None
}

fn parse_inline_duration_token(token: &str) -> Option<i64> {
    let lower = token.to_lowercase();
    if lower.ends_with('h') || lower.ends_with("std") || lower.ends_with("std.") {
        let num = lower
            .trim_end_matches('.')
            .trim_end_matches("std")
            .trim_end_matches('h')
            .replace(',', ".");
        let hours: f64 = num.parse().ok()?;
        if hours > 0.0 && hours <= 24.0 {
            return Some((hours * 3600.0).round() as i64);
        }
    } else if lower.ends_with('m') || lower.ends_with("min") || lower.ends_with("min.") {
        let num = lower
            .trim_end_matches('.')
            .trim_end_matches("min")
            .trim_end_matches('m')
            .replace(',', ".");
        let mins: f64 = num.parse().ok()?;
        if mins > 0.0 && mins <= 24.0 * 60.0 {
            return Some((mins * 60.0).round() as i64);
        }
    }
    None
}

fn weekday_from_token(token: &str) -> Option<chrono::Weekday> {
    match token.to_lowercase().as_str() {
        "montag" | "mo" | "monday" | "mon" => Some(chrono::Weekday::Mon),
        "dienstag" | "di" | "tuesday" | "tue" => Some(chrono::Weekday::Tue),
        "mittwoch" | "mi" | "wednesday" | "wed" => Some(chrono::Weekday::Wed),
        "donnerstag" | "do" | "thursday" | "thu" => Some(chrono::Weekday::Thu),
        "freitag" | "fr" | "friday" | "fri" => Some(chrono::Weekday::Fri),
        "samstag" | "sa" | "saturday" | "sat" => Some(chrono::Weekday::Sat),
        "sonntag" | "so" | "sunday" | "sun" => Some(chrono::Weekday::Sun),
        _ => None,
    }
}

fn resolve_past_weekday(today: &str, target: chrono::Weekday) -> String {
    let Ok(base) = NaiveDate::parse_from_str(today, "%Y-%m-%d") else {
        return today.to_string();
    };
    let mut d = base;
    for _ in 0..7 {
        if d.weekday() == target {
            return d.format("%Y-%m-%d").to_string();
        }
        d -= TimeDelta::days(1);
    }
    today.to_string()
}

pub fn parse_zeit_line(
    raw: &str,
    tasks: &[crate::api::Task],
    projects: &[crate::api::Project],
    clients: &[ClientRecord],
    today: &str,
) -> Option<ParsedZeitLine> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    let mut consumed = vec![false; tokens.len()];

    let mut date = today.to_string();
    let mut backdated_hm: Option<(u32, u32)> = None;
    let mut interval_hm: Option<((u32, u32), (u32, u32))> = None;
    let mut duration_secs: i64 = 0;

    let mut task: Option<u32> = None;
    let mut task_label: Option<String> = None;
    let mut project: Option<String> = None;
    let mut project_label: Option<String> = None;

    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i];
        let lower = tok.to_lowercase();

        if matches!(lower.as_str(), "seit" | "ab" | "since" | "from") && i + 1 < tokens.len() {
            if let Some(hm) = parse_hm_token(tokens[i + 1]) {
                backdated_hm = Some(hm);
                consumed[i] = true;
                consumed[i + 1] = true;
                i += 2;
                continue;
            }
        }

        if i + 2 < tokens.len()
            && (tokens[i + 1].eq_ignore_ascii_case("bis")
                || tokens[i + 1].eq_ignore_ascii_case("to")
                || tokens[i + 1] == "-"
                || tokens[i + 1] == "–")
        {
            if let (Some(a), Some(b)) = (parse_hm_token(tok), parse_hm_token(tokens[i + 2])) {
                let s1 = (a.0 * 60 + a.1) as i64 * 60;
                let s2 = (b.0 * 60 + b.1) as i64 * 60;
                if s2 > s1 {
                    interval_hm = Some((a, b));
                    consumed[i] = true;
                    consumed[i + 1] = true;
                    consumed[i + 2] = true;
                    i += 3;
                    continue;
                }
            }
        }

        if tok.contains(':') {
            let split = tok.split_once('–').or_else(|| tok.split_once('-'));
            if let Some((left, right)) = split {
                if let (Some(a), Some(b)) = (parse_hm_token(left), parse_hm_token(right)) {
                    let s1 = (a.0 * 60 + a.1) as i64 * 60;
                    let s2 = (b.0 * 60 + b.1) as i64 * 60;
                    if s2 > s1 {
                        interval_hm = Some((a, b));
                        consumed[i] = true;
                        i += 1;
                        continue;
                    }
                }
            }
        }

        if let Some(rest) = lower.strip_prefix("z-") {
            if let Ok(num) = rest.parse::<u32>() {
                if let Some(found) = tasks.iter().find(|t| t.num == num) {
                    task = Some(found.num);
                    task_label = Some(format!("{} {}", found.reference(), found.title));
                    if project.is_none() {
                        if let Some(slug) = &found.project {
                            project = Some(slug.clone());
                            project_label = projects
                                .iter()
                                .find(|p| p.slug == *slug)
                                .map(|p| p.name.clone());
                        }
                    }
                    consumed[i] = true;
                    i += 1;
                    continue;
                }
            }
        }

        if let Some(slug) = lower.strip_prefix('#') {
            if let Some(found) = projects.iter().find(|p| p.slug.eq_ignore_ascii_case(slug)) {
                project = Some(found.slug.clone());
                project_label = Some(found.name.clone());
                consumed[i] = true;
                i += 1;
                continue;
            }
        }

        if matches!(lower.as_str(), "gestern" | "yesterday") {
            date = plus_days(today, -1);
            consumed[i] = true;
            i += 1;
            continue;
        }
        if lower == "vorgestern" {
            date = plus_days(today, -2);
            consumed[i] = true;
            i += 1;
            continue;
        }
        if matches!(lower.as_str(), "heute" | "today") {
            date = today.to_string();
            consumed[i] = true;
            i += 1;
            continue;
        }
        if let Some(wd) = weekday_from_token(tok) {
            if tok.len() >= 4 || duration_secs > 0 || interval_hm.is_some() {
                date = resolve_past_weekday(today, wd);
                consumed[i] = true;
                i += 1;
                continue;
            }
        }

        if let Some(secs) = parse_inline_duration_token(tok) {
            duration_secs += secs;
            consumed[i] = true;
            i += 1;
            continue;
        }

        i += 1;
    }

    let remaining: Vec<&str> = tokens
        .iter()
        .enumerate()
        .filter_map(|(idx, tok)| (!consumed[idx]).then_some(*tok))
        .collect();
    let description = remaining.join(" ");

    if project.is_none() && !remaining.is_empty() {
        let lower_words: Vec<String> = remaining
            .iter()
            .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
            .filter(|w| w.len() >= 4)
            .collect();
        for w in &lower_words {
            if let Some(p) = projects.iter().find(|p| {
                p.slug.to_lowercase() == *w
                    || p.name.to_lowercase().contains(w.as_str())
                    || p.client
                        .as_ref()
                        .is_some_and(|c| c.name.to_lowercase().contains(w.as_str()))
            }) {
                project = Some(p.slug.clone());
                project_label = Some(p.name.clone());
                break;
            }
            if let Some(c) = clients
                .iter()
                .find(|c| c.archived_at.is_none() && c.name.to_lowercase().contains(w.as_str()))
            {
                if let Some(p) = projects
                    .iter()
                    .find(|p| p.client.as_ref().is_some_and(|pc| pc.id == c.id))
                {
                    project = Some(p.slug.clone());
                    project_label = Some(p.name.clone());
                    break;
                }
            }
        }
    }

    let action = if let Some((a, b)) = interval_hm {
        let secs = ((b.0 * 60 + b.1) as i64 - (a.0 * 60 + a.1) as i64) * 60;
        ParsedAction::AddInterval {
            date: date.clone(),
            start_hm: a,
            end_hm: b,
            seconds: secs,
        }
    } else if duration_secs > 0 {
        let mins = (duration_secs / 60).max(1);
        let h = mins / 60;
        let m = mins % 60;
        let text = if h > 0 && m > 0 {
            format!("{h}h {m}m")
        } else if h > 0 {
            format!("{h}h")
        } else {
            format!("{m}m")
        };
        ParsedAction::AddDuration {
            date: date.clone(),
            duration_text: text,
            seconds: duration_secs,
        }
    } else {
        ParsedAction::Start {
            at_hm: backdated_hm,
            date: today.to_string(),
        }
    };

    let day_tag = if date == today {
        messages::nav_today().to_string()
    } else if date == plus_days(today, -1) {
        messages::dates_yesterday().to_string()
    } else {
        short_ddmm(&date)
    };

    let mut parts: Vec<String> = Vec::new();
    match &action {
        ParsedAction::Start {
            at_hm: Some((h, m)),
            ..
        } => {
            parts.push(messages::desktop_time_start_timer_since(format!("{h:02}:{m:02}")));
        }
        ParsedAction::Start { at_hm: None, .. } => {
            parts.push(messages::desktop_time_start_timer().to_string());
        }
        ParsedAction::AddInterval {
            start_hm,
            end_hm,
            seconds,
            ..
        } => {
            parts.push(format!(
                "{} · {day_tag} {:02}:{:02}–{:02}:{:02}",
                format_duration(*seconds, false),
                start_hm.0,
                start_hm.1,
                end_hm.0,
                end_hm.1
            ));
        }
        ParsedAction::AddDuration { seconds, .. } => {
            parts.push(format!("{} · {day_tag}", format_duration(*seconds, false)));
        }
    }
    if let Some(slug) = &project {
        if let Some(p) = projects.iter().find(|p| p.slug == *slug) {
            if let Some(c) = &p.client {
                parts.push(c.name.clone());
            }
            parts.push(p.name.clone());
            parts.push(if p.billable { "abrechenbar" } else { "intern" }.to_string());
        } else if let Some(label) = &project_label {
            parts.push(label.clone());
        }
    } else if let Some(label) = &project_label {
        parts.push(label.clone());
    }
    if let Some(label) = &task_label {
        parts.push(label.clone());
    }
    if !description.is_empty() {
        parts.push(description.clone());
    }

    Some(ParsedZeitLine {
        action,
        task,
        project,
        project_label,
        task_label,
        description,
        summary: parts.join(" · "),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayGap {
    pub start_hm: String,
    pub end_hm: String,
    pub minutes: i64,
    pub prev_entry_id: String,
}

pub fn local_clock(at: &str, zone: &str) -> String {
    let input = local_input(at, zone);
    input.get(11..16).unwrap_or("00:00").to_string()
}

/// Find gaps of at least 15 minutes between chronological finished entries on a single day.
pub fn day_gaps(entries: &[&TimeEntry], zone: &str) -> Vec<DayGap> {
    let spans: Vec<(&str, &str, Option<&str>)> = entries
        .iter()
        .map(|e| (e.id.as_str(), e.started_at.as_str(), e.ended_at.as_deref()))
        .collect();
    span_gaps(&spans, zone)
}

/// Gaps between the parts of entries that lie on one day (`day_clip`).
pub fn day_clip_gaps(rows: &[(TimeEntry, DayClip)], zone: &str) -> Vec<DayGap> {
    let spans: Vec<(&str, &str, Option<&str>)> = rows
        .iter()
        .map(|(e, c)| (e.id.as_str(), c.start.as_str(), c.end.as_deref()))
        .collect();
    span_gaps(&spans, zone)
}

fn span_gaps(spans: &[(&str, &str, Option<&str>)], zone: &str) -> Vec<DayGap> {
    let mut spans: Vec<(i64, i64, &str, &str, &str)> = spans
        .iter()
        .filter_map(|(id, start, end)| {
            let end_iso = (*end)?;
            let s = crate::api::parse_time(start)?.timestamp();
            let t = crate::api::parse_time(end_iso)?.timestamp();
            (t > s).then_some((s, t, *id, *start, end_iso))
        })
        .collect();
    spans.sort_by_key(|span| span.0);
    let mut gaps = Vec::new();
    for pair in spans.windows(2) {
        let (_, end_a, id_a, _, end_iso_a) = pair[0];
        let (start_b, _, _, start_iso_b, _) = pair[1];
        let diff_min = (start_b - end_a) / 60;
        // Gaps of 30 min or more, as the web app and the design.
        if diff_min >= 30 {
            gaps.push(DayGap {
                start_hm: local_clock(end_iso_a, zone),
                end_hm: local_clock(start_iso_b, zone),
                minutes: diff_min,
                prev_entry_id: id_a.to_string(),
            });
        }
    }
    gaps
}

/// The part of an entry that lies on one local day. The web picks a day's entries by
/// overlap and clips them to the day (`Mine.tsx`), so a timer from Sunday 23:30 to
/// Monday 00:30 counts half an hour on each day. The entry itself stays whole for edits.
#[derive(Clone, Debug, PartialEq)]
pub struct DayClip {
    pub start: String,
    /// `None` only while the entry is still running inside this day.
    pub end: Option<String>,
    pub seconds: i64,
    /// The entry began on an earlier day ("seit gestern 23:30").
    pub started_before: bool,
}

pub fn day_clip(entry: &TimeEntry, day: &str, zone: &str, now_ms: i64) -> Option<DayClip> {
    let day_start = midnight_ms(day, zone);
    let day_end = midnight_ms(&plus_days(day, 1), zone);
    let start = crate::api::parse_time(&entry.started_at)?.timestamp_millis();
    let end = match entry.ended_at.as_deref() {
        Some(t) => crate::api::parse_time(t)?.timestamp_millis(),
        None => now_ms,
    };
    if !(start < day_end && end > day_start) {
        return None;
    }
    let shown_start = start.max(day_start);
    let shown_end = end.min(day_end);
    let iso = |ms: i64| {
        DateTime::from_timestamp_millis(ms)
            .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
            .unwrap_or_default()
    };
    Some(DayClip {
        start: if start < day_start { iso(shown_start) } else { entry.started_at.clone() },
        end: match entry.ended_at.as_deref() {
            Some(t) if end <= day_end => Some(t.to_string()),
            _ if shown_end < end => Some(iso(shown_end)),
            _ => None,
        },
        seconds: ((shown_end - shown_start) / 1000).max(0),
        started_before: start < day_start,
    })
}

/// A day's entries by overlap, clipped to the day, in start order.
pub fn day_rows(entries: &[TimeEntry], day: &str, zone: &str, now_ms: i64) -> Vec<(TimeEntry, DayClip)> {
    let mut rows: Vec<(TimeEntry, DayClip)> = entries
        .iter()
        .filter_map(|e| day_clip(e, day, zone, now_ms).map(|c| (e.clone(), c)))
        .collect();
    rows.sort_by(|a, b| a.0.started_at.cmp(&b.0.started_at));
    rows
}

pub fn iso_week_number(date: &str) -> u32 {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map(|d| d.iso_week().week())
        .unwrap_or(1)
}

pub fn day_heading_label(date: &str, today: &str) -> String {
    let Ok(d) = NaiveDate::parse_from_str(date, "%Y-%m-%d") else {
        return date.to_string();
    };
    let full = messages::desktop_time_date_with_weekday(d.day(), short_month(d.month()), full_weekday(d.weekday()));
    if date == today {
        messages::desktop_time_relative_day_heading(full, messages::dates_today())
    } else if date == plus_days(today, -1) {
        messages::desktop_time_relative_day_heading(full, messages::dates_yesterday())
    } else {
        full
    }
}

pub fn weekday_name_accusative(date: &str) -> &'static str {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map(|day| full_weekday(day.weekday()))
        .unwrap_or_else(|_| messages::desktop_time_day())
}

#[cfg(test)]
#[path = "time_live.rs"]
mod live;

#[cfg(test)]
mod tests {
    #![allow(dead_code)]

use super::*;

    #[test]
    fn public_holiday_wire_name_uses_the_viewer_language() {
        let holiday: PublicHoliday = serde_json::from_value(json!({
            "date": "2026-04-03",
            "name": "Karfreitag"
        }))
        .unwrap();
        assert_eq!(holiday.display_name(Lang::En), "Good Friday");
        assert_eq!(holiday.display_name(Lang::De), "Karfreitag");
        assert_eq!(holiday.name, "Karfreitag");

        let unfamiliar = PublicHoliday { name: "Regional holiday".into(), ..holiday };
        assert_eq!(unfamiliar.display_name(Lang::En), unfamiliar.name);
    }

    #[test]
    fn duration_formatting_and_parsing_match_web() {
        assert_eq!(format_duration(0, false), "0:00");
        assert_eq!(format_duration(5400, false), "1:30");
        assert_eq!(format_duration(5445, true), "1:30:45");
        assert_eq!(format_decimal_hours(5400), "1,50");
        assert_eq!(format_money(123450, Some("EUR")), "1.234,50\u{00a0}€");
        assert_eq!(format_money(0, Some("EUR")), "0,00\u{00a0}€");

        assert_eq!(preview_duration("1:30"), Some(5400));
        assert_eq!(preview_duration("1:30:45"), Some(5445));
        assert_eq!(preview_duration("1,5"), Some(5400));
        assert_eq!(preview_duration("90m"), Some(5400));
        assert_eq!(preview_duration("1h 30m"), Some(5400));
        assert_eq!(preview_duration("0"), Some(0));
        assert_eq!(preview_duration(""), Some(0));
        assert_eq!(preview_duration("1:75"), None);
        assert_eq!(preview_duration("abc"), None);
    }

    #[test]
    fn editable_hours_and_amounts_round_trip_in_both_languages() {
        use crate::i18n::Lang::{De, En};
        let parse_minutes = |input: &str| {
            parse_hours_input(input).map(|hours| (hours * 60.0).round() as i64)
        };
        for (language, separator) in [(En, '.'), (De, ',')] {
            for (hours, cents, whole, fraction) in [
                (1000.0_f64, 100000, 1000, "00"),
                (1234.5, 123450, 1234, "50"),
                (0.25, 25, 0, "25"),
            ] {
                let minutes = (hours * 60.0).round() as i64;
                let expected = format!("{whole}{separator}{fraction}");
                let hours_field = format_hours_input(minutes, language);
                let money_field = format_euro_input_in(Some(cents), language);
                assert_eq!(hours_field, expected);
                assert_eq!(money_field, expected);
                assert_eq!(parse_minutes(&hours_field), Some(minutes));
                assert_eq!(parse_cents(&money_field), Ok(Some(cents)));
            }
        }
        // Either decimal sign in either language, as on the web; never a grouped number.
        for typed in ["1,5", "1.5"] {
            assert_eq!(parse_minutes(typed), Some(90));
        }
        for typed in ["1,234", "1.234", "1.000,5", "-1", "1e3"] {
            assert_eq!(parse_minutes(typed), None);
        }
    }

    #[test]
    fn cents_parsing_matches_web() {
        assert_eq!(parse_cents(""), Ok(None));
        assert_eq!(parse_cents("125"), Ok(Some(12500)));
        assert_eq!(parse_cents("125,50"), Ok(Some(12550)));
        assert_eq!(parse_cents("99.5"), Ok(Some(9950)));
        assert!(parse_cents("12,345").is_err());
        assert!(parse_cents("-5").is_err());
    }

    #[test]
    fn berlin_dst_and_calendar_layout() {
        // CET winter (+01:00)
        let winter = date_time_iso("2026-12-08T09:00", "Europe/Berlin", false, false).unwrap();
        assert_eq!(winter, "2026-12-08T08:00:00.000Z");
        // CEST summer (+02:00)
        let summer = date_time_iso("2026-07-15T09:00", "Europe/Berlin", false, false).unwrap();
        assert_eq!(summer, "2026-07-15T07:00:00.000Z");
        // Spring-forward nonexistent hour (2026-03-29 02:30 Berlin)
        assert!(date_time_iso("2026-03-29T02:30", "Europe/Berlin", false, false).is_err());
        assert!(date_time_iso("2026-03-29T02:30", "Europe/Berlin", false, true).is_ok());

        let e1 = TimeEntry {
            id: "a".into(),
            started_at: "2026-12-08T08:00:00.000Z".into(),
            ended_at: Some("2026-12-08T10:00:00.000Z".into()),
            ..Default::default()
        };
        let e2 = TimeEntry {
            id: "b".into(),
            started_at: "2026-12-08T09:00:00.000Z".into(),
            ended_at: Some("2026-12-08T11:00:00.000Z".into()),
            ..Default::default()
        };
        let days = calendar_layout(&[e1, e2], &["2026-12-08".into()], "Europe/Berlin", 0);
        assert_eq!(days[0].blocks.len(), 2);
        assert_eq!(days[0].blocks[0].lanes, 2);
        assert_eq!(days[0].blocks[0].lane, 0);
        assert_eq!(days[0].blocks[1].lane, 1);
    }

    #[test]
    fn freeze_reason_and_finding_texts() {
        let mut entry = TimeEntry {
            id: "e1".into(),
            started_at: "2026-12-08T08:00:00.000Z".into(),
            ended_at: Some("2026-12-08T09:00:00.000Z".into()),
            invoice_ref: Some("RE-2026-001".into()),
            ..Default::default()
        };
        assert_eq!(
            freeze_reason(&entry, None, "Europe/Berlin", &[]).as_deref(),
            Some("Abgerechnet · RE-2026-001. Zum Bearbeiten Abrechnung aufheben.")
        );
        entry.invoice_ref = None;
        let cfg = TimeSettings {
            locked_until: Some("2026-12-10".into()),
            ..Default::default()
        };
        assert!(freeze_reason(&entry, Some(&cfg), "Europe/Berlin", &[])
            .unwrap()
            .starts_with("Gesperrt bis "));
        let finding = Finding {
            kind: "long_timer".into(),
            severity: "warning".into(),
            numbers: HashMap::from([("seconds".into(), json!(46800))]),
            ..Default::default()
        };
        assert_eq!(finding_text(&finding), "Der Timer läuft seit 13:00 Std. (über 12 Std.)");
    }

    #[test]
    fn time_review_preserves_german_dates_and_numbers_in_saved_copy() {
        use crate::i18n::Lang;
        let finding = Finding {
            kind: "missing_day".into(),
            date: Some("2025-12-08".into()),
            ..Default::default()
        };
        assert_eq!(finding_text_in(Lang::De, &finding), "Keine Zeit erfasst am 2025-12-08");
        let finding = Finding {
            kind: "duplicate".into(),
            numbers: HashMap::from([("count".into(), json!(1000))]),
            ..Default::default()
        };
        assert_eq!(finding_text_in(Lang::De, &finding), "1000 identische Einträge");
        assert_eq!(finding_text_in(Lang::En, &finding), "1,000 identical entries");
    }

    #[test]
    fn zeit_line_parser_covers_design_examples() {
        let mut p = crate::api::Project::default();
        p.id = "p1".into();
        p.slug = "flockentakt".into();
        p.name = "Töpferei Flockentakt".into();
        p.billable = true;
        p.budget_minutes = Some(1800);
        let projects = vec![p];

        let mut t = crate::api::Task::default();
        t.id = "t1".into();
        t.num = 12;
        t.title = "Angebot senden".into();
        t.project = Some("flockentakt".into());
        let tasks = vec![t];
        let p1 = parse_zeit_line("Angebot Flockentakt", &tasks, &projects, &[], "2026-12-08").unwrap();
        assert_eq!(p1.project.as_deref(), Some("flockentakt"));
        assert!(matches!(p1.action, ParsedAction::Start { at_hm: None, .. }));

        let p2 = parse_zeit_line("seit 9:30 Review", &tasks, &projects, &[], "2026-12-08").unwrap();
        assert_eq!(
            p2.action,
            ParsedAction::Start {
                at_hm: Some((9, 30)),
                date: "2026-12-08".into()
            }
        );
        assert_eq!(p2.description, "Review");

        let p3 = parse_zeit_line("2h gestern Angebot Kunde X", &tasks, &projects, &[], "2026-12-08").unwrap();
        assert_eq!(
            p3.action,
            ParsedAction::AddDuration {
                date: "2026-12-07".into(),
                duration_text: "2h".into(),
                seconds: 7200
            }
        );
        assert_eq!(p3.description, "Angebot Kunde X");

        let p4 = parse_zeit_line("9 bis 11 Daily und Review", &tasks, &projects, &[], "2026-12-08").unwrap();
        assert_eq!(
            p4.action,
            ParsedAction::AddInterval {
                date: "2026-12-08".into(),
                start_hm: (9, 0),
                end_hm: (11, 0),
                seconds: 7200
            }
        );
        assert_eq!(p4.description, "Daily und Review");

        let p5 = parse_zeit_line("Z-12 #flockentakt Prüfung", &tasks, &projects, &[], "2026-12-08").unwrap();
        assert_eq!(p5.task, Some(12));
        assert_eq!(p5.project.as_deref(), Some("flockentakt"));
        assert_eq!(p5.description, "Prüfung");
    }

    #[test]
    fn day_gap_detector_finds_gaps_of_half_an_hour_or_more() {
        let e1 = TimeEntry {
            id: "e1".into(),
            started_at: "2026-12-08T08:00:00.000Z".into(),
            ended_at: Some("2026-12-08T11:00:00.000Z".into()),
            ..Default::default()
        };
        let e2 = TimeEntry {
            id: "e2".into(),
            started_at: "2026-12-08T12:30:00.000Z".into(),
            ended_at: Some("2026-12-08T14:00:00.000Z".into()),
            ..Default::default()
        };
        let gaps = day_gaps(&[&e1, &e2], "Europe/Berlin");
        assert_eq!(gaps.len(), 1);
        assert_eq!(gaps[0].start_hm, "12:00");
        assert_eq!(gaps[0].end_hm, "13:30");
        assert_eq!(gaps[0].minutes, 90);
        assert_eq!(gaps[0].prev_entry_id, "e1");
        let e3 = TimeEntry {
            id: "e3".into(),
            started_at: "2026-12-08T14:15:00.000Z".into(),
            ended_at: Some("2026-12-08T15:00:00.000Z".into()),
            ..Default::default()
        };
        assert_eq!(day_gaps(&[&e2, &e3], "Europe/Berlin").len(), 0, "15 min is no gap");
    }
}
