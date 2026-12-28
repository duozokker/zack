//! `legacy_records`: what v1 held and v2 has no place for, as it was, for the people who could read
//! it. Sessions, tokens and everything about stored keys stay in v1.
//!
//! The archive says no by default. A record is for all owners of the workspace only if everything it
//! names is proven to be shared, and for one person if everything private in it is theirs. Whatever
//! else there is, or nobody can tell, is left out and counted. See [`Plan::owners`].

use super::rest::{Archived, RestReport};
use super::{
    Item, Mapper, READ, Source, code, derived, digest, fail, list, of_contacts, time, uuid,
};
use serde_json::{Map, Value, json};
use sqlx::{Connection, PgConnection, Row};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use zack_proto::{Id, Time};

/// Whose a row of v1 is. What it names beside that counts as well.
#[derive(Clone, Copy)]
enum Rule {
    /// Nobody's alone: v1 showed it to every owner of the workspace.
    Shared,
    /// Private as long as the draft, meeting or recording in this column is.
    With(&'static str),
    /// The owner of the page in this column, also when others read the page today. Its history carries
    /// texts and names from before it was published.
    Page(&'static str),
    /// The accountable human behind this column.
    Person(&'static str),
}
use Rule::*;

/// Every kind of row the archive may hold, by its table. The history of v1 uses the same names. What
/// is not on this list is left out.
const KINDS: &[(&str, Rule)] = &[
    ("actor", Shared),
    ("asset", Shared),
    ("asset_metric", Shared),
    ("assumption", Shared),
    ("client", Shared),
    ("comment", With("task_id")),
    ("crm_contact", Shared),
    ("crm_interaction", Shared),
    ("doc", Page("id")),
    ("doc_entry", Page("doc_id")),
    ("doc_link", Page("from_doc_id")),
    ("doc_pin", Person("actor_id")),
    ("doc_suggestion", Page("doc_id")),
    ("doc_version", Page("doc_id")),
    ("evidence", Shared),
    ("experiment", Shared),
    ("file", Shared),
    ("idea", Shared),
    ("idea_comment", Shared),
    ("idea_rating", Shared),
    ("idea_round", Shared),
    ("idea_round_vote", Shared),
    ("idea_vote", Shared),
    ("key_bundle", Person("owner_id")),
    ("meeting", With("id")),
    ("meeting_proposal", With("meeting_id")),
    ("meeting_series", Person("owner_id")),
    ("memory_digest", Person("actor_id")),
    ("memory_import", Person("actor_id")),
    ("playbook", Shared),
    ("portfolio_link", Shared),
    ("portfolio_suggestion", Person("recipient_id")),
    ("project", Shared),
    ("relay_message", Person("sender_id")),
    ("request", Person("owner_id")),
    ("routine", Shared),
    ("routine_run", Shared),
    ("source", With("id")),
    ("task", With("id")),
    ("task_link", With("from_id")),
    ("time_absence", Shared),
    ("time_budget_alert", Shared),
    ("time_entry", Shared),
    ("time_settings", Shared),
    ("time_week", Shared),
    // The history calls it by the first name.
    ("timeline", Shared),
    ("timeline_entry", Shared),
    ("win", Shared),
];
fn rule(kind: &str) -> Option<Rule> {
    KINDS.iter().find(|(k, _)| *k == kind).map(|(_, r)| *r)
}
/// Tables whose rows the archive keeps whole.
fn kept() -> impl Iterator<Item = &'static str> {
    let tables = KINDS.iter().map(|(table, _)| *table);
    tables.filter(|t| !READ.contains(t))
}
/// May the history of v1 tell about this kind? It tells nothing about keys.
fn tells(kind: &str) -> bool {
    rule(kind).is_some() && !kind.starts_with("key_")
}
fn told_kinds() -> Vec<&'static str> {
    let kinds = KINDS.iter().map(|(kind, _)| *kind);
    kinds.filter(|k| tells(k)).collect()
}
/// A kind the import knows and leaves behind, a notification for example.
fn stays(kind: &str) -> bool {
    left_out(kind).is_some() || READ.contains(&kind)
}

/// The owners of what others could not see in v1, by its id. A meeting covers its recording too.
pub(super) async fn private(
    connection: &mut PgConnection,
    tables: &HashSet<String>,
) -> Result<HashMap<Id, BTreeSet<Id>>, String> {
    let mut sql = vec!["SELECT id,coalesce(owner_id,created_by) FROM doc WHERE draft".to_owned()];
    for (table, rule) in KINDS {
        match rule {
            Person(column) if tables.contains(*table) => {
                sql.push(format!("SELECT id,{column} FROM {table}"));
            }
            _ => {}
        }
    }
    if tables.contains("meeting") {
        let of = "owner_id FROM meeting WHERE shared_at IS NULL";
        sql.push(format!("SELECT id,{of}"));
        sql.push(format!("SELECT source_id,{of} AND source_id IS NOT NULL"));
    }
    let rows: Vec<(Id, Id)> = sqlx::query_as(&sql.join(" UNION ALL "))
        .fetch_all(&mut *connection)
        .await
        .map_err(|e| fail("looking for private things", &e))?;
    let mut all: HashMap<Id, BTreeSet<Id>> = HashMap::new();
    for (id, owner) in rows {
        all.entry(id).or_default().insert(owner);
    }
    Ok(all)
}
/// What can be private and is still there. Of anything else that is named, nobody knows whose it was.
pub(super) async fn there(
    connection: &mut PgConnection,
    tables: &HashSet<String>,
) -> Result<HashSet<Id>, String> {
    let of = ["doc", "task", "meeting", "source"].into_iter();
    let of = of.filter(|t| tables.contains(*t));
    let sql: Vec<_> = of.map(|t| format!("SELECT id FROM {t}")).collect();
    let rows: Vec<Id> = sqlx::query_scalar(&sql.join(" UNION ALL "))
        .fetch_all(&mut *connection)
        .await
        .map_err(|e| fail("looking for private things", &e))?;
    Ok(rows.into_iter().collect())
}
/// Does this field name something that can be private?
fn refers(kind: &str, field: &str) -> bool {
    ["doc_id", "task_id", "meeting_id", "source_id"]
        .iter()
        .any(|f| field.ends_with(f))
        || matches!(
            (kind, field),
            ("doc", "parent_id") | ("task_link", "from_id" | "to_id")
        )
}
/// Every id in a row, with the field it stands in, however deep. Fields inside of others get a dot.
fn ids(value: &Value, field: &str, out: &mut Vec<(String, Id)>) {
    match value {
        Value::String(text) => out.extend(text.parse().map(|id| (field.to_owned(), id))),
        Value::Array(items) => items.iter().for_each(|v| ids(v, field, out)),
        Value::Object(fields) => {
            let inside = if field.is_empty() { "" } else { "." };
            for (name, value) in fields {
                ids(value, &format!("{inside}{}", column(name)), out);
            }
        }
        _ => {}
    }
}
/// The history has the names of the v1 code, `docId` instead of `doc_id`.
fn column(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

const SIGN_IN: &str = "sessions, tokens and sign-in stay in v1";
const KEYS: &str = "stored keys and who used them stay in v1";
const DELIVERY: &str = "notifications and deliveries are over";
const MACHINE: &str = "state of machines and agent sessions is over";
const SETTINGS: &str = "settings of v1 have no meaning in v2";

/// Tables that stay behind, and why. A table on no list stops the import.
const LEFT_OUT: &[(&str, &str)] = &[
    ("__drizzle_migrations", SETTINGS),
    ("account", SIGN_IN),
    ("agent_action", MACHINE),
    ("agent_connection", SIGN_IN),
    ("agent_receipt", MACHINE),
    ("agent_run", MACHINE),
    ("agent_session", MACHINE),
    ("agent_signal", DELIVERY),
    ("ai_tier", SETTINGS),
    ("ai_usage", MACHINE),
    ("device_code", SIGN_IN),
    ("harness_session", MACHINE),
    ("idempotency_key", MACHINE),
    ("inbox_item", DELIVERY),
    ("invitation", SIGN_IN),
    ("jwks", SIGN_IN),
    ("key_access", KEYS),
    ("key_lease", KEYS),
    ("meet_space", SETTINGS),
    ("meeting_connection", SIGN_IN),
    ("meeting_setting", SETTINGS),
    ("memory_settings", SETTINGS),
    ("memory_upkeep_run", MACHINE),
    ("oauth_access_token", SIGN_IN),
    ("oauth_client", SIGN_IN),
    ("oauth_client_assertion", SIGN_IN),
    ("oauth_client_resource", SIGN_IN),
    ("oauth_consent", SIGN_IN),
    ("oauth_refresh_token", SIGN_IN),
    ("oauth_resource", SIGN_IN),
    ("pairing_code", SIGN_IN),
    ("push_subscription", SIGN_IN),
    ("relay_unread", DELIVERY),
    ("request_secret", KEYS),
    ("run_signal_receipt", DELIVERY),
    ("session", SIGN_IN),
    ("session_signal", DELIVERY),
    ("session_subject", MACHINE),
    ("session_wake", MACHINE),
    ("slack_job", DELIVERY),
    ("slack_member", SETTINGS),
    ("slack_post", DELIVERY),
    ("ssh_registration", KEYS),
    ("time_favourite", SETTINGS),
    ("time_preference", SETTINGS),
    ("time_reminder_log", DELIVERY),
    ("time_runaway_alert", DELIVERY),
    ("time_suggestion_dismissal", SETTINGS),
    ("verification", SIGN_IN),
    ("worker", MACHINE),
    ("worker_delivery", DELIVERY),
    ("workspace_area", SETTINGS),
    ("workspace_setting", SETTINGS),
    ("workspace_settings", SETTINGS),
];

/// How v2 holds a column, and with that what to look for in the rows it became.
enum How {
    /// Every value has its own place or word in v2.
    Always,
    /// The same value in one of these fields.
    Same(&'static [&'static str]),
    /// Every part of the text, or of the list, stands whole in one of the texts.
    Text,
    /// Only these words have a counterpart.
    Words(&'static [&'static str]),
    /// As labels, which have no order, no blanks around them and at most 180 characters.
    Labels,
}
use How::*;

