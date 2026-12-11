use super::*;
use crate::i18n::messages;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct CapabilityProfile {
    pub description: String,
    pub tags: Vec<String>,
    pub allowed: Vec<String>,
}

pub const AUTONOMY: [(&str, fn() -> &'static str); 3] = [
    ("self", messages::desktop_agents_api_autonomy_all),
    ("safe", messages::desktop_agents_api_autonomy_safe),
    ("approval", messages::desktop_agents_api_autonomy_approval),
];

pub const ACTION_KINDS: [(&str, fn() -> &'static str); 5] = [
    ("move-money", messages::desktop_agents_api_move_money),
    ("send-external", messages::desktop_agents_api_send_external),
    ("delete", messages::desktop_agents_api_delete),
    ("other", messages::desktop_agents_api_other_irreversible),
    ("run-task", messages::desktop_agents_api_runner_tasks),
];

pub fn action_mode<'a>(actor: &'a Actor, preset: &str, action: &str) -> &'a str {
    let saved = actor.action_policy.as_ref().and_then(|policy| policy.get(action)).map(String::as_str);
    if saved == Some("never") {
        "never"
    } else if preset == "approval" {
        "approval"
    } else {
        saved.unwrap_or(match (preset, action) {
            ("self", _) => "self",
            (_, "move-money") => "never",
            (_, "delete") => "approval",
            _ => "self",
        })
    }
}

pub fn valid_handle(handle: &str) -> bool {
    !handle.is_empty()
        && handle.len() <= 80
        && handle.as_bytes()[0].is_ascii_alphanumeric()
        && handle
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

pub fn typed_handle(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| if c.is_whitespace() { '-' } else { c })
        .collect()
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Token {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub last_used_at: Option<String>,
}

/// What an agent connection may do (`packages/core/src/access.ts`), lowest first.
pub const ACCESS_LEVELS: [&str; 3] = ["read", "work", "admin"];

/// (title, detail, short) per level, worded as on the web's Agents page.
pub fn access_label(level: &str) -> (&'static str, &'static str, &'static str) {
    match level {
        "read" => (messages::desktop_agents_api_read_only(), messages::desktop_agents_api_read_only_detail(), messages::desktop_agents_api_read_short()),
        "admin" => (
            messages::desktop_agents_api_admin(),
            messages::desktop_agents_api_admin_detail(),
            messages::desktop_agents_api_admin_short(),
        ),
        _ => (
            messages::desktop_agents_api_work(),
            messages::desktop_agents_api_work_detail(),
            messages::desktop_agents_api_work(),
        ),
    }
}

/// An agent of mine an approval may reconnect instead of making a new one.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct RequestAgent {
    pub handle: String,
    #[serde(default)]
    pub name: String,
}

/// What an agent asks for (`connection.request`), with the approval page's preselection.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectRequest {
    pub client_name: Option<String>,
    pub verified_host: Option<String>,
    pub requested_at: Option<String>,
    pub ip: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub suggested_name: String,
    #[serde(default)]
    pub agents: Vec<RequestAgent>,
    pub current_agent: Option<String>,
    pub replacement_agent: Option<String>,
    #[serde(default)]
    pub access: String,
    pub days: Option<u32>,
}

