use crate::i18n::messages;
use super::*;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const PROJECT_ASSET_ENRICH_MAX: usize = 4;
const PROJECT_ASSET_ENRICH_BUDGET: Duration = Duration::from_millis(1500);

fn enrich_project_assets(
    assets: Vec<Asset>,
    project_wins: &[Win],
    max_details: usize,
    budget: Duration,
    mut elapsed: impl FnMut() -> Duration,
    mut fetch_detail: impl FnMut(&str, Duration) -> Option<AssetDetail>,
) -> Vec<ProjectAssetSummary> {
    let mut cards = Vec::with_capacity(assets.len());
    let mut enriched = 0usize;
    for asset in assets {
        let remaining = budget.saturating_sub(elapsed());
        let detail = if enriched < max_details && !remaining.is_zero() {
            enriched += 1;
            fetch_detail(&asset.id, remaining)
        } else {
            None
        };
        if let Some(detail) = detail {
            let latest_metric = detail.metrics.first().cloned();
            let newest_win = detail
                .wins
                .first()
                .into_iter()
                .chain(project_wins.first())
                .max_by(|a, b| a.at.cmp(&b.at))
                .map(|w| w.sentence.clone());
            cards.push(ProjectAssetSummary {
                id: detail.id,
                kind: detail.kind,
                status: detail.status,
                title: detail.title,
                latest_metric,
                newest_win,
            });
        } else {
            cards.push(ProjectAssetSummary {
                id: asset.id,
                kind: asset.kind,
                status: asset.status,
                title: asset.title,
                latest_metric: None,
                newest_win: project_wins.first().map(|w| w.sentence.clone()),
            });
        }
    }
    cards
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRoutineRef {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub asset_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetHit {
    pub id: String,
    #[serde(default)]
    pub _kind: Option<String>,
    pub title: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WinHit {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub _kind: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub id: String,
    pub title: String,
    pub kind: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub value: u8,
    pub effort: u8,
    pub confidence: u8,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub agent_written: bool,
    #[serde(default)]
    pub use_for: Option<String>,
    #[serde(default)]
    pub last_contact: Option<String>,
    #[serde(default)]
    pub expected_effect: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetMetric {
    pub id: String,
    #[serde(default)]
    pub asset_id: String,
    pub label: String,
    pub value: f64,
    pub at: String,
    #[serde(default)]
    pub agent_written: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductOverview {
    pub id: String,
    pub title: String,
    pub kind: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub value: u8,
    pub effort: u8,
    pub confidence: u8,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub agent_written: bool,
    #[serde(default)]
    pub latest: Option<AssetMetric>,
    #[serde(default)]
    pub trend: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioLink {
    pub id: String,
    pub from: String,
    pub to: String,
    pub label: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub agent_written: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Win {
    pub id: String,
    pub sentence: String,
    pub kind: String,
    pub at: String,
    #[serde(default)]
    pub contact_id: Option<String>,
    #[serde(default)]
    pub contact: Option<String>,
    #[serde(default)]
    pub of: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub agent_written: bool,
    #[serde(default)]
    pub evidence: Option<String>,
    #[serde(default)]
    pub source_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutineRun {
    pub id: String,
    pub at: String,
    #[serde(default)]
    pub scheduled_on: Option<String>,
    #[serde(default)]
    pub skipped: Option<String>,
    #[serde(default)]
    pub task: Option<u32>,
    #[serde(default)]
    pub task_status: Option<Status>,
    #[serde(default)]
    pub evidence: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Routine {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    pub time: String,
    #[serde(default)]
    pub weekdays: Vec<u8>,
    pub every_weeks: u8,
    #[serde(default)]
    pub paused_at: Option<String>,
    #[serde(default)]
    pub asset_id: Option<String>,
    #[serde(default)]
    pub weight: String,
    #[serde(default)]
    pub agent_written: bool,
    pub assignee: String,
    #[serde(default)]
    pub assignee_kind: String,
    pub project: String,
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub completed: usize,
    #[serde(default)]
    pub since: Option<String>,
    #[serde(default)]
    pub recent: Vec<RoutineRun>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetOverview {
    #[serde(default)]
    pub products: Vec<ProductOverview>,
    #[serde(default)]
    pub latest_wins: Vec<Win>,
    #[serde(default)]
    pub pinned_wins: Vec<Win>,
    #[serde(default)]
    pub routines: Vec<Routine>,
    #[serde(default)]
    pub contacts: Vec<Asset>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapNode {
    pub id: String,
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub value: Option<u8>,
    #[serde(default)]
    pub effort: Option<u8>,
    #[serde(default)]
    pub confidence: Option<u8>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioMap {
    #[serde(default)]
    pub nodes: Vec<MapNode>,
    #[serde(default)]
    pub edges: Vec<PortfolioLink>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetProjectRef {
    pub slug: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetTaskRef {
    pub num: u32,
    pub title: String,
    pub status: Status,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetDetail {
    pub id: String,
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub status: Option<String>,
    pub value: u8,
    pub effort: u8,
    pub confidence: u8,
    #[serde(default)]
    pub relationship: Option<String>,
    #[serde(default)]
    pub use_for: Option<String>,
    #[serde(default)]
    pub last_contact: Option<String>,
    #[serde(default)]
    pub expected_effect: Option<String>,
    #[serde(default)]
    pub archived_at: Option<String>,
    #[serde(default)]
    pub agent_written: bool,
    #[serde(default)]
    pub links: Vec<PortfolioLink>,
    #[serde(default)]
    pub wins: Vec<Win>,
    #[serde(default)]
    pub metrics: Vec<AssetMetric>,
    #[serde(default)]
    pub open_tasks: Vec<AssetTaskRef>,
    #[serde(default)]
    pub routines: Vec<Routine>,
    #[serde(default)]
    pub project: Option<AssetProjectRef>,
}

#[derive(Clone, Debug)]
pub struct ProjectAssetSummary {
    pub id: String,
    pub kind: String,
    pub status: Option<String>,
    pub title: String,
    pub latest_metric: Option<AssetMetric>,
    pub newest_win: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssePage {
    Overview,
    Map,
    List {
        kind: String,
        status: Option<String>,
        query: Option<String>,
    },
    Detail(String),
    Wins {
        kind: Option<String>,
        of: Option<String>,
    },
    Routines(Option<String>),
    RoutineRuns(String),
    ProjectAssets(String),
}

#[derive(Clone, Debug)]
pub enum AsseLoaded {
    Overview(AssetOverview),
    Map(PortfolioMap),
    List(Vec<Asset>),
    Detail(Box<AssetDetail>),
    Wins(Vec<Win>),
    Routines(Vec<Routine>),
    RoutineRuns(Vec<RoutineRun>),
    ProjectAssets(Vec<ProjectAssetSummary>),
}

#[derive(Clone, Debug)]
pub enum AsseEdit {
    CreateAsset { kind: String, title: String },
    UpdateAsset(Value),
    RateAsset { id: String, value: Option<u8>, effort: Option<u8>, confidence: Option<u8> },
    ArchiveAsset(String),
    AddMetric { id: String, label: String, value: f64, at: Option<String> },
    AddLink { from: String, to: String, label: String, note: String },
    RemoveLink(String),
    AddWin(Value),
    UpdateWin(Value),
    RemoveWin(String),
    CreateRoutine(Value),
    UpdateRoutine(Value),
    PauseRoutine(String),
    ResumeRoutine(String),
    RunRoutine(String),
    RemoveRoutine(String),
}

pub fn category_label(kind: &str) -> &'static str {
    match kind {
        "produkt" => messages::labels_side_product(),
        "kontakt" => messages::desktop_asse_contact(),
        "hebel" => messages::desktop_asse_lever(),
        _ => messages::desktop_asse_ace(),
    }
}

pub fn node_kind_label(kind: &str) -> &'static str {
    match kind {
        "produkt" => messages::labels_side_product(),
        "kontakt" => messages::desktop_asse_contact(),
        "hebel" => messages::desktop_asse_lever(),
        "project" => messages::labels_field_project(),
        "idea" => messages::desktop_asse_idea(),
        _ => messages::desktop_asse_record(),
    }
}

pub fn asset_state_label(state: &str) -> &'static str {
    match state {
        "aktiv" => messages::desktop_asse_active(),
        "läuft von selbst" => messages::desktop_asse_self_running(), // i18n-ignore: stored state key
        "geparkt" => messages::desktop_asse_parked(),
        "eingestellt" => messages::desktop_asse_discontinued(),
        "idee" => messages::desktop_asse_idea(),
        "läuft" => messages::desktop_asse_running(), // i18n-ignore: stored state key
        "automatisiert" => messages::desktop_asse_automated(),
        "beendet" => messages::desktop_asse_finished(),
        _ => "",
    }
}

pub fn states_for_kind(kind: &str) -> &'static [&'static str] {
    match kind {
        "produkt" => &["aktiv", "läuft von selbst", "geparkt", "eingestellt"], // i18n-ignore: stored state keys
        "hebel" => &["idee", "läuft", "automatisiert", "beendet"], // i18n-ignore: stored state keys
        _ => &[],
    }
}

pub fn win_kinds() -> [(&'static str, &'static str); 6] {
    [
    ("zahlender-kunde", messages::desktop_asse_paying_client()),
    ("lob", messages::desktop_asse_quote()),
    ("launch", messages::desktop_asse_launch()),
    ("abschluss", messages::desktop_asse_close_deal()),
    ("zahl", messages::desktop_asse_figure()),
    ("meilenstein", messages::desktop_asse_milestone()),
    ]
}

pub fn win_kind_label(kind: &str) -> &'static str {
    win_kinds()
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or(messages::desktop_asse_milestone(), |(_, label)| *label)
}

pub fn routine_weight_label(weight: &str) -> &'static str {
    match weight {
        "big" => messages::labels_weight_big(),
        "hard" => messages::desktop_asse_challenging(),
        _ => messages::desktop_asse_easy(),
    }
}

pub fn skip_label(reason: &str) -> &'static str {
    match reason {
        "reverted" => messages::desktop_asse_reverted(),
        "previous-open" => messages::desktop_asse_skipped_open(),
        "unavailable" => messages::desktop_asse_skipped_unavailable(),
        _ => messages::desktop_asse_skipped(),
    }
}

/// Schedule wording matching `apps/web/src/asse/Routines.tsx`.
pub fn format_schedule(routine: &Routine) -> String {
    let all_days = routine.weekdays.len() == 7;
    let days = if all_days {
        messages::desktop_asse_daily().to_string()
    } else {
        (0..7)
            .filter(|index| routine.weekdays.contains(&((*index + 1) as u8)))
            .map(crate::i18n::short_weekday)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let interval = if routine.every_weeks <= 1 {
        String::new()
    } else {
        messages::desktop_asse_schedule_interval(routine.every_weeks)
    };
    let head = if all_days && !interval.is_empty() {
        messages::desktop_asse_each_day_of_week()
    } else {
        &days
    };
    messages::desktop_asse_schedule(head, interval, &routine.time)
}

/// Format numbers as `Intl.NumberFormat("de-DE", { maximumFractionDigits: 2 })`.
pub fn format_number(value: f64) -> String {
    if !value.is_finite() {
        return "0".into();
    }
    let rounded = (value * 100.0).round() / 100.0;
    let negative = rounded < 0.0;
    let abs = rounded.abs();
    let int_part = abs.trunc() as u64;
    let frac = ((abs - int_part as f64) * 100.0).round() as u64;
    let (group_separator, decimal_separator) = match crate::i18n::lang() {
        crate::i18n::Lang::En => (',', '.'),
        crate::i18n::Lang::De => ('.', ','),
    };
    let int_str = int_part.to_string();
    let mut grouped = String::new();
    for (idx, ch) in int_str.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            grouped.push(group_separator);
        }
        grouped.push(ch);
    }
    let grouped: String = grouped.chars().rev().collect();
    let sign = if negative { "-" } else { "" };
    if frac == 0 {
        format!("{sign}{grouped}")
    } else if frac % 10 == 0 {
        format!("{sign}{grouped}{decimal_separator}{}", frac / 10)
    } else {
        format!("{sign}{grouped}{decimal_separator}{frac:02}")
    }
}

/// Format ISO date or timestamp as `12. Dez. 2026` (German short month, matching web).
pub fn format_day(raw: &str) -> String {
    let date = raw
        .get(..10)
        .and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        .or_else(|| parse_time(raw).map(|dt| dt.with_timezone(&chrono::Local).date_naive()));
    match date {
        Some(d) => {
            use chrono::Datelike;
            let month = if d.month() == 9 {
                messages::desktop_asse_september_short()
            } else {
                crate::i18n::short_month(d.month())
            };
            messages::desktop_dates_named_date(d.day(), month, d.year())
        }
        None => raw.to_string(),
    }
}

pub fn short_title(title: &str) -> String {
    title
        .split_whitespace()
        .take(2)
        .filter_map(|part| part.chars().next())
        .collect::<String>()
        .to_uppercase()
}

pub fn ref_for(id: &str) -> String {
    format!("asset:{id}")
}

impl Http {
    pub(super) fn load_asse(&self, page: &AssePage) -> Result<AsseLoaded> {
        Ok(match page {
            AssePage::Overview => AsseLoaded::Overview(self.call("asset.overview", json!({}))?),
            AssePage::Map => AsseLoaded::Map(self.call("asset.map", json!({}))?),
            AssePage::List { kind, status, query } => {
                let mut body = json!({ "kind": kind });
                if let Some(status) = status {
                    body["status"] = json!(status);
                }
                if let Some(query) = query.as_deref().filter(|q| !q.is_empty()) {
                    body["query"] = json!(query);
                }
                AsseLoaded::List(self.call("asset.list", body)?)
            }
            AssePage::Detail(id) => {
                AsseLoaded::Detail(Box::new(self.call("asset.get", json!({ "id": id }))?))
            }
            AssePage::Wins { kind, of } => {
                let mut body = json!({});
                if let Some(kind) = kind {
                    body["kind"] = json!(kind);
                }
                if let Some(of) = of {
                    body["of"] = json!(of);
                }
                AsseLoaded::Wins(self.call("win.list", body)?)
            }
            AssePage::Routines(asset_id) => {
                let mut body = json!({});
                if let Some(id) = asset_id {
                    body["assetId"] = json!(id);
                }
                AsseLoaded::Routines(self.call("routine.list", body)?)
            }
            AssePage::RoutineRuns(id) => {
                AsseLoaded::RoutineRuns(self.call("routine.runs", json!({ "id": id }))?)
            }
            AssePage::ProjectAssets(slug) => {
                let assets: Vec<Asset> = self.call("asset.list", json!({ "project": slug }))?;
                if assets.is_empty() {
                    return Ok(AsseLoaded::ProjectAssets(Vec::new()));
                }
                let start = Instant::now();
                let project_wins: Vec<Win> = self
                    .call_within(
                        self.client.post(format!("{}/api/v1/op/win.list", self.config.url)),
                        json!({ "of": format!("project:{slug}") }),
                        PROJECT_ASSET_ENRICH_BUDGET.saturating_sub(start.elapsed()),
                    )
                    .unwrap_or_default();
                let cards = enrich_project_assets(
                    assets,
                    &project_wins,
                    PROJECT_ASSET_ENRICH_MAX,
                    PROJECT_ASSET_ENRICH_BUDGET,
                    || start.elapsed(),
                    |id, remaining| {
                        self.call_within(self.client.post(format!("{}/api/v1/op/asset.get", self.config.url)), json!({ "id": id }), remaining)
                    },
                );
                AsseLoaded::ProjectAssets(cards)
            }
        })
    }

    /// `call` with a deadline; `request` is the operation's POST, its address built at the call.
    fn call_within<T: DeserializeOwned>(
        &self,
        request: reqwest::blocking::RequestBuilder,
        body: impl Serialize,
        timeout: Duration,
    ) -> Option<T> {
        #[derive(Deserialize)]
        struct Response<T> {
            ok: bool,
            data: Option<T>,
        }
        if timeout.is_zero() {
            return None;
        }
        let response = request
            .bearer_auth(&self.config.token)
            .timeout(timeout)
            .json(&body)
            .send()
            .ok()?;
        let reply = response.json::<Response<T>>().ok()?;
        reply.ok.then_some(reply.data).flatten()
    }

    pub(super) fn edit_asse(&self, edit: AsseEdit) -> Result<Outcome> {
        let (op, body) = match edit {
            AsseEdit::CreateAsset { kind, title } => {
                ("asset.create", json!({ "kind": kind, "title": title }))
            }
            AsseEdit::UpdateAsset(payload) => ("asset.update", payload),
            AsseEdit::RateAsset { id, value, effort, confidence } => {
                let mut body = json!({ "id": id });
                if let Some(v) = value {
                    body["value"] = json!(v);
                }
                if let Some(e) = effort {
                    body["effort"] = json!(e);
                }
                if let Some(c) = confidence {
                    body["confidence"] = json!(c);
                }
                ("asset.rate", body)
            }
            AsseEdit::ArchiveAsset(id) => ("asset.archive", json!({ "id": id })),
            AsseEdit::AddMetric { id, label, value, at } => {
                let mut body = json!({ "id": id, "label": label, "value": value });
                if let Some(at) = at.filter(|s| !s.is_empty()) {
                    body["at"] = json!(at);
                }
                ("asset.metric", body)
            }
            AsseEdit::AddLink { from, to, label, note } => (
                "link.add",
                json!({ "from": from, "to": to, "label": label, "note": note }),
            ),
            AsseEdit::RemoveLink(id) => ("link.remove", json!({ "id": id })),
            AsseEdit::AddWin(payload) => ("win.add", payload),
            AsseEdit::UpdateWin(payload) => ("win.update", payload),
            AsseEdit::RemoveWin(id) => ("win.remove", json!({ "id": id })),
            AsseEdit::CreateRoutine(payload) => ("routine.create", payload),
            AsseEdit::UpdateRoutine(payload) => ("routine.update", payload),
            AsseEdit::PauseRoutine(id) => ("routine.pause", json!({ "id": id })),
            AsseEdit::ResumeRoutine(id) => ("routine.resume", json!({ "id": id })),
            AsseEdit::RunRoutine(id) => ("routine.run", json!({ "id": id })),
            AsseEdit::RemoveRoutine(id) => ("routine.remove", json!({ "id": id })),
        };
        let (result, mut events) = self.send::<Value>(op, body)?;
        events.reverse();
        let suggested = result.get("suggestionId").is_some_and(|v| !v.is_null());
        let created_id = if op == "asset.create" {
            result.get("id").and_then(Value::as_str).map(str::to_string)
        } else {
            None
        };
        let created = if op == "routine.run" {
            result
                .get("task")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
        } else {
            None
        };
        Ok(Outcome {
            undo: Undo::events(events),
            created,
            created_id,
            suggested,
            ..Outcome::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_wording_matches_web() {
        let mut r = Routine {
            time: "09:15".into(),
            weekdays: vec![1, 2, 3, 4, 5, 6, 7],
            every_weeks: 1,
            ..Routine::default()
        };
        assert_eq!(format_schedule(&r), "Täglich · 09:15 Uhr");
        r.every_weeks = 2;
        assert_eq!(
            format_schedule(&r),
            "Jeden Tag der Startwoche · alle 2 Wochen · 09:15 Uhr"
        );
        r.weekdays = vec![1, 3, 5];
        r.every_weeks = 1;
        assert_eq!(format_schedule(&r), "Mo, Mi, Fr · 09:15 Uhr");
        r.every_weeks = 3;
        assert_eq!(format_schedule(&r), "Mo, Mi, Fr · alle 3 Wochen · 09:15 Uhr");
    }

    #[test]
    fn formats_german_numbers_and_dates() {
        assert_eq!(format_number(1200.0), "1.200");
        assert_eq!(format_number(12.5), "12,5");
        assert_eq!(format_number(3.25), "3,25");
        assert_eq!(format_number(-42.10), "-42,1");
        assert_eq!(format_day("2026-12-08"), "8. Dez. 2026");
        assert_eq!(short_title("Marla Eibensteg"), "ME");
    }

    #[test]
    fn deserializes_overview_and_detail_payloads() {
        let overview: AssetOverview = serde_json::from_value(json!({
            "products": [{
                "id": "a1", "title": "Glasurfächer", "kind": "produkt",
                "status": "aktiv", "summary": "Kurz", "tags": ["demo"],
                "value": 5, "effort": 3, "confidence": 5, "project": "farnquadrat",
                "agentWritten": false,
                "latest": { "id": "m1", "assetId": "a1", "label": "Bühnen", "value": 12.0, "at": "2026-12-08", "agentWritten": false },
                "trend": 4.0
            }],
            "latestWins": [{
                "id": "w1", "sentence": "Zwölf Bühnen proben.", "kind": "zahlender-kunde",
                "at": "2026-12-07", "contactId": null, "contact": null, "of": "asset:a1",
                "pinned": true, "agentWritten": false, "evidence": null, "sourceId": null
            }],
            "pinnedWins": [],
            "routines": [{
                "id": "r1", "title": "Werkstatttipp", "body": "Text", "time": "09:15",
                "weekdays": [1,2,3,4,5], "everyWeeks": 1, "pausedAt": null, "assetId": "a2",
                "weight": "easy", "agentWritten": false, "assignee": "claude-toni",
                "assigneeKind": "agent", "project": "farnquadrat", "total": 2, "completed": 1,
                "since": "2026-12-01T08:00:00Z",
                "recent": [{ "id": "rr1", "at": "2026-12-07T09:15:00Z", "scheduledOn": "2026-12-07", "skipped": null, "task": 48, "taskStatus": "done", "evidence": "Erledigt." }]
            }],
            "contacts": []
        })).unwrap();
        assert_eq!(overview.products[0].trend, Some(4.0));
        assert_eq!(overview.routines[0].recent[0].task, Some(48));
    }

    #[test]
    fn project_asset_enrichment_bounds_request_count_and_time_budget() {
        let make_assets = |n: usize| -> Vec<Asset> {
            (0..n)
                .map(|i| Asset {
                    id: format!("a-{i}"),
                    kind: "produkt".into(),
                    status: Some("aktiv".into()),
                    title: format!("Produkt {i}"),
                    ..Default::default()
                })
                .collect()
        };
        let win = Win {
            id: "w-proj".into(),
            sentence: "Projekt-Erfolg".into(),
            kind: "meilenstein".into(),
            at: "2026-12-01".into(),
            ..Default::default()
        };

        let mut calls = 0usize;
        let cards = enrich_project_assets(
            make_assets(7),
            std::slice::from_ref(&win),
            PROJECT_ASSET_ENRICH_MAX,
            Duration::from_secs(5),
            || Duration::from_millis(10),
            |id, _| {
                calls += 1;
                Some(AssetDetail {
                    id: id.into(),
                    kind: "produkt".into(),
                    status: Some("aktiv".into()),
                    title: format!("Detail {id}"),
                    metrics: vec![AssetMetric {
                        id: "m-1".into(),
                        label: "Bühnen".into(),
                        value: 12.0,
                        at: "2026-12-08".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                })
            },
        );
        assert_eq!(calls, PROJECT_ASSET_ENRICH_MAX);
        assert_eq!(cards.len(), 7);
        assert!(cards[0].latest_metric.is_some());
        assert!(cards[PROJECT_ASSET_ENRICH_MAX].latest_metric.is_none());
        assert_eq!(
            cards[PROJECT_ASSET_ENRICH_MAX].newest_win.as_deref(),
            Some("Projekt-Erfolg")
        );

        let clock_ms = std::cell::Cell::new(0u64);
        let mut timed_calls = 0usize;
        let cards = enrich_project_assets(
            make_assets(6),
            std::slice::from_ref(&win),
            PROJECT_ASSET_ENRICH_MAX,
            Duration::from_millis(1500),
            || Duration::from_millis(clock_ms.get()),
            |id, remaining| {
                assert!(remaining > Duration::ZERO);
                timed_calls += 1;
                clock_ms.set(clock_ms.get() + 800);
                Some(AssetDetail {
                    id: id.into(),
                    kind: "produkt".into(),
                    title: format!("Detail {id}"),
                    ..Default::default()
                })
            },
        );
        assert_eq!(timed_calls, 2);
        assert_eq!(cards.len(), 6);
    }

    #[test]
    #[ignore = "exercises every Asse op against a live local server (ZACK_URL + ZACK_TOKEN)"]
    fn live_server_asse_round_trip() {
        let url = std::env::var("ZACK_URL").expect("ZACK_URL");
        let token = std::env::var("ZACK_TOKEN").expect("ZACK_TOKEN");
        let mut http = Http::new(Config { url, token, id: "live-test".into(), app: false }).unwrap();

        // 1. Read seeded data through every read Page
        let Loaded::Asse(AsseLoaded::Overview(ov)) = http.load(&Page::Asse(AssePage::Overview)).unwrap() else { panic!("overview") };
        assert!(!ov.products.is_empty());
        let Loaded::Asse(AsseLoaded::Map(map)) = http.load(&Page::Asse(AssePage::Map)).unwrap() else { panic!("map") };
        assert!(!map.nodes.is_empty());
        let Loaded::Asse(AsseLoaded::ProjectAssets(pa)) = http.load(&Page::Asse(AssePage::ProjectAssets("farnquadrat".into()))).unwrap() else { panic!("project assets") };
        assert!(!pa.is_empty());

        // 2. asset.create, asset.update, asset.rate, asset.metric, asset.get, asset.list
        let created = http.edit(Edit::Asse(AsseEdit::CreateAsset {
            kind: "produkt".into(),
            title: "Live-Prüfprodukt".into(),
        })).unwrap();
        let prod_id = created.created_id.expect("created product id");
        http.edit(Edit::Asse(AsseEdit::UpdateAsset(json!({
            "id": prod_id,
            "title": "Live-Prüfprodukt Neu",
            "summary": "Kurzbeschreibung für den Live-Test",
            "notes": "### Notiz\n\nAlles geprüft.",
            "tags": ["live-test"],
            "status": "läuft von selbst",
            "value": 4,
            "effort": 2,
            "confidence": 5,
            "project": "farnquadrat",
        })))).unwrap();
        http.edit(Edit::Asse(AsseEdit::RateAsset {
            id: prod_id.clone(),
            value: Some(5),
            effort: Some(1),
            confidence: Some(5),
        })).unwrap();
        http.edit(Edit::Asse(AsseEdit::AddMetric {
            id: prod_id.clone(),
            label: "Prüfzahl".into(),
            value: 19.5,
            at: Some("2026-12-08".into()),
        })).unwrap();
        let Loaded::Asse(AsseLoaded::Detail(detail)) = http.load(&Page::Asse(AssePage::Detail(prod_id.clone()))).unwrap() else { panic!("detail") };
        assert_eq!(detail.title, "Live-Prüfprodukt Neu");
        assert_eq!(detail.value, 5);
        assert_eq!(detail.metrics.len(), 1);
        assert_eq!(detail.metrics[0].value, 19.5);
        let Loaded::Asse(AsseLoaded::List(found)) = http.load(&Page::Asse(AssePage::List {
            kind: "produkt".into(),
            status: Some("läuft von selbst".into()),
            query: Some("Live-Prüfprodukt".into()),
        })).unwrap() else { panic!("list") };
        assert!(found.iter().any(|a| a.id == prod_id));

        // 3. link.add, link.remove
        http.edit(Edit::Asse(AsseEdit::AddLink {
            from: ref_for(&prod_id),
            to: "project:farnquadrat".into(),
            label: "prüft Verbindung".into(),
            note: "Live-Notiz".into(),
        })).unwrap();
        let Loaded::Asse(AsseLoaded::Detail(detail)) = http.load(&Page::Asse(AssePage::Detail(prod_id.clone()))).unwrap() else { panic!("detail links") };
        let link_id = detail.links.iter().find(|l| l.label == "prüft Verbindung").expect("added link").id.clone();
        http.edit(Edit::Asse(AsseEdit::RemoveLink(link_id))).unwrap();

        // 4. win.add, win.list, win.update, win.remove
        http.edit(Edit::Asse(AsseEdit::AddWin(json!({
            "sentence": "Live-Erfolg wurde erfolgreich gespeichert.",
            "kind": "meilenstein",
            "of": ref_for(&prod_id),
            "at": "2026-12-08",
        })))).unwrap();
        let Loaded::Asse(AsseLoaded::Wins(wins)) = http.load(&Page::Asse(AssePage::Wins {
            kind: Some("meilenstein".into()),
            of: Some(ref_for(&prod_id)),
        })).unwrap() else { panic!("wins") };
        let win_id = wins.iter().find(|w| w.sentence.contains("Live-Erfolg")).expect("added win").id.clone();
        http.edit(Edit::Asse(AsseEdit::UpdateWin(json!({
            "id": win_id,
            "pinned": true,
            "sentence": "Live-Erfolg wurde aktualisiert.",
        })))).unwrap();
        http.edit(Edit::Asse(AsseEdit::RemoveWin(win_id))).unwrap();

        // 5. routine.create, routine.list, routine.update, routine.pause, routine.resume, routine.run, routine.runs, routine.remove
        let lever_id = http.edit(Edit::Asse(AsseEdit::CreateAsset {
            kind: "hebel".into(),
            title: "Live-Prüfhebel".into(),
        })).unwrap().created_id.expect("lever id");
        let me = http.snapshot().unwrap().me.handle;
        http.edit(Edit::Asse(AsseEdit::CreateRoutine(json!({
            "title": "Live-Prüfroutine",
            "body": "Wöchentlicher Check.",
            "project": "farnquadrat",
            "assignee": me,
            "weight": "easy",
            "time": "09:30",
            "everyWeeks": 2,
            "weekdays": [1, 4],
            "assetId": lever_id,
        })))).unwrap();
        let Loaded::Asse(AsseLoaded::Routines(routines)) = http.load(&Page::Asse(AssePage::Routines(Some(lever_id.clone())))).unwrap() else { panic!("routines") };
        let routine_id = routines.iter().find(|r| r.title == "Live-Prüfroutine").expect("created routine").id.clone();
        http.edit(Edit::Asse(AsseEdit::UpdateRoutine(json!({
            "id": routine_id,
            "title": "Live-Prüfroutine Neu",
            "time": "10:15",
        })))).unwrap();
        http.edit(Edit::Asse(AsseEdit::PauseRoutine(routine_id.clone()))).unwrap();
        http.edit(Edit::Asse(AsseEdit::ResumeRoutine(routine_id.clone()))).unwrap();
        let ran = http.edit(Edit::Asse(AsseEdit::RunRoutine(routine_id.clone()))).unwrap();
        assert!(ran.created.is_some(), "routine.run should create a task");
        let Loaded::Asse(AsseLoaded::RoutineRuns(runs)) = http.load(&Page::Asse(AssePage::RoutineRuns(routine_id.clone()))).unwrap() else { panic!("runs") };
        assert!(!runs.is_empty());
        http.edit(Edit::Asse(AsseEdit::RemoveRoutine(routine_id))).unwrap();

        // 6. asset.archive (cleanup)
        http.edit(Edit::Asse(AsseEdit::ArchiveAsset(prod_id))).unwrap();
        http.edit(Edit::Asse(AsseEdit::ArchiveAsset(lever_id))).unwrap();
    }
}