/// The columns that v2 may hold. Each value is looked up in what the import made of it, and one that
/// was cut, trimmed, reordered, replaced or dropped on the way goes to the archive as it was. So does
/// every other column of these tables, also one that is not known here, and a row that was not
/// imported whole. NULL, 0, false and an empty text are values too.
const HELD: &[(&str, &[(&str, How)])] = &[
    (
        "actor",
        &[
            ("id", Always),
            ("created_at", Same(&["created_at"])),
            ("kind", Same(&["kind"])),
            ("handle", Same(&["handle"])),
            ("name", Same(&["name"])),
            ("slack_user_id", Same(&["slack_user_id"])),
            ("autonomy_preset", Same(&["autonomy_preset"])),
            ("action_policy", Same(&["action_policy"])),
            ("capability_profile", Same(&["capability_profile"])),
        ],
    ),
    (
        "project",
        &[
            ("id", Always),
            ("created_at", Same(&["created_at"])),
            ("slug", Same(&["slug"])),
            ("name", Same(&["name"])),
            ("tier", Same(&["tier"])),
            ("note", Same(&["goal"])),
            ("archived_at", Same(&["archived_at"])),
        ],
    ),
    (
        "task",
        &[
            ("id", Always),
            ("created_at", Same(&["created_at"])),
            ("updated_at", Same(&["updated_at"])),
            ("num", Always),
            ("title", Same(&["title"])),
            ("body", Text),
            ("project_id", Same(&["project_id", "project"])),
            ("priority", Words(&["low", "mid", "high"])),
            ("status", Always),
            ("assignee_id", Same(&["assignee_id", "assignee"])),
            ("creator_id", Same(&["creator_id", "author_id"])),
            ("planned_on", Same(&["planned_on"])),
            ("due_on", Same(&["due_on"])),
            ("options", Text),
            ("selections", Text),
            ("answer", Text),
            ("blocker", Text),
            ("tags", Labels),
            ("trashed_at", Same(&["archived_at"])),
        ],
    ),
    (
        "task_link",
        &[
            ("id", Always),
            ("created_at", Same(&["created_at"])),
            ("from_id", Same(&["from_id"])),
            ("to_id", Same(&["to_id"])),
            ("kind", Same(&["relation"])),
        ],
    ),
    (
        "comment",
        &[
            ("id", Always),
            ("created_at", Same(&["created_at"])),
            ("task_id", Same(&["issue_id"])),
            ("author_id", Same(&["author_id"])),
            (
                "kind",
                Words(&["comment", "blocker", "suggestion", "answer"]),
            ),
            ("body", Text),
        ],
    ),
    (
        "doc",
        &[
            ("id", Always),
            ("created_at", Same(&["created_at"])),
            ("updated_at", Same(&["updated_at"])),
            ("updated_by", Same(&["author_id"])),
            ("body_md", Text),
            ("stand_md", Text),
            ("agent_notes", Text),
            ("project_id", Same(&["project_id"])),
            ("draft", Always),
            ("archived_at", Same(&["archived_at"])),
        ],
    ),
    (
        "doc_version",
        &[
            ("id", Always),
            // v2 has one time, when it was written. The other one decides between two of the same time.
            ("created_at", Same(&["created_at"])),
            ("at", Same(&["created_at"])),
            ("doc_id", Same(&["page_id"])),
            ("title", Same(&["title"])),
            ("body_md", Text),
            ("stand_md", Text),
            ("agent_notes", Text),
            ("actor_id", Same(&["author_id"])),
        ],
    ),
    (
        "doc_entry",
        &[
            ("id", Always),
            ("created_at", Same(&["created_at"])),
            ("doc_id", Same(&["page_id"])),
            ("at", Same(&["valid_from"])),
            ("kind", Same(&["kind"])),
            ("text", Text),
            ("source", Text),
            ("source_ref", Text),
            ("quote", Text),
            ("said_by", Text),
            ("review_state", Words(&["accepted"])),
            ("actor_id", Same(&["author_id"])),
        ],
    ),
    // What a contact has no field for is a line of its first note, so the original is there as well.
    (
        "crm_contact",
        &[
            ("id", Always),
            ("created_at", Same(&["created_at"])),
            ("updated_at", Same(&["updated_at"])),
            ("archived_at", Same(&["archived_at"])),
            ("project_id", Same(&["project_id"])),
            ("created_by", Same(&["creator_id"])),
            ("owner_id", Same(&["owner_id"])),
            ("next_task_id", Same(&["next_id"])),
            ("name", Same(&["name"])),
            ("company", Same(&["company"])),
            ("email", Same(&["email"])),
            ("phone", Same(&["phone"])),
            ("stage", Words(&["lead", "won", "lost"])),
            ("notes", Text),
        ],
    ),
    (
        "crm_interaction",
        &[
            ("id", Always),
            ("created_at", Same(&["created_at"])),
            ("occurred_at", Same(&["at"])),
            ("contact_id", Same(&["contact_id"])),
            ("actor_id", Same(&["author_id"])),
            ("kind", Words(&["meeting", "note"])),
            ("title", Text),
            ("summary", Text),
        ],
    ),
    // Only what names and describes a collection. Everything about its keys stays in v1.
    (
        "key_bundle",
        &[
            ("id", Always),
            ("created_at", Same(&["created_at"])),
            ("owner_id", Same(&["owner_id"])),
            ("name", Same(&["slug"])),
            ("purpose", Text),
            ("rotation_url", Text),
            ("archived_at", Same(&["archived_at"])),
        ],
    ),
];