/// The approval page's durations, worded as on the web.
pub const SPANS: [(Option<u32>, fn() -> &'static str); 4] = [
    (Some(1), messages::desktop_agents_api_one_day),
    (Some(30), messages::desktop_agents_api_thirty_days),
    (Some(90), messages::desktop_agents_api_ninety_days),
    (None, messages::desktop_agents_api_no_expiry),
];

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Decided {
    pub decision: String,
    pub agent: Option<RequestAgent>,
}

/// What an agents write hands back beyond "done".
#[derive(Clone, Debug)]
pub enum AgentsReply {
    Decided(Decided),
}

/// Suggestions for what an agent can do from one machine (free text otherwise).
pub const SUGGESTED_CAPABILITIES: [(&str, fn(crate::i18n::Lang) -> &'static str); 5] = [
    ("Shell", messages::desktop_agents_api_shell_capability_in), // i18n-ignore: existing suggestion ID
    ("Browser mit deinen Logins", messages::desktop_agents_api_browser_capability_in), // i18n-ignore: existing suggestion ID
    ("Computer bedienen", messages::desktop_agents_api_computer_capability_in), // i18n-ignore: existing suggestion ID
    ("E-Mails senden", messages::desktop_agents_api_email_capability_in), // i18n-ignore: existing suggestion ID
    ("Code schreiben und testen", messages::desktop_agents_api_coding_capability_in), // i18n-ignore: existing suggestion ID
];
/// A capability as the reader sees it: a suggestion's id in their words, anything typed as is.
pub fn capability_caption(item: &str, language: crate::i18n::Lang) -> &str {
    SUGGESTED_CAPABILITIES.iter().find(|(id, _)| *id == item).map_or(item, |(_, caption)| caption(language))
}

/// The suggestions not chosen yet: the id that is saved (as the web saves it), and its caption.
pub fn open_suggestions(items: &[String], language: crate::i18n::Lang) -> Vec<(&'static str, &'static str)> {
    SUGGESTED_CAPABILITIES.iter().filter(|(id, _)| !items.iter().any(|item| item == id)).map(|(id, caption)| (*id, caption(language))).collect()
}
pub const CAPABILITY_ITEMS: usize = 12;
pub const CAPABILITY_LENGTH: usize = 80;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessSession {
    #[serde(default)]
    pub session: String,
    pub task_num: Option<u64>,
    pub harness: String,
    pub machine: String,
    pub state: String,
    pub last_seen: String,
    #[serde(default)]
    pub wakes: Vec<SessionWake>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWake {
    pub at: String,
    pub status: String,
    pub kind: String,
    pub reason_code: Option<String>,
    pub output_path: Option<String>,
}

/// One agent connection (`connection.list`): who, from where, since when, what it may do.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub id: String,
    pub agent: String,
    #[serde(default)]
    pub agent_name: String,
    #[serde(default)]
    pub owner: String,
    pub client: Option<String>,
    pub verified_host: Option<String>,
    pub access: Option<String>,
    pub created_at: String,
    pub last_used_at: Option<String>,
    pub expires_at: Option<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default = "anyone")]
    pub work_from: String,
    #[serde(default)]
    pub sessions: Vec<HarnessSession>,
    pub wake_status: Option<String>,
    pub wake_enabled: Option<bool>,
    pub agent_wake_enabled: Option<bool>,
    /// Per harness whether it runs Zack's hooks: "ready", "review" or "unknown", in the
    /// order the web shows them (the column is `jsonb`, which orders keys by length, then bytes).
    #[serde(default, deserialize_with = "ordered")]
    pub hooks: Vec<(String, String)>,
}

/// A JSON object's entries as sent, so lines appear in the web's order.
fn ordered<'de, D: serde::Deserializer<'de>>(from: D) -> std::result::Result<Vec<(String, String)>, D::Error> {
    struct Entries;
    impl<'de> serde::de::Visitor<'de> for Entries {
        type Value = Vec<(String, String)>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an object of strings") // i18n-ignore: deserialization diagnostic
        }
        fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<Self::Value, E> {
            Ok(Vec::new())
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> std::result::Result<Self::Value, M::Error> {
            let mut entries = Vec::new();
            while let Some((key, value)) = map.next_entry::<String, Option<String>>()? {
                if let Some(value) = value {
                    entries.push((key, value));
                }
            }
            entries.sort_by(|(a, _), (b, _)| (a.len(), a).cmp(&(b.len(), b)));
            Ok(entries)
        }
    }
    from.deserialize_any(Entries)
}

/// The harness names behind `hooks`, as `hookHarnesses` in packages/core/src/access.ts.
pub fn hook_harness(id: &str) -> &str {
    match id {
        "claude-code" => "Claude Code", // i18n-ignore: harness name
        "codex" => "Codex",
        "cursor" => "Cursor", // i18n-ignore: harness name
        "gemini" => "Gemini CLI", // i18n-ignore: harness name
        "antigravity" => "Antigravity", // i18n-ignore: harness name
        other => other,
    }
}

/// What a harness that does not run Zack's hooks yet needs from the person, as on the web.
pub fn hook_note(state: &str) -> Option<&'static str> {
    match state {
        "review" => Some(messages::desktop_agents_api_hooks_review()),
        "unknown" => Some(messages::desktop_agents_api_hooks_unknown()),
        _ => None,
    }
}

fn anyone() -> String {
    "anyone".into()
}

/// A machine a runner works on (`worker.list`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Worker {
    pub id: String,
    #[serde(default)]
    pub agent_id: String,
    #[serde(default)]
    pub handle: String,
    #[serde(default)]
    pub machine: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub harnesses: Vec<String>,
    #[serde(default)]
    pub capabilities: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub update_problems: Vec<String>,
    #[serde(default)]
    pub concurrency: i64,
    #[serde(default)]
    pub daily_cap: i64,
    #[serde(default)]
    pub allowed_directories: i64,
    #[serde(default)]
    pub online_since: String,
    #[serde(default)]
    pub last_seen: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub controls: bool,
    #[serde(default)]
    pub tasks: Vec<u32>,
}

