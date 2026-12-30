//! A person's work survives a new approval. Receipts, unlike work, belong to one connection.
use super::*;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

impl Identity {
    pub(crate) fn work_file(&self) -> String {
        if self.actor_id.is_empty() {
            return self.file_name();
        }
        let parts = [&self.origin, &self.workspace_id, &self.actor_id];
        format!("work-{}.sqlite3", hex(json!(parts).to_string()))
    }
}

pub(super) fn bound(path: &Path) -> bool {
    path.file_stem().and_then(|s| s.to_str()).is_some_and(|s| {
        let hash = s.strip_prefix("work-").unwrap_or(s);
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

pub(super) fn migrate(db: &Connection) -> Result<()> {
    if !db
        .prepare("SELECT 1 FROM pragma_table_info('checkpoint') WHERE name='imports'")?
        .exists([])?
    {
        db.execute_batch("ALTER TABLE checkpoint ADD COLUMN imports TEXT NOT NULL DEFAULT '{}'")?;
    }
    if !db
        .prepare("SELECT 1 FROM pragma_table_info('pending') WHERE name='sent_on'")?
        .exists([])?
    {
        // Old queues carry no evidence of *non*-delivery.
        db.execute_batch("ALTER TABLE pending ADD COLUMN sent_on TEXT NOT NULL DEFAULT '';
            UPDATE pending SET sent_on=coalesce((SELECT connection_id FROM checkpoint WHERE workspace='main'),'?')")?;
    }
    if !db
        .prepare("SELECT 1 FROM pragma_table_info('pending') WHERE name='possible_sends'")?
        .exists([])?
    {
        // A pre-existing mark represents at least one unresolved send.
        db.execute_batch(
            "ALTER TABLE pending ADD COLUMN possible_sends INTEGER NOT NULL DEFAULT 1",
        )?;
    }
    Ok(())
}

pub(crate) fn export(path: &Path) -> Result<Vec<Value>> {
    let mut source = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let db = source.transaction()?;
    let mut edits: Vec<_> = read_queue(&db)?
        .into_iter()
        .map(|p| json!({"key":p.key,"op":p.op,"input":p.input,"base_rev":p.base_rev}))
        .collect();
    if has_table(&db, "conflicts")? {
        let mut q = db.prepare(
            "SELECT key,json_remove(local,'$.before','$.joins'),remote FROM conflicts
             WHERE coalesce(json_extract(local,'$.kept'),0)=0 ORDER BY rowid",
        )?;
        let mut rows = q.query([])?;
        while let Some(row) = rows.next()? {
            let (key, mut entry): (String, Value) = (row.get(0)?, row.get(1).map(super::json)?);
            if key != DRAFTS {
                entry["refused"] = row.get(2).map(super::json)?;
            }
            entry["key"] = json!(key);
            edits.push(entry);
        }
    }
    Ok(edits)
}

fn owner(db: &Connection, who: &Identity) -> Result<Option<String>> {
    db.query_row(
        "SELECT connection_id FROM checkpoint WHERE workspace=?1
         AND origin=?2 AND workspace_id=?3 AND actor_id=?4",
        params![MAIN, who.origin, who.workspace_id, who.actor_id],
        |r| r.get(0),
    )
    .optional()
}

impl Store {
    fn directory(&self, who: &Identity) -> Option<PathBuf> {
        let file = Path::new(self.db.path()?);
        (!who.actor_id.is_empty() && file.file_name()?.to_str()? == who.work_file())
            .then(|| file.parent().unwrap().to_owned())
    }
    /// Only the canonical person file can change connections, never an arbitrary path.
    pub(crate) fn same_person(&self, who: &Identity) -> Result<bool> {
        Ok(self.directory(who).is_some() && owner(&self.db, who)?.is_some())
    }

    /// Only after whoami may a connection change. A previously confirmed installation
    /// can pick up later work from the old app before showing its offline drafts.
    pub(crate) fn resume(&mut self, who: &Identity) -> Result<bool> {
        self.resume_for(who, None)
    }

    pub(crate) fn resume_for(
        &mut self,
        who: &Identity,
        installation: Option<&str>,
    ) -> Result<bool> {
        let Some(dir) = self.directory(who) else {
            return self.belongs_to(who);
        };
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(previous) = owner(&tx, who)? else {
            return Ok(false);
        };
        if let Some(proof) = installation
            && (previous != who.connection_id
                || !tx
                    .prepare("SELECT 1 FROM checkpoint WHERE workspace=?1 AND proven=?2")?
                    .exists(params![MAIN, proof])?)
        {
            return Ok(false);
        }
        let raw: String = tx.query_row(
            "SELECT imports FROM checkpoint WHERE workspace=?1",
            [MAIN],
            |r| r.get(0),
        )?;
        // A pre-release build only recorded file names. Baseline these once without
        // replaying work that may have already been settled.
        let mut sources: BTreeMap<String, Option<Imported>> = if raw.starts_with('[') {
            serde_json::from_str::<Vec<String>>(&raw)
                .map(|files| files.into_iter().map(|name| (name, None)).collect())
        } else {
            serde_json::from_str(&raw)
        }
        .map_err(|_| rusqlite::Error::InvalidQuery)?;
        let mut changed = previous != who.connection_id;
        self.unreadable.clear();
        let unreadable = |_| rusqlite::Error::InvalidPath(dir.clone());
        let mut files = std::fs::read_dir(&dir)
            .map_err(unreadable)?
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(unreadable)?;
        // Old editors have no timestamps of their own. Join drafts from the
        // oldest cache first, including commits still in SQLite's write-ahead log.
        files.retain(|entry| {
            let path = entry.path();
            bound(&path)
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| name.ends_with(".sqlite3") && !name.starts_with("work-"))
        });
        files.sort_by_cached_key(|entry| {
            let modified = |path: &Path| {
                path.symlink_metadata()
                    .ok()
                    .filter(|m| m.len() > 0)
                    .and_then(|m| m.modified().ok())
            };
            let path = entry.path();
            let time = modified(&path).max(modified(&path.with_extension("sqlite3-wal")));
            (time, entry.file_name())
        });
        for entry in files {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|v| v.to_str()) else {
                continue;
            };
            let prior = sources.get(name);
            let mut imported = prior.cloned().flatten().unwrap_or_default();
            let old = match read_source(&entry, name, who, &mut imported) {
                Ok(Some(old)) => old,
                Ok(None) => continue,
                Err(_) => {
                    self.unreadable.push(Legacy { path, unsent: None });
                    continue;
                }
            };
            if prior.and_then(Option::as_ref) == Some(&imported) {
                continue;
            }
            // Only reads of individual sources may fail independently. Every destination
            // write, including the record of imported keys, belongs to one transaction.
            if prior != Some(&None) {
                old.import(&tx, prior.and_then(Option::as_ref))?;
            }
            sources.insert(name.into(), Some(imported));
            changed = true;
        }
        if changed {
            fix_old_queue(&tx)?;
            tx.execute(
                "UPDATE checkpoint SET proven=CASE WHEN connection_id=?1 THEN proven END,
                 knows=CASE WHEN connection_id=?1 THEN knows END,
                 zone=CASE WHEN connection_id=?1 THEN zone END,
                 connection_id=?1,imports=?2 WHERE workspace=?3",
                params![who.connection_id, json!(sources).to_string(), MAIN],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// None means the row changed. Some(true) is the first possible send
    /// of these bytes. A crash leaves a possible delivery, as must a lost reply.
    pub(crate) fn sending(
        &self,
        p: &Pending,
        attempt: &str,
        connection: &str,
    ) -> Result<Option<bool>> {
        self.db.query_row(
            "UPDATE pending SET sent_on=?1,
                possible_sends=CASE WHEN sent_on='' THEN 1 ELSE possible_sends+1 END
             WHERE key=?2 AND base_rev=?3 AND coalesce(attempt,key)=?4
                AND sent_on IN ('',?1) AND EXISTS(SELECT 1 FROM checkpoint WHERE workspace=?5 AND connection_id=?1)
             RETURNING possible_sends=1",
            params![connection,p.key,p.base_rev,attempt,MAIN], |r| r.get(0)).optional()
    }

    /// Withdraw only this window's attempt. Another window may still receive
    /// a receipt. If Undo arrived during the last attempt, finish it locally.
    pub(crate) fn not_sent(&mut self, key: &str, attempt: &str, connection: &str) -> Result<bool> {
        let tx = self.db.transaction()?;
        let cancelled = tx
            .query_row(
                "UPDATE pending SET possible_sends=possible_sends-1,
                sent_on=CASE WHEN possible_sends=1 THEN '' ELSE sent_on END
             WHERE key=?1 AND coalesce(attempt,key)=?2 AND sent_on=?3
             RETURNING undo_after AND sent_on=''",
                params![key, attempt, connection],
                |r| r.get::<_, bool>(0),
            )
            .optional()?
            .unwrap_or(false);
        if cancelled {
            tx.execute("DELETE FROM pending WHERE key=?1", [key])?;
        }
        tx.commit()?;
        Ok(cancelled)
    }

    pub(crate) fn needs_recovery(&self, connection: &str) -> Result<bool> {
        self.db
            .prepare_cached("SELECT 1 FROM pending WHERE sent_on NOT IN ('',?1)")?
            .exists([connection])
    }
}

#[derive(Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Imported {
    keys: BTreeSet<String>,
    drafts: BTreeSet<String>,
}

impl Imported {
    // Drafts share a single key. Fingerprint each editor separately so typing a new
    // comment in the old app cannot resurrect an unrelated, already sent answer.
    fn new_drafts(&mut self, input: &mut Value) -> Result<bool> {
        let previous = std::mem::take(&mut self.drafts);
        for (kind, group) in input.as_object_mut().ok_or(rusqlite::Error::InvalidQuery)? {
            let mut fresh = |id: &str, value: &Value| {
                let key = hex(json!([kind, id, value]).to_string());
                let new = !previous.contains(&key);
                self.drafts.insert(key);
                new
            };
            match group {
                Value::Object(map) => map.retain(|id, v| fresh(id, v)),
                Value::Array(list) => list.retain(|v| fresh("", v)),
                _ => return Err(rusqlite::Error::InvalidQuery),
            }
        }
        Ok(!self.drafts.is_subset(&previous))
    }
}

struct Write {
    pending: Pending,
    attempt: Option<String>,
    before: Option<String>,
    restores: Option<String>,
    undo: bool,
    sent_on: String,
}

#[derive(Default)]
struct Source {
    writes: Vec<Write>,
    conflicts: Vec<(String, Value, Value)>,
}

fn parse(s: String) -> Result<Value> {
    serde_json::from_str(&s).map_err(|_| rusqlite::Error::InvalidQuery)
}

fn read_source(
    entry: &std::fs::DirEntry,
    name: &str,
    who: &Identity,
    imported: &mut Imported,
) -> Result<Option<Source>> {
    if !entry
        .file_type()
        .map_err(|_| rusqlite::Error::InvalidPath(entry.path()))?
        .is_file()
    {
        return Ok(None);
    }
    let mut db = Connection::open_with_flags(entry.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let source = db.transaction()?;
    let Some(connection_id) = owner(&source, who)? else {
        return Ok(None);
    };
    let old = Identity {
        connection_id,
        ..who.clone()
    };
    if old.file_name() != name {
        return Ok(None);
    }
    let mut data = Source::default();
    let mut saves = BTreeSet::new();
    let mut pending = source.prepare("SELECT * FROM pending ORDER BY order_no")?;
    let mut rows = pending.query([])?;
    while let Some(row) = rows.next()? {
        let key: String = row.get("key")?;
        if !imported.keys.insert(key.clone()) {
            continue;
        }
        let optional = |field: &str| -> Result<Option<String>> {
            match row.as_ref().column_index(field) {
                Ok(i) => row.get(i),
                Err(_) => Ok(None),
            }
        };
        let undo = row
            .as_ref()
            .column_index("undo_after")
            .ok()
            .map(|i| row.get::<_, bool>(i))
            .transpose()?
            .unwrap_or(false);
        let pending = Pending {
            key,
            op: row.get("op")?,
            input: parse(row.get("input")?)?,
            base_rev: row.get("base_rev")?,
        };
        let before = optional("before_json")?;
        if let Some(value) = &before {
            parse(value.clone())?;
        }
        let attempt = optional("attempt")?;
        // The old queue blocked later saves of the same object until the first
        // receipt. Only those successors can safely follow its revision in settle.
        let mut sent_on = optional("sent_on")?;
        if sent_on.is_none()
            && pending.is_save()
            && let Some(id) = pending.input["id"].as_str()
            && !saves.insert((pending.op.clone(), id.to_owned(), pending.base_rev.clone()))
            && !undo
            && attempt.is_none()
        {
            sent_on = Some(String::new());
        }
        data.writes.push(Write {
            pending,
            attempt,
            before,
            restores: optional("restores")?,
            undo,
            sent_on: sent_on.unwrap_or_else(|| old.connection_id.clone()),
        });
    }
    let mut questions = source.prepare("SELECT key,local,remote FROM conflicts ORDER BY rowid")?;
    let mut rows = questions.query([])?;
    let mut drafts = false;
    while let Some(row) = rows.next()? {
        let key: String = row.get(0)?;
        if key != DRAFTS && !imported.keys.insert(key.clone()) {
            continue;
        }
        let mut local = parse(row.get(1)?)?;
        if !local.is_object() {
            return Err(rusqlite::Error::InvalidQuery);
        }
        if key == DRAFTS {
            drafts = true;
            if !imported.new_drafts(&mut local["input"])? {
                continue;
            }
        }
        data.conflicts.push((key, local, parse(row.get(2)?)?));
    }
    if !drafts {
        imported.drafts.clear()
    }
    Ok(Some(data))
}

impl Source {
    fn import(self, db: &Connection, prior: Option<&Imported>) -> Result<()> {
        for write in self.writes {
            let p = write.pending;
            db.execute("INSERT INTO pending(key,op,input,base_rev,order_no,attempt,before_json,restores,undo_after,sent_on)
                VALUES(?1,?2,?3,?4,(SELECT coalesce(max(order_no),0)+1 FROM pending),?5,?6,?7,?8,?9)
                ON CONFLICT(key) DO NOTHING",
                params![p.key,p.op,p.input.to_string(),p.base_rev,write.attempt,write.before,write.restores,write.undo,write.sent_on])?;
        }
        for (key, mut local, remote) in self.conflicts {
            if key == DRAFTS
                && let Some(mut old) = db
                    .query_row("SELECT local FROM conflicts WHERE key=?1", [DRAFTS], |r| {
                        r.get(0)
                    })
                    .optional()?
                    .map(parse)
                    .transpose()?
            {
                // Continuing to type in the old editor replaces its own unmodified
                // draft. Keep both versions if the new editor has changed it too.
                for kind in ["comments", "answers"] {
                    for (id, value) in local["input"][kind].as_object().into_iter().flatten() {
                        let current = &old["input"][kind][id];
                        if current.is_string()
                            && prior.is_some_and(|p| {
                                p.drafts
                                    .contains(&hex(json!([kind, id, current]).to_string()))
                            })
                        {
                            old["input"][kind][id] = value.clone();
                        }
                    }
                }
                combine(&mut old["input"], &local["input"], &Value::Null);
                local = old;
            }
            db.execute(
                "INSERT INTO conflicts(key,local,remote) VALUES(?1,?2,?3)
                ON CONFLICT(key) DO UPDATE SET local=excluded.local WHERE key='drafts'",
                params![key, local.to_string(), remote.to_string()],
            )?;
        }
        Ok(())
    }
}

// A second window may have saved text after this one opened. Only replace what
// this window actually saw. Keep both versions of a colliding field for editing.
fn combine(into: &mut Value, other: &Value, seen: &Value) {
    if other == seen || other == into {
        return;
    }
    if into == seen {
        *into = other.clone();
        return;
    }
    // A comment correction has a single base. Keep its revision and snapshot together.
    if other["rev"].is_string() && other.get("seen").is_some() {
        if let Some(body) = into.get_mut("body") {
            combine(body, &other["body"], &seen["body"]);
        } else {
            *into = other.clone();
        }
        return;
    }
    match (into, other) {
        (a @ Value::Null, Value::Object(_)) => {
            *a = json!({});
            combine(a, other, seen);
        }
        // This window has none left. What it knew of the others it sent or threw away.
        (a @ Value::Null, Value::Array(_)) => {
            *a = json!([]);
            combine(a, other, seen);
        }
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                if seen[k] != *v {
                    combine(a.entry(k.clone()).or_insert(Value::Null), v, &seen[k]);
                }
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            for v in b {
                if !a.contains(v) && !seen.as_array().is_some_and(|s| s.contains(v)) {
                    a.push(v.clone());
                }
            }
        }
        (Value::String(a), Value::String(b)) => {
            a.push_str("\n\n");
            a.push_str(b);
        }
        (a @ Value::Null, b) => *a = b.clone(),
        _ => {}
    }
}

// Two open editors can share a comment or answer. Remember the exact join
// in the stored value. A blank line in someone's prose is not proof of a join.
fn merge_editors(next: &Value, other: &mut Value, seen: &Value, previous: &Value) -> Value {
    let mut joins = Value::Null;
    for kind in ["comments", "answers", "revisions"] {
        let Some(fields) = other.get_mut(kind).and_then(Value::as_object_mut) else {
            continue;
        };
        for (id, value) in fields {
            let (value, mine, last) = if kind == "revisions" {
                let Some(body) = value.get_mut("body") else {
                    continue;
                };
                (body, &next[kind][id]["body"], &seen[kind][id]["body"])
            } else {
                (value, &next[kind][id], &seen[kind][id])
            };
            let Some(text) = value.as_str() else { continue };
            let mine = mine.as_str();
            let last = last.as_str();
            if let Some(at) = previous[kind][id].as_u64()
                && let Some((a, rest)) = text.split_at_checked(at as usize)
                && let Some(b) = rest.strip_prefix("\n\n")
            {
                if mine == last {
                    joins[kind][id] = json!(at);
                    continue;
                }
                if last == Some(a) {
                    *value = json!(b);
                } else if last == Some(b) {
                    *value = json!(a);
                }
            }
            if let Some(mine) = mine
                && Some(mine) != last
                && value.as_str() != last
                && value.as_str() != Some(mine)
            {
                joins[kind][id] = json!(mine.len());
            }
        }
    }
    joins
}

// What another window sent or threw away is gone from the disk. It goes here too, unless
// somebody changed it in this window since.
fn forget(next: &mut Value, other: &Value, seen: &Value) {
    for (kind, group) in next.as_object_mut().into_iter().flatten() {
        let (other, seen) = (&other[kind], &seen[kind]);
        match group {
            Value::Object(map) => {
                map.retain(|id, v| seen.get(id) != Some(v) || other.get(id).is_some());
            }
            Value::Array(list) => {
                let has = |all: &Value, v: &Value| all.as_array().is_some_and(|l| l.contains(v));
                list.retain(|v| !has(seen, v) || has(other, v));
            }
            _ => {}
        }
    }
}

impl Store {
    pub(crate) fn save_drafts(
        &mut self,
        drafts: Option<&Value>,
        seen: Option<&Value>,
    ) -> Result<()> {
        if drafts == seen {
            return Ok(());
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut saved = tx
            .query_row("SELECT local FROM conflicts WHERE key=?1", [DRAFTS], |r| {
                r.get(0)
            })
            .optional()?
            .map(parse)
            .transpose()?
            .unwrap_or_default();
        let mut next = drafts.cloned().unwrap_or_default();
        let seen = seen.unwrap_or(&Value::Null);
        let previous = saved["joins"].take();
        let other = &mut saved["input"];
        let joins = merge_editors(&next, other, seen, &previous);
        forget(&mut next, other, seen);
        combine(&mut next, other, seen);
        Self::write_drafts(&tx, holds_text(&next).then_some(&next), joins)?;
        tx.commit()
    }

    /// Compare only with the server snapshot, never the optimistic overlay. Never infer
    /// delivery from an object with the same id in another restore generation.
    pub(crate) fn reconcile(&mut self, who: &Identity) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if owner(&tx, who)?.as_ref() != Some(&who.connection_id) {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        let generation = restores(&tx)?;
        let waiting = tx
            .prepare(
                "SELECT key,op,input,base_rev,undo_after,restores,before_json FROM pending
             WHERE sent_on NOT IN ('',?1) ORDER BY order_no",
            )?
            .query_map([&who.connection_id], |r| {
                let p = pending_row(r)?;
                let text = if p.op == "event.undo" {
                    r.get::<_, Option<String>>(6)?.map(super::json)
                } else {
                    None
                };
                Ok((
                    p,
                    r.get::<_, bool>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    text,
                ))
            })?
            .collect::<Result<Vec<_>>>()?;
        for (p, undo, epoch, undo_text) in waiting {
            let kind = match p.op.as_str() {
                "issue.create" => Some("issue"),
                "issue.comment" => Some("comment"),
                "request.ask" => Some("request"),
                "view.save" if p.input["expected"] == "0" => Some("saved_view"),
                // An edit queued behind a new contact or note can also have revision zero.
                op if REPLACEMENTS.iter().any(|r| r.0 == op) && !p.creates() => None,
                "time.save" if !p.input["start"].is_string() => None,
                op if p.is_save() && p.input["expected"] == "0" => replacement(op),
                _ => None,
            };
            let id = p.input["id"].as_str();
            let same = epoch.as_deref().unwrap_or("0") == generation.as_deref().unwrap_or("0");
            let exists = kind.is_some()
                && tx
                    .prepare_cached("SELECT 1 FROM replica WHERE kind=?1 AND id=?2")?
                    .exists(params![kind, id])?;
            // A proposed edit need not have changed the target row yet.
            let proposed = matches!(p.op.as_str(), "issue.create" | "issue.update" | "page.save")
                && tx.prepare_cached(
                    "SELECT 1 FROM replica WHERE kind='proposal' AND json_extract(json,'$.author')=?1
                     AND json_extract(json,'$.op')=?2 AND json_extract(json,'$.input')=?3"
                )?.exists(params![who.actor_id, p.op, p.request().to_string()])?;
            // An answer may be committed even when its receipt never arrived.
            // A fallback or an answer with different wording is not our intent.
            let answered = p.op == "request.answer"
                && p.input["reply"]["type"] == "answer"
                && tx
                    .prepare_cached(
                        "SELECT 1 FROM replica WHERE kind='request' AND id=?1
                     AND json_extract(json,'$.state')='answered'
                     AND json_extract(json,'$.outcome.text')=?2",
                    )?
                    .exists(params![id, p.input["reply"]["text"].as_str()])?;
            let delivered = exists || proposed || answered;
            if same && ((!undo && delivered) || (undo && kind.is_some() && !delivered)) {
                tx.execute("DELETE FROM pending WHERE key=?1", [&p.key])?;
                // The words of a kept edit that went out as a page of their own.
                let from = &p.input["from"];
                if !undo
                    && let (Some(page), Some(key)) = (from["page"].as_str(), from["key"].as_str())
                {
                    work(&tx, page, |w| w.kept.retain(|k| k.key != key))?;
                }
                continue;
            }
            if !undo && (p.input.get("expected").is_some() || kind.is_some() && id.is_some()) {
                // The original restore counter and revision still guard the operation.
                // Matching fields cannot establish whether a deadline was renewed.
                // Keep the revision guard, but do not automatically rebase that command.
                tx.execute(
                    "UPDATE pending SET sent_on='',before_json=CASE WHEN ?2 THEN NULL ELSE before_json END
                     WHERE key=?1",
                    params![p.key,p.has_command()]
                )?;
                continue;
            }
            // Never resend an original after Undo. Its inverse would require the missing
            // event id. Keep the text for review without inventing a receipt.
            let local = json!({"op":p.op,"input":p.input,"restores":epoch,"undo":undo,"undo_text":undo_text});
            tx.execute(
                "INSERT INTO conflicts(key,local,remote) VALUES(?1,?2,?3)",
                params![
                    p.key,
                    local.to_string(),
                    json!({"code":"delivery_unknown"}).to_string()
                ],
            )?;
            tx.execute("DELETE FROM pending WHERE key=?1", [&p.key])?;
        }
        tx.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn person(connection: &str) -> Identity {
        Identity {
            origin: "https://z.example".into(),
            workspace_id: "one".into(),
            actor_id: "me".into(),
            connection_id: connection.into(),
        }
    }
    fn pending(key: &str, op: &str, input: Value) -> Pending {
        Pending {
            key: key.into(),
            op: op.into(),
            base_rev: input["expected"].as_str().unwrap_or("0").into(),
            input,
        }
    }
    #[test]
    fn unreadable_old_files_are_named_and_retried_without_blocking_healthy_work() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("zack-app-{}", uuid::Uuid::new_v4()));
        let who = person("now");
        let mut dest = Store::open(Some(&dir.join(who.work_file())))?;
        assert!(dest.bind(&who)?);
        let stranger = Identity {
            actor_id: "another".into(),
            ..who.clone()
        };
        let foreign = dir.join(stranger.file_name());
        std::fs::write(&foreign, b"broken SQLite header").unwrap();
        let broken = dir.join(person("broken").file_name());
        let denied = dir.join(person("denied").file_name());
        for login in ["good", "broken", "denied"] {
            let old = person(login);
            let mut store = Store::open(Some(&dir.join(old.file_name())))?;
            assert!(store.bind(&old)?);
            store.push(&pending(login, "issue.comment", json!({"body":login})))?;
            if login == "broken" {
                // A read fails after the queue was read. Import none of this file yet.
                store
                    .db
                    .execute_batch("INSERT INTO conflicts VALUES('bad','{','{}')")?;
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&denied, std::fs::Permissions::from_mode(0o000)).unwrap();
        }
        let no_access = std::fs::File::open(&denied).is_err();
        assert!(dest.resume(&who)?);
        let imports: String = dest
            .db
            .query_row("SELECT imports FROM checkpoint", [], |row| row.get(0))?;
        let mut skipped = vec![broken.clone(), foreign.clone()];
        if no_access {
            skipped.push(denied.clone())
        }
        assert_eq!(dest.unreadable.len(), skipped.len());
        for path in skipped {
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(dest.unreadable.iter().any(|f| f.notice().contains(name)));
            assert!(!imports.contains(name));
        }
        let writes = dest.pending()?;
        assert!(writes.iter().any(|p| p.key == "good"));
        assert!(
            !writes
                .iter()
                .any(|p| p.key == "broken" || no_access && p.key == "denied")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&denied, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        Connection::open(broken)?.execute("DELETE FROM conflicts", [])?;
        assert!(dest.resume(&who)?);
        assert_eq!(dest.pending()?.len(), 3);
        assert_eq!(
            dest.unreadable,
            vec![Legacy {
                path: foreign,
                unsent: None
            }]
        );
        drop(dest);
        std::fs::remove_dir_all(dir).unwrap();
        Ok(())
    }

    #[test]
    fn older_app_can_add_work_later_without_replaying_settled_keys_or_drafts() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("zack-app-{}", uuid::Uuid::new_v4()));
        let who = person("same");
        let mut old = Store::open(Some(&dir.join(who.file_name())))?;
        assert!(old.bind(&who)?);
        old.push(&pending("done", "issue.comment", json!({"body":"first"})))?;
        old.set_drafts(Some(
            &json!({"answers":{"a":"already sent"},"comments":{"i":"early"}}),
        ))?;
        let file = dir.join(who.work_file());
        let mut dest = Store::open(Some(&file))?;
        assert!(dest.bind(&who)? && dest.resume(&who)?);
        dest.prove("confirmed")?;
        dest.settle("done", None, None)?;
        dest.set_drafts(Some(&json!({"answers":{},"comments":{"i":"early"}})))?;
        drop(dest);
        old.push(&pending("late", "issue.comment", json!({"body":"second"})))?;
        old.set_drafts(Some(
            &json!({"answers":{"a":"already sent"},"comments":{"i":"later"}}),
        ))?;
        let mut dest = Store::open(Some(&file))?;
        assert!(!dest.resume_for(&who, Some("unknown"))?);
        assert!(dest.pending()?.is_empty());
        assert_eq!(dest.drafts()?.unwrap()["comments"]["i"], "early");
        assert!(dest.resume_for(&who, Some("confirmed"))?);
        assert!(dest.is_proven("confirmed")?);
        assert_eq!(dest.pending()?.len(), 1);
        assert_eq!(dest.pending()?[0].key, "late");
        assert_eq!(
            dest.drafts()?,
            Some(json!({"answers":{},"comments":{"i":"later"}}))
        );
        dest.settle("late", None, None)?;
        dest.set_drafts(None)?;
        assert!(dest.resume(&who)?);
        assert!(dest.pending()?.is_empty() && dest.drafts()?.is_none());
        drop((dest, old));
        std::fs::remove_dir_all(dir).unwrap();
        Ok(())
    }

    #[test]
    fn legacy_successive_saves_follow_the_first_receipt() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("zack-app-{}", uuid::Uuid::new_v4()));
        let who = person("same");
        let mut old = Store::open(Some(&dir.join(who.file_name())))?;
        assert!(old.bind(&who)?);
        let saves = [
            ("page.save", "title"),
            ("project.save", "name"),
            ("contact.save", "name"),
            ("note.save", "text"),
            ("time.save", "note"),
        ];
        for (op, field) in saves {
            for number in [1, 2, 3] {
                old.push(&pending(
                    &format!("{op}{number}"),
                    op,
                    json!({"id":op,"expected":"1",(field):number.to_string()}),
                ))?;
            }
        }
        old.db
            .execute_batch("ALTER TABLE pending DROP COLUMN sent_on")?;
        drop(old);
        let mut dest = Store::open(Some(&dir.join(who.work_file())))?;
        assert!(dest.bind(&who)? && dest.resume(&who)?);
        for (from, to, left) in [("1", "2", 2), ("2", "3", 1)] {
            for (op, _) in saves {
                dest.settle(&format!("{op}{from}"), None, Some((op, from, to)))?;
            }
            let writes = dest.pending()?;
            assert_eq!(writes.len(), saves.len() * left);
            assert!(
                writes
                    .iter()
                    .all(|p| p.base_rev == to && p.input["expected"] == to)
            );
        }
        drop(dest);
        std::fs::remove_dir_all(dir).unwrap();
        Ok(())
    }

    #[test]
    fn comment_drafts_join_only_the_text_and_keep_one_revision() -> Result<()> {
        let mut store = Store::open(None)?;
        let draft = |rev: &str, body: &str| json!({"revisions":{"id":{"rev":rev,"body":body,"seen":{"row":{"rev":rev,"body":rev},"restores":rev}}}});
        let a = draft("3", "one");
        let b = draft("4", "two");
        store.save_drafts(Some(&a), None)?;
        store.save_drafts(Some(&b), None)?;
        assert_eq!(store.drafts()?, Some(draft("4", "two\n\none")));
        let c = draft("3", "three");
        store.save_drafts(Some(&c), Some(&a))?;
        assert_eq!(store.drafts()?, Some(draft("3", "three\n\ntwo")));
        store.save_drafts(None, Some(&b))?;
        assert_eq!(store.drafts()?, Some(c));
        Ok(())
    }

    #[test]
    fn only_the_last_draft_from_each_window_survives() -> Result<()> {
        let mut store = Store::open(None)?;
        for kind in ["comments", "answers"] {
            let draft = |text: &str| json!({(kind):{"i":text}});
            let a = draft("one\n\nparagraph");
            let b = draft("mine");
            let c = draft("mine 2");
            let d = draft("mine 3");
            let e = draft("theirs");
            store.save_drafts(Some(&a), None)?;
            store.save_drafts(Some(&b), None)?;
            store.save_drafts(Some(&c), Some(&b))?;
            store.save_drafts(Some(&d), Some(&c))?;
            assert_eq!(store.drafts()?, Some(draft("mine 3\n\none\n\nparagraph")));
            store.save_drafts(Some(&e), Some(&a))?;
            assert_eq!(store.drafts()?, Some(draft("theirs\n\nmine 3")));
            store.save_drafts(None, Some(&d))?;
            assert_eq!(store.drafts()?, Some(e.clone()));
            store.save_drafts(None, Some(&e))?;
            assert!(store.drafts()?.is_none());
        }
        Ok(())
    }

    #[test]
    fn takeover_is_atomic_for_two_windows_and_multiple_old_files() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("zack-app-{}", uuid::Uuid::new_v4()));
        let who = person("new");
        let file = dir.join(who.work_file());
        let mut order = ["one", "two"];
        order.sort_by_key(|login| std::cmp::Reverse(person(login).file_name()));
        for (index, login) in order.into_iter().enumerate() {
            let old = person(login);
            let mut s = Store::open(Some(&dir.join(old.file_name())))?;
            assert!(s.bind(&old)?);
            let question = pending(
                &format!("q-{login}"),
                "issue.comment",
                json!({"body":login}),
            );
            s.push(&question)?;
            s.conflict(&question, &json!({"code":"invalid_input"}))?;
            s.set_drafts(Some(
                &json!({"comments":{"i":login},"dialogs":[{"title":login}]}),
            ))?;
            s.push_replacing(
                &pending(login, "event.undo", json!({"event_id":login})),
                None,
                Some("4"),
            )?;
            s.db.execute_batch("ALTER TABLE pending DROP COLUMN sent_on")?;
            drop(s);
            let modified = std::time::UNIX_EPOCH
                + std::time::Duration::from_secs(1_700_000_000 + index as u64 * 60);
            std::fs::File::options()
                .write(true)
                .open(dir.join(old.file_name()))
                .unwrap()
                .set_modified(modified)
                .unwrap();
        }
        let other = Identity {
            actor_id: "you".into(),
            ..who.clone()
        };
        let mut theirs = Store::open(Some(&dir.join(other.file_name())))?;
        assert!(theirs.bind(&other)?);
        // Reading anything beyond this person's checkpoint would fail.
        theirs
            .db
            .execute_batch("DROP TABLE pending; DROP TABLE conflicts")?;
        drop(theirs);
        let mut first = Store::open(Some(&file))?;
        let initial = person("first");
        assert!(first.bind(&initial)?);
        first.prove("old")?;
        let existing = pending("already here", "issue.comment", json!({"body":"waiting"}));
        first.push(&existing)?;
        let typed = json!({"comments":{"here":"in this file"}});
        first.set_drafts(Some(&typed))?;
        assert!(!first.same_person(&other)?);
        first.db.execute_batch("CREATE TRIGGER stop BEFORE UPDATE OF imports ON checkpoint BEGIN SELECT RAISE(ABORT,'crash'); END;")?;
        assert!(first.resume(&who).is_err());
        assert_eq!(first.pending()?.as_slice(), std::slice::from_ref(&existing));
        assert!(first.conflicts()?.is_empty());
        assert_eq!(first.drafts()?, Some(typed));
        assert!(first.belongs_to(&initial)? && first.is_proven("old")?);
        first.db.execute_batch("DROP TRIGGER stop")?;
        drop(first);
        let mut first = Store::open(Some(&file))?;
        let mut second = Store::open(Some(&file))?;
        std::thread::scope(|scope| {
            let one = scope.spawn(|| first.resume(&who));
            let two = scope.spawn(|| second.resume(&who));
            assert!(one.join().unwrap().unwrap() && two.join().unwrap().unwrap());
        });
        assert!(!first.is_proven("old")?);
        assert!(first.belongs_to(&who)?);
        let queue = first.pending()?;
        assert_eq!(queue.len(), 3);
        assert_eq!(queue[0], existing);
        assert_eq!(first.conflicts()?.len(), 2);
        let text = first.drafts()?.unwrap();
        assert_eq!(text["dialogs"].as_array().unwrap().len(), 2);
        let words = text["comments"]["i"].as_str().unwrap();
        assert_eq!(words, order.join("\n\n"));
        assert_eq!(text["comments"]["here"], "in this file");
        assert_eq!(export(&file)?.len(), 6);
        first.settle(&existing.key, None, None)?;
        assert!(first.needs_recovery("new")?);
        first.replace_from(MAIN, &[], "10", "3", Some("5"))?;
        first.reconcile(&who)?;
        assert!(second.pending()?.is_empty());
        assert_eq!(second.conflicts()?.len(), 4);
        assert!(second.keep("one", true)?);
        assert!(second.retry("two", "again")?);
        assert!(!first.retry("two", "duplicate")?);
        let retry = first.next_write(&Default::default())?.unwrap();
        assert_eq!(retry.restores.as_deref(), Some("4"));
        assert_eq!(retry.write.input["event_id"], "two");
        assert_eq!(first.sending(&retry.write, "again", "first")?, None);
        assert_eq!(second.sending(&retry.write, "again", "new")?, Some(true));
        assert_eq!(first.sending(&retry.write, "again", "new")?, Some(false));
        second.settle("again", None, None)?;
        second.set_drafts(None)?;
        assert!(first.resume(&who)?);
        assert!(first.pending()?.is_empty() && first.drafts()?.is_none());
        assert_eq!(first.conflicts()?.len(), 2);
        assert_eq!(export(&dir.join(person("two").file_name()))?.len(), 3);
        drop((first, second));
        std::fs::remove_dir_all(dir).unwrap();
        Ok(())
    }

    #[test]
    fn recovery_undo_waits_for_every_window_and_preserves_a_lost_reply() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("zack-app-{}", uuid::Uuid::new_v4()));
        let path = dir.join("queue.sqlite3");
        let mut a = Store::open(Some(&path))?;
        let mut b = Store::open(Some(&path))?;
        assert!(a.bind(&person("me"))?);
        let write = pending("edit", "issue.update", json!({"expected":"1","id":"i"}));
        a.push(&write)?;
        assert_eq!(a.sending(&write, "edit", "me")?, Some(true));
        assert_eq!(b.sending(&write, "edit", "me")?, Some(false));
        assert!(a.undo(
            std::slice::from_ref(&write.key),
            &Default::default(),
            &Default::default()
        )?);
        assert!(!a.not_sent("edit", "edit", "me")?);
        assert_eq!(b.pending()?.len(), 1);
        assert!(b.not_sent("edit", "edit", "me")?);
        assert!(a.pending()?.is_empty());

        // Losing a reply (including a crash) leaves a mark after a later
        // connection failure. An old response cannot unmark a new payload.
        a.push(&write)?;
        assert_eq!(a.sending(&write, "edit", "me")?, Some(true));
        drop(a);
        let mut a = Store::open(Some(&path))?;
        assert_eq!(a.sending(&write, "edit", "me")?, Some(false));
        assert!(!a.not_sent("edit", "edit", "me")?);
        assert!(a.needs_recovery("next")?);
        a.db.execute(
            "UPDATE pending SET attempt='new',sent_on='' WHERE key='edit'",
            [],
        )?;
        assert_eq!(b.sending(&write, "new", "me")?, Some(true));
        assert!(!a.not_sent("edit", "edit", "me")?);
        assert!(a.needs_recovery("next")?);
        assert!(!b.not_sent("edit", "new", "me")?);
        assert!(!a.needs_recovery("next")?);
        drop((a, b));
        std::fs::remove_dir_all(dir).unwrap();
        Ok(())
    }

    #[test]
    fn only_a_matching_server_object_confirms_a_lost_delivery() -> Result<()> {
        let mut s = Store::open(None)?;
        let who = person("old");
        assert!(s.bind(&who)?);
        let proposal = json!({"id":"page","expected":"1","title":"Mine"});
        let operations = [
            ("present", "issue.comment", json!({"id":"known"})),
            ("absent", "issue.comment", json!({"id":"missing"})),
            ("other_restore", "issue.comment", json!({"id":"known"})),
            ("proposed", "page.save", proposal.clone()),
            (
                "answered",
                "request.answer",
                json!({"id":"ask","expected":"1","reply":{"type":"answer","text":"Yes"}}),
            ),
            (
                "different",
                "request.answer",
                json!({"id":"ask","expected":"1","reply":{"type":"answer","text":"No"}}),
            ),
            (
                "fallback",
                "request.answer",
                json!({"id":"expired","expected":"1","reply":{"type":"answer","text":"Yes"}}),
            ),
            (
                "changed",
                "issue.update",
                json!({"id":"i","expected":"1","patch":{"title":"Hi"}}),
            ),
            (
                "cancelled",
                "issue.comment",
                json!({"id":"known","body":"Undo this"}),
            ),
            ("never_sent", "event.undo", json!({"event_id":"e"})),
        ];
        for (key, op, input) in operations {
            let p = pending(key, op, input);
            s.push_replacing(
                &p,
                None,
                Some(if key == "other_restore" { "1" } else { "2" }),
            )?;
            if key != "never_sent" {
                assert_eq!(s.sending(&p, key, "old")?, Some(true));
            }
        }
        assert!(s.undo(
            &["cancelled".into()],
            &Default::default(),
            &Default::default()
        )?);
        assert!(!s.needs_recovery("old")?);
        s.db.execute("UPDATE checkpoint SET connection_id='new',proven=NULL", [])?;
        let row = |kind: &str, id: &str, data: Value| Row {
            kind: kind.into(),
            id: id.into(),
            rev: "1".into(),
            data,
        };
        s.replace_from(
            MAIN,
            &[
                row("comment", "known", json!({})),
                row(
                    "request",
                    "ask",
                    json!({"state":"answered","outcome":{"text":"Yes"}}),
                ),
                row(
                    "request",
                    "expired",
                    json!({"state":"fallback","outcome":{"text":"Yes"}}),
                ),
                row("issue", "missing", json!({})),
                row(
                    "proposal",
                    "proposed",
                    json!({"author":"me","op":"page.save","input":proposal}),
                ),
            ],
            "10",
            "1",
            Some("2"),
        )?;
        s.reconcile(&person("new"))?;
        assert_eq!(
            s.pending()?
                .iter()
                .map(|p| p.key.clone())
                .collect::<Vec<_>>(),
            [
                "absent",
                "other_restore",
                "different",
                "fallback",
                "changed",
                "never_sent"
            ]
        );
        assert_eq!(s.conflicts()?[0].1["input"]["body"], "Undo this");
        assert!(!s.retry("cancelled", "unwanted")?);
        assert_eq!(s.conflicts()?.len(), 1);
        assert!(!s.needs_recovery("new")?);
        Ok(())
    }

    /// What the window notes in a page for itself is not part of what the server got. And an undone page
    /// that may have arrived is asked about once, in the dialog, never as an unsaved edit of the page.
    #[test]
    fn a_page_with_its_base_is_found_again_and_asked_about_once() -> Result<()> {
        let mut s = Store::open(None)?;
        assert!(s.bind(&person("old"))?);
        let base = json!({"title":"Page","markdown":"base"});
        let save = |key: &str, from: Value| {
            let text = format!("base {key}");
            pending(
                key,
                "page.save",
                json!({"id":key,"expected":"1","title":"Page","markdown":text,"base":base,
                    "own":{"expected":"1"},"from":from}),
            )
        };
        let from = json!({"page":"lost","key":"kept"});
        let mut writes = [
            save("proposed", Value::Null),
            save("rescued", from),
            save("undone", Value::Null),
            save("open", Value::Null),
        ];
        writes[1].base_rev = "0".into();
        writes[1].input["expected"] = json!("0");
        s.work("lost", |w| {
            w.kept.push(Held {
                key: "kept".into(),
                input: json!({"id":"lost","title":"Page","markdown":"words","base":base}),
                remote: json!({"code":"not_found"}),
            });
        })?;
        for p in &writes {
            s.push(p)?;
            assert_eq!(s.sending(p, &p.key, "old")?, Some(true));
        }
        let none = Default::default();
        assert!(s.undo(&["undone".into()], &Default::default(), &none)?);
        s.db.execute("UPDATE checkpoint SET connection_id='new',proven=NULL", [])?;
        let row = |kind: &str, id: &str, data: Value| Row {
            kind: kind.into(),
            id: id.into(),
            rev: "1".into(),
            data,
        };
        let input = json!({"id":"proposed","expected":"1","title":"Page",
            "markdown":"base proposed"});
        let proposal = json!({"author":"me","op":"page.save","input":input});
        let rows = [
            row("proposal", "p", proposal),
            row("page", "rescued", json!({})),
        ];
        s.replace_from(MAIN, &rows, "10", "1", None)?;
        s.reconcile(&person("new"))?;
        let left: Vec<_> = s.pending()?.into_iter().map(|p| p.key).collect();
        assert_eq!(left, ["open"]);
        assert!(s.work("lost", |w| w.kept.is_empty())?);
        assert!(s.work("undone", |w| w.kept.is_empty() && w.queue.is_empty())?);
        let asked = s.conflicts()?;
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].2["code"], "delivery_unknown");
        assert_eq!(asked[0].1["input"]["markdown"], "base undone");
        Ok(())
    }

    /// Two old files, each with an edit of the same page that waits for a person: taken over they are
    /// one, with every word, and the next start does not bring the old ones back.
    #[test]
    fn unsaved_edits_of_a_page_in_two_old_files_become_one() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("zack-app-{}", uuid::Uuid::new_v4()));
        let base = json!({"title":"Page","markdown":"A\n\nB"});
        for (login, text) in [("one", "A1\n\nB"), ("two", "A\n\nB2")] {
            let old = person(login);
            let mut s = Store::open(Some(&dir.join(old.file_name())))?;
            assert!(s.bind(&old)?);
            s.work("page", |w| {
                w.kept.push(Held {
                    key: login.into(),
                    input: json!({"id":"page","title":"Page","markdown":text,"base":base}),
                    remote: json!({"code":"stale_revision"}),
                });
            })?;
        }
        let who = person("new");
        let mut s = Store::open(Some(&dir.join(who.work_file())))?;
        assert!(s.bind(&who)?);
        for _ in 0..2 {
            assert!(s.resume(&who)?);
            let text = s.work("page", |w| w.kept[0].input["markdown"].clone())?;
            assert_eq!(text, "A1\n\nB2");
            assert_eq!(s.conflicts()?.len(), 1);
        }
        drop(s);
        std::fs::remove_dir_all(dir).unwrap();
        Ok(())
    }

    /// The app can end between any two of its steps. The queue has the last word of a field, and the
    /// half of it that was typed before is gone in the same step, or the next start would send it last.
    #[test]
    fn a_saved_field_leaves_no_older_half_of_it_behind() -> Result<()> {
        let issue =
            json!({"issue":"i","on":["i","6"],"patch":{"title":"T","body":"Half"},"seen":null});
        let other = json!({"issue":"other","on":["other","2"],"patch":{"body":"Half"},"seen":null});
        let contact = json!({"contact":"c","fields":["Half",null,null,null],"seen":null});
        let all = |fields: &[&Value]| json!({"comments":{"i":"mine"},"fields":fields});
        let mut s = Store::open(None)?;
        s.save_drafts(Some(&all(&[&issue, &other, &contact])), None)?;
        // Another property of the same issue says nothing about its words.
        let prio = json!({"id":"i","expected":"6","patch":{"priority":1}});
        s.push(&pending("prio", "issue.update", prio))?;
        let owner = json!({"id":"c","expected":"3","owner_id":"me"});
        s.push(&pending("owner", "contact.save", owner))?;
        assert_eq!(s.drafts()?, Some(all(&[&issue, &other, &contact])));

        let words = json!({"id":"i","expected":"6","patch":{"body":"Half a thought"}});
        s.push(&pending("words", "issue.update", words))?;
        assert_eq!(s.drafts()?, Some(all(&[&other, &contact])));
        // What is typed after that save is newer than it and stays, shorter or longer.
        for later in ["Ha", "Half a thought and more"] {
            let mut on = issue.clone();
            on["patch"] = json!({"body":later});
            s.save_drafts(
                Some(&all(&[&on, &other, &contact])),
                Some(&all(&[&other, &contact])),
            )?;
            assert_eq!(s.drafts()?, Some(all(&[&on, &other, &contact])));
            s.save_drafts(
                Some(&all(&[&other, &contact])),
                Some(&all(&[&on, &other, &contact])),
            )?;
        }
        let name = json!({"id":"c","expected":"3","name":"Half a name"});
        s.push(&pending("name", "contact.save", name.clone()))?;
        assert_eq!(s.drafts()?, Some(all(&[&other])));
        // A write the queue does not take leaves the words where they are.
        s.save_drafts(Some(&all(&[&contact])), Some(&all(&[&other])))?;
        assert!(
            s.push(&pending("name", "contact.save", name.clone()))
                .is_err()
        );
        assert_eq!(s.drafts()?, Some(all(&[&contact])));
        // The last text of all leaves nothing.
        s.save_drafts(Some(&json!({"fields":[contact]})), Some(&all(&[&contact])))?;
        s.push(&pending("again", "contact.save", name))?;
        assert_eq!(s.drafts()?, None);
        Ok(())
    }

    #[test]
    fn a_draft_sent_in_one_window_does_not_come_back_from_the_other() -> Result<()> {
        let mut s = Store::open(None)?;
        let both = json!({"dialogs":["a","b"],"comments":{"i":"one"}});
        s.save_drafts(Some(&both), None)?;
        // One window sends "a" and the comment. The other one still remembers both.
        s.save_drafts(Some(&json!({"dialogs":["b"],"comments":{}})), Some(&both))?;
        let more = json!({"dialogs":["a","b","c"],"comments":{"i":"one"}});
        s.save_drafts(Some(&more), Some(&both))?;
        assert_eq!(
            s.drafts()?,
            Some(json!({"dialogs":["b","c"],"comments":{}}))
        );
        // Typed on since then, it is a text of its own.
        let on = json!({"dialogs":["b","c"],"comments":{"i":"one, two"}});
        s.save_drafts(Some(&on), Some(&more))?;
        assert_eq!(s.drafts()?, Some(on.clone()));
        // A window that sends its last one leaves those of the others.
        let mine = json!({"dialogs":["c"],"comments":{"i":"one, two"}});
        s.save_drafts(None, Some(&mine))?;
        assert_eq!(s.drafts()?, Some(json!({"dialogs":["b"]})));
        s.save_drafts(None, Some(&on))?;
        assert_eq!(s.drafts()?, None);
        Ok(())
    }

    /// The mark is about the bytes of one request. A page that was merged goes out as another one, and
    /// one that never left is the window's own again.
    #[test]
    fn a_page_is_marked_for_every_request_it_goes_out_with() -> Result<()> {
        let mut s = Store::open(None)?;
        assert!(s.bind(&person("me"))?);
        let base = json!({"title":"Page","markdown":"base"});
        let input =
            json!({"id":"page","expected":"1","title":"Page","markdown":"base one","base":base});
        let p = pending("a", "page.save", input);
        s.push(&p)?;
        assert_eq!(s.sending(&p, "a", "me")?, Some(true));
        assert!(s.work("page", |w| w.queue[0].sent)?);
        s.work("page", |w| w.queue[0].attempt = "b".into())?;
        assert!(!s.work("page", |w| w.queue[0].sent)?);
        assert_eq!(s.sending(&p, "a", "me")?, None);
        assert_eq!(s.sending(&p, "b", "me")?, Some(true));
        // The answer to the request before says nothing about this one.
        assert!(!s.not_sent("a", "a", "me")?);
        assert!(s.work("page", |w| w.queue[0].sent)?);
        // What may have arrived does not become part of a question.
        s.work("page", |w| {
            w.kept.push(Held {
                key: "k".into(),
                input: json!({"id":"page","title":"Page","markdown":"base two","base":base}),
                remote: json!({"code":"stale_revision"}),
            });
        })?;
        assert!(!s.work("page", Work::fold)?);
        let none = Default::default();
        assert!(!s.not_sent("a", "b", "me")?);
        assert!(!s.undo(&["a".into()], &Default::default(), &none)?);
        assert!(s.pending()?.is_empty());
        Ok(())
    }

    #[test]
    fn closing_a_second_window_cannot_erase_the_first_windows_draft() -> Result<()> {
        let mut s = Store::open(None)?;
        let a = json!({"comments":{"one":"text A"}});
        let b = json!({"comments":{"two":"text B"}});
        s.save_drafts(Some(&a), None)?;
        s.save_drafts(Some(&b), None)?;
        assert_eq!(
            s.drafts()?,
            Some(json!({"comments":{"one":"text A","two":"text B"}}))
        );
        s.save_drafts(None, Some(&b))?;
        assert_eq!(s.drafts()?, Some(a));
        Ok(())
    }
}
