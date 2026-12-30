//! Local replica in SQLite: `replica`, `pending`, `checkpoint`, `conflicts`. Nothing else is persisted,
//! and secret values never reach this file.
use rusqlite::{Connection, OpenFlags, OptionalExtension, Result, TransactionBehavior, params};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zack_proto::{REPLICA_KINDS, ReplicaRow, Rev};

mod recovery;
pub(crate) use recovery::export;

pub const SCHEMA: &str = r#"
 CREATE TABLE IF NOT EXISTS replica(
  kind TEXT NOT NULL,id TEXT NOT NULL,rev TEXT NOT NULL,json TEXT NOT NULL CHECK(json_valid(json)),
  PRIMARY KEY(kind,id)
 );
 CREATE TABLE IF NOT EXISTS pending(
  key TEXT PRIMARY KEY NOT NULL,op TEXT NOT NULL,input TEXT NOT NULL CHECK(json_valid(input)),
  base_rev TEXT NOT NULL,order_no INTEGER UNIQUE NOT NULL
 );
 CREATE TABLE IF NOT EXISTS checkpoint(
  workspace TEXT PRIMARY KEY NOT NULL,seq TEXT NOT NULL,epoch TEXT NOT NULL,
  origin TEXT,workspace_id TEXT,actor_id TEXT,connection_id TEXT,proven TEXT
 );
 CREATE TABLE IF NOT EXISTS conflicts(
  key TEXT PRIMARY KEY NOT NULL,local TEXT NOT NULL,remote TEXT NOT NULL
 );
"#;

/// The replica's one checkpoint row. It also says whose replica this is.
pub const MAIN: &str = "main";
/// The row of `conflicts` with text that was still being typed.
const DRAFTS: &str = "drafts";
/// Append only: saved drafts use these positions.
pub(crate) const CONTACT_FIELDS: [&str; 6] =
    ["name", "company", "email", "phone", "role", "website"];

/// Whose replica this is. Cached rows and queued writes belong to exactly one of these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// Canonical, see `sync::canonical_origin`.
    pub origin: String,
    pub workspace_id: String,
    pub actor_id: String,
    pub connection_id: String,
}
impl Identity {
    /// A hash over all four parts. JSON keeps the borders between them unambiguous.
    pub fn file_name(&self) -> String {
        let parts = [
            &self.origin,
            &self.workspace_id,
            &self.actor_id,
            &self.connection_id,
        ];
        format!("{}.sqlite3", hex(serde_json::json!(parts).to_string()))
    }
}
/// SHA-256 in lowercase hex.
pub fn hex(bytes: impl AsRef<[u8]>) -> String {
    let sum = Sha256::digest(bytes);
    sum.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn init(db: &mut Connection) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(SCHEMA)?;
    // Replicas from before the server had to confirm a login.
    let known = tx
        .prepare("SELECT 1 FROM pragma_table_info('checkpoint') WHERE name='proven'")?
        .exists([])?;
    if !known {
        tx.execute_batch("ALTER TABLE checkpoint ADD COLUMN proven TEXT")?;
    }
    if !tx
        .prepare("SELECT 1 FROM pragma_table_info('pending') WHERE name='undo_after'")?
        .exists([])?
    {
        tx.execute_batch("ALTER TABLE pending ADD COLUMN undo_after INTEGER NOT NULL DEFAULT 0")?;
    }
    if !tx
        .prepare("SELECT 1 FROM pragma_table_info('checkpoint') WHERE name='kinds'")?
        .exists([])?
    {
        tx.execute_batch("ALTER TABLE checkpoint ADD COLUMN kinds TEXT")?;
    }
    if !tx
        .prepare("SELECT 1 FROM pragma_table_info('pending') WHERE name='attempt'")?
        .exists([])?
    {
        tx.execute_batch("ALTER TABLE pending ADD COLUMN attempt TEXT")?;
    }
    if !tx
        .prepare("SELECT 1 FROM pragma_table_info('pending') WHERE name='before_json'")?
        .exists([])?
    {
        tx.execute_batch("ALTER TABLE pending ADD COLUMN before_json TEXT")?;
    }
    for table in ["pending", "checkpoint"] {
        if !tx
            .prepare("SELECT 1 FROM pragma_table_info(?1) WHERE name='restores'")?
            .exists([table])?
        {
            tx.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN restores TEXT"))?;
        }
    }
    // What the server of this replica last said about itself: what it knows, and which zone the days
    // of this person are counted in. Empty until it says so.
    for column in ["knows", "zone"] {
        if !tx
            .prepare("SELECT 1 FROM pragma_table_info('checkpoint') WHERE name=?1")?
            .exists([column])?
        {
            tx.execute_batch(&format!("ALTER TABLE checkpoint ADD COLUMN {column} TEXT"))?;
        }
    }
    recovery::migrate(&tx)?;
    fix_old_queue(&tx)?;
    tx.commit()
}

fn fix_old_queue(tx: &Connection) -> Result<()> {
    // The first generation of every workspace is zero. Never bless legacy
    // pending edits with the generation of a later snapshot.
    tx.execute("UPDATE pending SET restores='0' WHERE restores IS NULL", [])?;
    // 0.1.0 used an invalid mode and included null optional create fields.
    // These bytes could never produce a receipt. Keep the local identity.
    tx.execute_batch(
        "UPDATE pending SET input=json_set(json_patch('{}',input),'$.mode','commit')
         WHERE op='issue.create' AND json_extract(input,'$.mode')='create';
         UPDATE conflicts SET local=json_set(json_patch('{}',local),'$.input.mode','commit')
         WHERE json_extract(local,'$.op')='issue.create' AND json_extract(local,'$.input.mode')='create';"
    )?;
    Ok(())
}

/// Strict decoding against the shared protocol types.
pub fn decode(json: &str) -> serde_json::Result<ReplicaRow> {
    serde_json::from_str(json)
}