/// Does v2 hold this value as it was? `main` is the row the v1 row became, `all` has the ones made of
/// it beside that.
fn held(how: &How, value: &Value, main: &Value, all: &[&Value]) -> bool {
    match how {
        Always => true,
        Same(fields) => {
            let places = [main, &main["frozen_input"]["fields"], &main["policy"]["v1"]];
            let mut there = places
                .iter()
                .flat_map(|p| fields.iter().map(move |f| &p[*f]))
                .filter(|v| !v.is_null());
            if value.is_null() {
                there.next().is_none()
            } else {
                there.any(|v| v == value || same_time(v, value))
            }
        }
        Text => match value {
            Value::Null => true,
            Value::Array(parts) => {
                !parts.is_empty() && parts.iter().all(|p| p.is_string() && stands(p, all))
            }
            one => stands(one, all),
        },
        Words(known) => value.as_str().is_some_and(|w| known.contains(&w)),
        Labels => value.as_array().is_some_and(|tags| {
            let clean = |t: &str| !t.is_empty() && t.trim() == t && t.chars().count() <= 180;
            let tags: Vec<_> = tags
                .iter()
                .map(|t| t.as_str().unwrap_or_default())
                .collect();
            tags.iter().all(|t| clean(t)) && tags.is_sorted_by(|a, b| a < b)
        }),
    }
}
fn same_time(a: &Value, b: &Value) -> bool {
    let time = |v: &Value| serde_json::from_value::<Time>(v.clone()).ok();
    time(a).is_some_and(|a| time(b) == Some(a))
}
/// A text without anything in it left no trace. Blanks at its ends count only at the ends of a text,
/// because between two parts they could be from either.
fn stands(text: &Value, all: &[&Value]) -> bool {
    fn any(value: &Value, test: &dyn Fn(&str) -> bool) -> bool {
        match value {
            Value::String(s) => test(s),
            Value::Array(items) => items.iter().any(|v| any(v, test)),
            Value::Object(fields) => fields.values().any(|v| any(v, test)),
            _ => false,
        }
    }
    let Some(text) = text.as_str().filter(|t| !t.trim().is_empty()) else {
        return false;
    };
    let (start, end) = (text.trim_start() == text, text.trim_end() == text);
    let whole = |s: &str| match (start, end) {
        (true, true) => s.contains(text),
        (true, false) => s.ends_with(text),
        (false, true) => s.starts_with(text),
        (false, false) => s == text,
    };
    all.iter().any(|row| any(row, &whole))
}

