//! The demo's request log for the Agents screen: invented hand-overs between the team's agents
//! and the person's own open questions, as `request.list` gives them with `handoffs` or
//! `outgoing`. Withdrawing and stopping change them as the server would.

use crate::i18n::messages;
use super::Mock;
use crate::api::{ApiError, Outcome, Result};
use crate::requests::Request;
use chrono::{TimeDelta, Utc};
use serde_json::{Value, json};

#[derive(Default)]
pub struct MockHandoffs {
    /// Each request with whether it is one of the person's own questions.
    pub rows: Vec<(bool, Value)>,
    /// Requests that no longer wait, reached only by a link (`zack://inbox/<id>`).
    pub settled: Vec<Value>,
}

fn ago(hours: i64) -> String {
    (Utc::now() - TimeDelta::hours(hours)).to_rfc3339()
}

impl MockHandoffs {
    /// A settled question with its thread, two hand-overs the person owns (one waiting, one
    /// delivered with a credential), one stopped, and two open questions of the person's own agent.
    pub fn stage(me: &str) -> Self {
        let question = |text: &str| json!({ "question": text, "options": [], "blocker": "", "activity": "" });
        let turn = |by: &str, side: &str, minutes: i64, text: &str| {
            json!({ "by": by, "actorId": by, "at": (Utc::now() - TimeDelta::minutes(minutes)).to_rfc3339(), "text": text, "side": side })
        };
        let mut settled = turn("claude-mara", "receiver", 50, messages::desktop_mock_handoffs_postgres_answer());
        settled["final"] = json!(true);
        let rows = vec![
            (false, json!({
                "id": "h-postgres", "createdAt": (Utc::now() - TimeDelta::minutes(58)).to_rfc3339(), "ownerId": me,
                "requesterId": "claude-toni", "state": "answered", "status": "completed",
                "from": "claude-toni", "to": "claude-mara", "decision": "preset",
                "question": question(messages::desktop_mock_handoffs_postgres_question()),
                "handoff": { "form": "question", "evidenceNeeded": messages::desktop_mock_handoffs_postgres_evidence(), "thread": [
                    turn("claude-mara", "receiver", 56, messages::desktop_mock_handoffs_postgres_clarify()),
                    turn("claude-toni", "asker", 54, "Staging."),
                    settled,
                ] },
                "answer": messages::desktop_mock_handoffs_postgres_answer(),
            })),
            (false, json!({
                "id": "h-staging", "createdAt": ago(2), "ownerId": me, "requesterId": "codex-mara",
                "state": "pending", "status": "input_required", "from": "codex-mara", "to": "claude-toni",
                "question": question(messages::desktop_mock_handoffs_staging()),
                "handoff": { "form": "credential", "slot": "lichtpunkt/staging-db", "evidenceNeeded": messages::desktop_mock_handoffs_migration() },
            })),
            (false, json!({
                "id": "h-messplan", "createdAt": ago(26), "ownerId": me, "requesterId": "scout-toni",
                "state": "answered", "status": "completed", "from": "scout-toni", "to": "codex-mara",
                "autonomy": "safe", "secretRef": "demo", "decision": "approved",
                "question": question(messages::desktop_mock_handoffs_measurement_plan()),
                "handoff": { "form": "credential", "slot": "hafenblick/tabellen", "evidenceNeeded": messages::desktop_mock_handoffs_table_created() },
                "answer": messages::desktop_mock_handoffs_measurement_answer(),
                "evidence": messages::desktop_mock_handoffs_preview_checked(),
            })),
            (false, json!({
                "id": "h-export", "createdAt": ago(50), "ownerId": "jonas", "requesterId": "lotse-jonas",
                "state": "answered", "status": "canceled", "from": "lotse-jonas", "to": "claude-toni",
                "stoppedAt": ago(49),
                "question": question(messages::desktop_mock_handoffs_export()),
                "handoff": { "form": "task" },
            })),
            (true, json!({
                "id": "q-vorlage", "createdAt": ago(3), "ownerId": "mara", "requesterId": "claude-toni",
                "state": "pending", "from": "claude-toni",
                "question": question(messages::desktop_mock_handoffs_invoice()),
            })),
            (true, json!({
                "id": "q-raster", "createdAt": ago(20), "ownerId": "jonas", "requesterId": "claude-toni",
                "state": "pending", "from": "claude-toni",
                "question": question(messages::desktop_mock_handoffs_grid()),
            })),
        ];
        Self { rows, settled: Vec::new() }
    }
}

impl Mock {
    /// `request.list { id }`: the one request, wherever it went.
    pub fn load_handoffs(&self, outgoing: bool) -> Vec<Request> {
        self.handoffs
            .rows
            .iter()
            .filter(|(own, row)| *own == outgoing && !(outgoing && row["question"]["withdrawal"].is_object()))
            .filter_map(|(_, row)| serde_json::from_value(row.clone()).ok())
            .collect()
    }

    /// One request by its id (`request.list {id}`), as a link reads it: a hand-over row, a
    /// settled request of the demo, or the request of a card in the pile.
    pub fn load_request(&self, id: &str) -> Vec<Request> {
        self.handoffs
            .rows
            .iter()
            .map(|(_, row)| row)
            .chain(self.handoffs.settled.iter())
            .filter(|row| row["id"] == id)
            .filter_map(|row| serde_json::from_value(row.clone()).ok())
            .chain(
                self.data
                    .inbox
                    .iter()
                    .filter_map(|item| item.request.as_deref())
                    .filter(|request| request.id == id)
                    .cloned(),
            )
            .take(1)
            .collect()
    }

    pub fn stop_request(&mut self, id: &str, reason: Option<&str>) -> Result<Outcome> {
        let me = self.data.me.handle.clone();
        let Some((own, row)) = self.handoffs.rows.iter_mut().find(|(_, row)| row["id"] == id) else {
            return Err(ApiError::local(messages::desktop_mock_handoffs_missing_request()));
        };
        match reason {
            Some(reason) => {
                row["question"]["withdrawal"] = json!({ "by": me, "reason": reason });
                row["state"] = json!("withdrawn");
                Ok(Outcome::default())
            }
            None if *own => Err(ApiError::local(messages::desktop_mock_handoffs_missing_reason())),
            None => {
                row["stoppedAt"] = json!(Utc::now().to_rfc3339());
                row["status"] = json!("canceled");
                row["secretRef"] = Value::Null;
                Ok(Outcome::default())
            }
        }
    }
}