/// One replicated object. `data` stays JSON, so a newer server can add fields.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Row {
    pub kind: String,
    pub id: String,
    pub rev: String,
    pub data: Value,
}
impl Row {
    pub(crate) fn is(&self, kind: &str, id: &str) -> bool {
        (&*self.kind, &*self.id) == (kind, id)
    }
    /// None unless every field is there and usable.
    pub fn parse(v: &Value) -> Option<Self> {
        Some(Self {
            kind: kind(v)?,
            id: id(v)?,
            rev: rev(v)?,
            data: v.get("data").filter(|d| d.is_object())?.clone(),
        })
    }
}
fn kind(v: &Value) -> Option<String> {
    let s = v.get("kind")?.as_str()?;
    (!s.is_empty()).then(|| s.into())
}
/// Object IDs are UUIDs. They are kept in the one spelling the server uses, so a removal always finds
/// the row it is about.
fn id(v: &Value) -> Option<String> {
    let id = uuid::Uuid::parse_str(v.get("id")?.as_str()?).ok()?;
    Some(id.to_string())
}
fn rev(v: &Value) -> Option<String> {
    let rev: Rev = v.get("rev")?.as_str()?.parse().ok()?;
    Some(rev.to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Delta {
    Upsert(Row),
    Remove { kind: String, id: String },
}
impl Delta {
    pub fn parse(v: &Value) -> Option<Self> {
        match v.get("type")?.as_str()? {
            "upsert" => Row::parse(v.get("row")?).map(Delta::Upsert),
            "remove" => {
                rev(v)?;
                Some(Delta::Remove {
                    kind: kind(v)?,
                    id: id(v)?,
                })
            }
            _ => None,
        }
    }
}

/// A local write waiting for the server.
#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub key: String,
    pub op: String,
    pub input: Value,
    pub base_rev: String,
}

pub(crate) struct View {
    pub rows: Vec<Arc<Row>>,
    pub pending: Vec<Pending>,
    pub restores: Option<String>,
}

/// Keep the words and restore generation of the original change with its receipt.
pub(crate) struct UndoReceipt {
    pub event: String,
    pub text: Option<String>,
    pub restores: Option<String>,
}

pub(crate) struct Delivery {
    pub write: Pending,
    pub attempt: String,
    pub restores: Option<String>,
}

/// Everything about one page that only this disk has. What waits for a person and what waits to be sent
/// are one thing: words of the same page, one after the other.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Work {
    /// The edit a person has to decide about. There is never more than one, see [`Work::unite`].
    pub kept: Vec<Held>,
    /// What the server refused and has no words of its own: to move the page, or to put it away. It
    /// never becomes part of an edit.
    pub other: Vec<Held>,
    /// What waits to be sent, in its order.
    pub queue: Vec<Queued>,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Held {
    /// Another one whenever its words change without the window that shows them.
    pub key: String,
    pub input: Value,
    /// What the server said.
    pub remote: Value,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Queued {
    pub write: Pending,
    /// The key of the request that carries it.
    pub attempt: String,
    /// A request may have carried it already.
    pub sent: bool,
    /// Only of a new one: what its editor showed.
    pub restores: Option<String>,
    pub seen: Option<Row>,
}

pub(crate) enum Resolution {
    Done(Option<String>),
    Rebase { input: Value, before: Value },
    Compare,
}

/// Only these operations replace the entire row, including optional fields
/// that were absent when the editor opened.
pub(crate) fn full_fields(op: &str) -> &'static [&'static str] {
    match op {
        "project.save" => &[
            "name",
            "slug",
            "tier",
            "side",
            "goal",
            "lead_id",
            "start_date",
            "target_date",
            "health",
            "archived",
            "color",
        ],
        "page.save" => &["slug", "title", "markdown", "project", "purpose", "scope"],
        "milestone.save" => &["project", "name", "due_on", "archived"],
        "cycle.save" => &["project", "name", "start", "end", "archived"],
        "label.save" => &["name", "color"],
        _ => &[],
    }
}

impl Pending {
    /// These are requests to the server. Matching row fields cannot
    /// establish that the server executed a command.
    pub(crate) fn has_command(&self) -> bool {
        self.op == "issue.update" && self.input["patch"]["renew_backlog"] == true
    }

    pub(crate) fn is_save(&self) -> bool {
        patches(&self.op) || !full_fields(&self.op).is_empty()
    }

    /// A page that says itself what it started from. It is merged by block, see `sync/pages.rs`, and its
    /// questions are asked in the page. The comparison by field is for every other save.
    pub(crate) fn is_merged(&self) -> bool {
        self.op == "page.save" && self.input["base"].is_object()
    }

    /// The request as the server gets it. What the window notes in a page for itself stays here.
    pub(crate) fn request(&self) -> Value {
        let mut input = self.input.clone();
        if self.op == "page.save"
            && let Some(o) = input.as_object_mut()
        {
            o.retain(|k, _| !matches!(k.as_str(), "base" | "own" | "from"));
        }
        input
    }
    pub(crate) fn is_decision(&self) -> bool {
        self.decision_kind().is_some()
            || matches!(
                self.op.as_str(),
                "key.grant" | "key.extend" | "key.revoke" | "issue.relate"
            )
    }

    pub(crate) fn decision_kind(&self) -> Option<&'static str> {
        match self.op.as_str() {
            "request.answer" | "request.stop" => Some("request"),
            "proposal.resolve" => Some("proposal"),
            _ => None,
        }
    }

    pub(crate) fn reviewable(&self, stale: bool) -> bool {
        self.decision_kind().is_some()
            || self.is_save()
            || self.has_command()
            || self.draft_text().is_some()
            || (stale && self.is_decision())
    }

    /// The same comparison drives the dialog and its answer. Compare normalized
    /// values, but keep the original input bytes for fields the editor touched.
    pub(crate) fn changes(
        &self,
        before: &Value,
        current: &Value,
    ) -> Option<serde_json::Map<String, Value>> {
        let before = before.as_object()?;
        let mut fields = self.patch()?;
        fields.retain(|k, v| {
            let old = before
                .get(k)
                .or_else(|| before.get("fields")?.get(own_key(k)?));
            old.is_some_and(|old| old != v) && field(current, k) != v
        });
        Some(fields)
    }

    /// Keep the original bytes for the fields we mean to change. A project
    /// or page replaces a whole row, while a contact or note is a patch.
    fn apply_changes(
        &self,
        input: &mut Value,
        changes: &serde_json::Map<String, Value>,
        current: &Value,
    ) {
        let data = input.as_object_mut().expect("patch has an object input");
        if let Some(own) = data.get_mut("fields").and_then(Value::as_object_mut) {
            own.retain(|k, _| changes.contains_key(&format!("fields.{k}")));
        }
        data.retain(|k, v| match k.as_str() {
            "id" | "expected" | "told" => true,
            "fields" => v.as_object().is_some_and(|own| !own.is_empty()),
            // Where the deals of a stage go that is gone now.
            "moved" => changes.contains_key("stages"),
            _ => changes.contains_key(k),
        });
        for &key in full_fields(&self.op) {
            if !changes.contains_key(key) && !current[key].is_null() {
                data.insert(key.into(), current[key].clone());
            }
        }
    }

    /// Makes something new. A change that waits behind the new one has revision zero as well, but it
    /// does not say everything that a new one needs.
    pub(crate) fn creates(&self) -> bool {
        let v = &self.input;
        let words = |names: &[&str]| names.iter().any(|k| v[k].is_string());
        // The window says of each new record that it is in use, and no change says only that.
        let used = v["archived"] == false;
        v["expected"] == "0"
            && match self.op.as_str() {
                "contact.save" => words(&["name", "email"]) && (used || words(&["project"])),
                "note.save" => {
                    words(&["text", "title"]) && (words(&["contact"]) || v["about"].is_object())
                }
                "company.save" | "deal.save" | "crm.pipeline" => words(&["name"]) && used,
                "crm.field" => words(&["name"]) && words(&["key"]),
                "crm.settings" => false,
                _ => true,
            }
    }

    pub(crate) fn restored_creation(&self) -> bool {
        self.input["expected"] == "0"
            && self.input["id"].is_string()
            && match self.op.as_str() {
                "contact.save" | "note.save" | "company.save" | "deal.save" | "crm.pipeline"
                | "crm.field" => self.creates(),
                "project.save" | "label.save" => self.input["name"].is_string(),
                "milestone.save" => {
                    self.input["project"].is_string() && self.input["name"].is_string()
                }
                "cycle.save" => self.input["start"].is_string() && self.input["end"].is_string(),
                "time.save" => self.input["start"].is_string(),
                _ => false,
            }
    }

    /// Only user-authored text can be copied out of a refused edit.
    pub(crate) fn draft_text(&self) -> Option<String> {
        let v = &self.input;
        let mut parts = match self.op.as_str() {
            "issue.update" => vec![&v["patch"]["title"], &v["patch"]["body"]],
            "issue.create" => vec![&v["fields"]["title"], &v["fields"]["body"]],
            "issue.comment" | "comment.edit" => vec![&v["body"]],
            "page.save" => vec![&v["title"], &v["markdown"]],
            "project.save" => vec![&v["name"], &v["goal"]],
            "milestone.save" | "cycle.save" | "label.save" | "view.save" | "crm.field"
            | "crm.pipeline" => vec![&v["name"]],
            "company.save" => vec![&v["name"], &v["about"]],
            "deal.save" => vec![&v["name"], &v["about"], &v["reason"]],
            "contact.save" => CONTACT_FIELDS.into_iter().map(|k| &v[k]).collect(),
            "note.save" => vec![&v["title"], &v["text"]],
            "time.save" => vec![&v["note"]],
            "request.ask" => vec![&v["question"]],
            "request.answer" => vec![&v["reply"]["text"]],
            _ => vec![],
        };
        parts.extend([&v["evidence"]["source_ref"], &v["evidence"]["note"]]);
        let text = parts
            .into_iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>();
        (!text.is_empty()).then(|| text.join("\n\n"))
    }

    pub(crate) fn patch(&self) -> Option<serde_json::Map<String, Value>> {
        replacement(&self.op)?;
        if self.input.get("evidence").is_some() {
            return None;
        }
        let mut fields = self
            .input
            .get("patch")
            .unwrap_or(&self.input)
            .as_object()?
            .clone();
        let page = self.op == "page.save";
        fields.retain(|k, _| match k.as_str() {
            "id" | "expected" => false,
            "base" | "own" => !page,
            // Of a mail this is who wrote it.
            "from" => self.op == "note.save",
            // Says how it is meant, and is no part of the record.
            "told" | "moved" => false,
            _ => true,
        });
        // Match the values stored by the server, both when comparing a
        // receipt and when applying it locally. Keep the POST bytes intact.
        match self.op.as_str() {
            "issue.transition" => fields.retain(|k, _| k == "status"),
            "issue.update" => {
                // A command that changes expires_at, never a row field.
                fields.remove("renew_backlog");
                if let Some(labels) = fields.get_mut("labels")
                    && labels.is_array()
                {
                    let mut ids =
                        serde_json::from_value::<Vec<zack_proto::Id>>(labels.clone()).ok()?;
                    ids.sort_unstable();
                    ids.dedup();
                    *labels = serde_json::json!((!ids.is_empty()).then_some(ids));
                }
            }
            "contact.save" | "company.save" | "deal.save" => {
                for value in fields.values_mut() {
                    match value {
                        Value::String(text) => {
                            let text = text.trim();
                            *value = serde_json::json!((!text.is_empty()).then_some(text));
                        }
                        Value::Array(all) if all.is_empty() => *value = Value::Null,
                        _ => {}
                    }
                }
                // Two people can fill two own fields of one record.
                if let Some(Value::Object(own)) = fields.remove("fields") {
                    let own = own.into_iter().map(|(k, v)| (format!("fields.{k}"), v));
                    fields.extend(own);
                }
            }
            "time.save" => {
                // It only decides which day this is.
                fields.remove("zone");
                for key in ["start", "end"] {
                    if let Some(at) = fields.get_mut(key).filter(|at| !at.is_null()) {
                        *at = instant(at)?;
                    }
                }
            }
            "note.save" => {
                if let Some(at) = fields.get_mut("at") {
                    *at = instant(at)?;
                }
                if let Some(names) = fields.get_mut("attendees") {
                    let all = names
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str);
                    *names = serde_json::json!(all.map(str::trim).collect::<Vec<_>>());
                }
            }
            _ => {}
        }
        Some(fields)
    }

    /// What `id` names here. Rows of two kinds can have the same id.
    pub(crate) fn kind(&self) -> &str {
        match self.op.as_str() {
            "issue.create" => "issue",
            "issue.comment" => "comment",
            "key.grant" => "request",
            "time.lock" => "time_lock",
            op => replacement(op).or(self.decision_kind()).unwrap_or(op),
        }
    }

    /// The operation and its input as the server gets them. An entry and what a project is worth are
    /// two kinds of rows here and one operation there.
    pub(crate) fn wire(&self) -> (&str, Value) {
        let mut input = self.input.clone();
        match self.op.as_str() {
            "time.save" => {
                // A stop holds whatever the server knows of the timer by now, as long as it is there.
                let stop = |o: &serde_json::Map<String, Value>| {
                    o.len() == 3 && o.get("end").is_some_and(Value::is_string)
                };
                if input["expected"] == "0" && input.as_object().is_some_and(stop) {
                    input["expected"] = "1".into();
                }
                ("time.save", serde_json::json!({ "entry": input }))
            }
            "time.worth" => ("time.save", serde_json::json!({ "project": input })),
            "time.lock" => ("time.save", serde_json::json!({ "lock": input })),
            "time.import" => ("time.save", serde_json::json!({ "import": input })),
            "crm.field" => ("crm.save", serde_json::json!({ "field": input })),
            "crm.pipeline" => ("crm.save", serde_json::json!({ "pipeline": input })),
            "crm.settings" => {
                // There is only one of them, so the server asks for no ID.
                input.as_object_mut().and_then(|o| o.remove("id"));
                ("crm.save", serde_json::json!({ "settings": input }))
            }
            op => (op, input),
        }
    }

    pub fn subject(&self) -> &str {
        self.input["issue"]
            .as_str()
            // An entry only mentions its issue.
            .filter(|_| self.op != "time.save")
            .or_else(|| self.input["id"].as_str())
            .unwrap_or_default()
    }

    /// The day of the hours in this write, if it says one.
    fn day(&self) -> Option<chrono::NaiveDate> {
        let at = self.input["start"].as_str().or(self.input["end"].as_str());
        let at = at?.parse::<chrono::DateTime<chrono::Utc>>().ok()?;
        Some(at.with_timezone(&chrono::Local).date_naive())
    }
    /// Closes one of these days. An unknown one counts as closed, and so does the day after: a clock
    /// that was ahead can have said it.
    fn closes_any(&self, days: &[Option<chrono::NaiveDate>]) -> bool {
        let opens = self.input["archived"] == true || self.input["state"] == "returned";
        if self.op != "time.lock" || opens {
            return false;
        }
        let day = |k: &str| self.input[k].as_str()?.parse::<chrono::NaiveDate>().ok();
        let (from, until) = (day("from"), day("until").and_then(|d| d.succ_opt()));
        days.iter()
            .any(|d| d.is_none_or(|d| from.is_none_or(|f| f <= d) && until.is_none_or(|u| d <= u)))
    }
    fn waits_for(&self, blocked: &std::collections::HashSet<String>) -> bool {
        fn references(value: &Value, ids: &std::collections::HashSet<String>) -> bool {
            match value {
                Value::String(s) => !s.is_empty() && ids.contains(s),
                Value::Array(a) => a.iter().any(|v| references(v, ids)),
                Value::Object(o) => o.values().any(|v| references(v, ids)),
                _ => false,
            }
        }
        !blocked.is_empty()
            && (blocked.contains(self.subject()) || references(&self.input, blocked))
    }
}

// These are the editable rows the desktop projects. The registry test requires
// an explicit decision for each new write and each new replica kind.
pub(crate) const REPLACEMENTS: &[(&str, &str)] = &[
    ("issue.update", "issue"),
    ("issue.transition", "issue"),
    ("comment.edit", "comment"),
    ("page.save", "page"),
    ("project.save", "project"),
    ("contact.save", "contact"),
    ("note.save", "contact_note"),
    ("company.save", "company"),
    ("deal.save", "deal"),
    ("crm.field", "crm_field"),
    ("crm.pipeline", "crm_pipeline"),
    ("crm.settings", "crm_settings"),
    ("milestone.save", "milestone"),
    ("cycle.save", "cycle"),
    ("label.save", "label"),
    ("view.save", "saved_view"),
    ("time.save", "time_entry"),
    ("time.worth", "time_project"),
];
/// These saves name only the fields that somebody changed.
fn patches(op: &str) -> bool {
    matches!(
        op,
        "comment.edit"
            | "contact.save"
            | "note.save"
            | "company.save"
            | "deal.save"
            | "crm.field"
            | "crm.pipeline"
            | "crm.settings"
            | "time.save"
            | "time.worth"
    )
}
/// Of these a comparison says whose they are, whatever was changed.
fn has_name(op: &str) -> bool {
    patches(op)
        && !matches!(
            op,
            "comment.edit" | "note.save" | "crm.settings" | "time.save" | "time.worth"
        )
}
fn own_key(name: &str) -> Option<&str> {
    name.strip_prefix("fields.")
}
/// A field of a row by the name that [`Pending::patch`] gives it. An own field stands one level
/// deeper in a row.
pub(crate) fn field<'a>(row: &'a Value, name: &str) -> &'a Value {
    match (row.get(name), own_key(name)) {
        (None, Some(key)) => &row["fields"][key],
        _ => &row[name],
    }
}
pub(crate) fn set_field(row: &mut Value, name: &str, value: Value) {
    match own_key(name) {
        None => row[name] = value,
        Some(key) => {
            let own = &mut row["fields"];
            if value.is_null() {
                own.as_object_mut().and_then(|own| own.remove(key));
            } else {
                own[key] = value;
            }
        }
    }
}
/// UTC +00:00 and Z denote the same instant. Postgres timestamps have microsecond precision.
fn instant(at: &Value) -> Option<Value> {
    let time = at.as_str()?.parse::<zack_proto::Time>().ok()?;
    let time = zack_proto::Time::from_timestamp_micros(time.timestamp_micros())?;
    Some(serde_json::json!(time))
}
pub(crate) fn replacement(op: &str) -> Option<&'static str> {
    REPLACEMENTS
        .iter()
        .find_map(|&(name, kind)| (op == name).then_some(kind))
}