/// Columns of the same tables that stay in v1 on purpose. The report names and counts them.
const LEFT_COLUMNS: &[(&str, &str, &str)] = &[
    ("actor", "user_id", SIGN_IN),
    ("actor", "invite_email", SIGN_IN),
    ("actor", "worker_delivery", MACHINE),
    ("actor", "run_default", MACHINE),
    ("actor", "workspace_run_default", MACHINE),
    ("actor", "wake_after", MACHINE),
    ("actor", "wake_enabled", MACHINE),
    ("task", "uncertain_run_id", MACHINE),
    ("task", "run_preference", MACHINE),
    ("task", "previous_run", MACHINE),
];

pub(super) fn left_out(table: &str) -> Option<&'static str> {
    LEFT_OUT.iter().find(|(t, _)| *t == table).map(|(_, r)| *r)
}
pub(super) fn keeps(table: &str) -> bool {
    table == "event" || kept().any(|t| t == table)
}

/// `None` is everybody who owns the workspace.
type Reader = Option<Id>;
/// Why a record has no reader.
type Nobody = &'static str;
const GONE: Nobody = "nobody who may read it is left";
const SEVERAL: Nobody = "it holds private things of more than one person";
const UNKNOWN: Nobody = "nothing in it proves whose it is";
const STRANGE: Nobody = "it tells of a kind of thing that this version does not know";
const NO_ID: &str = "a row without an id";
struct Record {
    table: &'static str,
    id: String,
    reader: Reader,
    at: Option<Time>,
    actor: Option<Id>,
    subject: Option<String>,
    data: Value,
}

