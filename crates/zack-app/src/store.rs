//! Local replica in SQLite: `replica`, `pending`, `checkpoint`, `conflicts`. Nothing else is persisted,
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
    let tx = db.transaction()?;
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

/// A local write waiting for the server.
#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub key: String,
    pub op: String,
    pub input: Value,
    pub base_rev: String,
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

pub struct Store {
    db: Connection,
}
impl Store {
    pub fn open(path: Option<&Path>) -> Result<Self> {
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
        db.pragma_update(None, "journal_mode", "WAL")?;
        init(&mut db)?;
        // What newer versions replaced, because the window may still show it. In memory only.
        db.pragma_update(None, "temp_store", "MEMORY")?;
        db.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS replaced(kind TEXT NOT NULL,id TEXT NOT NULL,
             rev TEXT NOT NULL,json TEXT NOT NULL,PRIMARY KEY(kind,id,rev));",
        )?;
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
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM replica", [])?;
        for r in rows {
            put(&tx, r)?;
        }
        checkpoint(&tx, ws, seq, epoch)?;
        tx.commit()
    }

    /// Apply ordered deltas and move the checkpoint in one transaction.
    pub fn apply(&mut self, ws: &str, deltas: &[Delta], seq: &str, epoch: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        for d in deltas {
            match d {
                Delta::Upsert(r) => {
                    set_aside(&tx, r)?;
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
        checkpoint(&tx, ws, seq, epoch)?;
        tx.commit()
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

    /// Forget the rows and the cursor, not whose replica this is.
    pub fn reset(&mut self) -> Result<()> {
        self.db.execute_batch(
            "DELETE FROM replica; DELETE FROM replaced; UPDATE checkpoint SET seq='0',epoch='';",
        )
    }

    /// The object as the window showed it at `rev`: that version with our own edits since.
    pub fn seen(&self, kind: &str, id: &str, rev: &str) -> Result<Option<Value>> {
        Self::seen_in(&self.db, kind, id, rev)
    }
    fn seen_in(db: &Connection, kind: &str, id: &str, rev: &str) -> Result<Option<Value>> {
        db.query_row(
            "SELECT json FROM replica WHERE kind=?1 AND id=?2 AND rev=?3
             UNION ALL SELECT json FROM replaced WHERE kind=?1 AND id=?2 AND rev=?3 LIMIT 1",
            [kind, id, rev],
            |r| Ok(json(r.get(0)?)),
        )
        .optional()
    }

    pub fn push(&mut self, p: &Pending) -> Result<()> {
        Self::insert(&self.db, p)
    }
    /// Only retire a refused comment once its edited replacement is on disk.
    pub fn push_replacing(&mut self, p: &Pending, replaces: Option<&str>) -> Result<()> {
        let Some(key) = replaces else {
            return self.push(p);
        };
        let tx = self.db.transaction()?;
        Self::insert(&tx, p)?;
        tx.execute("DELETE FROM conflicts WHERE key=?1", [key])?;
        tx.commit()
    }
    fn insert(db: &Connection, p: &Pending) -> Result<()> {
        // Each edit needs its own base. A pull can replace the replica before
        // this write gets its turn, including between two delivery attempts.
        let before = if matches!(p.op.as_str(), "issue.update" | "issue.transition") {
            let id = p.input["id"].as_str().unwrap_or_default();
            match Self::seen_in(db, "issue", id, &p.base_rev)? {
                Some(row) => Some(Self::before(db, p, &row)?),
                None => None,
            }
        } else if let Some(whole) = whole(&p.op) {
            Self::touched(db, p, whole)?
        } else {
            None
        };
        db.execute(
            "INSERT INTO pending(key,op,input,base_rev,before_json,order_no)
             VALUES(?1,?2,?3,?4,?5,(SELECT coalesce(max(order_no),0)+1 FROM pending))",
            params![p.key, p.op, p.input.to_string(), p.base_rev, before],
        )?;
        Ok(())
    }

    /// The fields an edit of an issue changes, with the values the person saw before.
    fn before(db: &Connection, p: &Pending, row: &Value) -> Result<String> {
        let mut fields = serde_json::Map::new();
        if p.op == "issue.transition" {
            fields.insert("status".into(), row["status"].clone());
        } else if let Some(patch) = p.input["patch"].as_object() {
            for k in patch.keys() {
                fields.insert(k.clone(), row[k].clone());
            }
        }
        // A second offline edit to the same field starts from the
        // first local value, even if neither has been sent yet.
        let mut earlier = db.prepare_cached(
            "SELECT input FROM pending WHERE op IN ('issue.update','issue.transition')
             AND json_extract(input,'$.id')=?1 AND json_type(input,'$.evidence') IS NULL
             ORDER BY order_no",
        )?;
        let edits = earlier.query_map([p.input["id"].as_str()], |r| Ok(json(r.get(0)?)))?;
        for edit in edits {
            let edit = edit?;
            let patch = edit.get("patch").unwrap_or(&edit);
            for (k, value) in &mut fields {
                if let Some(previous) = patch.get(k) {
                    *value = previous.clone();
                }
            }
        }
        Ok(Value::Object(fields).to_string())
    }
    /// The fields a whole save really changes, with the values the person saw before.
    fn touched(db: &Connection, p: &Pending, (kind, fields): Whole) -> Result<Option<String>> {
        let id = p.input["id"].as_str().unwrap_or_default();
        let row = Self::seen_in(db, kind, id, &p.base_rev)?;
        let Some(mut row) = row else { return Ok(None) };
        let mut earlier = db.prepare_cached(
            "SELECT input FROM pending WHERE op=?1 AND json_extract(input,'$.id')=?2
             AND json_type(input,'$.evidence') IS NULL ORDER BY order_no",
        )?;
        for edit in earlier.query_map(params![p.op, id], |r| Ok(json(r.get(0)?)))? {
            let edit = edit?;
            for (f, _) in fields {
                row[*f] = edit[*f].clone();
            }
        }
        let before: serde_json::Map<String, Value> = fields
            .iter()
            .filter(|(f, _)| row[*f] != p.input[*f])
            .map(|(f, _)| ((*f).to_string(), row[*f].clone()))
            .collect();
        Ok(Some(Value::Object(before).to_string()))
    }

    pub fn first(&self) -> Result<Option<(Pending, String)>> {
        self.db
            .query_row(
                "SELECT key,op,input,base_rev,coalesce(attempt,key) FROM pending ORDER BY order_no LIMIT 1",
                [],
                |r| Ok((pending_row(r)?, r.get(4)?)),
            )
            .optional()
    }
    /// Older queues have no saved fields. Never guess in that case.
    pub fn unchanged(&self, p: &Pending, rev: &str) -> Result<bool> {
        self.db
            .query_row(
                "SELECT before_json,json FROM pending JOIN replica
             ON kind=?4 AND id=?2 AND rev=?3 WHERE key=?1 AND before_json IS NOT NULL",
                params![
                    p.key,
                    p.input["id"].as_str(),
                    rev,
                    whole(&p.op).map_or("issue", |w| w.0)
                ],
                |r| {
                    let before = json(r.get(0)?);
                    let current = json(r.get(1)?);
                    Ok(before.as_object().is_some_and(|fields| {
                        !fields.is_empty() && fields.iter().all(|(k, v)| current[k] == *v)
                    }))
                },
            )
            .optional()
            .map(|same| same.unwrap_or(false))
    }

    /// The original attempt was definitively refused. Keep the local undo key
    /// and queue position, but commit a new idempotency key with the new bytes.
    ///
    /// A whole save takes everything the person did not touch from the row as it is now.
    pub fn rebase(&self, p: &Pending, rev: &str) -> Result<()> {
        let mut input = p.input.clone();
        input["expected"] = rev.into();
        if let Some((kind, fields)) = whole(&p.op) {
            let (before, now) = self.db.query_row(
                "SELECT before_json,json FROM pending JOIN replica ON kind=?1 AND id=?2 WHERE key=?3",
                params![kind, p.input["id"].as_str(), p.key],
                |r| Ok((json(r.get(0)?), json(r.get(1)?))),
            )?;
            if let Some(input) = input.as_object_mut() {
                for (f, _) in fields.iter().filter(|(f, _)| before.get(*f).is_none()) {
                    match &now[*f] {
                        Value::Null => input.remove(*f),
                        v => input.insert((*f).into(), v.clone()),
                    };
                }
            }
        }
        self.db.execute(
            "UPDATE pending SET base_rev=?2,input=?4,attempt=?3 WHERE key=?1",
            params![
                p.key,
                rev,
                uuid::Uuid::new_v4().to_string(),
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

    fn inverse(tx: &Connection, event: &str) -> Result<()> {
        Self::insert(
            tx,
            &Pending {
                key: uuid::Uuid::new_v4().to_string(),
                op: "event.undo".into(),
                input: serde_json::json!({"event_id":event}),
                base_rev: "0".into(),
            },
        )
    }

    /// Cancel a whole local action. A missing reply is not proof of non-delivery:
    /// in that case keep the original key and invert its receipt when it arrives.
    pub fn undo(
        &mut self,
        keys: &[String],
        done: &std::collections::HashMap<String, String>,
        uncertain: &std::collections::HashSet<String>,
    ) -> Result<bool> {
        let tx = self.db.transaction()?;
        let mut queued = false;
        for key in keys.iter().rev() {
            if let Some(event) = done.get(key) {
                Self::inverse(&tx, event)?;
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
        let inverse: bool = tx.query_row(
            "DELETE FROM pending WHERE key=?1 RETURNING undo_after",
            [key],
            |r| r.get(0),
        )?;
        if inverse && let Some(event) = event {
            Self::inverse(&tx, event)?;
        }
        tx.commit()?;
        Ok(inverse)
    }

    /// The server took this edit, and it still waits in the queue. The window showed it on whatever
    /// version it had, so an edit made there next starts from it and is no clash with ourselves.
    pub fn ours(&mut self, p: &Pending) -> Result<()> {
        let kind = match p.op.as_str() {
            "issue.update" | "issue.transition" => "issue",
            op => match whole(op) {
                Some((kind, _)) => kind,
                None => return Ok(()),
            },
        };
        let id = p.input["id"].as_str().unwrap_or_default();
        let tx = self.db.transaction()?;
        let before: Option<String> = tx.query_row(
            "SELECT before_json FROM pending WHERE key=?1",
            [&p.key],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO replaced SELECT kind,id,rev,json FROM replica
             WHERE kind=?1 AND id=?2",
            [kind, id],
        )?;
        let edit = p.input.get("patch").unwrap_or(&p.input);
        for field in before
            .map(json)
            .iter()
            .filter_map(Value::as_object)
            .flat_map(|b| b.keys())
        {
            tx.execute(
                "UPDATE replaced SET json=json_set(json,'$.'||?3,json(?4)) WHERE kind=?1 AND id=?2",
                params![kind, id, field, edit[field].to_string()],
            )?;
        }
        tx.commit()
    }

    /// The server has this whole save as `rev`. The row says so before the next pull, so an edit made
    /// until then starts from it.
    pub fn received(&mut self, p: &Pending, rev: &str) -> Result<()> {
        let (Some((kind, fields)), Some(id)) = (whole(&p.op), p.input["id"].as_str()) else {
            return Ok(());
        };
        let tx = self.db.transaction()?;
        let now: Option<(String, Value)> = tx
            .query_row(
                "SELECT rev,json FROM replica WHERE kind=?1 AND id=?2",
                [kind, id],
                |r| Ok((r.get(0)?, json(r.get(1)?))),
            )
            .optional()?;
        let mut data = match now {
            Some((at, data)) if at == p.base_rev => data,
            None if p.base_rev == "0" => serde_json::json!({ "id": id }),
            // Somebody was faster, and the pull knows better.
            _ => return Ok(()),
        };
        if kind != "project" && p.input["archived"] == true {
            tx.execute("DELETE FROM replica WHERE kind=?1 AND id=?2", [kind, id])?;
            return tx.commit();
        }
        if let Some(data) = data.as_object_mut() {
            for (f, _) in fields {
                match &p.input[*f] {
                    Value::Null => data.remove(*f),
                    v => data.insert((*f).into(), v.clone()),
                };
            }
        }
        data["rev"] = rev.into();
        let row = Row {
            kind: kind.into(),
            id: id.into(),
            rev: rev.into(),
            data,
        };
        set_aside(&tx, &row)?;
        put(&tx, &row)?;
        tx.commit()
    }

    /// A rejected write leaves the queue and is kept for Retry.
    pub fn conflict(&mut self, p: &Pending, remote: &Value) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM pending WHERE key=?1", [&p.key])?;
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
/// Keep the version `r` is about to replace, and the last few before it. One that is there already
/// may carry our own edits and stays.
fn set_aside(tx: &Connection, r: &Row) -> Result<()> {
    tx.prepare_cached(
        "INSERT OR IGNORE INTO replaced SELECT kind,id,rev,json FROM replica
         WHERE kind=?1 AND id=?2 AND rev<>?3",
    )?
    .execute([&r.kind, &r.id, &r.rev])?;
    tx.prepare_cached(
        "DELETE FROM replaced WHERE kind=?1 AND id=?2 AND rowid NOT IN
         (SELECT rowid FROM replaced WHERE kind=?1 AND id=?2 ORDER BY rowid DESC LIMIT 16)",
    )?
    .execute([&r.kind, &r.id])?;
    Ok(())
}
fn put(tx: &Connection, r: &Row) -> Result<()> {
    if !known_kind(&r.kind) {
        return Ok(());
    }
    tx.prepare_cached("INSERT OR REPLACE INTO replica(kind,id,rev,json) VALUES(?1,?2,?3,?4)")?
        .execute(params![r.kind, r.id, r.rev, r.data.to_string()])?;
    Ok(())
}
fn checkpoint(tx: &Connection, ws: &str, seq: &str, epoch: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO checkpoint(workspace,seq,epoch,kinds) VALUES(?1,?2,?3,?4)
         ON CONFLICT(workspace) DO UPDATE SET seq=excluded.seq,epoch=excluded.epoch,kinds=excluded.kinds",
        params![ws, seq, epoch, REPLICA_KINDS],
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
        let queue = s.pending().unwrap();
        assert_eq!(queue.len(), 2);
        assert_eq!(queue[0], write("first"));
        assert_eq!(queue[1].op, "event.undo");
        assert_eq!(queue[1].input, json!({"event_id":"new"}));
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
        assert!(s.push_replacing(&write("4"), Some("k2")).is_err());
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

    /// Two people change one project at once: only the field somebody touched counts.
    #[test]
    fn a_whole_save_moves_to_a_new_revision_by_field() {
        const ID: &str = "00000000-0000-0000-0000-0000000000a1";
        let project = |rev: &str, name: &str, goal: Option<&str>| Row {
            kind: "project".into(),
            id: ID.into(),
            rev: rev.into(),
            data: json!({"name": name, "slug": "shop", "tier": "firma", "goal": goal,
                "health": "unknown", "archived": false}),
        };
        let save = |key: &str, name: &str, goal: &str| Pending {
            key: key.into(),
            op: "project.save".into(),
            input: json!({"id": ID, "expected": "1", "name": name, "slug": "shop",
                "tier": "firma", "goal": goal, "health": "unknown", "archived": false}),
            base_rev: "1".into(),
        };
        let mut s = Store::open(None).unwrap();
        s.replace(MAIN, &[project("1", "Shop", Some("Old"))], "1", "1")
            .unwrap();
        s.push(&save("goal", "Shop", "New")).unwrap();
        // The second edit sees the first one, so it only touches the name.
        s.push(&save("name", "Store", "New")).unwrap();

        // Somebody else changed the name.
        s.replace(MAIN, &[project("2", "Market", Some("Old"))], "2", "1")
            .unwrap();
        let (p, attempt) = s.first().unwrap().unwrap();
        assert!(s.unchanged(&p, "2").unwrap());
        s.rebase(&p, "2").unwrap();
        let (p, again) = s.first().unwrap().unwrap();
        assert_ne!(attempt, again);
        assert_eq!(
            (&p.input["name"], &p.input["goal"], &p.input["expected"]),
            (&json!("Market"), &json!("New"), &json!("2"))
        );
        s.settle("goal", None, None).unwrap();
        // Here both changed the name, so the person decides.
        let (p, _) = s.first().unwrap().unwrap();
        assert!(!s.unchanged(&p, "2").unwrap());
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

    /// The window shows the old project when somebody else's change arrives, and the edit made there
    /// still knows what it started from.
    #[test]
    fn an_edit_of_an_older_version_knows_what_the_person_saw() {
        const ID: &str = "00000000-0000-0000-0000-0000000000a1";
        let row = |rev: &str, name: &str, health: &str| Row {
            kind: "project".into(),
            id: ID.into(),
            rev: rev.into(),
            data: json!({"id": ID, "rev": rev, "name": name, "slug": "shop", "tier": "firma",
                "health": health, "archived": false}),
        };
        let save = |key: &str, base: &str, name: &str, health: &str| {
            let mut input = row(base, name, health).data;
            input.as_object_mut().unwrap().remove("rev");
            input["expected"] = json!(base);
            Pending {
                key: key.into(),
                op: "project.save".into(),
                input,
                base_rev: base.into(),
            }
        };
        let mut s = Store::open(None).unwrap();
        s.replace(MAIN, &[row("1", "Shop", "unknown")], "1", "1")
            .unwrap();
        s.apply(
            MAIN,
            &[Delta::Upsert(row("2", "Shop", "at_risk"))],
            "2",
            "1",
        )
        .unwrap();
        s.push(&save("a", "1", "Store", "unknown")).unwrap();
        let (p, _) = s.first().unwrap().unwrap();
        assert!(s.unchanged(&p, "2").unwrap());
        s.rebase(&p, "2").unwrap();
        let (p, _) = s.first().unwrap().unwrap();
        assert_eq!(p.input, save("a", "2", "Store", "at_risk").input);

        // The receipt is in the row before any pull, and older versions show it as the window does.
        s.ours(&p).unwrap();
        s.settle("a", None, None).unwrap();
        s.received(&p, "3").unwrap();
        assert_eq!(s.rows().unwrap(), [row("3", "Store", "at_risk")]);
        for (rev, health) in [("1", "unknown"), ("2", "at_risk")] {
            let seen = s.seen("project", ID, rev).unwrap().unwrap();
            assert_eq!(
                (&seen["name"], &seen["health"]),
                (&json!("Store"), &json!(health))
            );
        }

        // The window has not drawn any of it. Its next rename is no clash with our own first one, but
        // the health somebody else set still is one.
        s.push(&save("b", "1", "Market", "unknown")).unwrap();
        let (p, _) = s.first().unwrap().unwrap();
        assert!(s.unchanged(&p, "3").unwrap());
        s.settle("b", None, None).unwrap();
        s.push(&save("c", "1", "Store", "on_track")).unwrap();
        let (p, _) = s.first().unwrap().unwrap();
        assert!(!s.unchanged(&p, "3").unwrap());
    }
}