/// Which agent, machine and harness runs a task (`worker.defaults`, a task's `runPreference`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunPreference {
    pub agent_id: String,
    pub worker_id: Option<String>,
    pub harness: String,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct WorkerDefaults {
    pub personal: Option<RunPreference>,
    pub workspace: Option<RunPreference>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Delivery {
    pub mode: String,
    pub destination: Option<String>,
    pub slack_user: Option<String>,
}

/// An agent's delivery (`worker.delivery-settings`): none means the runner.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct DeliverySetting {
    pub agent: String,
    pub delivery: Option<Delivery>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiTier {
    pub tier: String,
    pub label: String,
    pub name: String,
    #[serde(rename = "override")]
    pub pinned: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiJob {
    pub job: String,
    pub label: String,
    #[serde(default)]
    pub calls: i64,
    #[serde(default)]
    pub spent_usd: f64,
}

/// The owner's background AI (`ai.settings`): this month's spend, models, problem, budget.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSettings {
    pub budget_usd: f64,
    pub spent_usd: f64,
    #[serde(default)]
    pub state: String,
    pub problem: Option<String>,
    pub problem_code: Option<String>,
    #[serde(default)]
    pub tiers: Vec<AiTier>,
    #[serde(default)]
    pub jobs: Vec<AiJob>,
}

impl AiSettings {
    pub fn problem_text(&self) -> Option<&str> {
        self.problem_code
            .as_deref()
            .and_then(ai_problem_label)
            .or_else(|| self.problem.as_deref().map(localize_ai_problem))
    }
}

type AiProblemCopy = fn(crate::i18n::Lang) -> &'static str;

const AI_PROBLEMS: &[(&str, AiProblemCopy)] = &[
    ("budget", messages::server_errors_ai_budget_in),
    ("no_key", messages::server_errors_ai_no_key_in),
    ("invalid_key", messages::server_errors_ai_invalid_key_in),
    ("no_credit", messages::server_errors_ai_no_credit_in),
    ("outage", messages::server_errors_ai_outage_in),
    ("no_model", messages::server_errors_ai_no_model_in),
    ("refused", messages::server_errors_ai_refused_in),
    ("invalid_output", messages::server_errors_ai_invalid_output_in),
    ("failed", messages::server_errors_ai_failed_in),
];

pub fn ai_problem_label(code: &str) -> Option<&'static str> {
    AI_PROBLEMS.iter().find(|(id, _)| *id == code)
        .map(|(_, copy)| copy(crate::i18n::lang()))
}