pub(super) struct Plan<'a> {
    source: &'a Source,
    /// The accountable human behind each actor.
    owners: HashMap<Id, Id>,
    /// The humans whose private pages, drafts, meetings and so on these are, in v1 or in v2.
    private: HashMap<Id, BTreeSet<Result<Id, Nobody>>>,
    /// The owner of each page, as v2 has them.
    pages: HashMap<Id, Id>,
    /// The people who are still there, in v1 and in v2.
    people: HashSet<Id>,
    /// The columns that go to the archive, with the row they are from.
    fields: Vec<(Record, &'a Value)>,
    /// How many imported rows say something in each column that the archive keeps.
    columns: BTreeMap<String, u64>,
    /// What stays in v1 of the tables that were imported, by reason and name.
    left: BTreeMap<(&'static str, String), u64>,
    contacts_only: bool,
}
pub(super) fn plan<'a>(mapper: &Mapper<'_>, source: &'a Source) -> Plan<'a> {
    let pages = source.rows("doc").iter().filter_map(|d| {
        let owner = mapper.human(uuid(d, "owner_id").or(uuid(d, "created_by")));
        Some((uuid(d, "id")?, owner.unwrap_or(mapper.lead)))
    });
    let mut private: HashMap<Id, BTreeSet<Result<Id, Nobody>>> = HashMap::new();
    for (id, owners) in &source.private {
        let humans = owners.iter().map(|o| mapper.human(Some(*o)).ok_or(GONE));
        private.entry(*id).or_default().extend(humans);
    }
    for (task, reviewer) in &mapper.drafts {
        private
            .entry(*task)
            .or_default()
            .insert(reviewer.ok_or(GONE));
    }
    let people = source.rows("actor").iter();
    let people = people.filter(|a| a["kind"] == "human" && a["removed_at"].is_null());
    let mut plan = Plan {
        source,
        owners: mapper.owners.clone(),
        private,
        pages: pages.collect(),
        people: people.filter_map(|a| uuid(a, "id")).collect(),
        fields: vec![],
        columns: BTreeMap::new(),
        left: BTreeMap::new(),
        contacts_only: false,
    };
    plan.leftovers(&mapper.items);
    plan
}

impl<'a> Plan<'a> {
    /// The owners of everything a row or a change of this kind is and names. `sides` is the row, or
    /// what stood there before and after. Nobody private: everybody who owns the workspace.
    fn owners(
        &self,
        kind: &str,
        id: Option<Id>,
        sides: &[&Value],
        out: &mut BTreeSet<Id>,
    ) -> Result<(), Nobody> {
        // What stays in v1 is not shown to anybody, but it can name something private too.
        let rule = rule(kind)
            .or(stays(kind).then_some(Shared))
            .ok_or(STRANGE)?;
        let mut named = vec![];
        for side in sides {
            ids(side, "", &mut named);
        }
        if let Some(id) = id {
            named.push(("id".into(), id));
        }
        let mut proven = false;
        for (field, id) in &named {
            // An answer names the message before it, which its writer could read.
            if field == "reply_to_id" {
                continue;
            }
            if refers(kind, field) && !self.source.there.contains(id) {
                return Err(UNKNOWN);
            }
            for owner in self.private.get(id).into_iter().flatten() {
                out.insert((*owner)?);
            }
            let here = |column: &str| field == column;
            match rule {
                With(column) if here(column) => {
                    if !self.source.there.contains(id) {
                        return Err(UNKNOWN);
                    }
                    proven = true;
                }
                Page(column) if here(column) => {
                    if let Some(owner) = self.pages.get(id) {
                        out.insert(*owner);
                        proven = true;
                    }
                }
                _ => {}
            }
            // A page that changed hands holds things of both. One that is gone is known by this alone.
            let person = match rule {
                Person(column) => here(column),
                _ => kind == "doc" && here("owner_id"),
            };
            if person {
                out.insert(self.owners.get(id).copied().ok_or(GONE)?);
                proven = true;
            }
        }
        let known = id.is_some_and(|id| self.private.contains_key(&id));
        if proven || known || matches!(rule, Shared) {
            Ok(())
        } else {
            Err(UNKNOWN)
        }
    }
    /// What somebody made private in v2 since the import is private in the archive as well.
    async fn closed_in_v2(&mut self, tx: &mut crate::Tx<'_>, workspace: Id) -> Result<(), String> {
        let what = "looking for what is private in v2";
        // Rows with a `#` came beside the one that stands for the v1 row.
        let imported: Vec<(String, String, Id)> = sqlx::query_as(
            "SELECT source_id,split_part(target_ref,':',1),split_part(target_ref,':',2)::uuid FROM migration_map
             WHERE workspace_id=$1 AND strpos(source_table,'#')=0 AND source_table NOT LIKE 'legacy:%'
                AND target_ref ~ '^[a-z_]+:[0-9a-f]{8}-[0-9a-f-]{27}$'",
        )
        .bind(workspace)
        .fetch_all(&mut **tx)
        .await
        .map_err(|e| fail(what, &e))?;
        let mut from: HashMap<Id, Vec<Id>> = HashMap::new();
        let mut records = vec![];
        for (source, kind, id) in imported {
            if let Ok(source) = source.parse() {
                from.entry(id).or_default().push(source);
                records.push((kind, id));
            }
        }
        let closed = zack_memory::scope::closed(tx, workspace, &records);
        for (id, owner) in closed.await.map_err(code(what))? {
            for source in &from[&id] {
                let owners = self.private.entry(*source).or_default();
                owners.insert(owner.ok_or(UNKNOWN));
            }
        }
        Ok(())
    }
    fn reader(&self, table: &str, row: &Value) -> Result<Reader, Nobody> {
        let mut owners = BTreeSet::new();
        self.owners(table, uuid(row, "id"), &[row], &mut owners)?;
        one(owners)
    }

    fn leftovers(&mut self, items: &[Item]) {
        // What each v1 row became: its own row first, then the ones beside it, `task#notes` for example.
        type Became<'i> = (Option<&'i Value>, Vec<&'i Value>);
        let mut became: HashMap<(&str, &str), Became<'_>> = HashMap::new();
        for item in items {
            let table = item.source.split('#').next().unwrap_or_default();
            if let Some(from) = &item.from {
                let (main, all) = became.entry((table, from.as_str())).or_default();
                // A long note is several rows. The first one has its time.
                if item.source == table {
                    main.get_or_insert(&item.row);
                }
                all.push(&item.row);
            }
        }
        // Sign-in stays in v1. v2 has the addresses in lower case.
        for row in self.source.rows("removed_login") {
            if row["email"].as_str().is_some_and(|e| e.to_lowercase() != e) {
                let name = "removed_login.email".to_owned();
                *self.left.entry((SIGN_IN, name)).or_default() += 1;
            }
        }
        let users = self.source.rows("user").len() as u64;
        if users > 0 {
            self.left.insert((SIGN_IN, "user".into()), users);
        }
        let mut out = vec![];
        for (table, columns) in HELD {
            for row in self.source.rows(table) {
                let (Some(id), Some(all)) = (name(row), row.as_object()) else {
                    *self.left.entry((NO_ID, (*table).into())).or_default() += 1;
                    continue;
                };
                let (main, beside) = became
                    .get(&(*table, id.as_str()))
                    .map_or((None, &[][..]), |(main, all)| (*main, all.as_slice()));
                let mut data = Map::new();
                for (column, value) in all {
                    let how = columns
                        .iter()
                        .find(|(c, _)| c == column)
                        .map(|(_, how)| how);
                    let left = LEFT_COLUMNS
                        .iter()
                        .find(|(t, c, _)| t == table && c == column)
                        .map(|(_, _, why)| *why)
                        .or((*table == "key_bundle" && how.is_none()).then_some(KEYS));
                    if let Some(why) = left {
                        if !value.is_null() {
                            let name = format!("{table}.{column}");
                            *self.left.entry((why, name)).or_default() += 1;
                        }
                    } else if !main
                        .zip(how)
                        .is_some_and(|(m, how)| held(how, value, m, beside))
                    {
                        if main.is_some() && !value.is_null() {
                            let note = format!("{table}.{column} is in the archive as it was");
                            *self.columns.entry(note).or_default() += 1;
                        }
                        data.insert(column.clone(), value.clone());
                    }
                }
                if data.is_empty() {
                    continue;
                }
                let at = ["at", "occurred_at", "created_at"]
                    .iter()
                    .find_map(|f| time(row, f));
                let record = Record {
                    table,
                    subject: Some(subject(table, &id)),
                    id,
                    // Known once v2 was asked.
                    reader: None,
                    at,
                    actor: ["actor_id", "author_id", "created_by", "creator_id"]
                        .iter()
                        .find_map(|f| uuid(row, f)),
                    data: data.into(),
                };
                out.push((record, row));
            }
        }
        self.fields = out;
    }
    /// Contacts can come alone. Then the archive takes nothing else either.
    pub fn keep_contacts(&mut self) {
        self.contacts_only = true;
        self.fields.retain(|(f, _)| of_contacts(f.table));
        self.columns.retain(|note, _| of_contacts(note));
        self.left.clear();
    }
    pub fn columns(&self) -> BTreeMap<String, u64> {
        self.columns.clone()
    }
}

fn one(mut owners: BTreeSet<Id>) -> Result<Reader, Nobody> {
    match owners.len() {
        0 | 1 => Ok(owners.pop_first()),
        _ => Err(SEVERAL),
    }
}

/// The id of a v1 row, whatever its type.
fn name(row: &Value) -> Option<String> {
    match &row["id"] {
        Value::String(id) => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        _ => None,
    }
}

/// The name the record has in v2, where it has one.
fn subject(table: &str, id: &str) -> String {
    let kind = match table {
        "task" => "issue",
        "doc" => "page",
        "doc_entry" => "fact",
        "timeline" => "timeline_entry",
        "key_bundle" => "key_collection",
        "crm_contact" => "contact",
        "crm_interaction" => "contact_note",
        other => other,
    };
    format!("{kind}:{id}")
}

/// Write everything that is not in the archive yet. The rows of v1 pass through one block at a time.
pub(super) async fn write(
    tx: &mut crate::Tx<'_>,
    snapshot: &mut PgConnection,
    workspace: Id,
    mut plan: Plan<'_>,
    known: &HashSet<(String, String)>,
    report: &mut RestReport,
) -> Result<(), String> {
    // Who left v2 since gets nothing any more.
    let active: Vec<Id> = sqlx::query_scalar(
        "SELECT id FROM actors WHERE workspace_id=$1 AND kind='human' AND enabled AND archived_at IS NULL",
    )
    .bind(workspace)
    .fetch_all(&mut **tx)
    .await
    .map_err(|e| fail("looking for the people", &e))?;
    plan.people.retain(|p| active.contains(p));
    plan.closed_in_v2(tx, workspace).await?;
    let mut out = Writer {
        workspace,
        known,
        people: plan.people.clone(),
        report,
        waiting: vec![],
    };
    for (table, reason) in LEFT_OUT {
        if !plan.contacts_only && plan.source.tables.contains(*table) {
            let rows: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM \"{table}\""))
                .fetch_one(&mut *snapshot)
                .await
                .map_err(|e| fail(table, &e))?;
            if rows > 0 {
                out.report.impossible(reason, table, rows.unsigned_abs());
            }
        }
    }
    for ((why, name), rows) in std::mem::take(&mut plan.left) {
        out.report.impossible(why, &name, rows);
    }
    for (mut record, row) in std::mem::take(&mut plan.fields) {
        match plan.reader(record.table, row) {
            Ok(reader) => record.reader = reader,
            Err(why) => {
                out.report.impossible(why, record.table, 1);
                continue;
            }
        }
        out.push(tx, record).await?;
    }
    if plan.contacts_only {
        return out.flush(tx).await;
    }
    for table in kept() {
        if plan.source.tables.contains(table) {
            whole(tx, snapshot, &plan, table, &mut out).await?;
        }
    }
    if plan.source.tables.contains("event") {
        events(tx, snapshot, &plan, &mut out).await?;
    }
    out.flush(tx).await
}