/// A cache from before replicas were bound to an identity. It says nothing about its owner, so its
/// writes are only ever shown, never sent and never moved to another store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Legacy {
    pub path: PathBuf,
    /// How many edits never reached a server. `None` when the file cannot be read.
    pub unsent: Option<usize>,
}
impl Legacy {
    pub fn notice(&self) -> String {
        let name = self.path.file_name().unwrap_or_default().to_string_lossy();
        match self.unsent {
            Some(n) => tn!("store.unsent_in_legacy_cache", n, name = name),
            None => t!("store.legacy_cache_cannot_be_read", name = name),
        }
    }
}
/// Legacy caches in `dir` with unsent edits. `open` is the replica in use. Bound replicas are named
/// after a hash, everything else is from before.
pub fn legacy(dir: &Path, open: &Path) -> Vec<Legacy> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut found: Vec<Legacy> = files
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|x| x == "sqlite3") && p.is_file())
        .filter(|p| p.file_name() != open.file_name() && !recovery::bound(p))
        .map(|path| {
            let unsent = unsent(&path).map(|q| q.len());
            if let Err(e) = &unsent {
                tracing::warn!("{} not read: {e}", path.display());
            }
            Legacy {
                path,
                unsent: unsent.ok(),
            }
        })
        .filter(|l| l.unsent != Some(0))
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}
/// The queued writes of any replica file, in order. Opened read-only: nothing is claimed, migrated
/// or sent.
pub fn unsent(path: &Path) -> Result<Vec<Pending>> {
    // Not `immutable`: after a crash the newest edits are still in the write-ahead log.
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(path, flags)?;
    read_queue(&db)
}
fn read_queue(db: &Connection) -> Result<Vec<Pending>> {
    if has_table(db, "pending")? {
        queue(db)
    } else {
        Ok(vec![])
    }
}
fn has_table(db: &Connection, name: &str) -> Result<bool> {
    db.prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?1")?
        .exists([name])
}
/// Edits of any replica file that the server did not take: key, edit, and what the server said.
pub fn refused(path: &Path) -> Result<Vec<(String, Value, Value)>> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(path, flags)?;
    if has_table(&db, "conflicts")? {
        conflicts(&db)
    } else {
        Ok(vec![])
    }
}
fn conflicts(db: &Connection) -> Result<Vec<(String, Value, Value)>> {
    let mut q = db.prepare_cached(
        "SELECT key,local,remote FROM conflicts
            WHERE coalesce(json_extract(local,'$.kept'),0)=0 AND key<>'drafts' ORDER BY rowid",
    )?;
    let rows = q.query_map([], |r| Ok((r.get(0)?, json(r.get(1)?), json(r.get(2)?))))?;
    rows.collect()
}
fn queue(db: &Connection) -> Result<Vec<Pending>> {
    let mut q = db.prepare_cached("SELECT key,op,input,base_rev FROM pending ORDER BY order_no")?;
    q.query_map([], pending_row)?.collect()
}
fn pending_row(r: &rusqlite::Row<'_>) -> Result<Pending> {
    Ok(Pending {
        key: r.get(0)?,
        op: r.get(1)?,
        input: json(r.get(2)?),
        base_rev: r.get(3)?,
    })
}

/// The replica holds workspace content, so only this user may enter its folder.
fn private_dir(dir: &Path) {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    if let Err(e) = b.create(dir) {
        tracing::warn!("{} not created: {e}", dir.display());
    }
}

