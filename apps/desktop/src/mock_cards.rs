//! What the server stamps on every `inbox.list` row, for the mock: its `card` and `role`
//! (`packages/core/src/inbox-cards.ts`: `inboxCardKey`, `inboxRowRole`, `groupBursts`). The
//! desktop itself never decides this; only the mock has to, because it is its own server.

use crate::api::{InboxItem, InboxKind, Role, Snapshot, parse_time};
use crate::requests::{self, Reply, RequestState};

/// Bursts: no gap longer than this between two drafts of one stream…
const GAP_MINUTES: i64 = 20;
/// …and no stream longer than this in all.
const SPAN_HOURS: i64 = 2;

/// Stamps every row that has no card yet, then groups bursts, as `listInbox` does.
pub fn stamp(data: &Snapshot, rows: Vec<InboxItem>) -> Vec<InboxItem> {
    let rows: Vec<InboxItem> = rows
        .into_iter()
        .map(|mut row| {
            if row.card.is_empty() {
                row.card = card_key(&row);
                row.role = role(&row, data);
            }
            row
        })
        .collect();
    group_bursts(rows)
}

fn card_key(row: &InboxItem) -> String {
    use InboxKind::*;
    let task = row.task.as_ref().map(|t| t.id.as_str());
    match (row.kind, &row.request, task) {
        (MemoryDigest, ..) => format!("memory_digest:{}", row.id),
        (AgentConnected, ..) => format!("agent_connected:{}", row.id),
        (KeyEnded, ..) => format!("key_ended:{}", row.id),
        (DocChange, ..) => format!("doc_change:{}", row.id),
        (Notice, ..) => format!("notice:{}", row.id),
        (Meeting, ..) => format!("meeting:{}", row.meeting.as_ref().map_or(row.id.as_str(), |m| m.id.as_str())),
        (_, Some(request), _) => format!("request:{}", request.id),
        (Suggestion | Mention, _, Some(_)) => {
            format!("{}:{}", row.kind_name_or_default(), row.comment_id.as_deref().unwrap_or(&row.id))
        }
        (Assigned | Answer | Draft | Approval | Expiry, _, Some(task)) => format!("task:{task}"),
        (TimeSubmitted | TimeRejected | TimeReminder | TimeRunaway | TimeBudget, ..) => format!("time:{}", row.id),
        _ => format!("item:{}", row.id),
    }
}

fn role(row: &InboxItem, data: &Snapshot) -> Role {
    use InboxKind::*;
    let record = |is: bool| if is { Role::Record } else { Role::Blocker };
    if row.action.as_deref() == Some("withdrawn") {
        return Role::Record;
    }
    match row.kind {
        AgentConnected | KeyEnded | DocChange | Notice | Unknown => Role::Record,
        // Waits while Zack asks whether to read it or proposals are open; else a record.
        Meeting => record(!row.meeting.as_ref().is_some_and(|m| m.asking() || m.open() > 0)),
        MemoryDigest => record(row.digest.as_ref().is_none_or(|d| d.open() == 0)),
        TimeSubmitted => record(row.week.is_none() && row.time_week_id.is_none()),
        TimeRejected | TimeReminder | TimeRunaway | TimeBudget => Role::Record,
        Request => {
            let Some(request) = &row.request else { return Role::Record };
            if request.question.withdrawal.is_some() || request.state != RequestState::Pending {
                return Role::Record;
            }
            // Only "Seen" left (a finished prompt, a hand-over for someone else): a record. The
            // choice's reply says so in any language; both carry the "Seen" label.
            let (options, fields) = requests::item_choices(row, &data.me.id, &[], &[], data.me.autonomy_preset.as_deref() != Some("approval"));
            record(fields.is_empty() && options.len() == 1 && matches!(options[0].reply, Reply::Seen | Reply::Acknowledge))
        }
        _ if row.task.is_none() => Role::Record,
        Draft => record(own_note(row, data) || own_agent_draft(row, data)),
        Assigned => record(own_agent_assignment(row, data)),
        _ => Role::Blocker,
    }
}