/// Reads a query in blocks through a cursor, so a long history never sits in memory at once.
struct Blocks<'c> {
    connection: sqlx::Transaction<'c, sqlx::Postgres>,
    what: &'static str,
}
impl<'c> Blocks<'c> {
    async fn open(
        snapshot: &'c mut PgConnection,
        what: &'static str,
        sql: &str,
        names: &[&str],
    ) -> Result<Self, String> {
        let mut connection = snapshot.begin().await.map_err(|e| fail(what, &e))?;
        sqlx::query(&format!("DECLARE legacy NO SCROLL CURSOR FOR {sql}"))
            .bind(names)
            .execute(&mut *connection)
            .await
            .map_err(|e| fail(what, &e))?;
        Ok(Self { connection, what })
    }
    async fn next(&mut self) -> Result<Vec<Value>, String> {
        let rows = sqlx::query("FETCH 200 FROM legacy")
            .fetch_all(&mut *self.connection)
            .await
            .map_err(|e| fail(self.what, &e))?;
        Ok(rows.iter().map(|r| r.get(0)).collect())
    }
    async fn close(self) -> Result<(), String> {
        let what = self.what;
        self.connection.rollback().await.map_err(|e| fail(what, &e))
    }
}

async fn whole(
    tx: &mut crate::Tx<'_>,
    snapshot: &mut PgConnection,
    plan: &Plan<'_>,
    table: &'static str,
    out: &mut Writer<'_>,
) -> Result<(), String> {
    // `$1` is always bound, so that one cursor fits every query.
    let sql = format!(
        "SELECT to_jsonb(t) FROM \"{table}\" t WHERE cardinality($1::text[])>=0 ORDER BY t.id"
    );
    let mut blocks = Blocks::open(snapshot, table, &sql, &[]).await?;
    loop {
        let rows = blocks.next().await?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            let Some(id) = name(&row) else {
                out.report.impossible(NO_ID, table, 1);
                continue;
            };
            let at = ["at", "occurred_at", "started_at", "created_at"]
                .iter()
                .find_map(|f| time(&row, f));
            let reader = match plan.reader(table, &row) {
                Ok(reader) => reader,
                Err(why) => {
                    out.report.impossible(why, table, 1);
                    continue;
                }
            };
            let actor = [
                "actor_id",
                "author_id",
                "requester_id",
                "created_by",
                "creator_id",
                "sender_id",
                "owner_id",
            ]
            .iter()
            .find_map(|f| uuid(&row, f));
            let about = [
                ("task_id", "task"),
                ("doc_id", "doc"),
                ("project_id", "project"),
            ]
            .iter()
            .find_map(|(f, table)| Some(subject(table, row[*f].as_str()?)));
            let record = Record {
                table,
                subject: about.or_else(|| Some(subject(table, &id))),
                id,
                reader,
                at,
                actor,
                data: row,
            };
            out.push(tx, record).await?;
        }
    }
    blocks.close().await
}

/// The history, one record per event and reader. An event is never split: if one of its changes is
/// for one person, all of it is.
async fn events(
    tx: &mut crate::Tx<'_>,
    snapshot: &mut PgConnection,
    plan: &Plan<'_>,
    out: &mut Writer<'_>,
) -> Result<(), String> {
    let left: Vec<(String, i64)> = sqlx::query_as(
        "SELECT entity::text,count(*) FROM event WHERE entity::text<>ALL($1) GROUP BY 1",
    )
    .bind(told_kinds())
    .fetch_all(&mut *snapshot)
    .await
    .map_err(|e| fail("event", &e))?;
    for (entity, rows) in left {
        let reason = left_out(&entity).unwrap_or(match entity.as_str() {
            "api_token" | "removed_login" => SIGN_IN,
            e if e.starts_with("key_") => KEYS,
            e if keeps(e) || HELD.iter().any(|(t, _)| *t == e) => {
                "the archive holds the rows themselves"
            }
            _ => SETTINGS,
        });
        let name = format!("event about {entity}");
        out.report.impossible(reason, &name, rows.unsigned_abs());
    }
    // The changes say who may read an event. What else it carries has no reader of its own.
    let beside: Vec<(String, i64)> = sqlx::query_as(
        "SELECT 'event.before',count(*) FROM event WHERE entity::text=ANY($1) AND before IS NOT NULL
         UNION ALL SELECT 'event.after',count(*) FROM event WHERE entity::text=ANY($1) AND after IS NOT NULL
         UNION ALL SELECT 'change of '||coalesce(c.value->>'entity','?'),count(*) FROM event e, jsonb_array_elements(e.changes) c
            WHERE e.entity::text=ANY($1) AND (c.value->>'entity'=ANY($1)) IS NOT TRUE GROUP BY c.value->>'entity'",
    )
    .bind(told_kinds())
    .fetch_all(&mut *snapshot)
    .await
    .map_err(|e| fail("event", &e))?;
    for (name, rows) in beside {
        if rows > 0 {
            let reason = "it stands beside the changes that say who may read an event";
            out.report.impossible(reason, &name, rows.unsigned_abs());
        }
    }
    let sql = "SELECT jsonb_build_object('id',e.id,'at',e.at,'created_at',e.created_at,'actor_id',e.actor_id,'via',e.via,'op',e.op,'entity',e.entity,
            'entity_id',e.entity_id,'summary',e.summary,'audience',e.audience,'open',e.audience IS NULL,'reverts_id',e.reverts_id,'proposed',e.proposed,
            'changes',e.changes)
        FROM event e WHERE e.entity::text=ANY($1) ORDER BY e.at,e.id";
    let mut blocks = Blocks::open(snapshot, "event", sql, &told_kinds()).await?;
    loop {
        let rows = blocks.next().await?;
        if rows.is_empty() {
            break;
        }
        for event in rows {
            match told(plan, event) {
                Ok(records) => {
                    for record in records {
                        out.push(tx, record).await?;
                    }
                }
                Err(why) => out.report.impossible(why, "event", 1),
            }
        }
    }
    blocks.close().await
}