/// Older observations and the meeting model expose the diagnostic instead of a code.
pub fn localize_ai_problem(problem: &str) -> &str {
    use crate::i18n::Lang;
    AI_PROBLEMS.iter()
        .find(|(_, copy)| problem == copy(Lang::De) || problem == copy(Lang::En))
        .map_or(problem, |(_, copy)| copy(crate::i18n::lang()))
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Invitation {
    pub id: String,
    pub email: String,
    pub invited_by: Option<String>,
    pub issued_at: String,
    #[serde(default)]
    pub delivery: String,
    #[serde(default)]
    pub expired: bool,
}

/// Open invitations and the language new ones default to (`invite.list`, owner only).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Invitations {
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub invitations: Vec<Invitation>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentsPage {
    Prompt(crate::i18n::Lang),
    Setup,
    Recent,
    Tokens(Option<String>),
    Connections,
    Workers,
    Defaults,
    Delivery,
    Ai,
    Invitations,
    /// `connection.request` for a code an agent showed.
    Request(String),
    /// `connection.request` for a browser authorization's signed query: shown, decided in the browser.
    Authorization(String),
    /// `run.output`: what a run retained.
    RunOutput(String),
}

#[derive(Clone, Debug)]
pub enum AgentsData {
    Prompt(String),
    Setup(String),
    Recent(Vec<HistoryEvent>),
    Tokens(Vec<Token>),
    Connections(Vec<Connection>),
    Workers(Vec<Worker>),
    Defaults(WorkerDefaults),
    Delivery(Vec<DeliverySetting>),
    Ai(AiSettings),
    Invitations(Invitations),
    Request(ConnectRequest),
    RunOutput(String),
}

#[derive(Clone, Debug)]
pub enum AgentsEdit {
    Autonomy(&'static str),
    ActionPolicy { agent: String, kind: &'static str, mode: &'static str },
    Capability { agent: String, profile: CapabilityProfile },
    Create { handle: String, name: String },
    Token { actor: Option<String>, name: String },
    Revoke { id: String },
    /// `connection.update`: one of access, capabilities or workFrom.
    Connection { id: String, change: Value },
    /// `connection.revoke`: one connection, or (None) all of mine.
    Disconnect(Option<String>),
    /// `worker.control`: ready, paused or disconnected.
    Worker { id: String, state: String },
    /// `worker.set-default`: personal or workspace; None clears it.
    Default { scope: String, selection: Option<Value> },
    /// `worker.delivery`: runner, webhook or slack.
    Delivery { agent: String, mode: String, destination: Option<String>, slack_user: Option<String> },
    /// `ai.settings` with a new monthly budget.
    AiBudget(f64),
    Invite { email: String, name: Option<String>, language: String },
    InviteResend(String),
    InviteWithdraw(String),
    /// `connection.decide` for a code an agent showed.
    Decide {
        code: String,
        approve: bool,
        agent: Option<String>,
        name: Option<String>,
        access: String,
        days: Option<u32>,
    },
}

/// Returned once by the write operation. Never included in the debug view of a response.
#[derive(Deserialize)]
pub struct FreshToken {
    pub token: String,
}

fn token_input(actor: &Option<String>) -> Value {
    actor
        .as_ref()
        .map_or_else(|| json!({}), |actor| json!({"actor": actor}))
}

impl Http {
    pub(super) fn load_agents(&self, page: &AgentsPage) -> Result<AgentsData> {
        let public = |path| {
            self.client
                .get(format!("{}{path}", self.config.url))
                .send()
                .and_then(reqwest::blocking::Response::error_for_status)
                .map_err(|_| ApiError::offline())
        };
        Ok(match page {
            AgentsPage::Prompt(language) => {
                let body: Value = self.client
                    .get(format!("{}/api/v1/onboarding.prompt", self.config.url))
                    .header(reqwest::header::ACCEPT_LANGUAGE, language.code())
                    .send()
                    .and_then(reqwest::blocking::Response::error_for_status)
                    .map_err(|_| ApiError::local(messages::desktop_api_unreachable()))?
                    .json()
                    .map_err(|_| ApiError::local(messages::desktop_agents_api_load_prompt_failed()))?;
                let prompt = body
                    .get("data")
                    .and_then(|d| d.get("prompt"))
                    .and_then(Value::as_str)
                    .filter(|_| body["ok"] == true)
                    .ok_or_else(|| ApiError::local(messages::desktop_agents_api_load_prompt_failed()))?;
                AgentsData::Prompt(prompt.into())
            }
            AgentsPage::Setup => AgentsData::Setup(
                public("/setup.md")?
                    .text()
                    .map_err(|_| ApiError::local(messages::desktop_agents_api_load_guide_failed()))?,
            ),
            AgentsPage::Recent => AgentsData::Recent(
                self.call("history.list", json!({"agentsOnly": true, "limit": 6}))?,
            ),
            AgentsPage::Tokens(actor) => {
                AgentsData::Tokens(self.call("token.list", token_input(actor))?)
            }
            AgentsPage::Connections => AgentsData::Connections(self.call("connection.list", json!({}))?),
            AgentsPage::Workers => AgentsData::Workers(self.call("worker.list", json!({}))?),
            AgentsPage::Defaults => AgentsData::Defaults(self.call("worker.defaults", json!({}))?),
            AgentsPage::Delivery => {
                AgentsData::Delivery(self.call("worker.delivery-settings", json!({}))?)
            }
            // Without input `ai.settings` only reads.
            AgentsPage::Ai => AgentsData::Ai(self.call("ai.settings", json!({}))?),
            AgentsPage::Invitations => AgentsData::Invitations(self.call("invite.list", json!({}))?),
            AgentsPage::Request(code) => {
                AgentsData::Request(self.call("connection.request", json!({"code": code}))?)
            }
            AgentsPage::Authorization(query) => AgentsData::Request(
                self.call("connection.request", json!({"authorization": query}))?,
            ),
            AgentsPage::RunOutput(id) => {
                #[derive(Deserialize)]
                struct Output {
                    output: Option<String>,
                }
                let Output { output } = self.call("run.output", json!({"id": id}))?;
                AgentsData::RunOutput(output.unwrap_or_default())
            }
        })
    }

    pub(super) fn edit_agents(&self, edit: AgentsEdit) -> Result<Outcome> {
        let mut outcome = Outcome::default();
        match edit {
            AgentsEdit::Autonomy(preset) => {
                self.write("agent.autonomy", json!({ "preset": preset }))?;
            }
            AgentsEdit::ActionPolicy { agent, kind, mode } => {
                self.write("agent.action-policy", json!({ "agent": agent, "actionKind": kind, "mode": mode }))?;
            }
            AgentsEdit::Capability { agent, profile } => {
                self.write("agent.profile", json!({
                    "agent": agent, "description": profile.description, "tags": profile.tags, "allowed": profile.allowed,
                }))?;
            }
            AgentsEdit::Create { handle, name } => {
                let mut body = json!({"handle": handle});
                if !name.is_empty() {
                    body["name"] = json!(name);
                }
                self.write("agent.create", body)?;
            }
            AgentsEdit::Token { actor, name } => {
                let mut body = token_input(&actor);
                body["name"] = json!(name);
                outcome.fresh_token = Some(self.call("token.create", body)?);
            }
            AgentsEdit::Revoke { id } => {
                self.write("token.revoke", json!({"id": id}))?;
            }
            AgentsEdit::Connection { id, mut change } => {
                change["id"] = json!(id);
                self.write("connection.update", change)?;
            }
            AgentsEdit::Disconnect(id) => {
                self.write(
                    "connection.revoke",
                    match id {
                        Some(id) => json!({"id": id}),
                        None => json!({"all": true}),
                    },
                )?;
            }
            AgentsEdit::Worker { id, state } => {
                self.write("worker.control", json!({"workerId": id, "state": state}))?;
            }
            AgentsEdit::Default { scope, selection } => {
                self.write("worker.set-default", json!({"scope": scope, "selection": selection}))?;
            }
            AgentsEdit::Delivery { agent, mode, destination, slack_user } => {
                let mut body = json!({"agent": agent, "mode": mode});
                if let Some(destination) = destination {
                    body["destination"] = json!(destination);
                }
                if let Some(user) = slack_user {
                    body["slackUser"] = json!(user);
                }
                self.write("worker.delivery", body)?;
            }
            AgentsEdit::AiBudget(budget) => {
                self.write("ai.settings", json!({"budgetUsd": budget}))?;
            }
            AgentsEdit::Invite { email, name, language } => {
                let mut body = json!({"email": email, "language": language});
                if let Some(name) = name {
                    body["name"] = json!(name);
                }
                self.write("invite.create", body)?;
            }
            AgentsEdit::InviteResend(email) => {
                self.write("invite.resend", json!({"email": email}))?;
            }
            AgentsEdit::InviteWithdraw(email) => {
                self.write("invite.withdraw", json!({"email": email}))?;
            }
            AgentsEdit::Decide { code, approve, agent, name, access, days } => {
                let mut body = json!({"code": code, "decision": if approve { "approve" } else { "decline" }});
                if approve {
                    body["access"] = json!(access);
                    body["days"] = json!(days);
                    match (agent, name) {
                        (Some(agent), _) => body["agent"] = json!(agent),
                        (None, Some(name)) => body["name"] = json!(name),
                        (None, None) => {}
                    }
                }
                outcome.agents = Some(AgentsReply::Decided(self.call("connection.decide", body)?));
            }
        }
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capability_suggestion_saves_its_id_and_shows_the_readers_words() {
        use crate::i18n::Lang;
        let browser = "Browser mit deinen Logins";
        let offered = open_suggestions(&[], Lang::En);
        assert!(offered.contains(&(browser, "Use the browser with your sign-ins")), "saved as the web saves it");
        let chosen = vec![browser.to_string(), "Eigene Notiz".to_string()];
        assert!(open_suggestions(&chosen, Lang::En).iter().all(|(id, _)| *id != browser));
        assert_eq!(capability_caption(browser, Lang::En), "Use the browser with your sign-ins");
        assert_eq!(capability_caption(browser, Lang::De), browser);
        assert_eq!(capability_caption("Eigene Notiz", Lang::En), "Eigene Notiz");
    }

    #[test]
    fn hooks_come_in_the_order_the_web_shows() {
        let row: Connection = serde_json::from_value(serde_json::json!({
            "id": "c", "agent": "a", "createdAt": "2026-12-09T08:00:00Z",
            "hooks": {"claude-code": "ready", "gemini": "unknown", "codex": "review", "cursor": null}
        }))
        .unwrap();
        assert_eq!(
            row.hooks,
            vec![("codex".into(), "review".into()), ("gemini".into(), "unknown".into()), ("claude-code".into(), "ready".into())]
        );
        assert_eq!(hook_harness("gemini"), "Gemini CLI");
        assert!(hook_note("ready").is_none());
        let none: Connection = serde_json::from_value(serde_json::json!({
            "id": "c", "agent": "a", "createdAt": "2026-12-09T08:00:00Z"
        }))
        .unwrap();
        assert!(none.hooks.is_empty());
    }
}