/// An agent's draft for its own work or for another agent of the same person, not taken
/// from a source: a record (`isRecord` in `ops/records.ts`). Every other draft waits.
fn own_note(row: &InboxItem, data: &Snapshot) -> bool {
    let Some(task) = &row.task else { return false };
    if task.source_id.is_some() {
        return false;
    }
    let creator = data.actor(task.creator_id.as_deref(), task.creator.as_deref());
    let assignee = data.actor(task.assignee_id.as_deref(), task.assignee.as_deref());
    match (creator, assignee) {
        (Some(creator), Some(assignee)) if creator.agent() && assignee.agent() => {
            assignee.id == creator.id || (creator.owner_id.is_some() && assignee.owner_id == creator.owner_id)
        }
        _ => false,
    }
}

/// A draft one of the person's own active agents proposes waits for nobody, unless the
/// person approves every task first (`ownAgentDraft` in `inbox-cards.ts`).
fn own_agent_draft(row: &InboxItem, data: &Snapshot) -> bool {
    let Some(task) = &row.task else { return false };
    data.me.autonomy_preset.as_deref() != Some("approval")
        && data
            .actor(task.creator_id.as_deref(), task.creator.as_deref())
            .is_some_and(|c| c.agent() && c.disabled_at.is_none() && c.owner_id.as_deref() == Some(data.me.id.as_str()))
}

/// A task the person's own agent made and put on their list (`ownAgentAssignment`).
fn own_agent_assignment(row: &InboxItem, data: &Snapshot) -> bool {
    let Some(task) = &row.task else { return false };
    if row.comment_id.is_some() {
        return false;
    }
    let Some(creator) = data.actor(task.creator_id.as_deref(), task.creator.as_deref()).filter(|c| c.agent()) else {
        return false;
    };
    let Some(owner) = creator.owner_id.as_deref() else { return false };
    let assignee_owner = data
        .actor(task.assignee_id.as_deref(), task.assignee.as_deref())
        .and_then(|a| a.owner_id.as_deref());
    owner == data.me.id || Some(owner) == assignee_owner
}

/// Drafts one agent made for the person in one go are one card (`groupBursts`).
pub fn group_bursts(mut rows: Vec<InboxItem>) -> Vec<InboxItem> {
    let mut parties: Vec<((String, String), Vec<usize>)> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let (Some(task), Some(from), Some(_)) = (&row.task, &row.from, &row.created_at) else { continue };
        if row.kind != InboxKind::Draft || row.role != Role::Blocker {
            continue;
        }
        let key = (from.clone(), task.source_id.clone().unwrap_or_default());
        match parties.iter_mut().find(|(k, _)| *k == key) {
            Some((_, party)) => party.push(index),
            None => parties.push((key, vec![index])),
        }
    }
    let at = |row: &InboxItem| row.created_at.as_deref().and_then(parse_time).map_or(0, |t| t.timestamp_millis());
    let mut keys: Vec<(usize, String)> = Vec::new();
    for ((from, source), mut party) in parties {
        if !source.is_empty() {
            if party.len() > 1 {
                keys.extend(party.iter().map(|&i| (i, format!("burst:{from}:source:{source}"))));
            }
            continue;
        }
        party.sort_by(|&a, &b| at(&rows[a]).cmp(&at(&rows[b])).then_with(|| rows[a].id.cmp(&rows[b].id)));
        let mut run: Vec<usize> = Vec::new();
        let close = |run: &mut Vec<usize>, keys: &mut Vec<(usize, String)>| {
            if run.len() > 1 {
                let first = rows[run[0]].id.clone();
                keys.extend(run.iter().map(|&i| (i, format!("burst:{from}:{first}"))));
            }
            run.clear();
        };
        for index in party {
            let now = at(&rows[index]);
            if let (Some(&last), Some(&first)) = (run.last(), run.first())
                && (now - at(&rows[last]) > GAP_MINUTES * 60_000 || now - at(&rows[first]) > SPAN_HOURS * 3_600_000)
            {
                close(&mut run, &mut keys);
            }
            run.push(index);
        }
        close(&mut run, &mut keys);
    }
    for (index, key) in keys {
        rows[index].card = key;
    }
    rows
}

trait KindName {
    fn kind_name_or_default(&self) -> String;
}

impl KindName for InboxItem {
    fn kind_name_or_default(&self) -> String {
        if self.kind_name.is_empty() { format!("{:?}", self.kind).to_lowercase() } else { self.kind_name.clone() }
    }
}