fn told(plan: &Plan<'_>, mut event: Value) -> Result<Vec<Record>, Nobody> {
    let id = event["id"].as_str().unwrap_or_default().to_owned();
    let (at, actor) = (time(&event, "at"), uuid(&event, "actor_id"));
    let entity = event["entity"].as_str().unwrap_or_default();
    let about = event["entity_id"].as_str().map(|id| subject(entity, id));

    let mut private = BTreeSet::new();
    let changes: Vec<_> = event["changes"].as_array().into_iter().flatten().collect();
    let says = |c: &&Value| tells(c["entity"].as_str().unwrap_or_default());
    if !changes.iter().any(says) && !matches!(rule(entity), Some(Shared)) {
        return Err(UNKNOWN);
    }
    let own = uuid(&event, "entity_id");
    let mut itself = false;
    for change in changes {
        let (kind, id) = (
            change["entity"].as_str().unwrap_or_default(),
            uuid(change, "id"),
        );
        itself |= kind == entity && id == own;
        let sides = [&change["before"], &change["after"]];
        plan.owners(kind, id, &sides, &mut private)?;
    }
    if !itself {
        plan.owners(entity, own, &[], &mut private)?;
    }
    let private = one(private)?;
    // v1 told everybody only where it kept no list. An empty list named nobody.
    let readers: Vec<Reader> = if event["open"] == true {
        vec![private]
    } else {
        let named: BTreeSet<Id> = list(&event, "audience")
            .filter_map(|a| a.parse().ok())
            .filter(|a| plan.people.contains(a))
            .filter(|a| private.is_none_or(|p| p == *a))
            .collect();
        named.into_iter().map(Some).collect()
    };
    if readers.is_empty() {
        return Err(GONE);
    }
    if let Some(fields) = event.as_object_mut() {
        fields.remove("open");
    }
    if let Some(changes) = event["changes"].as_array_mut() {
        changes.retain(|c| tells(c["entity"].as_str().unwrap_or_default()));
    }
    Ok(readers
        .into_iter()
        .map(|reader| Record {
            table: "event",
            id: id.clone(),
            reader,
            at,
            actor,
            subject: about.clone(),
            data: event.clone(),
        })
        .collect())
}

struct Writer<'a> {
    workspace: Id,
    known: &'a HashSet<(String, String)>,
    people: HashSet<Id>,
    report: &'a mut RestReport,
    waiting: Vec<(Value, String, String, Vec<u8>)>,
}
impl Writer<'_> {
    async fn push(&mut self, tx: &mut crate::Tx<'_>, mut r: Record) -> Result<(), String> {
        if r.reader.is_some_and(|p| !self.people.contains(&p)) {
            self.report.impossible(GONE, r.table, 1);
            return Ok(());
        }
        let source = format!("legacy:{}", r.table);
        let name = match r.reader {
            Some(person) => format!("{}#{person}", r.id),
            None => r.id.clone(),
        };
        let entry: &mut Archived = self.report.archive.entry(r.table.into()).or_default();
        entry.found += 1;
        if self.known.contains(&(source.clone(), name.clone())) {
            entry.already_there += 1;
            return Ok(());
        }
        entry.written += 1;
        self.report.removed_secrets += scrub(&mut r.data);
        let id = derived(self.workspace, &source, &name);
        let digest = digest(&r.data).to_vec();
        let row = json!({"workspace_id":self.workspace,"id":id,"source_table":r.table,"source_id":r.id,"at":r.at,
            "actor_id":r.actor,"private_to":r.reader,"subject":r.subject,"data":r.data});
        self.waiting.push((row, source, name, digest));
        if self.waiting.len() >= 200 {
            self.flush(tx).await?;
        }
        Ok(())
    }
    async fn flush(&mut self, tx: &mut crate::Tx<'_>) -> Result<(), String> {
        let waiting = std::mem::take(&mut self.waiting);
        if waiting.is_empty() {
            return Ok(());
        }
        let mut rows = Vec::with_capacity(waiting.len());
        let (mut sources, mut ids, mut targets, mut digests) = (vec![], vec![], vec![], vec![]);
        for (row, source, id, digest) in waiting {
            targets.push(format!(
                "legacy_record:{}",
                row["id"].as_str().unwrap_or_default()
            ));
            rows.push(row);
            sources.push(source);
            ids.push(id);
            digests.push(digest);
        }
        let what = "writing the archive";
        sqlx::query(
            "INSERT INTO legacy_records(workspace_id,id,source_table,source_id,at,actor_id,private_to,subject,data)
             SELECT workspace_id,id,source_table,source_id,at,actor_id,private_to,subject,data
             FROM jsonb_populate_recordset(NULL::legacy_records,$1)",
        )
        .bind(Value::Array(rows))
        .execute(&mut **tx)
        .await
        .map_err(|e| fail(what, &e))?;
        sqlx::query(
            "INSERT INTO migration_map(workspace_id,source_instance,source_table,source_id,target_ref,digest)
             SELECT $1,$2,* FROM unnest($3::text[],$4::text[],$5::text[],$6::bytea[])",
        )
        .bind(self.workspace)
        .bind(self.workspace.to_string())
        .bind(sources)
        .bind(ids)
        .bind(targets)
        .bind(digests)
        .execute(&mut **tx)
        .await
        .map_err(|e| fail(what, &e))?;
        Ok(())
    }
}

