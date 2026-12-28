//! Local replica in SQLite: `replica`, `pending`, `checkpoint`, `conflicts`, `drafts`. Nothing else is persisted,
//! and secret values never reach this file.
use rusqlite::{Connection, OpenFlags, OptionalExtension, Result, TransactionBehavior, params};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use zack_proto::{REPLICA_KINDS, ReplicaRow, Rev};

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
 CREATE TABLE IF NOT EXISTS drafts(key TEXT PRIMARY KEY NOT NULL,text TEXT NOT NULL);
"#;

/// The replica's one checkpoint row. It also says whose replica this is.
pub const MAIN: &str = "main";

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
    tx.commit()
}

/// Strict decoding against the shared protocol types.
pub fn decode(json: &str) -> serde_json::Result<ReplicaRow> {
    serde_json::from_str(json)
}

/// One replicated object. `data` stays JSON, so a newer server can add fields.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub kind: String,
    pub id: String,
    pub rev: String,
    pub data: Value,
}
impl Row {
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

/// A save that replaces a whole object: the kind of its row, and every field with whether it can be
/// empty. A field that is not in a queued input is empty on purpose.
type Whole = (&'static str, &'static [(&'static str, bool)]);
pub(crate) fn whole(op: &str) -> Option<Whole> {
    Some(match op {
        "project.save" => (
            "project",
            &[
                ("name", false),
                ("slug", false),
                ("tier", false),
                ("side", true),
                ("goal", true),
                ("lead_id", true),
                ("start_date", true),
                ("target_date", true),
                ("health", false),
                ("archived", false),
            ],
        ),
        "milestone.save" => (
            "milestone",
            &[("project", false), ("name", false), ("due_on", true)],
        ),
        "cycle.save" => (
            "cycle",
            &[
                ("project", true),
                ("name", false),
                ("start", false),
                ("end", false),
            ],
        ),
        "view.save" => (
            "saved_view",
            &[
                ("name", false),
                ("filter", false),
                ("layout", false),
                ("visibility", false),
            ],
        ),
        "label.save" => ("label", &[("name", false), ("color", false)]),
        "page.save" => (
            "page",
            &[
                ("slug", false),
                ("title", false),
                ("markdown", false),
                ("project", true),
                ("purpose", false),
                ("scope", false),
            ],
        ),
        _ => return None,
    })
}
/// Whole saves that go on by field when somebody else changed another field. A page is one text, so
/// there a person compares.
fn by_field(op: &str) -> bool {
    op != "page.save" && whole(op).is_some()
}

type Fields = serde_json::Map<String, Value>;
/// A local write waiting for the server.
#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub key: String,
    pub op: String,
    pub input: Value,
    pub base_rev: String,
}

pub(crate) struct View {
    pub rows: Vec<Row>,
    pub pending: Vec<Pending>,
    pub restores: Option<String>,
}

pub(crate) struct Delivery {
    pub write: Pending,
    pub attempt: String,
    pub restores: Option<String>,
}

/// Parts of an `issue.update` that are no fields of the row: one changes expires_at, a move names a
/// neighbour.
const COMMANDS: [&str; 3] = ["renew_backlog", "after", "first"];

/// What a write changed: each field with its value before and after.
#[derive(Clone, Debug)]
pub(crate) struct Was {
    kind: &'static str,
    id: String,
    fields: Vec<(String, Value, Value)>,
}
impl Was {
    /// Everything had that value before.
    pub fn nothing(&self) -> bool {
        self.fields.iter().all(|(_, before, after)| before == after)
    }
}

/// A field that an own `event.undo` has put back.
#[derive(Clone, Debug)]
pub(crate) struct Restored {
    pub field: String,
    pub from: Value,
    pub to: Value,
}

pub(crate) enum Resolution {
    Done,
    Rebase,
    Compare,
}

impl Pending {
    /// Only user-authored text can be copied out of a refused edit.
    pub(crate) fn draft_text(&self) -> Option<String> {
        let v = &self.input;
        let mut parts = match self.op.as_str() {
            "issue.update" => vec![&v["patch"]["title"], &v["patch"]["body"]],
            "issue.create" => vec![&v["fields"]["title"], &v["fields"]["body"]],
            "issue.comment" => vec![&v["body"]],
            "page.save" => vec![&v["title"], &v["markdown"]],
            "project.save" => vec![&v["name"], &v["goal"]],
            "contact.save" => vec![&v["name"], &v["company"], &v["email"], &v["phone"]],
            "note.save" => vec![&v["text"]],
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
        fields.retain(|k, _| !matches!(k.as_str(), "id" | "expected"));
        // Match the values stored by the server, both when comparing a
        // receipt and when applying it locally. Keep the POST bytes intact.
        match self.op.as_str() {
            "issue.transition" => fields.retain(|k, _| k == "status"),
            "issue.update" => {
                fields.retain(|k, _| !COMMANDS.contains(&k.as_str()));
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
            "contact.save" => {
                for key in ["name", "company", "email", "phone"] {
                    if let Some(value) = fields.get_mut(key)
                        && let Some(text) = value.as_str().map(str::trim)
                    {
                        *value = serde_json::json!((!text.is_empty()).then_some(text));
                    }
                }
            }
            "note.save" => {
                if let Some(at) = fields.get_mut("at") {
                    // UTC +00:00 and Z denote the same instant. Postgres
                    // timestamps have microsecond precision.
                    let time = at.as_str()?.parse::<zack_proto::Time>().ok()?;
                    *at = serde_json::json!(zack_proto::Time::from_timestamp_micros(
                        time.timestamp_micros()
                    )?);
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

    /// The commands in this write. Both ways to name a place are the same one.
    fn commands(&self) -> Vec<&'static str> {
        let patch = &self.input["patch"];
        let asked = COMMANDS
            .into_iter()
            .filter(|c| self.op == "issue.update" && patch.get(c).is_some());
        asked
            .map(|c| if c == "first" { "after" } else { c })
            .collect()
    }
    /// A new place in the list and nothing else. The neighbour it names says where on any version.
    fn only_moves(&self) -> bool {
        self.commands() == ["after"] && self.patch().is_some_and(|fields| fields.is_empty())
    }

    /// `patch` of a queued write. A field that a whole save leaves out is empty on purpose.
    fn stored(&self) -> Option<serde_json::Map<String, Value>> {
        let mut fields = self.patch()?;
        for (field, _) in whole(&self.op).into_iter().flat_map(|w| w.1) {
            fields.entry(*field).or_insert(Value::Null);
        }
        Some(fields)
    }

    pub fn subject(&self) -> &str {
        self.input["issue"]
            .as_str()
            .or_else(|| self.input["id"].as_str())
            .unwrap_or_default()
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
    ("page.save", "page"),
    ("project.save", "project"),
    ("contact.save", "contact"),
    ("note.save", "contact_note"),
    ("milestone.save", "milestone"),
    ("cycle.save", "cycle"),
    ("label.save", "label"),
    ("view.save", "saved_view"),
];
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
            Some(n) => format!(
                "{n} unsent offline edit{} found in legacy cache {name} — export or inspect before discarding",
                if n == 1 { "" } else { "s" }
            ),
            None => format!(
                "Legacy cache {name} cannot be read and may hold unsent offline edits — inspect before discarding"
            ),
        }
    }
}
/// Legacy caches in `dir` with unsent edits. `open` is the replica in use. Bound replicas are named
/// after a hash, everything else is from before.
pub fn legacy(dir: &Path, open: &Path) -> Vec<Legacy> {
    let bound = |p: &Path| {
        p.file_stem().is_some_and(|s| {
            s.len() == 64 && s.to_string_lossy().bytes().all(|b| b.is_ascii_hexdigit())
        })
    };
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut found: Vec<Legacy> = files
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|x| x == "sqlite3") && p.is_file())
        .filter(|p| p.file_name() != open.file_name() && !bound(p))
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
    let any = db
        .prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='pending'")?
        .exists([])?;
    if any { queue(&db) } else { Ok(vec![]) }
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
        Ok(Self { db })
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

    pub fn rows(&self) -> Result<Vec<Row>> {
        let mut q = self
            .db
            .prepare_cached("SELECT kind,id,rev,json FROM replica ORDER BY kind,id")?;
        let rows = q.query_map([], |r| {
            Ok(Row {
                kind: r.get(0)?,
                id: r.get(1)?,
                rev: r.get(2)?,
                data: json(r.get(3)?),
            })
        })?;
        rows.collect()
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
                Delta::Upsert(r) => {
                    put(&tx, r)?;
                }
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

    /// Saved cursor and epoch.
    pub fn checkpoint(&self, ws: &str) -> Result<Option<(String, String)>> {
        self.db
            .query_row(
                "SELECT seq,epoch FROM checkpoint WHERE workspace=?1 AND kinds=?2",
                [ws, REPLICA_KINDS],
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
        Self::insert(&tx, p, restores, seen)?;
        if let Some(key) = replaces {
            tx.execute("DELETE FROM conflicts WHERE key=?1", [key])?;
        }
        tx.commit()
    }
    fn insert(
        db: &Connection,
        p: &Pending,
        restores: Option<&str>,
        seen: Option<&Row>,
    ) -> Result<()> {
        let mut input = p.input.clone();
        let mut base = p.base_rev.clone();
        let mut before = None;
        if let Some(mut fields) = p.stored() {
            let wanted = fields.clone();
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
            // The UI can send two edits before it has seen a new frame.
            let mut earlier = db.prepare_cached(
                "SELECT key,op,input,base_rev,before_json FROM pending
                 WHERE json_extract(input,'$.id')=?1 AND undo_after=0 ORDER BY order_no",
            )?;
            for (k, v) in &mut fields {
                *v = original.as_ref().map_or(Value::Null, |row| row[k].clone());
            }
            let shown = seen.is_some().then(|| fields.clone());
            let earlier = earlier.query_map([id], |r| {
                Ok((pending_row(r)?, r.get::<_, Option<String>>(4)?.map(json)))
            })?;
            for edit in earlier {
                let (edit, touched) = edit?;
                let Some(patch) = edit.stored() else { continue };
                // The rest of a whole save may be news from somebody else by now.
                let touched = touched.filter(|_| by_field(&edit.op));
                for (k, v) in &mut fields {
                    if let Some(previous) = patch.get(k) {
                        if touched.as_ref().is_none_or(|t| t.get(k).is_some()) {
                            *v = previous.clone();
                        }
                        if edit.base_rev.parse::<u64>().ok() < base.parse::<u64>().ok() {
                            base.clone_from(&edit.base_rev);
                            input["expected"] = Value::String(base.clone());
                        }
                    }
                }
            }
            // The rest of a whole save is what the window showed, not what the person wanted.
            if by_field(&p.op) {
                fields.retain(|k, v| wanted[k] != *shown.as_ref().map_or(&*v, |s| &s[k]));
            }
            if original.is_some() {
                before = Some(Value::Object(fields).to_string());
            }
        }
        db.execute(
            "INSERT INTO pending(key,op,input,base_rev,before_json,order_no,restores)
             VALUES(?1,?2,?3,?4,?5,(SELECT coalesce(max(order_no),0)+1 FROM pending),?6)",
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
        while let Some(row) = rows.next()? {
            let p = pending_row(row)?;
            if p.waits_for(&waiting) {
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
        let queued = self
            .db
            .query_row(
                "SELECT undo_after,before_json FROM pending WHERE key=?1 AND base_rev=?2",
                params![p.key, p.base_rev],
                |r| {
                    Ok((
                        r.get::<_, bool>(0)?,
                        r.get::<_, Option<String>>(1)?.map(json),
                    ))
                },
            )
            .optional()?;
        let Some((false, before)) = queued else {
            return Ok(Resolution::Done);
        };
        let later = self.later(p)?;
        // No row shows whether a command was carried out. Only a later one of its kind makes it void.
        let commands = p.commands();
        let void = commands
            .iter()
            .all(|c| later.iter().any(|(next, _)| next.commands().contains(c)));
        if rev.is_some() && p.only_moves() {
            return Ok(if void {
                Resolution::Done
            } else {
                Resolution::Rebase
            });
        }
        let Some(mut fields) = p.stored().filter(|m| !m.is_empty() || !commands.is_empty()) else {
            return Ok(Resolution::Compare);
        };
        if by_field(&p.op)
            && let Some(before) = &before
        {
            fields.retain(|k, _| before.get(k).is_some());
        }
        if let Some(rev) = rev {
            let Some(current) = self.at(p, rev)? else {
                return Ok(Resolution::Compare);
            };
            if fields.iter().all(|(k, v)| current[k] == *v) {
                return Ok(if void {
                    Resolution::Done
                } else {
                    Resolution::Rebase
                });
            }
            // Old queues have no saved base. Never guess what the user saw.
            if (replacement(&p.op) == Some("issue")
                || by_field(&p.op)
                || (matches!(p.op.as_str(), "contact.save" | "note.save")
                    && p.draft_text().is_some()))
                && before.is_some_and(|old| {
                    fields
                        .iter()
                        .all(|(k, v)| current[k] == *v || old.get(k) == Some(&current[k]))
                })
            {
                return Ok(Resolution::Rebase);
            }
        }
        // One later edit that sets all of these fields again.
        let again = later.iter().any(|(_, newer)| {
            newer
                .as_ref()
                .is_some_and(|newer| fields.keys().all(|k| newer.contains_key(k)))
        });
        let superseded = void && (fields.is_empty() || again);
        Ok(if superseded {
            Resolution::Done
        } else {
            Resolution::Compare
        })
    }

    /// The edits of the same object that wait behind this one, each with the fields it stands for.
    fn later(&self, p: &Pending) -> Result<Vec<(Pending, Option<Fields>)>> {
        let mut later = self.db.prepare_cached(
            "SELECT key,op,input,base_rev,before_json FROM pending WHERE order_no >
             (SELECT order_no FROM pending WHERE key=?1) AND json_extract(input,'$.id')=?2
             AND json_type(input,'$.evidence') IS NULL AND undo_after=0",
        )?;
        let later = later.query_map(params![p.key, p.subject()], |r| {
            let (next, before) = (pending_row(r)?, r.get::<_, Option<String>>(4)?.map(json));
            // A newer whole save carries every field, but it only stands for those it changed.
            let newer = match before {
                Some(Value::Object(touched)) if by_field(&next.op) => Some(touched),
                _ => next.stored(),
            };
            Ok((next, newer))
        })?;
        later.collect()
    }

    /// The server took a change of ours back because we asked. Its receipt names no revision, so the
    /// next edit is refused once, but what it was based on is what we put back, not somebody else's
    /// word. Returns the revision this device had until now: every window that shows it, or an older
    /// one, still shows the state from before.
    pub(crate) fn restored(&self, undo: &str, id: &str, back: &[Restored]) -> Result<Option<u64>> {
        let mut later = self.db.prepare_cached(
            "SELECT key,before_json FROM pending WHERE order_no >
             (SELECT order_no FROM pending WHERE key=?1) AND json_extract(input,'$.id')=?2
             AND before_json IS NOT NULL ORDER BY order_no",
        )?;
        let later = later
            .query_map([undo, id], |r| Ok((r.get(0)?, json(r.get(1)?))))?
            .collect::<Result<Vec<(String, Value)>>>()?;
        // Only the first edit of a field stands on it. The next one stands on that edit.
        let mut open: Vec<&Restored> = back.iter().collect();
        for (key, mut before) in later {
            let mut moved = false;
            open.retain(|f| match before.get_mut(&f.field) {
                Some(v) => {
                    if *v == f.from {
                        v.clone_from(&f.to);
                        moved = true;
                    }
                    false
                }
                None => true,
            });
            if moved {
                self.db.execute(
                    "UPDATE pending SET before_json=?2 WHERE key=?1",
                    [key, before.to_string()],
                )?;
            }
        }
        let rev: Option<String> = self
            .db
            .query_row("SELECT rev FROM replica WHERE id=?1", [id], |r| r.get(0))
            .optional()?;
        Ok(rev.and_then(|r| r.parse().ok()))
    }

    /// What a queued write changes, as far as rows can tell. None if it does something else as well.
    pub(crate) fn was(&self, p: &Pending) -> Result<Option<Was>> {
        let (Some(kind), Some(after)) = (replacement(&p.op), p.stored()) else {
            return Ok(None);
        };
        if COMMANDS.iter().any(|c| p.input["patch"].get(c).is_some()) {
            return Ok(None);
        }
        let before = self
            .db
            .query_row(
                "SELECT before_json FROM pending WHERE key=?1",
                [&p.key],
                |r| Ok(r.get::<_, Option<String>>(0)?.map(json)),
            )
            .optional()?
            .flatten();
        let Some(Value::Object(before)) = before else {
            return Ok(None);
        };
        let fields = before.into_iter().map(|(field, old)| {
            let new = after.get(&field).cloned().unwrap_or_default();
            (field, old, new)
        });
        Ok(Some(Was {
            kind,
            id: p.subject().into(),
            fields: fields.collect(),
        }))
    }
    /// Whether every field of that write has its old value again.
    pub(crate) fn is_back(&self, was: &Was) -> Result<bool> {
        let row: Option<Value> = self
            .db
            .query_row(
                "SELECT json FROM replica WHERE kind=?1 AND id=?2",
                [was.kind, &was.id],
                |r| r.get(0).map(json),
            )
            .optional()?;
        Ok(row.is_some_and(|row| was.fields.iter().all(|(f, before, _)| row[f] == *before)))
    }

    /// The row an edit is about, if it is at `rev`.
    fn at(&self, p: &Pending, rev: &str) -> Result<Option<Value>> {
        self.db
            .query_row(
                "SELECT json FROM replica WHERE kind=?1 AND id=?2 AND rev=?3",
                params![replacement(&p.op), p.subject(), rev],
                |r| r.get(0).map(json),
            )
            .optional()
    }

    pub(crate) fn retire(&self, p: &Pending) -> Result<()> {
        self.db.execute(
            "DELETE FROM pending WHERE key=?1 AND base_rev=?2",
            params![p.key, p.base_rev],
        )?;
        Ok(())
    }

    /// The original attempt was definitively refused. Keep the local undo key
    /// and queue position, but commit a new idempotency key with the new bytes.
    ///
    /// A whole save takes everything the person did not touch from the row as it is now.
    pub fn rebase(&self, p: &Pending, rev: &str) -> Result<()> {
        let mut input = p.input.clone();
        input["expected"] = rev.into();
        if by_field(&p.op)
            && let Some(now) = self.at(p, rev)?
            && let (Some((_, fields)), Some(input)) = (whole(&p.op), input.as_object_mut())
        {
            let before = self.db.query_row(
                "SELECT before_json FROM pending WHERE key=?1",
                [&p.key],
                |r| r.get(0).map(json),
            )?;
            for (f, _) in fields.iter().filter(|(f, _)| before.get(*f).is_none()) {
                match &now[*f] {
                    Value::Null => input.remove(*f),
                    v => input.insert((*f).into(), v.clone()),
                };
            }
        }
        self.db.execute(
            "UPDATE pending SET base_rev=?2,input=?5,attempt=?3
             WHERE key=?1 AND base_rev=?4 AND undo_after=0",
            params![
                p.key,
                rev,
                uuid::Uuid::new_v4().to_string(),
                p.base_rev,
                input.to_string()
            ],
        )?;
        Ok(())
    }

    /// Text somebody has not sent yet. An empty one is forgotten.
    pub fn keep_draft(&self, key: &str, text: &str) -> Result<()> {
        if text.is_empty() {
            self.db.execute("DELETE FROM drafts WHERE key=?1", [key])?;
        } else {
            self.db.execute(
                "INSERT OR REPLACE INTO drafts(key,text) VALUES(?1,?2)",
                [key, text],
            )?;
        }
        Ok(())
    }
    pub fn drafts(&self) -> Result<std::collections::HashMap<String, String>> {
        let mut q = self.db.prepare("SELECT key,text FROM drafts")?;
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
    }

    pub fn pending(&self) -> Result<Vec<Pending>> {
        queue(&self.db)
    }

    fn inverse(tx: &Connection, event: &str, position: Option<i64>) -> Result<()> {
        let key = uuid::Uuid::new_v4().to_string();
        Self::insert(
            tx,
            &Pending {
                key: key.clone(),
                op: "event.undo".into(),
                input: serde_json::json!({"event_id":event}),
                base_rev: "0".into(),
            },
            restores(tx)?.as_deref(),
            None,
        )?;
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
    pub fn undo(
        &mut self,
        keys: &[String],
        done: &std::collections::HashMap<String, String>,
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
            } else if uncertain.contains(key) {
                tx.execute("UPDATE pending SET undo_after=1 WHERE key=?1", [key])?;
                queued = true;
            } else if tx.execute("DELETE FROM pending WHERE key=?1", [key])? == 0 {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
        }
        tx.commit()?;
        Ok(queued)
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
                AND json_extract(input,'$.id')=?1 AND json_extract(input,'$.expected')=?2",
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
            && let (Some(kind), Some(fields)) = (replacement(&p.op), p.stored())
            && let Some(mut row) = tx
                .query_row(
                    "SELECT json FROM replica WHERE kind=?1 AND id=?2 AND rev=?3",
                    params![kind, id, from],
                    |r| r.get(0).map(json),
                )
                .optional()?
                // A new one has no row yet.
                .or_else(|| (from == "0" && by_field(&p.op)).then(|| serde_json::json!({"id": id})))
        {
            for (k, v) in fields {
                row[&k] = v;
                if row[&k].is_null()
                    && let Some(row) = row.as_object_mut()
                {
                    row.remove(&k);
                }
            }
            row["rev"] = Value::String(to.into());
            // The server stops sending these once they are archived.
            let gone = row["archived"] == true
                && matches!(
                    kind,
                    "issue" | "milestone" | "cycle" | "label" | "saved_view"
                );
            if gone {
                tx.execute(
                    "DELETE FROM replica WHERE kind=?1 AND id=?2 AND rev=?3",
                    params![kind, id, from],
                )?;
            } else if tx.execute(
                "UPDATE replica SET json=?4,rev=?5 WHERE kind=?1 AND id=?2 AND rev=?3",
                params![kind, id, from, row.to_string(), to],
            )? == 0
            {
                // A pull may have brought it already.
                tx.execute(
                    "INSERT OR IGNORE INTO replica(kind,id,rev,json) VALUES(?1,?2,?3,?4)",
                    params![kind, id, to, row.to_string()],
                )?;
            }
        }
        // Another window may have settled this same idempotent receipt.
        let (inverse, position): (bool, i64) = tx
            .query_row(
                "DELETE FROM pending WHERE key=?1 RETURNING undo_after,order_no",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .unwrap_or_default();
        if inverse && let Some(event) = event {
            Self::inverse(&tx, event, Some(position))?;
        }
        tx.commit()?;
        Ok(inverse)
    }

    /// A rejected write leaves the queue and is kept for Retry.
    pub fn conflict(&mut self, p: &Pending, remote: &Value) -> Result<()> {
        let tx = self.db.transaction()?;
        if tx.execute(
            "DELETE FROM pending WHERE key=?1 AND base_rev=?2",
            params![p.key, p.base_rev],
        )? == 0
        {
            return Ok(());
        }
        let local = serde_json::json!({ "op": p.op, "input": p.input });
        tx.execute(
            "INSERT OR REPLACE INTO conflicts(key,local,remote) VALUES(?1,?2,?3)",
            params![p.key, local.to_string(), remote.to_string()],
        )?;
        tx.commit()
    }

    pub fn conflicts(&self) -> Result<Vec<(String, Value, Value)>> {
        let mut q = self.db.prepare_cached(
            "SELECT key,local,remote FROM conflicts
                WHERE coalesce(json_extract(local,'$.kept'),0)=0 ORDER BY rowid",
        )?;
        let rows = q.query_map([], |r| Ok((r.get(0)?, json(r.get(1)?), json(r.get(2)?))))?;
        rows.collect()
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
        let tx = self.db.transaction()?;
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
        let mut input = local["input"].clone();
        let rev = remote["current_rev"]
            .as_str()
            .or(input["expected"].as_str())
            .unwrap_or("0")
            .to_string();
        if input.get("expected").is_some() {
            input["expected"] = serde_json::json!(rev);
        }
        Self::insert(
            &tx,
            &Pending {
                key: new_key.into(),
                op: local["op"]
                    .as_str()
                    .ok_or(rusqlite::Error::InvalidQuery)?
                    .into(),
                input,
                base_rev: rev,
            },
            restores(&tx)?.as_deref(),
            None,
        )?;
        tx.commit()?;
        Ok(true)
    }
}

fn json(s: String) -> Value {
    serde_json::from_str(&s).unwrap_or(Value::Null)
}
pub(crate) fn known_kind(kind: &str) -> bool {
    REPLICA_KINDS.split_ascii_whitespace().any(|k| k == kind)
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
        params![ws, seq, epoch, REPLICA_KINDS,restores],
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

    #[test]
    fn every_write_and_replica_kind_has_an_outbox_policy() {
        use std::collections::BTreeSet;
        let other_writes = "session.beat event.undo issue.create issue.relate issue.comment proposal.resolve fact.record graph.link memory.embed request.ask request.handoff request.claim request.answer request.takeover request.deliver request.stop request.ack key.collection key.set key.request key.grant key.extend key.revoke key.redeem key.ssh key.receive connector.save";
        let other_rows = "actor agent_session issue_relation comment pr_link proposal request fact memory_edge key_collection connector";
        let editable = REPLACEMENTS.iter().map(|&(op, _)| op);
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
                "project.save" => ("name", "First", "Last"),
                "page.save" => ("markdown", "First", "Last"),
                "contact.save" => ("company", "First", "Last"),
                "note.save" => ("text", "First", "Last"),
                "milestone.save" | "cycle.save" | "label.save" | "view.save" => {
                    ("name", "First", "Last")
                }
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
                (!matches!(
                    op,
                    "issue.transition"
                        | "milestone.save"
                        | "cycle.save"
                        | "label.save"
                        | "view.save"
                ))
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
            assert_eq!(pending[1].input["expected"], "1", "{op}");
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
            Resolution::Done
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
        assert_eq!(s.rows().unwrap(), vec![other]);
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
        let done = [("create".into(), "older".into())].into();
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
        let done = [("first".into(), "old".into())].into();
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
        s.rebase(&p, "2").unwrap();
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
            Resolution::Rebase
        ));
        remote.data["title"] = json!("Two");
        s.replace(MAIN, &[remote], "2", "1").unwrap();
        for p in [&first, &last] {
            assert!(matches!(s.resolve(p, Some("2")).unwrap(), Resolution::Done));
        }
        let keys = [last.key.clone()];
        s.undo(&keys, &Default::default(), &keys.clone().into())
            .unwrap();
        assert!(matches!(s.resolve(&last, None).unwrap(), Resolution::Done));
    }

    #[test]
    fn unknown_rows_advance_the_cursor_until_the_app_knows_the_kind() {
        let mut s = Store::open(None).unwrap();
        let mut future = row(A, "1");
        future.kind = "future_object".into();
        s.replace(MAIN, &[future.clone(), row(B, "1")], "1", "1")
            .unwrap();
        s.apply(MAIN, &[Delta::Upsert(future)], "2", "1").unwrap();
        assert_eq!(s.rows().unwrap(), [row(B, "1")]);
        assert_eq!(s.checkpoint(MAIN).unwrap(), Some(("2".into(), "1".into())));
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
        assert_eq!(tables, "checkpoint,conflicts,drafts,pending,replica");
    }

    #[test]
    fn the_tables_round_trip_across_a_restart() {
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
        assert_eq!(s.rows().unwrap(), vec![row(A, "2")]);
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
        assert_eq!(s.rows().unwrap(), vec![row(A, "1")]);
    }

    fn shop(rev: &str, name: &str, health: &str) -> Row {
        Row {
            kind: "project".into(),
            id: A.into(),
            rev: rev.into(),
            data: json!({"id": A, "rev": rev, "name": name, "slug": "shop", "tier": "firma",
                "health": health, "archived": false}),
        }
    }
    /// A whole save as the worker queues it: complete, from the row in the window.
    fn save(key: &str, seen: &Row, field: &str, value: &str) -> Pending {
        let mut input = seen.data.clone();
        input.as_object_mut().unwrap().remove("rev");
        input["expected"] = json!(seen.rev);
        input[field] = json!(value);
        Pending {
            key: key.into(),
            op: "project.save".into(),
            input,
            base_rev: seen.rev.clone(),
        }
    }
    fn next(s: &Store) -> Pending {
        s.next_write(&Default::default()).unwrap().unwrap().write
    }

    /// Two people change one project at once: only the field somebody touched counts.
    #[test]
    fn a_whole_save_moves_to_a_new_revision_by_field() {
        let mut s = Store::open(None).unwrap();
        let old = shop("1", "Shop", "unknown");
        s.replace(MAIN, std::slice::from_ref(&old), "1", "1")
            .unwrap();
        s.push(&save("health", &old, "health", "on_track")).unwrap();
        // The second edit sees the first one, so it only touches the name.
        let seen = shop("1", "Shop", "on_track");
        s.push(&save("name", &seen, "name", "Store")).unwrap();

        // Somebody else changed the name.
        s.replace(MAIN, &[shop("2", "Market", "unknown")], "2", "1")
            .unwrap();
        let p = next(&s);
        assert!(matches!(
            s.resolve(&p, Some("2")).unwrap(),
            Resolution::Rebase
        ));
        s.rebase(&p, "2").unwrap();
        let p = next(&s);
        assert_eq!(
            (&p.input["name"], &p.input["health"], &p.input["expected"]),
            (&json!("Market"), &json!("on_track"), &json!("2"))
        );
        s.settle("health", None, Some((A, "2", "3"))).unwrap();
        assert_eq!(s.rows().unwrap(), [shop("3", "Market", "on_track")]);
        // Here both changed the name, so the person decides.
        assert!(matches!(
            s.resolve(&next(&s), Some("3")).unwrap(),
            Resolution::Compare
        ));
    }

    /// A newer save carries the older one's field as well. If it only wanted another field, it must
    /// not stand for the older one, or that edit would vanish without a word.
    #[test]
    fn a_later_save_only_stands_for_the_fields_it_changed() {
        let mut s = Store::open(None).unwrap();
        let old = shop("1", "Shop", "unknown");
        s.replace(MAIN, std::slice::from_ref(&old), "1", "1")
            .unwrap();
        s.push(&save("name", &old, "name", "Store")).unwrap();
        let seen = shop("1", "Store", "unknown");
        s.push(&save("health", &seen, "health", "on_track"))
            .unwrap();
        s.replace(MAIN, &[shop("2", "Market", "unknown")], "2", "1")
            .unwrap();
        let p = next(&s);
        assert!(matches!(
            s.resolve(&p, Some("2")).unwrap(),
            Resolution::Compare
        ));
        s.push(&save("again", &seen, "name", "Bazaar")).unwrap();
        assert!(matches!(
            s.resolve(&p, Some("2")).unwrap(),
            Resolution::Done
        ));
    }

    /// The server took two edits, and the window still shows them on the version from before somebody
    /// else's change. The next edit there is no clash with ourselves, but still one with them.
    #[test]
    fn an_edit_of_an_older_version_knows_what_the_person_saw() {
        for (field, value, clash) in [("name", "Market", false), ("health", "on_track", true)] {
            let mut s = Store::open(None).unwrap();
            s.replace(MAIN, &[shop("4", "Store", "at_risk")], "4", "1")
                .unwrap();
            let seen = shop("1", "Store", "unknown");
            s.push_seen(&save("third", &seen, field, value), None, None, Some(&seen))
                .unwrap();
            let p = next(&s);
            let clashes = matches!(s.resolve(&p, Some("4")).unwrap(), Resolution::Compare);
            assert_eq!(clashes, clash, "{field}");
            if !clash {
                s.rebase(&p, "4").unwrap();
                let now = shop("4", "Store", "at_risk");
                assert_eq!(next(&s).input, save("third", &now, field, value).input);
            }
        }
    }

    /// The first edit already moved on over somebody else's change when the second one arrives from a
    /// window that shows neither. What the window shows of theirs is no edit.
    #[test]
    fn an_edit_during_a_request_does_not_take_back_what_the_first_one_picked_up() {
        for (theirs, clash) in [(("Shop", "at_risk"), false), (("Market", "at_risk"), true)] {
            let mut s = Store::open(None).unwrap();
            let old = shop("1", "Shop", "unknown");
            s.replace(MAIN, std::slice::from_ref(&old), "1", "1")
                .unwrap();
            s.push(&save("slug", &old, "slug", "store")).unwrap();
            s.replace(MAIN, &[shop("2", theirs.0, theirs.1)], "2", "1")
                .unwrap();
            let p = next(&s);
            assert!(matches!(
                s.resolve(&p, Some("2")).unwrap(),
                Resolution::Rebase
            ));
            s.rebase(&p, "2").unwrap();

            let mut seen = old;
            seen.data["slug"] = json!("store");
            let name = save("name", &seen, "name", "Store");
            s.push_seen(&name, None, None, Some(&seen)).unwrap();
            s.settle("slug", None, Some((A, "2", "3"))).unwrap();
            let p = next(&s);
            let clashes = matches!(s.resolve(&p, Some("3")).unwrap(), Resolution::Compare);
            assert_eq!(clashes, clash);
            if !clash {
                s.rebase(&p, "3").unwrap();
                let input = next(&s).input;
                assert_eq!(
                    (&input["name"], &input["slug"], &input["health"]),
                    (&json!("Store"), &json!("store"), &json!("at_risk"))
                );
            }
        }
    }

    fn issue_edit(key: &str, rev: &str, patch: Value) -> Pending {
        Pending {
            key: key.into(),
            op: "issue.update".into(),
            input: json!({"id": A, "expected": rev, "patch": patch}),
            base_rev: rev.into(),
        }
    }

    /// Whoever chooses again right after an Undo is in no clash with that Undo. Somebody else's
    /// choice in between is one.
    #[test]
    fn an_edit_after_an_own_undo_is_no_clash_with_it() {
        for (now, clash) in [("none", false), ("low", true)] {
            let mut s = Store::open(None).unwrap();
            let at = |rev: &str, prio: &str| {
                let mut r = row(A, rev);
                r.data["priority"] = json!(prio);
                r
            };
            s.replace(MAIN, &[at("2", "urgent")], "2", "1").unwrap();
            let undo = Pending {
                key: "undo".into(),
                op: "event.undo".into(),
                input: json!({"event_id": B}),
                base_rev: "0".into(),
            };
            s.push(&undo).unwrap();
            s.push(&issue_edit("again", "2", json!({"priority": "high"})))
                .unwrap();
            s.push(&issue_edit("last", "2", json!({"priority": "medium"})))
                .unwrap();
            let back = Restored {
                field: "priority".into(),
                from: json!("urgent"),
                to: json!("none"),
            };
            assert_eq!(s.restored("undo", A, &[back]).unwrap(), Some(2));
            s.settle("undo", None, None).unwrap();

            s.replace(MAIN, &[at("3", now)], "3", "1").unwrap();
            let again = next(&s);
            if clash {
                // The last edit wants the same field, so that is the one to compare.
                assert!(matches!(
                    s.resolve(&again, Some("3")).unwrap(),
                    Resolution::Done
                ));
                s.retire(&again).unwrap();
                assert!(matches!(
                    s.resolve(&next(&s), Some("3")).unwrap(),
                    Resolution::Compare
                ));
                continue;
            }
            assert!(matches!(
                s.resolve(&again, Some("3")).unwrap(),
                Resolution::Rebase
            ));
            s.rebase(&again, "3").unwrap();
            s.settle("again", None, Some((A, "3", "4"))).unwrap();
            // The last one stands on the one before it, not on what the Undo put back.
            assert!(matches!(
                s.resolve(&next(&s), Some("4")).unwrap(),
                Resolution::Rebase
            ));
        }
    }

    /// The server refuses to undo what changed nothing, and what somebody has already put back. Then
    /// there is nothing left to do. A move changes a place that no row field tells.
    #[test]
    fn a_write_knows_whether_anything_is_left_to_undo() {
        let mut s = Store::open(None).unwrap();
        let at = |rev: &str, prio: &str| {
            let mut r = row(A, rev);
            r.data["priority"] = json!(prio);
            r
        };
        s.replace(MAIN, &[at("1", "high")], "1", "1").unwrap();
        let same = issue_edit("same", "1", json!({"priority": "high"}));
        let raise = issue_edit("raise", "1", json!({"priority": "urgent"}));
        let place = issue_edit("place", "1", json!({"priority": "high", "after": B}));
        for p in [&same, &raise, &place] {
            s.push(p).unwrap();
        }
        assert!(s.was(&same).unwrap().unwrap().nothing());
        assert!(s.was(&place).unwrap().is_none());
        let was = s.was(&raise).unwrap().unwrap();
        assert!(!was.nothing());
        for (rev, now, back) in [
            ("2", "urgent", false),
            ("3", "low", false),
            ("4", "high", true),
        ] {
            s.replace(MAIN, &[at(rev, now)], rev, "1").unwrap();
            assert_eq!(s.is_back(&was).unwrap(), back, "{now}");
        }
        s.replace(MAIN, &[], "5", "1").unwrap();
        assert!(!s.is_back(&was).unwrap());
    }

    /// `after` and `first` tell the server where to put an issue. They are nothing to compare.
    #[test]
    fn a_move_goes_on_over_any_change() {
        for patch in [json!({"after": B}), json!({"first": true})] {
            let mut s = Store::open(None).unwrap();
            s.replace(MAIN, &[row(A, "1")], "1", "1").unwrap();
            let p = issue_edit("move", "1", patch.clone());
            assert!(p.patch().unwrap().is_empty());
            s.push(&p).unwrap();
            s.replace(MAIN, &[row(A, "2")], "2", "1").unwrap();
            assert!(matches!(
                s.resolve(&p, Some("2")).unwrap(),
                Resolution::Rebase
            ));
            s.rebase(&p, "2").unwrap();
            let p = next(&s);
            assert_eq!(p.input, issue_edit("move", "2", patch).input);
            s.settle("move", None, Some((A, "2", "3"))).unwrap();
            let row = s.rows().unwrap().pop().unwrap();
            assert_eq!(row.rev, "3");
            assert!(row.data.get("after").is_none() && row.data.get("first").is_none());
        }
    }

    /// No row shows whether a command was carried out, so equal fields next to it prove nothing.
    #[test]
    fn a_command_is_only_done_when_a_later_one_replaces_it() {
        for (name, command, other) in [
            ("renew_backlog", json!(true), ("renew_backlog", json!(true))),
            ("after", json!(B), ("first", json!(true))),
            ("first", json!(true), ("after", json!(B))),
        ] {
            let mut s = Store::open(None).unwrap();
            let at = |rev: &str, priority: &str| {
                let mut r = row(A, rev);
                r.data["priority"] = json!(priority);
                r
            };
            s.replace(MAIN, &[at("1", "none")], "1", "1").unwrap();
            let mut patch = json!({"priority": "high"});
            patch[name] = command.clone();
            let p = issue_edit("both", "1", patch);
            s.push(&p).unwrap();
            // Somebody else already chose the same priority.
            s.replace(MAIN, &[at("2", "high")], "2", "1").unwrap();
            let on = |s: &Store| s.resolve(&p, Some("2")).unwrap();
            assert!(matches!(on(&s), Resolution::Rebase), "{name}");
            // A later edit of the priority alone says nothing about the command.
            s.push(&issue_edit("later", "1", json!({"priority": "low"})))
                .unwrap();
            assert!(matches!(on(&s), Resolution::Rebase), "{name}");
            assert!(matches!(s.resolve(&p, None).unwrap(), Resolution::Compare));
            let mut patch = json!({});
            patch[other.0] = other.1;
            s.push(&issue_edit("again", "1", patch)).unwrap();
            assert!(matches!(on(&s), Resolution::Done), "{name}");
            assert!(matches!(s.resolve(&p, None).unwrap(), Resolution::Done));
        }
    }

    /// The neighbour of the first move is gone by the time it is sent. The second move says where.
    #[test]
    fn a_move_with_a_later_one_behind_it_asks_nothing() {
        let mut s = Store::open(None).unwrap();
        s.replace(MAIN, &[row(A, "1")], "1", "1").unwrap();
        let first = issue_edit("first", "1", json!({"after": B}));
        s.push(&first).unwrap();
        assert!(matches!(
            s.resolve(&first, None).unwrap(),
            Resolution::Compare
        ));
        s.push(&issue_edit("second", "1", json!({"first": true})))
            .unwrap();
        // Refused because of the neighbour, or because the issue changed.
        for rev in [None, Some("2")] {
            assert!(matches!(s.resolve(&first, rev).unwrap(), Resolution::Done));
        }
    }

    /// A page is saved as a whole, also when a field like its project is left out. So the newest save
    /// is the one to compare.
    #[test]
    fn a_later_page_stands_for_the_earlier_one() {
        let mut s = Store::open(None).unwrap();
        let page = |rev: &str, text: &str| Row {
            kind: "page".into(),
            id: A.into(),
            rev: rev.into(),
            data: json!({"id": A, "slug": "notes", "title": "Notes", "markdown": text,
                "purpose": "knowledge", "scope": "workspace"}),
        };
        let old = page("1", "One");
        s.replace(MAIN, std::slice::from_ref(&old), "1", "1")
            .unwrap();
        for text in ["First", "Last"] {
            let mut p = save(text, &old, "markdown", text);
            p.op = "page.save".into();
            s.push(&p).unwrap();
        }
        s.replace(MAIN, &[page("2", "Theirs")], "2", "1").unwrap();
        let first = next(&s);
        assert!(matches!(
            s.resolve(&first, Some("2")).unwrap(),
            Resolution::Done
        ));
        s.retire(&first).unwrap();
        let last = next(&s);
        assert_eq!(last.input["markdown"], "Last");
        assert!(matches!(
            s.resolve(&last, Some("2")).unwrap(),
            Resolution::Compare
        ));
    }

    /// The receipt of a new or an archived object is in the local copy before the next pull.
    #[test]
    fn a_receipt_adds_the_new_and_removes_the_archived() {
        let mut s = Store::open(None).unwrap();
        let mut p = Pending {
            key: "new".into(),
            op: "milestone.save".into(),
            input: json!({"id": A, "expected": "0", "project": B, "name": "Beta"}),
            base_rev: "0".into(),
        };
        s.push(&p).unwrap();
        s.settle("new", None, Some((A, "0", "1"))).unwrap();
        let row = s.rows().unwrap().pop().unwrap();
        assert_eq!((row.rev.as_str(), &row.data["name"]), ("1", &json!("Beta")));
        p.key = "archive".into();
        p.base_rev = "1".into();
        (p.input["expected"], p.input["archived"]) = (json!("1"), json!(true));
        s.push(&p).unwrap();
        s.settle("archive", None, Some((A, "1", "2"))).unwrap();
        assert!(s.rows().unwrap().is_empty());
    }

    #[test]
    fn drafts_are_kept_until_they_are_empty() {
        let s = Store::open(None).unwrap();
        s.keep_draft("comment/1", "Half a").unwrap();
        s.keep_draft("comment/1", "Half a sentence").unwrap();
        assert_eq!(s.drafts().unwrap()["comment/1"], "Half a sentence");
        s.keep_draft("comment/1", "").unwrap();
        assert!(s.drafts().unwrap().is_empty());
    }
}