// Dropping the window closes a channel, but its worker can still own the
// last WAL connection. Serialize that final cleanup with opening a replica.
// No ordinary transaction or network request holds this lock.
static HANDOFF: std::sync::Mutex<()> = std::sync::Mutex::new(());
pub struct Store {
    db: Connection,
    /// The rows as they were read the last time, by a hash of what the file says about them.
    parsed: RefCell<HashMap<u64, Arc<Row>>>,
    pub(crate) unreadable: Vec<Legacy>,
}
impl Store {
    pub(crate) fn close(self) {
        let _handoff = HANDOFF.lock().unwrap_or_else(|e| e.into_inner());
        drop(self);
    }
    pub fn open(path: Option<&Path>) -> Result<Self> {
        let _handoff = HANDOFF.lock().unwrap_or_else(|e| e.into_inner());
        let mut db = match path {
            Some(p) => {
                // The first start has no folder yet. If this fails, opening reports the path.
                if let Some(dir) = p.parent() {
                    private_dir(dir);
                }
                Connection::open(p)?
            }
            None => Connection::open_in_memory()?,
        };
        // journal_mode persists. A reconnect must not try to change the journal
        // while the preceding window is closing its last WAL connection.
        if path.is_some()
            && db.pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0))? != "wal"
        {
            db.pragma_update(None, "journal_mode", "WAL")?;
        }
        init(&mut db)?;
        Ok(Self {
            db,
            parsed: RefCell::default(),
            unreadable: Vec::new(),
        })
    }

    /// Claim an empty store for `who`. False when it already holds anything of somebody else, or
    /// of nobody known.
    pub fn bind(&mut self, who: &Identity) -> Result<bool> {
        // Takes the write lock first, so two starts cannot both find the store empty.
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO checkpoint(workspace,seq,epoch,origin,workspace_id,actor_id,connection_id)
             SELECT ?1,'0','',?2,?3,?4,?5
             WHERE NOT EXISTS(SELECT 1 FROM checkpoint) AND NOT EXISTS(SELECT 1 FROM replica)
              AND NOT EXISTS(SELECT 1 FROM pending) AND NOT EXISTS(SELECT 1 FROM conflicts)",
            params![
                MAIN,
                who.origin,
                who.workspace_id,
                who.actor_id,
                who.connection_id
            ],
        )?;
        tx.commit()?;
        self.belongs_to(who)
    }
    pub fn belongs_to(&self, who: &Identity) -> Result<bool> {
        self.db
            .prepare_cached(
                "SELECT 1 FROM checkpoint WHERE workspace=?1
                 AND origin=?2 AND workspace_id=?3 AND actor_id=?4 AND connection_id=?5",
            )?
            .exists(params![
                MAIN,
                who.origin,
                who.workspace_id,
                who.actor_id,
                who.connection_id
            ])
    }

    /// The server confirmed that this installation is the one the store is bound to, and served it.
    pub fn prove(&mut self, installation: &str) -> Result<()> {
        self.db.execute(
            "UPDATE checkpoint SET proven=?2 WHERE workspace=?1",
            [MAIN, installation],
        )?;
        Ok(())
    }
    /// The server refused this installation. Its rows wait until it is confirmed again.
    pub fn disprove(&mut self, installation: &str) -> Result<()> {
        self.db.execute(
            "UPDATE checkpoint SET proven=NULL WHERE workspace=?1 AND proven=?2",
            [MAIN, installation],
        )?;
        Ok(())
    }
    /// Whether the server did, and has not refused it since. Only then may the rows be shown without
    /// asking it again.
    pub fn is_proven(&self, installation: &str) -> Result<bool> {
        self.db
            .prepare_cached("SELECT 1 FROM checkpoint WHERE workspace=?1 AND proven=?2")?
            .exists([MAIN, installation])
    }

    pub fn has_collections(&self) -> Result<bool> {
        self.db
            .prepare_cached("SELECT 1 FROM replica WHERE kind='key_collection'")?
            .exists([])
    }

    /// Another number whenever somebody else wrote to this file, and not after a write of our own.
    pub(crate) fn others(&self) -> Result<i64> {
        self.db.query_row("PRAGMA data_version", [], |r| r.get(0))
    }

    /// Read one consistent frame even if another window is syncing to this file.
    pub(crate) fn view(&self) -> Result<View> {
        let tx = self.db.unchecked_transaction()?;
        let view = View {
            rows: self.rows()?,
            pending: self.pending()?,
            restores: restores(&tx)?,
        };
        tx.commit()?;
        Ok(view)
    }

    /// Every row. Only one that says something new is parsed.
    pub fn rows(&self) -> Result<Vec<Arc<Row>>> {
        let mut q = self
            .db
            .prepare_cached("SELECT kind,id,rev,json FROM replica ORDER BY kind,id")?;
        let mut known = self.parsed.borrow_mut();
        let old = std::mem::take(&mut *known);
        let rows = q.query_map([], |r| {
            let mut text = DefaultHasher::new();
            for n in 0..4 {
                r.get_ref(n)?.as_bytes()?.hash(&mut text);
            }
            let text = text.finish();
            let row = match old.get(&text) {
                Some(row) => row.clone(),
                None => Arc::new(Row {
                    kind: r.get(0)?,
                    id: r.get(1)?,
                    rev: r.get(2)?,
                    data: json(r.get(3)?),
                }),
            };
            known.insert(text, row.clone());
            Ok(row)
        })?;
        rows.collect()
    }

    /// The page as this replica has it.
    pub(crate) fn page(&self, id: &str) -> Result<Option<Value>> {
        let mut q = self
            .db
            .prepare_cached("SELECT json,rev FROM replica WHERE kind='page' AND id=?1")?;
        let row = q.query_row([id], |r| {
            let mut page = json(r.get(0)?);
            page["rev"] = Value::String(r.get(1)?);
            Ok(page)
        });
        row.optional()
    }

    /// Replace the whole replica and move the checkpoint, all or nothing.
    pub fn replace(&mut self, ws: &str, rows: &[Row], seq: &str, epoch: &str) -> Result<()> {
        self.replace_from(ws, rows, seq, epoch, None)
    }
    pub(crate) fn replace_from(
        &mut self,
        ws: &str,
        rows: &[Row],
        seq: &str,
        epoch: &str,
        restores: Option<&str>,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM replica", [])?;
        for r in rows {
            put(&tx, r)?;
        }
        checkpoint(&tx, ws, seq, epoch, restores)?;
        tx.commit()
    }

    /// Apply ordered deltas and move the checkpoint in one transaction.
    pub fn apply(&mut self, ws: &str, deltas: &[Delta], seq: &str, epoch: &str) -> Result<()> {
        self.apply_from(ws, deltas, seq, epoch, None)
    }
    pub(crate) fn apply_from(
        &mut self,
        ws: &str,
        deltas: &[Delta],
        seq: &str,
        epoch: &str,
        restores: Option<&str>,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        for d in deltas {
            match d {
                Delta::Upsert(r) => put(&tx, r)?,
                Delta::Remove { kind, id } => {
                    tx.execute(
                        "DELETE FROM replica WHERE kind=?1 AND id=?2",
                        params![kind, id],
                    )?;
                }
            }
        }
        checkpoint(&tx, ws, seq, epoch, restores)?;
        tx.commit()
    }

    pub(crate) fn restore_counter(&self) -> Result<Option<String>> {
        restores(&self.db)
    }

    /// What the server last said about itself, see [`Store::hear`].
    pub(crate) fn heard(&self) -> Result<(Option<String>, Option<String>)> {
        let said = self
            .db
            .query_row(
                "SELECT knows,zone FROM checkpoint WHERE workspace=?1",
                [MAIN],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(said.unwrap_or_default())
    }
    /// Keeps the names of what the server knows and the time zone in the profile of this person, for
    /// a start without a connection. A replica belongs to one connection, so they do as well.
    pub(crate) fn hear(&self, knows: &str, zone: Option<&str>) -> Result<()> {
        self.db.execute(
            "UPDATE checkpoint SET knows=?2,zone=?3 WHERE workspace=?1",
            params![MAIN, knows, zone],
        )?;
        Ok(())
    }

    /// Saved cursor and epoch.
    pub fn checkpoint(&self, ws: &str) -> Result<Option<(String, String)>> {
        self.db
            .query_row(
                "SELECT seq,epoch FROM checkpoint WHERE workspace=?1 AND kinds=?2",
                params![ws, replica_format()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
    }

    /// A replayed receipt or restored server can reuse a sequence we
    /// already passed. Keep the last replica until its replacement arrives.
    pub(crate) fn refresh_snapshot(&self) -> Result<()> {
        self.db
            .execute("UPDATE checkpoint SET seq='0' WHERE workspace=?1", [MAIN])?;
        Ok(())
    }

    /// Forget the rows and the cursor, not whose replica this is.
    pub fn reset(&mut self) -> Result<()> {
        self.db
            .execute_batch("DELETE FROM replica; UPDATE checkpoint SET seq='0',epoch='';")
    }

    pub fn push(&mut self, p: &Pending) -> Result<()> {
        self.push_replacing(p, None, restores(&self.db)?.as_deref())
    }
    /// Only retire a refused draft once its replacement is on disk.
    pub(crate) fn push_replacing(
        &mut self,
        p: &Pending,
        replaces: Option<&str>,
        restores: Option<&str>,
    ) -> Result<()> {
        self.push_seen(p, replaces, restores, None)
    }
    pub(crate) fn push_seen(
        &mut self,
        p: &Pending,
        replaces: Option<&str>,
        restores: Option<&str>,
        seen: Option<&Row>,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::insert(&tx, p, restores, seen, None)?;
        if let Some(key) = replaces {
            tx.execute("DELETE FROM conflicts WHERE key=?1", [key])?;
        }
        Self::leave_field(&tx, p)?;
        tx.commit()
    }
    /// The words of a field go from the drafts into the queue in one step. The end of the app between
    /// two steps would leave an older half of them behind, and the next start would send it last.
    fn leave_field(tx: &Connection, p: &Pending) -> Result<()> {
        if !matches!(p.op.as_str(), "issue.update" | "contact.save") {
            return Ok(());
        }
        let mut q = tx.prepare_cached("SELECT local FROM conflicts WHERE key=?1")?;
        let kept = q.query_row([DRAFTS], |r| r.get(0).map(json)).optional()?;
        if let Some(mut local) = kept
            && left_field(&mut local["input"], p)
        {
            let any = holds_text(&local["input"]).then_some(&local["input"]);
            Self::write_drafts(tx, any, local["joins"].clone())?;
        }
        Ok(())
    }
    fn insert(
        db: &Connection,
        p: &Pending,
        restores: Option<&str>,
        seen: Option<&Row>,
        retry_from: Option<&Value>,
    ) -> Result<()> {
        let mut input = p.input.clone();
        let mut base = p.base_rev.clone();
        let mut before = None;
        if let Some(mut fields) = p.patch() {
            let id = p.input["id"].as_str();
            let original = match seen {
                Some(r) => Some(r.data.clone()),
                None => db
                    .query_row(
                        "SELECT json FROM replica WHERE kind=?1 AND id=?2 AND rev=?3",
                        params![replacement(&p.op), id, base],
                        |r| r.get(0).map(json),
                    )
                    .optional()?,
            };
            // A sparse write still needs a subject if the row disappears.
            if has_name(&p.op) {
                fields.entry("name").or_insert(Value::Null);
            }
            if retry_from.is_some() {
                for &k in full_fields(&p.op) {
                    fields.entry(k).or_insert(Value::Null);
                }
            }
            // The UI can send two edits before it has seen a new frame.
            let mut earlier = db.prepare_cached(
                "SELECT key,op,input,base_rev FROM pending WHERE json_extract(input,'$.id')=?1
                 AND undo_after=0 ORDER BY order_no",
            )?;
            for (k, v) in &mut fields {
                *v = original
                    .as_ref()
                    .map_or(Value::Null, |row| field(row, k).clone());
            }
            for edit in earlier.query_map([id], pending_row)? {
                let edit = edit?;
                // Another window can be editing the same comment from the same revision.
                // A queued body is no proof that this writer saw it.
                if p.op == "comment.edit" || edit.kind() != p.kind() {
                    continue;
                }
                let Some(patch) = edit.patch() else { continue };
                for (k, v) in &mut fields {
                    if let Some(previous) = patch.get(k) {
                        *v = previous.clone();
                        if edit.base_rev.parse::<u64>().ok() < base.parse::<u64>().ok() {
                            base.clone_from(&edit.base_rev);
                            input["expected"] = Value::String(base.clone());
                        }
                    }
                }
            }
            if original.is_some() {
                let current = Value::Object(fields);
                if let Some(old) = retry_from {
                    let changes = p
                        .changes(old, &current)
                        .ok_or(rusqlite::Error::InvalidQuery)?;
                    if changes.is_empty() {
                        return Ok(());
                    }
                    p.apply_changes(&mut input, &changes, &current);
                }
                before = Some(current.to_string());
            }
        }
        db.execute(
            "INSERT INTO pending(key,op,input,base_rev,before_json,order_no,restores,sent_on)
             VALUES(?1,?2,?3,?4,?5,(SELECT coalesce(max(order_no),0)+1 FROM pending),?6,'')",
            params![p.key, p.op, input.to_string(), base, before, restores],
        )?;
        Ok(())
    }

    pub(crate) fn next_write(
        &self,
        blocked: &std::collections::HashSet<String>,
    ) -> Result<Option<Delivery>> {
        let mut q = self.db.prepare_cached(
            "SELECT key,op,input,base_rev,coalesce(attempt,key),restores,undo_after FROM pending ORDER BY order_no",
        )?;
        let mut rows = q.query([])?;
        let mut waiting = blocked.clone();
        // The days of hours that wait. Nobody closes these days before the hours are there.
        let mut held: Vec<Option<chrono::NaiveDate>> = vec![];
        while let Some(row) = rows.next()? {
            let p = pending_row(row)?;
            if p.waits_for(&waiting) || p.closes_any(&held) {
                if p.op == "time.save" {
                    held.push(p.day());
                }
                // Older inverses cannot pass an outstanding newer receipt.
                if row.get::<_, bool>(6)? {
                    waiting.insert(String::new());
                }
                if let Some(id) = p.input["id"].as_str() {
                    waiting.insert(id.to_owned());
                }
            } else {
                return Ok(Some(Delivery {
                    write: p,
                    attempt: row.get(4)?,
                    restores: row.get(5)?,
                }));
            }
        }
        Ok(None)
    }
    /// Reconcile a definitive refusal with the intent still on disk.
    /// The object may already have the desired value from another client.
    pub(crate) fn resolve(&self, p: &Pending, rev: Option<&str>) -> Result<Resolution> {
        let undo = self
            .db
            .query_row(
                "SELECT undo_after FROM pending WHERE key=?1 AND base_rev=?2",
                params![p.key, p.base_rev],
                |r| r.get::<_, bool>(0),
            )
            .optional()?;
        if undo != Some(false) {
            return Ok(Resolution::Done(None));
        }
        // A page that says what it started from was merged already, word by word.
        let fields = p.patch().filter(|m| !m.is_empty() || p.has_command());
        let Some(fields) = fields.filter(|_| !p.is_merged()) else {
            return Ok(Resolution::Compare);
        };
        let mut resolution = Resolution::Compare;
        if let Some(rev) = rev {
            let values = self
                .db
                .query_row(
                    "SELECT before_json,json FROM pending JOIN replica
             ON kind=?4 AND id=?2 AND rev=?3 WHERE key=?1",
                    params![p.key, p.subject(), rev, replacement(&p.op)],
                    |r| Ok((r.get::<_, Option<String>>(0)?.map(json), json(r.get(1)?))),
                )
                .optional()?;
            let Some((before, current)) = values else {
                return Ok(Resolution::Compare);
            };
            if (!p.has_command() && fields.iter().all(|(k, v)| field(&current, k) == v))
                || (p.is_save()
                    && before
                        .as_ref()
                        .and_then(|b| p.changes(b, &current))
                        .is_some_and(|c| c.is_empty()))
            {
                return Ok(Resolution::Done(None));
            }
            // Old queues have no saved base. Never guess what the user saw.
            if let Some(old) = before {
                if replacement(&p.op) == Some("issue")
                    // A yes or a no to finished work counts only for what was read.
                    && !(p.op == "issue.transition" && old["status"] == "in_review")
                    && fields
                        .iter()
                        .all(|(k, v)| current[k] == *v || old.get(k) == Some(&current[k]))
                {
                    return Ok(Resolution::Rebase {
                        input: p.input.clone(),
                        before: old,
                    });
                }
                if (patches(&p.op) || p.op == "project.save")
                    && current["archived"] != true
                    && let Some(changes) = p.changes(&old, &current)
                    && changes.keys().all(|k| field(&current, k) == field(&old, k))
                {
                    let mut input = p.input.clone();
                    p.apply_changes(&mut input, &changes, &current);
                    // Carry the new baseline through another refusal. A copied
                    // field must never become our own edit on the next attempt.
                    let mut base = old;
                    for &key in full_fields(&p.op) {
                        base[key] = current[key].clone();
                    }
                    if has_name(&p.op) {
                        base["name"] = current["name"].clone();
                    }
                    // A later queued save can already contain the whole edit.
                    // Give it the original baseline before deciding to resend.
                    resolution = Resolution::Rebase {
                        input,
                        before: base,
                    };
                }
            }
        }
        if p.has_command() || p.op == "comment.edit" {
            return Ok(Resolution::Compare);
        }
        // Each stage that a deal comes to makes tasks and a line of its own. So a step is sent again,
        // also when a later one waits behind it.
        if p.op == "deal.save"
            && fields.contains_key("stage")
            && matches!(resolution, Resolution::Rebase { .. })
        {
            return Ok(resolution);
        }
        let mut later = self.db.prepare_cached(
            "SELECT key,op,input,base_rev FROM pending WHERE order_no >
             (SELECT order_no FROM pending WHERE key=?1) AND json_extract(input,'$.id')=?2
             AND json_type(input,'$.evidence') IS NULL AND undo_after=0",
        )?;
        for next in later.query_map(params![p.key, p.subject()], pending_row)? {
            let next = next?;
            if next.kind() == p.kind()
                && let Some(newer) = next.patch()
                && fields.keys().all(|k| newer.get(k).is_some())
            {
                return Ok(Resolution::Done(
                    (p.is_save() && p.op == next.op).then_some(next.key),
                ));
            }
        }
        Ok(resolution)
    }

    pub(crate) fn retire(&mut self, p: &Pending, successor: Option<String>) -> Result<()> {
        let tx = self.db.transaction()?;
        let old = unqueue(&tx, p)?;
        // Two offline saves can become one comparison. The later edit saw
        // the earlier one optimistically, not as a confirmed server value.
        if let (Some(key), Some(old)) = (successor, old) {
            let next = tx.query_row(
                "SELECT before_json FROM pending WHERE key=?1",
                [&key],
                |r| r.get::<_, Option<String>>(0),
            )?;
            let base = old.zip(next).map(|(old, next)| {
                let mut next = json(next);
                if let Value::Object(first) = json(old) {
                    for (field, value) in first {
                        if next.get(&field) == p.patch().and_then(|mut m| m.remove(&field)).as_ref()
                        {
                            next[field] = value;
                        }
                    }
                }
                next.to_string()
            });
            tx.execute(
                "UPDATE pending SET before_json=?1 WHERE key=?2",
                params![base, key],
            )?;
        }
        tx.commit()
    }

    /// The original attempt was definitively refused. Keep the local undo key
    /// and queue position, but commit a new idempotency key with the new bytes.
    pub(crate) fn rebase(
        &self,
        p: &Pending,
        rev: &str,
        input: &Value,
        before: &Value,
    ) -> Result<()> {
        self.db.execute(
            "UPDATE pending SET base_rev=?2,input=json_set(?5,'$.expected',?2),attempt=?3,sent_on='',before_json=?6
             WHERE key=?1 AND base_rev=?4 AND undo_after=0",
            params![p.key, rev, uuid::Uuid::new_v4().to_string(), p.base_rev,input.to_string(),before.to_string()],
        )?;
        Ok(())
    }

    pub fn pending(&self) -> Result<Vec<Pending>> {
        queue(&self.db)
    }

    /// Timers that wait here may come from a clock that was ahead. Nobody sends anything before that
    /// clock is right again, so what lies in the future now shows how far it was off. All of them move
    /// by the same amount: how long something took is what somebody knows best. If one still runs, no
    /// clock knows how long already. Then they all wait, by their IDs, until a person says when it
    /// began, and that says for all of them how far the clock was off. The write keeps in `asks` that
    /// it waits for this, because a moment later its start is in the future no more. Answers whether
    /// something changed, and who waits.
    pub(crate) fn set_clocks_back(
        &mut self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<(bool, std::collections::HashSet<String>)> {
        type At = chrono::DateTime<chrono::Utc>;
        type Waits = (String, Value, &'static str, At);
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let write = |key: &str, input: &Value| {
            tx.execute(
                "UPDATE pending SET input=?2 WHERE key=?1",
                params![key, input.to_string()],
            )
        };
        let time = |v: &Value| v.as_str().and_then(|t| t.parse::<At>().ok());
        let rows = tx
            .prepare_cached("SELECT key,input FROM pending WHERE op='time.save' AND sent_on='' ORDER BY order_no")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, json(r.get(1)?))))?
            .collect::<Result<Vec<_>>>()?;
        let mut waiting: Vec<Waits> = vec![];
        let mut changed = false;
        for (key, input) in &rows {
            let mut same = rows.iter().filter(|r| r.1["id"] == input["id"]);
            if same.any(|r| r.1["archived"] == true) {
                // Somebody threw it away, so its start is no question any more.
                if input["asks"] == true {
                    let mut input = input.clone();
                    input["start"] = serde_json::json!(time(&input["start"]).map(|t| t.min(now)));
                    input.as_object_mut().and_then(|o| o.remove("asks"));
                    write(key, &input)?;
                    changed = true;
                }
                continue;
            }
            let starts = input["start"].is_string() && input["end"].is_null();
            let stops = input["end"].is_string() && input.as_object().is_some_and(|o| o.len() == 3);
            let field = if starts { "start" } else { "end" };
            if let Some(at) = time(&input[field]).filter(|_| starts || stops) {
                waiting.push((key.clone(), input.clone(), field, at));
            }
        }
        let ids = |all: &[Waits]| {
            let all = all.iter().filter_map(|w| w.1["id"].as_str());
            all.map(String::from).collect()
        };
        let asks = waiting.iter().find(|w| w.1["asks"] == true);
        // Every start ends the timer before it, so only the last one can still run.
        let mut seen = std::collections::HashSet::new();
        let last = waiting.iter().filter(|w| seen.insert(w.1["id"].as_str()));
        let last = last.filter(|w| w.2 == "start").max_by_key(|w| w.3);
        let runs = asks.or(last.filter(|w| {
            let mut all = waiting.iter().filter(|o| o.1["id"] == w.1["id"]);
            all.all(|o| o.2 == "start") && (w.3 - now).num_seconds() > 60
        }));
        let (ahead, said) = match runs.cloned() {
            Some((key, mut input, _, at)) => {
                let later = rows
                    .iter()
                    .filter(|r| r.0 != key && r.1["id"] == input["id"]);
                let mut said = later.filter_map(|r| Some((r.0.clone(), time(&r.1["start"])?)));
                let Some((said, began)) = said.next_back().filter(|said| said.1 <= now) else {
                    let new = input["asks"] != true;
                    if new {
                        input["asks"] = true.into();
                        write(&key, &input)?;
                    }
                    tx.commit()?;
                    return Ok((changed || new, ids(&waiting)));
                };
                for w in waiting.iter_mut().filter(|w| w.0 == key) {
                    if w.1.as_object_mut().and_then(|o| o.remove("asks")).is_some() {
                        write(&key, &w.1)?;
                        changed = true;
                    }
                }
                (Some(at - began), Some(said))
            }
            None => (waiting.iter().map(|w| w.3 - now).max(), None),
        };
        if let Some(ahead) = ahead.filter(|d| *d > chrono::Duration::zero()) {
            waiting.retain(|w| Some(&w.0) != said.as_ref());
            for (key, mut input, field, at) in waiting {
                input[field] = serde_json::json!(at - ahead);
                write(&key, &input)?;
                changed = true;
            }
        }
        tx.commit()?;
        Ok((changed, Default::default()))
    }

    /// The work on one page, read, changed by `f` and written back in one step. Nothing else touches it.
    pub(crate) fn work<T>(&mut self, page: &str, f: impl FnOnce(&mut Work) -> T) -> Result<T> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let out = work(&tx, page, f)?;
        tx.commit()?;
        Ok(out)
    }

    /// The edit of one page goes on as an edit of another one, in one step: it is never on neither.
    pub(crate) fn hand_over(
        &mut self,
        from: &str,
        to: &str,
        take: impl FnOnce(&mut Work) -> Option<Held>,
        put: impl FnOnce(&mut Work, Held),
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(held) = work(&tx, from, take)? {
            work(&tx, to, |w| put(w, held))?;
        }
        tx.commit()
    }

    fn inverse(tx: &Connection, receipt: &UndoReceipt, position: Option<i64>) -> Result<()> {
        let key = uuid::Uuid::new_v4().to_string();
        Self::insert(
            tx,
            &Pending {
                key: key.clone(),
                op: "event.undo".into(),
                input: serde_json::json!({"event_id":receipt.event}),
                base_rev: "0".into(),
            },
            receipt.restores.as_deref(),
            None,
            None,
        )?;
        if let Some(text) = &receipt.text {
            tx.execute(
                "UPDATE pending SET before_json=json_quote(?1) WHERE key=?2",
                params![text, key],
            )?;
        }
        if let Some(position) = position {
            // The newer part of a step was still in flight at Undo. Its
            // inverse belongs ahead of those already queued for older parts.
            tx.execute(
                "UPDATE pending SET order_no=?1 WHERE key=?2",
                params![position, key],
            )?;
        }
        Ok(())
    }

    /// Cancel a whole local action. A missing reply is not proof of non-delivery:
    /// in that case keep the original key and invert its receipt when it arrives.
    pub(crate) fn undo(
        &mut self,
        keys: &[String],
        done: &std::collections::HashMap<String, UndoReceipt>,
        uncertain: &std::collections::HashSet<String>,
    ) -> Result<bool> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut queued = false;
        for key in keys.iter().rev() {
            if let Some(event) = done.get(key) {
                Self::inverse(&tx, event, None)?;
                queued = true;
            } else if uncertain.contains(key)
                || tx
                    .prepare_cached("SELECT 1 FROM pending WHERE key=?1 AND sent_on<>''")?
                    .exists([key])?
            {
                tx.execute("UPDATE pending SET undo_after=1 WHERE key=?1", [key])?;
                queued = true;
            } else if tx.execute("DELETE FROM pending WHERE key=?1", [key])? == 0 {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
        }
        tx.commit()?;
        Ok(queued)
    }

    /// The server took `sent`, a save of a page, and has `now` since. In one step the replica has it,
    /// or no longer has a page that was put away, `follow` sees to the rest of the queue, and both the
    /// save and the kept edit it was made from are gone. Words another window put into it meanwhile
    /// stay, as an edit of `was`: the save as it was typed.
    pub(crate) fn settle_page(
        &mut self,
        sent: &Pending,
        event: Option<&str>,
        was: &Value,
        now: Option<&Row>,
        follow: impl FnOnce(&mut Work),
    ) -> Result<bool> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(row) = now {
            let known: Option<String> = tx
                .query_row(
                    "SELECT rev FROM replica WHERE kind=?1 AND id=?2",
                    params![row.kind, row.id],
                    |r| r.get(0),
                )
                .optional()?;
            let number = |rev: &str| rev.parse::<u64>().unwrap_or(0);
            // A repeated request answers with what it did the first time.
            let news = known.is_none_or(|k| number(&k) < number(&row.rev));
            if news && sent.input["archived"] == true {
                tx.execute(
                    "DELETE FROM replica WHERE kind=?1 AND id=?2",
                    params![row.kind, row.id],
                )?;
            } else if news {
                put(&tx, row)?;
            }
        }
        work(&tx, sent.subject(), follow)?;
        let from = &sent.input["from"];
        if let (Some(page), Some(key)) = (from["page"].as_str(), from["key"].as_str()) {
            work(&tx, page, |w| w.kept.retain(|k| k.key != key))?;
        }
        let mine = tx
            .query_row(
                "SELECT key,op,input,base_rev FROM pending WHERE key=?1",
                [&sent.key],
                pending_row,
            )
            .optional()?;
        let inverse = taken(&tx, &sent.key, event)?;
        if let Some(mut more) = mine.filter(|p| !inverse && p.input != sent.input) {
            more.key = uuid::Uuid::new_v4().to_string();
            more.base_rev.clone_from(&sent.base_rev);
            more.input["expected"] = Value::String(sent.base_rev.clone());
            more.input["base"] = was.clone();
            if let Some(o) = more.input.as_object_mut() {
                o.remove("own");
            }
            Self::insert(&tx, &more, restores(&tx)?.as_deref(), None, None)?;
        }
        tx.commit()?;
        Ok(inverse)
    }

    pub fn settle(
        &mut self,
        key: &str,
        event: Option<&str>,
        advance: Option<(&str, &str, &str)>,
    ) -> Result<bool> {
        let tx = self.db.transaction()?;
        // Only later, unsent writes can follow this receipt. Persist their exact
        // new input before the first POST so replay cannot change the payload.
        if let Some((id, from, to)) = advance {
            tx.execute(
                "UPDATE pending SET base_rev=?3,input=json_set(input,'$.expected',?3)
                WHERE order_no > (SELECT order_no FROM pending WHERE key=?4)
                AND op<>'comment.edit' AND (SELECT op FROM pending WHERE key=?4)<>'comment.edit'
                AND sent_on='' AND json_extract(input,'$.id')=?1 AND json_extract(input,'$.expected')=?2",
                params![id, from, to, key],
            )?;
        }
        // The receipt is about exactly the row this write was based on. Keep its result, so that
        // nothing shows or saves the old value until the next pull.
        if let Some((id, from, to)) = advance
            && let Some(p) = tx
                .query_row(
                    "SELECT key,op,input,base_rev FROM pending WHERE key=?1",
                    [key],
                    pending_row,
                )
                .optional()?
            && let (Some(kind), Some(fields)) = (replacement(&p.op), p.patch())
            && let Some(mut row) = tx
                .query_row(
                    "SELECT json FROM replica WHERE kind=?1 AND id=?2 AND rev=?3",
                    params![kind, id, from],
                    |r| r.get(0).map(json),
                )
                .optional()?
        {
            for (k, v) in fields {
                set_field(&mut row, &k, v);
            }
            row["rev"] = Value::String(to.into());
            tx.execute(
                "UPDATE replica SET json=?4,rev=?5 WHERE kind=?1 AND id=?2 AND rev=?3",
                params![kind, id, from, row.to_string(), to],
            )?;
        }
        let requested = taken(&tx, key, event)?;
        tx.commit()?;
        Ok(requested)
    }

    /// A rejected write leaves the queue and is kept for Retry.
    pub fn conflict(&mut self, p: &Pending, remote: &Value) -> Result<Option<Value>> {
        let tx = self.db.transaction()?;
        let Some(before) = unqueue(&tx, p)? else {
            return Ok(None);
        };
        let before = before.filter(|_| p.is_save() && !p.is_merged()).map(json);
        let local = serde_json::json!({ "op": p.op, "input": p.input, "before":before });
        tx.execute(
            "INSERT OR REPLACE INTO conflicts(key,local,remote) VALUES(?1,?2,?3)",
            params![p.key, local.to_string(), remote.to_string()],
        )?;
        tx.commit()?;
        Ok(before)
    }

    /// Typed text that is in no queue yet, one value for all of it.
    pub fn drafts(&self) -> Result<Option<Value>> {
        let mut q = self
            .db
            .prepare_cached("SELECT json_extract(local,'$.input') FROM conflicts WHERE key=?1")?;
        q.query_row([DRAFTS], |r| r.get(0).map(json)).optional()
    }
    pub fn set_drafts(&self, drafts: Option<&Value>) -> Result<()> {
        Self::write_drafts(&self.db, drafts, Value::Null)
    }
    fn write_drafts(db: &Connection, drafts: Option<&Value>, joins: Value) -> Result<()> {
        match drafts {
            Some(d) => db.execute(
                "INSERT OR REPLACE INTO conflicts(key,local,remote) VALUES(?1,?2,'{}')",
                params![
                    DRAFTS,
                    serde_json::json!({"op": DRAFTS, "input": d, "joins":joins}).to_string()
                ],
            ),
            None => db.execute("DELETE FROM conflicts WHERE key=?1", [DRAFTS]),
        }
        .map(drop)
    }

    /// Drop a write that made no sense without an earlier one that was refused.
    pub fn forget(&self, key: &str) -> Result<()> {
        self.db.execute("DELETE FROM pending WHERE key=?1", [key])?;
        Ok(())
    }

    pub fn conflicts(&self) -> Result<Vec<(String, Value, Value)>> {
        conflicts(&self.db)
    }

    pub fn keep(&self, key: &str, kept: bool) -> Result<bool> {
        self.db
            .execute(
                "UPDATE conflicts SET local=json_set(local,'$.kept',?2) WHERE key=?1",
                params![key, kept],
            )
            .map(|n| n != 0)
    }

    /// Requeue and remove the conflict in one transaction. If the disk fills up,
    /// the original edit is still available.
    pub fn retry(&mut self, key: &str, new_key: &str) -> Result<bool> {
        self.retry_reviewed(key, new_key, None)
    }
    pub(crate) fn retry_reviewed(
        &mut self,
        key: &str,
        new_key: &str,
        reviewed: Option<&Value>,
    ) -> Result<bool> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let found = tx
            .query_row(
                "DELETE FROM conflicts WHERE key=?1 RETURNING local,remote",
                [key],
                |r| Ok((json(r.get(0)?), json(r.get(1)?))),
            )
            .optional()?;
        let Some((local, remote)) = found else {
            return Ok(false);
        };
        if remote["code"] == "delivery_unknown" && local["undo"] == true {
            return Ok(false);
        }
        let mut write = Pending {
            key: new_key.into(),
            op: local["op"]
                .as_str()
                .ok_or(rusqlite::Error::InvalidQuery)?
                .into(),
            input: local["input"].clone(),
            base_rev: String::new(),
        };
        // A page that says what it started from is merged with what is there now, never written over it.
        let replaces = write.is_save() && !write.is_merged();
        let before = reviewed
            .or_else(|| local.get("before"))
            .filter(|v| replaces && v.is_object());
        let create =
            remote["code"] == "cursor_expired" && write.restored_creation() && before.is_none();
        if replaces && before.is_none() && !create {
            return Err(rusqlite::Error::InvalidQuery);
        }
        // The refusal may be older than this replica. Without the row there
        // is no safe replacement. Roll back, leaving the conflict intact.
        write.base_rev = if replaces {
            // The row may have appeared or been archived after the click.
            let row = tx.query_row(
                "SELECT rev, json_extract(json,'$.archived') FROM replica WHERE kind=?1 AND id=?2",
                params![replacement(&write.op), write.subject()],
                |r| Ok((r.get(0)?, r.get::<_,Option<bool>>(1)?)),
            ).optional()?;
            match (create, row) {
                (true, None) => "0".into(),
                (false, Some((rev, None | Some(false)))) => rev,
                _ => return Err(rusqlite::Error::QueryReturnedNoRows),
            }
        } else {
            remote["current_rev"]
                .as_str()
                .or(write.input["expected"].as_str())
                .unwrap_or("0")
                .into()
        };
        if write.input.get("expected").is_some() && !write.is_merged() {
            write.input["expected"] = serde_json::json!(write.base_rev);
        }
        let epoch = restores(&tx)?;
        let original = local["restores"].as_str().or(epoch.as_deref());
        Self::insert(&tx, &write, original, None, before)?;
        if let Some(text) = local["undo_text"].as_str() {
            tx.execute(
                "UPDATE pending SET before_json=json_quote(?1) WHERE key=?2",
                params![text, new_key],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }
}