const REMOVED: &str = "[removed by the import]";
/// Take out what is a secret by its name or by its form. People paste tokens into comments.
fn scrub(value: &mut Value) -> u64 {
    match value {
        Value::Object(fields) => fields
            .iter_mut()
            .map(|(name, value)| {
                let name = name.to_lowercase().replace('_', "");
                let secret = [
                    "token",
                    "secret",
                    "password",
                    "ciphertext",
                    "wrapped",
                    "privatekey",
                    "credential",
                    "hash",
                ]
                .iter()
                .any(|s| name.contains(s));
                match value {
                    Value::String(text) if secret && !text.is_empty() => {
                        *value = REMOVED.into();
                        1
                    }
                    _ => scrub(value),
                }
            })
            .sum(),
        Value::Array(items) => items.iter_mut().map(scrub).sum(),
        Value::String(text) => {
            let (clean, found) = censor(text);
            if found > 0 {
                *text = clean;
            }
            found
        }
        _ => 0,
    }
}
fn censor(text: &str) -> (String, u64) {
    const PREFIXES: &[&str] = &[
        "zk_",
        "sk-",
        "sk_",
        "rk_",
        "xoxa-",
        "xoxb-",
        "xoxp-",
        "xoxe",
        "xapp-",
        "ghp_",
        "gho_",
        "ghs_",
        "ghu_",
        "github_pat_",
        "glpat-",
        "npm_",
        "re_",
        "AKIA",
        "eyJ",
        "whsec_",
    ];
    let part =
        |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '/' | '=');
    let (mut out, mut found) = (String::with_capacity(text.len()), 0);
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(tail) = rest.strip_prefix("-----BEGIN ")
            && tail
                .lines()
                .next()
                .is_some_and(|l| l.contains("PRIVATE KEY"))
        {
            let end = tail.find("-----END ").map_or(tail.len(), |n| {
                n + tail[n..].find('\n').unwrap_or(tail.len() - n)
            });
            out.push_str(REMOVED);
            found += 1;
            rest = &tail[end..];
            continue;
        }
        // The password in an address: scheme://name:password@host.
        if let Some(tail) = rest.strip_prefix("://") {
            let end = tail
                .find(|c: char| c.is_whitespace() || matches!(c, '/' | '"' | '\'' | '`'))
                .unwrap_or(tail.len());
            if let Some((name, _)) = tail[..end]
                .rsplit_once('@')
                .and_then(|(login, _)| login.split_once(':'))
                .filter(|(_, password)| !password.is_empty())
            {
                let at = tail[..end].rfind('@').unwrap_or(end);
                out.push_str(&format!("://{name}:{REMOVED}"));
                found += 1;
                rest = &tail[at..];
                continue;
            }
        }
        let word = out.chars().next_back().is_some_and(char::is_alphanumeric);
        if !word && let Some(prefix) = PREFIXES.iter().find(|p| rest.starts_with(**p)) {
            let end = rest.find(|c| !part(c)).unwrap_or(rest.len());
            if end >= prefix.len() + 16 {
                out.push_str(REMOVED);
                found += 1;
                rest = &rest[end..];
                continue;
            }
        }
        let next = rest.chars().next().map_or(0, char::len_utf8);
        out.push_str(&rest[..next]);
        rest = &rest[next..];
    }
    (out, found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_table_is_on_one_list() {
        let all: Vec<&str> = READ
            .iter()
            .copied()
            .chain(kept())
            .chain(LEFT_OUT.iter().map(|(t, _)| *t))
            .collect();
        let once: BTreeSet<&str> = all.iter().copied().collect();
        assert_eq!(all.len(), once.len());
        for (table, _) in HELD {
            assert!(rule(table).is_some(), "{table}");
        }
        // The history tells nothing about what has to stay behind.
        for kind in told_kinds() {
            assert!(left_out(kind).is_none(), "{kind}");
        }
    }

    #[test]
    fn secrets_leave_the_text_and_the_text_stays() {
        let key = "A1b2C3d4E5f6G7h8I9j0";
        for (text, clean) in [
            (
                format!("use zk_{key}, then go"),
                format!("use {REMOVED}, then go"),
            ),
            (format!("(sk-ant-{key})"), format!("({REMOVED})")),
            (
                format!("postgres://zack:{key}@db/x and more"),
                format!("postgres://zack:{REMOVED}@db/x and more"),
            ),
            (
                format!(
                    "a\n-----BEGIN OPENSSH PRIVATE KEY-----\n{key}\n-----END OPENSSH PRIVATE KEY-----\nb"
                ),
                format!("a\n{REMOVED}\nb"),
            ),
        ] {
            assert_eq!(censor(&text), (clean, 1), "{text}");
        }
        for text in [
            "a task-force-of-many-people-is-here",
            "see https://example.org/a:b@c and re_do",
            "zk_short, größer ✓",
            "-----BEGIN CERTIFICATE-----",
        ] {
            assert_eq!(censor(text), (text.to_owned(), 0));
        }
        let mut row =
            json!({"token_hash":"abc","note":["fine",{"accessToken":"x"}],"input_tokens":5});
        assert_eq!(scrub(&mut row), 2);
        assert_eq!(
            row,
            json!({"token_hash":REMOVED,"note":["fine",{"accessToken":REMOVED}],"input_tokens":5})
        );
    }
}