/// Takes out of the drafts what was typed in a field until this write saved the field. What is on the
/// disk by then is older than the write. True if something was there.
pub(crate) fn left_field(drafts: &mut Value, p: &Pending) -> bool {
    let id = p.input["id"].as_str().unwrap_or_default();
    let saved = |fields: &Value, name: &str| !fields[name].is_null();
    let of = |f: &Value| match p.op.as_str() {
        "issue.update" => {
            (f["issue"] == id || f["on"][0] == id)
                && ["title", "body"]
                    .iter()
                    .any(|k| saved(&f["patch"], k) && saved(&p.input["patch"], k))
        }
        "contact.save" => {
            f["contact"] == id
                && CONTACT_FIELDS
                    .iter()
                    .enumerate()
                    .any(|(n, k)| !f["fields"][n].is_null() && p.input.get(k).is_some())
        }
        _ => false,
    };
    let Some(fields) = drafts.get_mut("fields").and_then(Value::as_array_mut) else {
        return false;
    };
    let all = fields.len();
    fields.retain(|f| !of(f));
    fields.len() < all
}
/// Whether there is anything in the drafts.
pub(crate) fn holds_text(drafts: &Value) -> bool {
    let empty = |v: &Value| match v {
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => true,
    };
    drafts.as_object().is_some_and(|o| !o.values().all(empty))
}

/// Takes a write out of the queue. What comes back is the value it was based on, if it had one.
fn unqueue(tx: &Connection, p: &Pending) -> Result<Option<Option<String>>> {
    let sql = "DELETE FROM pending WHERE key=?1 AND base_rev=?2 RETURNING before_json";
    tx.query_row(sql, params![p.key, p.base_rev], |r| r.get(0))
        .optional()
}

fn work<T>(tx: &Connection, page: &str, f: impl FnOnce(&mut Work) -> T) -> Result<T> {
    let held = tx
        .prepare_cached(
            "SELECT key,json_extract(local,'$.input'),remote FROM conflicts
             WHERE json_extract(local,'$.op')='page.save' AND json_extract(local,'$.input.id')=?1
             AND json_type(local,'$.input.base')='object'
             AND json_extract(remote,'$.code') IS NOT 'delivery_unknown' ORDER BY rowid",
        )?
        .query_map([page], |r| {
            Ok(Held {
                key: r.get(0)?,
                input: json(r.get(1)?),
                remote: json(r.get(2)?),
            })
        })?
        .collect::<Result<Vec<_>>>()?;
    let queue = tx
        .prepare_cached(
            "SELECT key,op,input,base_rev,coalesce(attempt,key),sent_on<>'' FROM pending
             WHERE op='page.save' AND json_extract(input,'$.id')=?1 AND undo_after=0
             ORDER BY order_no",
        )?
        .query_map([page], |r| {
            Ok(Queued {
                write: pending_row(r)?,
                attempt: r.get(4)?,
                sent: r.get(5)?,
                restores: None,
                seen: None,
            })
        })?
        .collect::<Result<Vec<_>>>()?;
    let (kept, other) = held.into_iter().partition(Held::has_words);
    let was = Work { kept, other, queue };
    let mut now = was.clone();
    now.unite();
    let out = f(&mut now);
    let held = |w: &Work| [&w.kept[..], &w.other].concat();
    let (old, new) = (held(&was), held(&now));
    for k in old.iter().filter(|k| !new.contains(k)) {
        tx.execute("DELETE FROM conflicts WHERE key=?1", [&k.key])?;
    }
    for k in new.iter().filter(|k| !old.contains(k)) {
        let local = serde_json::json!({"op": "page.save", "input": k.input});
        tx.execute(
            "INSERT OR REPLACE INTO conflicts(key,local,remote) VALUES(?1,?2,?3)",
            params![k.key, local.to_string(), k.remote.to_string()],
        )?;
    }
    for old in &was.queue {
        let p = &old.write;
        match now.queue.iter().find(|q| q.write.key == p.key) {
            Some(new) if new == old => {}
            Some(new) => {
                let q = &new.write;
                tx.execute(
                    "UPDATE pending SET input=?2,base_rev=?3,attempt=?4,
                     sent_on=CASE WHEN coalesce(attempt,key)=?4 THEN sent_on ELSE '' END WHERE key=?1",
                    params![q.key, q.input.to_string(), q.base_rev, new.attempt],
                )?;
            }
            None => _ = tx.execute("DELETE FROM pending WHERE key=?1", [&p.key])?,
        }
    }
    let known = |q: &&Queued| was.queue.iter().any(|old| old.write.key == q.write.key);
    for q in now.queue.iter().filter(|q| !known(q)) {
        Store::insert(tx, &q.write, q.restores.as_deref(), q.seen.as_ref(), None)?;
    }
    Ok(out)
}
/// The queue lets go of a write the server took. True when somebody took it back meanwhile.
fn taken(tx: &Connection, key: &str, event: Option<&str>) -> Result<bool> {
    // Another window may have settled this same idempotent receipt.
    let inverse = tx
        .query_row(
            "DELETE FROM pending WHERE key=?1
             RETURNING key,op,input,base_rev,undo_after,order_no,restores",
            [key],
            |r| {
                if !r.get::<_, bool>(4)? {
                    return Ok(None);
                }
                let text = pending_row(r)?.draft_text();
                Ok(Some((r.get::<_, i64>(5)?, r.get(6)?, text)))
            },
        )
        .optional()?
        .flatten();
    let requested = inverse.is_some();
    if let (Some((position, restores, text)), Some(event)) = (inverse, event) {
        let receipt = UndoReceipt {
            event: event.into(),
            text,
            restores,
        };
        Store::inverse(tx, &receipt, Some(position))?;
    }
    Ok(requested)
}
fn json(s: String) -> Value {
    serde_json::from_str(&s).unwrap_or(Value::Null)
}
pub(crate) fn known_kind(kind: &str) -> bool {
    REPLICA_KINDS.split_ascii_whitespace().any(|k| k == kind)
}
/// A new kind or a field left out for an older app needs a fresh snapshot.
fn replica_format() -> String {
    format!("{REPLICA_KINDS}:{}", zack_proto::knows())
}
fn put(tx: &Connection, r: &Row) -> Result<()> {
    if !known_kind(&r.kind) {
        return Ok(());
    }
    tx.prepare_cached("INSERT OR REPLACE INTO replica(kind,id,rev,json) VALUES(?1,?2,?3,?4)")?
        .execute(params![r.kind, r.id, r.rev, r.data.to_string()])?;
    Ok(())
}
fn restores(db: &Connection) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT restores FROM checkpoint WHERE workspace=?1",
            [MAIN],
            |r| r.get(0),
        )
        .optional()?
        .flatten())
}
fn checkpoint(
    tx: &Connection,
    ws: &str,
    seq: &str,
    epoch: &str,
    restores: Option<&str>,
) -> Result<()> {
    tx.execute(
        "INSERT INTO checkpoint(workspace,seq,epoch,kinds,restores) VALUES(?1,?2,?3,?4,?5)
         ON CONFLICT(workspace) DO UPDATE SET seq=excluded.seq,epoch=excluded.epoch,kinds=excluded.kinds,restores=excluded.restores",
        params![ws, seq, epoch, replica_format(), restores],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const A: &str = "00000000-0000-4000-8000-00000000000a";
    const B: &str = "00000000-0000-4000-8000-00000000000b";
    const C: &str = "00000000-0000-4000-8000-00000000000c";

    fn row(id: &str, rev: &str) -> Row {
        Row {
            kind: "issue".into(),
            id: id.into(),
            rev: rev.into(),
            data: json!({"title": id, "rev": rev}),
        }
    }

    /// The clock was an hour ahead while nothing could be sent. Now it is right, and half an hour of
    /// work is still half an hour.
    #[test]
    fn a_clock_that_was_ahead_moves_start_and_end_alike() {
        let mut s = Store::open(None).unwrap();
        let push = |s: &mut Store, key: &str, input: Value| {
            let write = Pending {
                op: "time.save".into(),
                key: key.into(),
                input,
                base_rev: "0".into(),
            };
            s.push(&write).unwrap();
        };
        let start = json!({"id":A,"expected":"0","start":"2026-12-21T11:00:00Z","note":"Call"});
        push(&mut s, "start", start);
        let stop = json!({"id":A,"expected":"0","end":"2026-12-21T11:30:00Z"});
        push(&mut s, "stop", stop);
        let by_hand = json!({"id":B,"expected":"0","start":"2026-12-21T11:00:00Z","end":"2026-12-21T12:00:00Z"});
        push(&mut s, "by hand", by_hand.clone());
        let now = "2026-12-21T10:30:00Z".parse().unwrap();
        assert!(s.set_clocks_back(now).unwrap().0);
        let all = s.pending().unwrap();
        assert_eq!(all[0].input["start"], "2026-12-21T10:00:00Z");
        assert_eq!(all[0].input["note"], "Call");
        assert_eq!(all[1].input["end"], "2026-12-21T10:30:00Z");
        assert_eq!(all[2].input, by_hand);
        // It is right now, so nothing moves twice.
        assert_eq!(s.set_clocks_back(now).unwrap(), Default::default());
    }
    /// One of them still runs. Nobody but the person knows when it began, and then all are right.
    #[test]
    fn a_timer_of_a_wrong_clock_waits_for_its_person() {
        let dir = std::env::temp_dir().join(format!("zack-clock-{}", uuid::Uuid::new_v4()));
        let path = dir.join("store.db");
        let mut s = Store::open(Some(&path)).unwrap();
        let push = |s: &mut Store, key: &str, input: Value| {
            let write = Pending {
                op: "time.save".into(),
                key: key.into(),
                input,
                base_rev: "0".into(),
            };
            s.push(&write).unwrap();
        };
        // An hour ahead: the first one ran from ten to half past nine, as the sun has it.
        push(
            &mut s,
            "first",
            json!({"id":B,"expected":"0","start":"2026-12-21T10:30:00Z"}),
        );
        push(
            &mut s,
            "second",
            json!({"id":A,"expected":"0","start":"2026-12-21T11:00:00Z","note":"Call"}),
        );
        let now = "2026-12-21T10:30:00Z".parse().unwrap();
        let (moved, waits) = s.set_clocks_back(now).unwrap();
        assert!(moved && waits.contains(A) && waits.contains(B));
        assert!(s.next_write(&waits).unwrap().is_none());
        // Nobody answers, the window opens again, and by now that start is over. It still waits.
        drop(s);
        let mut s = Store::open(Some(&path)).unwrap();
        let later = "2026-12-21T11:00:00Z".parse().unwrap();
        let (moved, waits) = s.set_clocks_back(later).unwrap();
        assert!(!moved && waits.contains(A) && waits.contains(B));
        assert!(s.next_write(&waits).unwrap().is_none());
        let timer = s.pending().unwrap().remove(1).input;
        assert_eq!(
            (&timer["start"], &timer["asks"]),
            (&json!("2026-12-21T11:00:00Z"), &json!(true))
        );
        push(
            &mut s,
            "said",
            json!({"id":A,"expected":"0","start":"2026-12-21T10:00:00Z"}),
        );
        let (moved, waits) = s.set_clocks_back(later).unwrap();
        assert!(moved && waits.is_empty());
        assert!(
            s.pending()
                .unwrap()
                .iter()
                .all(|p| p.input["asks"].is_null())
        );
        let starts: Vec<_> = s
            .pending()
            .unwrap()
            .iter()
            .map(|p| p.input["start"].clone())
            .collect();
        assert_eq!(
            starts,
            [
                "2026-12-21T09:30:00Z",
                "2026-12-21T10:00:00Z",
                "2026-12-21T10:00:00Z"
            ]
        );
        assert_eq!(s.set_clocks_back(later).unwrap(), Default::default());
        drop(s);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A switch ends the first timer, so both are over when the week is handed in. The week goes last.
    #[test]
    fn a_week_is_handed_in_behind_its_hours() {
        let mut s = Store::open(None).unwrap();
        let mut push = |op: &str, key: &str, input: Value| {
            let write = Pending {
                op: op.into(),
                key: key.into(),
                input,
                base_rev: "0".into(),
            };
            s.push(&write).unwrap();
        };
        let start = |id: &str, at: &str| json!({"id":id,"expected":"0","start":at,"zone":"UTC"});
        push("time.save", "first", start(A, "2026-12-23T11:00:00Z"));
        push("time.save", "second", start(B, "2026-12-23T11:10:00Z"));
        push(
            "time.save",
            "stop",
            json!({"id":B,"expected":"0","end":"2026-12-23T11:20:00Z"}),
        );
        push(
            "time.lock",
            "week",
            json!({"id":"018f0000-0000-7000-8000-0000000000ff","from":"2026-12-21","until":"2026-12-27","state":"handed_in"}),
        );
        // As long as one of them waits, the week does too. Another week does not.
        let held = [A.to_owned()].into();
        assert_eq!(s.next_write(&held).unwrap().unwrap().write.key, "second");
        let held = [A.to_owned(), B.to_owned()].into();
        assert!(s.next_write(&held).unwrap().is_none());
        s.db.execute(
            "UPDATE pending SET input=json_set(input,'$.from','2026-12-14','$.until','2026-12-20') WHERE key='week'",
            [],
        )
        .unwrap();
        assert_eq!(s.next_write(&held).unwrap().unwrap().write.key, "week");
        // The clock is right again, and nothing runs. All of it moves by the hour, nobody is asked.
        let now = "2026-12-23T10:20:00Z".parse().unwrap();
        assert_eq!(s.set_clocks_back(now).unwrap(), (true, Default::default()));
        let all = s.pending().unwrap();
        let at = |n: usize, k: &str| all[n].input[k].as_str().unwrap().to_owned();
        assert_eq!(
            [at(0, "start"), at(1, "start"), at(2, "end")],
            [
                "2026-12-23T10:00:00Z",
                "2026-12-23T10:10:00Z",
                "2026-12-23T10:20:00Z"
            ]
        );
    }

    #[test]
    fn every_write_and_replica_kind_has_an_outbox_policy() {
        use std::collections::BTreeSet;
        let other_writes = "crm.merge crm.import session.beat event.undo issue.create issue.relate issue.comment proposal.resolve fact.record request.ask request.handoff request.claim request.answer request.deliver request.stop key.collection key.set key.request key.grant key.extend key.revoke key.redeem key.ssh key.receive connector.save tool.call feedback.send";
        let other_rows = "actor agent_session issue_relation pr_link proposal request fact memory_edge key_collection connector time_lock workspace_parts";
        // What a project is worth goes to the server as the same operation as an entry.
        // All that a team sets up goes as one operation, too.
        let editable = REPLACEMENTS.iter().map(|&(op, _)| match op {
            "crm.field" | "crm.pipeline" | "crm.settings" => "crm.save",
            op => op,
        });
        let editable = editable.filter(|op| *op != "time.worth");
        let kinds = REPLACEMENTS.iter().map(|&(_, kind)| kind);
        assert_eq!(
            editable
                .chain(other_writes.split_whitespace())
                .collect::<BTreeSet<_>>(),
            zack_proto::OPERATIONS
                .iter()
                .filter(|op| op.kind != zack_proto::Kind::Read)
                .map(|op| op.name)
                .collect()
        );
        assert_eq!(
            kinds
                .chain(other_rows.split_whitespace())
                .collect::<BTreeSet<_>>(),
            REPLICA_KINDS.split_whitespace().collect()
        );
        for &(op, kind) in REPLACEMENTS {
            let (field, first, last) = match op {
                "issue.update" => ("title", "First", "Last"),
                "issue.transition" => ("status", "todo", "done"),
                "project.save" | "milestone.save" | "cycle.save" | "label.save" | "view.save" => {
                    ("name", "First", "Last")
                }
                "page.save" => ("markdown", "First", "Last"),
                "contact.save" => ("company", "First", "Last"),
                "comment.edit" => ("body", "First", "Last"),
                "company.save" | "deal.save" | "crm.field" | "crm.pipeline" => {
                    ("name", "First", "Last")
                }
                "crm.settings" => ("currency", "USD", "CHF"),
                "note.save" => ("text", "First", "Last"),
                "time.save" => ("note", "First", "Last"),
                "time.worth" => ("currency", "USD", "CHF"),
                other => panic!("missing replacement case for {other}"),
            };
            let mut s = Store::open(None).unwrap();
            let mut original = row(A, "1");
            original.kind = kind.into();
            original.data[field] = json!("Original");
            s.replace_from(MAIN, std::slice::from_ref(&original), "1", "1", Some("0"))
                .unwrap();
            let edit = |key: &str, rev: &str| {
                let mut input = json!({"id":A,"expected":rev});
                if op == "issue.update" {
                    input["patch"][field] = json!(key);
                } else {
                    input[field] = json!(key);
                }
                Pending {
                    op: op.into(),
                    key: key.into(),
                    input,
                    base_rev: rev.into(),
                }
            };
            let write = edit(first, "1");
            assert_eq!(
                write.draft_text().as_deref(),
                (!matches!(op, "issue.transition" | "time.worth" | "crm.settings"))
                    .then_some(first),
                "{op}"
            );
            s.push(&write).unwrap();
            s.settle(first, None, Some((A, "1", "2"))).unwrap();
            let saved = s.rows().unwrap().pop().unwrap();
            assert_eq!(saved.rev, "2", "{op}");
            assert_eq!(saved.data[field], first, "{op}");
            assert!(s.pending().unwrap().is_empty());

            s.replace_from(MAIN, std::slice::from_ref(&original), "1", "1", Some("0"))
                .unwrap();
            s.push(&write).unwrap();
            original.rev = "2".into();
            original.data[field] = json!("Theirs");
            s.replace_from(MAIN, &[original], "2", "1", Some("1"))
                .unwrap();
            s.push(&edit(last, "2")).unwrap();
            let pending = s.pending().unwrap();
            let expected = if op == "comment.edit" { "2" } else { "1" };
            assert_eq!(pending[1].input["expected"], expected, "{op}");
            assert!(matches!(
                s.resolve(&pending[1], Some("2")).unwrap(),
                Resolution::Compare
            ));
            assert_eq!(
                s.next_write(&Default::default())
                    .unwrap()
                    .unwrap()
                    .restores
                    .as_deref(),
                Some("0")
            );
        }
    }

    #[test]
    fn a_receipt_never_advances_a_second_comment_edit_without_consent() {
        let mut store = Store::open(None).unwrap();
        let mut comment = row(A, "1");
        comment.kind = "comment".into();
        comment.data["body"] = json!("Original");
        store.replace(MAIN, &[comment], "1", "1").unwrap();
        for key in ["First", "Second"] {
            store
                .push(&Pending {
                    op: "comment.edit".into(),
                    key: key.into(),
                    base_rev: "1".into(),
                    input: json!({"id":A,"expected":"1","body":key}),
                })
                .unwrap();
        }
        let first = store.pending().unwrap().remove(0);
        assert!(matches!(
            store.resolve(&first, None).unwrap(),
            Resolution::Compare
        ));
        store.settle("First", None, Some((A, "1", "2"))).unwrap();
        let second = store.pending().unwrap().remove(0);
        assert_eq!(second.input["expected"], "1");
        assert!(matches!(
            store.resolve(&second, Some("2")).unwrap(),
            Resolution::Compare
        ));
    }

    #[test]
    fn a_note_and_its_correction_wait_for_the_contact() {
        let mut s = Store::open(None).unwrap();
        for (key, input) in [
            (
                "new",
                json!({"id":B,"contact":A,"expected":"0","text":"First"}),
            ),
            ("edit", json!({"id":B,"expected":"1","text":"Last"})),
            ("free", json!({"id":C,"expected":"1","text":"Unrelated"})),
        ] {
            s.push(&Pending {
                op: "note.save".into(),
                key: key.into(),
                base_rev: input["expected"].as_str().unwrap().into(),
                input,
            })
            .unwrap();
        }
        let next = s.next_write(&[A.to_owned()].into()).unwrap().unwrap();
        assert_eq!(next.write.key, "free");
    }

    #[test]
    fn reopening_a_live_replica_does_not_change_its_journal() {
        let dir = std::env::temp_dir().join(format!("zack-reopen-{}", uuid::Uuid::new_v4()));
        let path = dir.join("replica.db");
        let s = Store::open(Some(&path)).unwrap();
        assert!(
            s.db.pragma_query_value(None, "busy_timeout", |r| r.get::<_, u32>(0))
                .unwrap()
                > 0
        );
        std::thread::scope(|scope| {
            let closing = scope.spawn(move || s.close());
            let next = Store::open(Some(&path)).unwrap();
            closing.join().unwrap();
            assert_eq!(
                next.db
                    .pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0))
                    .unwrap(),
                "wal"
            );
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_equal_value_needs_no_rebase() {
        let mut s = Store::open(None).unwrap();
        let p = Pending {
            key: "same".into(),
            op: "issue.update".into(),
            base_rev: "1".into(),
            input: json!({"id":A,"expected":"1","patch":{"title":"Same"}}),
        };
        s.replace(MAIN, &[row(A, "1")], "1", "1").unwrap();
        s.push(&p).unwrap();
        let mut current = row(A, "2");
        current.data["title"] = json!("Same");
        s.replace(MAIN, &[current], "2", "1").unwrap();
        assert!(matches!(
            s.resolve(&p, Some("2")).unwrap(),
            Resolution::Done(None)
        ));
    }

    #[test]
    fn synced_objects_and_removals_need_a_uuid() {
        let object = |id: Value| json!({"kind": "issue", "id": id, "rev": "2", "data": {}});
        let gone = |id: Value| json!({"type": "remove", "kind": "issue", "id": id, "rev": "2"});
        for id in [
            json!("i1"),
            json!(""),
            json!(7),
            json!(null),
            json!(&A[1..]),
            json!(format!("{A}0")),
            json!(format!(" {A}")),
            json!(A.replace('a', "g")),
        ] {
            assert_eq!(Row::parse(&object(id.clone())), None, "{id}");
            let upsert = json!({"type": "upsert", "row": object(id.clone())});
            assert_eq!(Delta::parse(&upsert), None, "{id}");
            assert_eq!(Delta::parse(&gone(id.clone())), None, "{id}");
        }
        // However it is spelled, a removal finds its row.
        let mut s = Store::open(None).unwrap();
        let kept = Row::parse(&object(json!(A))).unwrap();
        let other = Row::parse(&object(json!(B))).unwrap();
        s.replace("ws", &[kept, other.clone()], "7", "1").unwrap();
        let gone = Delta::parse(&gone(json!(A.to_uppercase()))).unwrap();
        s.apply("ws", &[gone], "8", "1").unwrap();
        assert_eq!(s.rows().unwrap(), [Arc::new(other)]);
    }

    #[test]
    fn undo_of_an_in_flight_step_keeps_reverse_receipt_order() {
        let mut s = Store::open(None).unwrap();
        s.push(&Pending {
            key: "link".into(),
            op: "contact.save".into(),
            input: json!({"id":A,"next":B,"expected":"3"}),
            base_rev: "3".into(),
        })
        .unwrap();
        let done = [(
            "create".into(),
            UndoReceipt {
                event: "older".into(),
                text: None,
                restores: None,
            },
        )]
        .into();
        let uncertain = ["link".into()].into();
        assert!(
            s.undo(&["create".into(), "link".into()], &done, &uncertain)
                .unwrap()
        );
        assert!(s.next_write(&[A.to_owned()].into()).unwrap().is_none());
        assert!(s.settle("link", Some("newer"), None).unwrap());
        let queue = s.pending().unwrap();
        assert_eq!(queue.len(), 2);
        assert!(queue.iter().all(|p| p.op == "event.undo"));
        assert_eq!(queue[0].input["event_id"], "newer");
        assert_eq!(queue[1].input["event_id"], "older");
    }

    #[test]
    fn undo_is_atomic_and_waits_for_an_uncertain_receipt() {
        let mut s = Store::open(None).unwrap();
        let write = |key: &str| Pending {
            key: key.into(),
            op: "issue.comment".into(),
            input: json!({}),
            base_rev: "0".into(),
        };
        s.push(&write("first")).unwrap();
        s.push(&write("second")).unwrap();
        let keys = ["first".into(), "second".into()];
        let done = [(
            "first".into(),
            UndoReceipt {
                event: "old".into(),
                text: None,
                restores: None,
            },
        )]
        .into();
        let uncertain = ["second".into()].into();
        s.db.execute_batch(
            "CREATE TRIGGER full BEFORE INSERT ON pending BEGIN SELECT RAISE(ABORT,'full'); END;",
        )
        .unwrap();
        assert!(s.undo(&keys, &done, &Default::default()).is_err());
        assert_eq!(s.pending().unwrap(), [write("first"), write("second")]);
        s.db.execute_batch("DROP TRIGGER full").unwrap();
        assert!(s.undo(&keys[1..], &done, &uncertain).unwrap());
        assert!(s.settle("second", Some("new"), None).unwrap());
        assert!(!s.settle("second", Some("new"), None).unwrap());
        let queue = s.pending().unwrap();
        assert_eq!(queue.len(), 2);
        assert_eq!(queue[0], write("first"));
        assert_eq!(queue[1].op, "event.undo");
        assert_eq!(queue[1].input, json!({"event_id":"new"}));
    }

    #[test]
    fn retry_keeps_the_restore_counter_of_the_edit_until_the_user_resubmits() {
        let mut s = Store::open(None).unwrap();
        s.replace_from(MAIN, &[row(A, "1")], "5", "1", Some("8"))
            .unwrap();
        let p = Pending {
            key: "edit".into(),
            op: "issue.update".into(),
            input: json!({"id":A,"expected":"1","patch":{"title":"Mine"}}),
            base_rev: "1".into(),
        };
        let shown = s.view().unwrap();
        s.replace_from(MAIN, &[row(A, "2")], "6", "2", Some("9"))
            .unwrap();
        // Another window has already refreshed the file before this edit arrives.
        s.push_replacing(&p, None, shown.restores.as_deref())
            .unwrap();
        s.rebase(&p, "2", &p.input, &json!({"title":A})).unwrap();
        let next = s.next_write(&Default::default()).unwrap().unwrap();
        assert_eq!(next.restores.as_deref(), Some("8"));
        s.conflict(&next.write, &json!({"code":"cursor_expired"}))
            .unwrap();
        assert!(s.retry("edit", "again").unwrap());
        assert_eq!(
            s.next_write(&Default::default())
                .unwrap()
                .unwrap()
                .restores
                .as_deref(),
            Some("9")
        );
    }

    #[test]
    fn stale_edits_are_compared_to_the_last_intent() {
        let mut s = Store::open(None).unwrap();
        let write = |key: &str, title: &str| Pending {
            key: key.into(),
            op: "issue.update".into(),
            base_rev: "1".into(),
            input: json!({"id":A,"expected":"1","patch":{"title":title}}),
        };
        s.replace(MAIN, &[row(A, "1")], "1", "1").unwrap();
        let first = write("first", "One");
        let last = write("last", "Two");
        s.push(&first).unwrap();
        s.push(&last).unwrap();
        let mut remote = row(A, "2");
        s.replace(MAIN, &[remote.clone()], "2", "1").unwrap();
        assert!(matches!(
            s.resolve(&first, Some("2")).unwrap(),
            Resolution::Rebase { .. }
        ));
        remote.data["title"] = json!("Two");
        s.replace(MAIN, &[remote], "2", "1").unwrap();
        for p in [&first, &last] {
            assert!(matches!(
                s.resolve(p, Some("2")).unwrap(),
                Resolution::Done(None)
            ));
        }
        let keys = [last.key.clone()];
        s.undo(&keys, &Default::default(), &keys.clone().into())
            .unwrap();
        assert!(matches!(
            s.resolve(&last, None).unwrap(),
            Resolution::Done(None)
        ));
    }

    #[test]
    fn unknown_rows_advance_the_cursor_until_the_app_knows_the_kind() {
        let mut s = Store::open(None).unwrap();
        let mut future = row(A, "1");
        future.kind = "future_object".into();
        s.replace(MAIN, &[future.clone(), row(B, "1")], "1", "1")
            .unwrap();
        s.apply(MAIN, &[Delta::Upsert(future)], "2", "1").unwrap();
        assert_eq!(s.rows().unwrap(), [Arc::new(row(B, "1"))]);
        assert_eq!(s.checkpoint(MAIN).unwrap(), Some(("2".into(), "1".into())));
        // The same kinds, before clients recorded which fields they could read.
        s.db.execute("UPDATE checkpoint SET kinds=?1", [REPLICA_KINDS])
            .unwrap();
        assert_eq!(s.checkpoint(MAIN).unwrap(), None);
        s.db.execute("UPDATE checkpoint SET kinds='older app'", [])
            .unwrap();
        assert_eq!(s.checkpoint(MAIN).unwrap(), None);
    }

    #[test]
    fn local_inventory() {
        let mut db = Connection::open_in_memory().unwrap();
        init(&mut db).unwrap();
        init(&mut db).unwrap();
        let tables: String = db
            .query_row(
                "SELECT group_concat(name, ',' ORDER BY name) FROM sqlite_schema WHERE type='table'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, "checkpoint,conflicts,pending,replica");
    }

    #[test]
    fn four_tables_round_trip_across_a_restart() {
        let dir = std::env::temp_dir().join(format!("zack-app-{}", uuid::Uuid::new_v4()));
        let path = dir.join("replica.db");
        let write = |n: &str| Pending {
            key: format!("k{n}"),
            op: "issue.update".into(),
            input: json!({"id": n}),
            base_rev: "1".into(),
        };
        {
            let mut s = Store::open(Some(&path)).unwrap();
            s.replace("ws", &[row(A, "1"), row(B, "1")], "7", "1")
                .unwrap();
            s.apply(
                "ws",
                &[
                    Delta::Upsert(row(A, "2")),
                    Delta::Remove {
                        kind: "issue".into(),
                        id: B.into(),
                    },
                ],
                "9",
                "1",
            )
            .unwrap();
            for n in ["2", "1", "3"] {
                s.push(&write(n)).unwrap();
            }
            s.settle("k1", None, None).unwrap();
            s.conflict(&write("2"), &json!({"current_rev": "5"}))
                .unwrap();
        }
        let mut s = Store::open(Some(&path)).unwrap();
        assert_eq!(s.rows().unwrap(), [Arc::new(row(A, "2"))]);
        assert_eq!(s.checkpoint("ws").unwrap(), Some(("9".into(), "1".into())));
        assert_eq!(s.pending().unwrap(), vec![write("3")]);
        let c = s.conflicts().unwrap();
        assert_eq!(
            (c.len(), c[0].0.as_str(), &c[0].2["current_rev"]),
            (1, "k2", &json!("5"))
        );
        s.db.execute_batch(
            "CREATE TRIGGER full BEFORE INSERT ON pending BEGIN SELECT RAISE(ABORT,'full'); END;",
        )
        .unwrap();
        assert!(s.retry("k2", "replacement").is_err());
        assert!(s.push_replacing(&write("4"), Some("k2"), None).is_err());
        assert_eq!(s.conflicts().unwrap(), c);
        s.db.execute_batch("DROP TRIGGER full").unwrap();
        assert!(s.retry("k2", "replacement").unwrap());
        assert_eq!(s.pending().unwrap()[1].op, "issue.update");
        assert!(s.conflicts().unwrap().is_empty());
        drop(s);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_store_belongs_to_one_identity_for_good() {
        let who = |origin: &str, workspace: &str, actor: &str, connection: &str| Identity {
            origin: origin.into(),
            workspace_id: workspace.into(),
            actor_id: actor.into(),
            connection_id: connection.into(),
        };
        let me = who("https://z.example", "w", "a", "c");
        let others = [
            who("https://y.example", "w", "a", "c"),
            who("https://z.example", "x", "a", "c"),
            who("https://z.example", "w", "x", "c"),
            who("https://z.example", "w", "a", "x"),
            // The same letters, split differently.
            who("https://z.example", "wa", "", "c"),
        ];
        let mut s = Store::open(None).unwrap();
        assert!(!s.belongs_to(&me).unwrap());
        assert!(s.bind(&me).unwrap() && s.bind(&me).unwrap());
        s.replace(MAIN, &[row(A, "1")], "7", "1").unwrap();
        s.reset().unwrap();
        assert_eq!(s.checkpoint(MAIN).unwrap(), Some(("0".into(), "".into())));
        assert!(s.belongs_to(&me).unwrap());
        for other in &others {
            assert_ne!(other.file_name(), me.file_name());
            assert!(!s.bind(other).unwrap() && !s.belongs_to(other).unwrap());
        }

        // Rows and writes nobody signed are never adopted.
        let mut s = Store::open(None).unwrap();
        s.replace(MAIN, &[row(A, "1")], "7", "1").unwrap();
        assert!(!s.bind(&me).unwrap());
        let mut s = Store::open(None).unwrap();
        let write = Pending {
            key: "k".into(),
            op: "issue.update".into(),
            input: json!({}),
            base_rev: "1".into(),
        };
        s.push(&write).unwrap();
        assert!(!s.bind(&me).unwrap());
    }

    #[test]
    fn a_proof_outlives_a_reset_and_older_replicas_have_none() {
        let me = Identity {
            origin: "https://z.example".into(),
            workspace_id: "w".into(),
            actor_id: "a".into(),
            connection_id: "c".into(),
        };
        let mut s = Store::open(None).unwrap();
        assert!(s.bind(&me).unwrap() && !s.is_proven("key").unwrap());
        s.prove("key").unwrap();
        s.replace(MAIN, &[row(A, "1")], "7", "1").unwrap();
        s.reset().unwrap();
        assert!(s.is_proven("key").unwrap() && !s.is_proven("other").unwrap());

        // The bound replicas of the last version had no such column.
        s.db.execute_batch("ALTER TABLE checkpoint DROP COLUMN proven")
            .unwrap();
        init(&mut s.db).unwrap();
        assert!(s.belongs_to(&me).unwrap() && !s.is_proven("key").unwrap());
    }

    #[test]
    fn a_failed_page_leaves_the_replica_alone() {
        let mut s = Store::open(None).unwrap();
        s.replace("ws", &[row(A, "1")], "7", "1").unwrap();
        s.db.execute_batch(
            "CREATE TRIGGER no BEFORE INSERT ON checkpoint BEGIN SELECT raise(ABORT,'x'); END;",
        )
        .unwrap();
        assert!(s.replace("ws", &[row(C, "1")], "8", "1").is_err());
        assert_eq!(s.rows().unwrap(), [Arc::new(row(A, "1"))]);
    }
}

#[cfg(test)]
mod retry_tests;
