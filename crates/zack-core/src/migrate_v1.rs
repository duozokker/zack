//! One-way import of a Zack v1 database into an empty or previously imported v2 workspace.
//!
//! The source is read in one read-only snapshot. Every v1 row is mapped in memory first, so a dry
//! run finds the same problems as the real one. Applying writes everything in one transaction and
//! remembers each source row in `migration_map`, which makes a second run a no-op.
//! Reports name ids, tables and counts. They never carry a title, an address or a value.
//!
//! What v2 keeps in another shape than v1, and the archive of what it has no place for, is in
//! [`rest`]. It also completes a workspace that an earlier importer brought over.

mod archive;
pub mod rest;

use crate::access::{object, scope_tx, wire};
use chrono::Duration;
use rest::{Extra, RestReport};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use sqlx::{ConnectOptions, Connection, PgConnection, PgPool, postgres::PgConnectOptions};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::str::FromStr;
use zack_proto::*;
use zack_vault::{
    VaultRoot,
    crypto::{Binding, seal},
    v1_compat::unseal_v1,
};

#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TableReport {
    pub read: u64,
    /// Rows written, or rows a real run would write.
    pub imported: u64,
    /// Rows an earlier run already brought over.
    pub unchanged: u64,
    pub skipped: u64,
}

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct MigrationReport {
    pub source_instance: String,
    pub workspace: Id,
    pub dry_run: bool,
    /// True only after a commit. Blockers leave the target untouched.
    pub applied: bool,
    pub tables: BTreeMap<String, TableReport>,
    /// Tables that stay behind in v1, with the rows they hold.
    pub excluded: BTreeMap<String, u64>,
    pub next_issue_number: u32,
    pub verified_key_versions: u64,
    pub unreadable_key_versions: u64,
    /// What was left out or changed on the way, by reason.
    pub notes: BTreeMap<String, u64>,
    /// What came over in another shape, and what only the archive keeps.
    #[serde(serialize_with = "rest::shown")]
    pub rest: RestReport,
    pub blockers: Vec<String>,
}
impl MigrationReport {
    fn note(&mut self, reason: &str) {
        *self.notes.entry(reason.into()).or_default() += 1;
    }
    fn skip(&mut self, table: &str, reason: &str) {
        self.tables.entry(table.into()).or_default().skipped += 1;
        self.note(reason);
    }
    fn block(&mut self, table: &str, id: &str, reason: &str) {
        self.blockers.push(format!("{table} {id}: {reason}"));
    }
}

const READ: &[&str] = &[
    "actor",
    "removed_login",
    "api_token",
    "project",
    "task",
    "task_link",
    "comment",
    "file",
    "doc",
    "doc_version",
    "doc_entry",
    "key_workspace",
    "key_group",
    "key_bundle",
    "key_version",
    "user",
    "crm_contact",
    "crm_interaction",
];
/// Read for what [`rest`] carries over. The archive keeps every row of them too.
const REST: &[&str] = &["request", "doc_suggestion"];

/// One target row and the v1 row it came from. Without a table there is nothing to write: the row is
/// only remembered, so that a copy of v1 without it is noticed.
struct Item {
    source: &'static str,
    id: String,
    /// The id of the v1 row. One row can become several here.
    from: Option<String>,
    digest: [u8; 32],
    table: &'static str,
    target: Ref,
    row: Value,
}

struct Source {
    values: HashMap<&'static str, Vec<Value>>,
    /// Every table the v1 database has.
    tables: HashSet<String>,
    /// Who finished each task, by the log of v1.
    finished: HashMap<Id, Id>,
    /// Whose the things are that nobody else could see, and which of them there are.
    private: HashMap<Id, BTreeSet<Id>>,
    there: HashSet<Id>,
    now: Time,
}
impl Source {
    fn rows(&self, table: &str) -> &[Value] {
        self.values.get(table).map_or(&[], Vec::as_slice)
    }
}

// Database messages can quote rows and connection details, so only the code is passed on.
fn fail(what: &str, error: &sqlx::Error) -> String {
    match error.as_database_error() {
        Some(e) => format!(
            "{what}: database error {}{}",
            e.code().unwrap_or_default(),
            e.constraint()
                .map(|c| format!(" on {c}"))
                .unwrap_or_default()
        ),
        None => format!("{what}: the database did not answer as expected"),
    }
}
fn code(what: &str) -> impl Fn(ErrorCode) -> String {
    move |e| format!("{what}: {e:?}")
}

fn text<'a>(row: &'a Value, field: &str) -> Option<&'a str> {
    row[field].as_str().filter(|s| !s.trim().is_empty())
}
fn uuid(row: &Value, field: &str) -> Option<Id> {
    row[field].as_str()?.parse().ok()
}
fn key(row: &Value) -> Result<Id, String> {
    uuid(row, "id").ok_or_else(|| "a v1 row has no uuid".into())
}
fn time(row: &Value, field: &str) -> Option<Time> {
    serde_json::from_value(row[field].clone()).ok()
}
fn list<'a>(row: &'a Value, field: &str) -> impl Iterator<Item = &'a str> {
    row[field]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}
fn cut(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}
/// What one note holds.
const NOTE: usize = 20_000;
/// The text in pieces that fit a note, cut between words where there is one to cut at.
fn pieces(text: &str) -> Vec<String> {
    let mut found = vec![];
    let mut rest = text.trim();
    while let Some((most, _)) = rest.char_indices().nth(NOTE) {
        let at = match rest[..most].rfind(char::is_whitespace) {
            Some(at) if at > most / 2 => at,
            _ => most,
        };
        found.push(rest[..at].trim_end().to_owned());
        rest = rest[at..].trim_start();
    }
    if !rest.is_empty() {
        found.push(rest.to_owned());
    }
    found
}
fn digest(row: &Value) -> [u8; 32] {
    Sha256::digest(row.to_string()).into()
}
/// Stable ids for records that v1 kept as part of another row.
fn derived(workspace: Id, kind: &str, name: &str) -> Id {
    let hash = Sha256::new()
        .chain_update(workspace.as_bytes())
        .chain_update(kind)
        .chain_update([0])
        .chain_update(name)
        .finalize();
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash[..16]);
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}
/// Lowercase ASCII with single dashes. Wiki slugs also keep `/` and `_`.
fn slug(name: &str, wiki: bool, max: usize) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        match c {
            'ä' => out.push_str("ae"),
            'ö' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'ß' => out.push_str("ss"),
            c if c.is_ascii_alphanumeric() => out.push(c),
            '/' | '_' if wiki && !out.is_empty() => out.push(c),
            _ if !out.is_empty() && !out.ends_with('-') => out.push('-'),
            _ => {}
        }
    }
    out.truncate(max);
    let out = out.trim_end_matches(['-', '/']);
    if out.is_empty() { "import" } else { out }.to_owned()
}
fn unique(taken: &mut HashSet<String>, wanted: String, max: usize) -> String {
    let mut name = wanted.clone();
    let mut n = 1;
    while !taken.insert(name.clone()) {
        n += 1;
        let tail = format!("-{n}");
        name = format!("{}{tail}", &wanted[..wanted.len().min(max - tail.len())]);
    }
    name
}

async fn read(
    connection: &mut PgConnection,
    report: &mut MigrationReport,
) -> Result<Source, String> {
    let schema = |e: sqlx::Error| fail("reading the v1 schema", &e);
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables WHERE table_schema=current_schema() AND table_type='BASE TABLE' ORDER BY 1",
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(schema)?;
    let missing: Vec<_> = ["actor", "task", "doc", "key_workspace"]
        .into_iter()
        .filter(|t| !tables.iter().any(|x| x == t))
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "this is not a Zack v1 database, it has no table {}",
            missing.join(", ")
        ));
    }
    for table in &tables {
        if READ.contains(&table.as_str()) {
            continue;
        }
        let quoted = format!("\"{}\"", table.replace('"', "\"\""));
        let rows: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {quoted}"))
            .fetch_one(&mut *connection)
            .await
            .map_err(schema)?;
        if rows == 0 {
            continue;
        }
        if archive::left_out(table).is_some() {
            report.excluded.insert(table.clone(), rows.unsigned_abs());
        } else if !archive::keeps(table) {
            report.block(table, "", "this table is unknown and holds data");
        }
    }
    let mut values = HashMap::new();
    for table in READ.iter().chain(REST) {
        if !tables.iter().any(|t| t == table) {
            continue;
        }
        // File contents stay in the database until their row is written.
        let projection = if *table == "file" {
            "SELECT jsonb_build_object('id',id,'name',name,'mime',mime,'size',size,'owner_only',owner_only,
                'created_by',created_by,'created_at',created_at,'deleted_at',deleted_at,'sha',encode(sha256(data),'hex'))
             FROM file ORDER BY id"
                .to_owned()
        } else {
            format!("SELECT to_jsonb(t) FROM \"{table}\" t ORDER BY to_jsonb(t)->>'id'")
        };
        let rows: Vec<Value> = sqlx::query_scalar(&projection)
            .fetch_all(&mut *connection)
            .await
            .map_err(|e| fail(table, &e))?;
        if READ.contains(table) && *table != "user" && *table != "key_workspace" {
            report.tables.entry((*table).into()).or_default().read = rows.len() as u64;
        }
        values.insert(*table, rows);
    }
    let tables: HashSet<String> = tables.into_iter().collect();
    let finished = if tables.contains("event") {
        finished(connection).await?
    } else {
        HashMap::new()
    };
    let private = archive::private(connection, &tables).await?;
    let there = archive::there(connection, &tables).await?;
    let now = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(connection)
        .await
        .map_err(schema)?;
    Ok(Source {
        values,
        tables,
        finished,
        private,
        there,
        now,
    })
}
async fn finished(connection: &mut PgConnection) -> Result<HashMap<Id, Id>, String> {
    let done: Vec<(String, Id)> = sqlx::query_as(
        "SELECT c.value->>'id',e.actor_id FROM event e CROSS JOIN LATERAL jsonb_array_elements(e.changes) c
         WHERE c.value->>'entity'='task' AND c.value->'after'->>'status'='done'
           AND c.value->'before'->>'status' IS DISTINCT FROM 'done' AND e.actor_id IS NOT NULL ORDER BY e.at,e.id",
    )
    .fetch_all(connection)
    .await
    .map_err(|e| fail("reading who finished what", &e))?;
    Ok(done
        .into_iter()
        .filter_map(|(task, who)| Some((task.parse().ok()?, who)))
        .collect())
}

struct Mapper<'a> {
    source: &'a Source,
    report: &'a mut MigrationReport,
    workspace: Id,
    items: Vec<Item>,
    /// Actor to accountable human.
    owners: HashMap<Id, Id>,
    /// An enabled owner, for work whose own person is gone.
    lead: Id,
    enabled: HashSet<Id>,
    handles: HashMap<Id, String>,
    products: HashSet<Id>,
    labels: HashMap<String, Id>,
    pages: HashSet<String>,
    /// Pages and issues that exist in v2, and the reviewer of each task that became a proposal.
    imported: HashSet<Id>,
    drafts: HashMap<Id, Option<Id>>,
    extras: Vec<Extra>,
}
impl Mapper<'_> {
    fn push(
        &mut self,
        source: &'static str,
        from: &Value,
        id: impl ToString,
        table: &'static str,
        target: Ref,
        row: Value,
    ) {
        self.items.push(Item {
            source,
            id: id.to_string(),
            from: from["id"].as_str().map(str::to_owned),
            digest: digest(from),
            table,
            target,
            row,
        });
    }
    fn human(&self, actor: Option<Id>) -> Option<Id> {
        self.owners.get(&actor?).copied()
    }

    fn actors(&mut self) -> Result<(), String> {
        let emails: HashMap<&str, &str> = self
            .source
            .rows("user")
            .iter()
            .filter_map(|u| Some((u["id"].as_str()?, u["email"].as_str()?)))
            .collect();
        let rows = self.source.rows("actor");
        let humans: HashSet<Id> = rows
            .iter()
            .filter(|a| a["kind"] == "human")
            .filter_map(|a| uuid(a, "id"))
            .collect();
        // Credentials that still work. Their agent never gets an owner by default.
        let live: HashSet<Id> = self
            .source
            .rows("api_token")
            .iter()
            .filter(|t| t["revoked_at"].is_null())
            .filter_map(|t| uuid(t, "actor_id"))
            .collect();
        let mut seen = HashSet::new();
        let mut lead = None;
        // Agents refer to their owner, so people come first.
        for human in [true, false] {
            if !human {
                lead = rows
                    .iter()
                    .filter(|a| a["role"] == "owner" && a["kind"] == "human")
                    .filter_map(|a| uuid(a, "id"))
                    .find(|id| self.enabled.contains(id));
                match lead {
                    Some(id) => self.lead = id,
                    None => self
                        .report
                        .block("actor", "", "the workspace has no enabled owner"),
                }
            }
            for a in rows.iter().filter(|a| (a["kind"] == "human") == human) {
                let id = key(a)?;
                let mut owner = uuid(a, "owner_id").filter(|o| !human && humans.contains(o));
                let mut archived = time(a, "removed_at");
                let mut enabled = archived.is_none() && a["disabled_at"].is_null();
                if !human && owner.is_none() {
                    // The built-in v1 bot has no owner. It stays as the author of its old records.
                    owner = lead.filter(|_| !live.contains(&id));
                    archived = archived.or(time(a, "created_at"));
                    enabled = false;
                    if owner.is_some() {
                        self.report
                            .note("unowned v1 agents were archived under the workspace owner");
                    }
                }
                if !human && owner.is_none() {
                    self.report
                        .block("actor", &id.to_string(), "this agent has no human owner");
                    continue;
                }
                self.owners.insert(id, owner.unwrap_or(id));
                self.handles
                    .insert(id, text(a, "handle").unwrap_or("?").to_owned());
                if enabled {
                    self.enabled.insert(id);
                }
                let email = text(a, "user_id")
                    .and_then(|u| emails.get(u).copied())
                    .or(text(a, "invite_email"))
                    .map(str::to_lowercase)
                    .filter(|_| human && archived.is_none());
                if let Some(email) = &email
                    && !seen.insert(email.clone())
                {
                    self.report.block(
                        "actor",
                        &id.to_string(),
                        "another person has the same address",
                    );
                    continue;
                }
                let profile = &a["capability_profile"];
                let tags: BTreeSet<&str> = list(profile, "tags").collect();
                let mut policy = Map::new();
                if a["work_from"] == "anyone" {
                    policy.insert("work_from".into(), "anyone".into());
                }
                // Kept for reference. Nothing in v2 grants rights from it.
                let old: Map<String, Value> =
                    ["capability_profile", "action_policy", "autonomy_preset"]
                        .into_iter()
                        .filter(|f| !a[f].is_null())
                        .map(|f| (f.to_owned(), a[f].clone()))
                        .collect();
                if !old.is_empty() {
                    policy.insert("v1".into(), old.into());
                }
                let role = if human && a["role"] == "owner" {
                    "owner"
                } else {
                    "member"
                };
                let row = json!({
                    "id":id,"created_at":a["created_at"],"updated_at":a["created_at"],"archived_at":archived,
                    "rev":1,"name":a["name"],"handle":a["handle"],"kind":a["kind"],"owner_id":owner,"role":role,
                    "capabilities":tags,"enabled":enabled,"policy":policy,"verified_email":email,
                    "slack_user_id":a["slack_user_id"],
                });
                self.push("actor", a, id, "actors", object("actor", id), row);
            }
        }
        for r in self.source.rows("removed_login") {
            let id = key(r)?;
            let row = json!({"email":text(r,"email").unwrap_or_default().to_lowercase(),"removed_at":r["created_at"]});
            let target = object("removed_login", id);
            self.push("removed_login", r, id, "removed_logins", target, row);
        }
        for t in self.source.rows("api_token") {
            let id = key(t)?;
            if !self.known("api_token", t, &["actor_id"]) {
                continue;
            }
            let mut row =
                json!({"id":id,"app_session":t["app_session"].as_bool().unwrap_or(false)});
            for field in [
                "actor_id",
                "name",
                "prefix",
                "token_hash",
                "last_used_at",
                "revoked_at",
                "created_at",
            ] {
                row[field] = t[field].clone();
            }
            self.push(
                "api_token",
                t,
                id,
                "api_tokens",
                object("api_token", id),
                row,
            );
        }
        Ok(())
    }
    /// Blocks a row whose required actor cannot be imported.
    fn known(&mut self, table: &str, row: &Value, fields: &[&str]) -> bool {
        for field in fields {
            if uuid(row, field).is_none_or(|id| !self.owners.contains_key(&id)) {
                self.report.block(
                    table,
                    row["id"].as_str().unwrap_or_default(),
                    &format!("{field} names no imported actor"),
                );
                return false;
            }
        }
        true
    }

    fn projects(&mut self) -> Result<(), String> {
        for p in self.source.rows("project") {
            let id = key(p)?;
            let product = p["tier"] == "produkt";
            if product {
                self.products.insert(id);
            }
            let row = json!({
                "id":id,"created_at":p["created_at"],"updated_at":p["last_activity_at"].as_str().or(p["created_at"].as_str()),
                "archived_at":p["archived_at"],"rev":1,"slug":p["slug"],"name":p["name"],"tier":p["tier"],
                "side":if product { p["focus"].clone() } else { Value::Null },
                "health":p["health"].as_str().unwrap_or("unknown"),"goal":p["note"],
            });
            self.push("project", p, id, "projects", object("project", id), row);
        }
        Ok(())
    }

    fn label(&mut self, tag: &str) -> Id {
        let name = cut(tag.trim(), 180);
        if let Some(id) = self.labels.get(&name) {
            return *id;
        }
        let id = derived(self.workspace, "label", &name);
        let from = json!({ "tag": name });
        let row = json!({"id":id,"name":name,"color":"#8a8f98","rev":1});
        self.push("task.tags", &from, id, "labels", object("label", id), row);
        self.labels.insert(name, id);
        id
    }

    /// Question, blocker and handover details that v2 has no fields for.
    fn leftovers(&self, t: &Value) -> Vec<String> {
        let mut parts = vec![];
        if let Some(blocker) = text(t, "blocker") {
            parts.push(format!("**Blocker**\n{blocker}"));
        }
        let options: Vec<_> = list(t, "options").map(|o| format!("- {o}")).collect();
        if !options.is_empty() {
            parts.push(format!("**Options**\n{}", options.join("\n")));
        }
        let selected: Vec<_> = list(t, "selections").collect();
        if !selected.is_empty() {
            parts.push(format!("**Selected**\n{}", selected.join(", ")));
        }
        if let Some(answer) = text(t, "answer") {
            parts.push(format!("**Answer**\n{answer}"));
        }
        for c in t["clarifications"].as_array().into_iter().flatten() {
            if let (Some(q), Some(a)) = (text(c, "question"), text(c, "answer")) {
                parts.push(format!("**{q}**\n{a}"));
            }
        }
        parts
    }
    /// The five public fields. Longer texts are shortened here and kept whole as a comment.
    fn stand(&mut self, t: &Value, parts: &mut Vec<String>) -> Value {
        const FIELDS: [&str; 5] = ["goal", "done", "next", "where", "open"];
        let s = &t["stand"];
        if !s.is_object() {
            return Value::Null;
        }
        let long = FIELDS
            .iter()
            .any(|f| s[f].as_str().is_some_and(|v| v.chars().count() > 300));
        if long {
            let all: Vec<_> = FIELDS
                .iter()
                .filter_map(|f| Some(format!("- {f}: {}", text(s, f)?)))
                .collect();
            parts.push(format!("**Progress**\n{}", all.join("\n")));
            self.report
                .note("long progress texts were shortened, the full text is a comment");
        }
        FIELDS
            .iter()
            .map(|f| {
                (
                    (*f).to_owned(),
                    Value::from(cut(s[f].as_str().unwrap_or_default(), 300)),
                )
            })
            .collect::<Map<_, _>>()
            .into()
    }

    fn tasks(&mut self) -> Result<(), String> {
        let mut drafts = HashMap::new();
        let mut issues = HashSet::new();
        let mut numbers = 0;
        let mut comments: BTreeMap<Id, Vec<&Value>> = BTreeMap::new();
        for c in self.source.rows("comment") {
            if let Some(task) = uuid(c, "task_id") {
                comments.entry(task).or_default().push(c);
            }
        }
        for t in self.source.rows("task") {
            let id = key(t)?;
            let number = t["num"].as_i64().unwrap_or(0);
            numbers = numbers.max(number);
            if !u32::try_from(number).is_ok_and(|n| n > 0) {
                self.report
                    .block("task", &id.to_string(), "its number does not fit");
                continue;
            }
            if !self.known("task", t, &["creator_id"]) {
                continue;
            }
            let creator = uuid(t, "creator_id").ok_or("a task has no creator")?;
            let assignee = uuid(t, "assignee_id").filter(|a| self.owners.contains_key(a));
            let project = uuid(t, "project_id");
            let full = t["title"].as_str().unwrap_or_default();
            let title = match cut(full.trim(), 180) {
                s if s.is_empty() => format!("Z-{number}"),
                s => s,
            };
            let mut body = t["body"].as_str().unwrap_or_default().to_owned();
            if title.len() < full.trim().len() {
                body = format!("{}\n\n{body}", full.trim());
                self.report
                    .note("long titles were shortened, the full title is in the text");
            }
            let mut parts = self.leftovers(t);
            let stand = self.stand(t, &mut parts);
            let side = t["side"]
                .as_str()
                .filter(|_| project.is_some_and(|p| self.products.contains(&p)));
            if side.is_none() && !t["side"].is_null() {
                self.report
                    .note("sides outside of product projects are not carried over");
            }
            let priority = match t["priority"].as_str() {
                Some("high") => "high",
                Some("low") => "low",
                _ => "medium",
            };
            let tags: BTreeSet<Id> = list(t, "tags")
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
                .iter()
                .map(|tag| self.label(tag))
                .collect();
            let week = self.source.now + Duration::hours(168);
            let expires = time(t, "expires_at")
                .filter(|e| *e > self.source.now)
                .unwrap_or(week);

            if t["status"] == "draft" {
                drafts.insert(id, number);
                let mut said = comments.remove(&id).unwrap_or_default();
                said.sort_by_key(|c| time(c, "created_at"));
                for c in said {
                    let who = uuid(c, "author_id")
                        .and_then(|a| self.handles.get(&a))
                        .map_or("?", String::as_str);
                    parts.push(format!("**@{who}**\n{}", comment(c)));
                    self.report
                        .skip("comment", "draft comments became part of the draft text");
                }
                if !parts.is_empty() {
                    body = format!("{body}\n\n{}", parts.join("\n\n"));
                }
                let reviewer = self
                    .human(assignee)
                    .into_iter()
                    .chain(self.human(Some(creator)))
                    .find(|h| self.enabled.contains(h));
                self.drafts.insert(id, reviewer);
                let reviewer = reviewer.unwrap_or(self.lead);
                let body = body.trim();
                let body = if body.chars().count() > 4000 {
                    // A proposal carries 4000 characters. The rest waits on the reviewer's own page.
                    let name = unique(&mut self.pages, format!("import/z-{number}"), 120);
                    let page = derived(self.workspace, "draft", &id.to_string());
                    self.page(
                        t,
                        "task#text",
                        PageRow {
                            id: page,
                            slug: name.clone(),
                            title: title.clone(),
                            markdown: body.to_owned(),
                            owner: reviewer,
                            author: creator,
                        },
                    );
                    self.report
                        .note("long drafts were shortened, the full text is a private page");
                    format!("{}\n\n[[{name}]]", cut(body, 3800))
                } else {
                    body.to_owned()
                };
                let evidence = json!({"note":format!("Imported from Zack v1, where it was Z-{number}."),
                    "source_ref":object("actor",creator)});
                let fields = json!({
                    "title":title,"body":Some(body).filter(|b| !b.is_empty()),"project":project,"side":side,"priority":priority,
                    "assignee":assignee,"labels":Some(&tags).filter(|t| !t.is_empty()),"stand":stand,
                    "due_on":t["due_on"],"planned_on":t["planned_on"],
                });
                let fields: Map<String, Value> = fields
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(_, v)| !v.is_null())
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                let frozen = json!({"id":id,"fields":fields,"mode":"commit","evidence":evidence});
                if serde_json::from_value::<IssueCreateInput>(frozen.clone()).is_err() {
                    self.report.block(
                        "task",
                        &id.to_string(),
                        "this draft does not fit a proposal",
                    );
                    continue;
                }
                let proposal = derived(self.workspace, "proposal", &id.to_string());
                let row = json!({
                    "id":proposal,"created_at":t["created_at"],"updated_at":t["updated_at"],"rev":1,"kind":"draft",
                    "target_id":id,"base_rev":0,"op":"issue.create","frozen_input":frozen,"evidence":evidence,
                    "author_id":creator,"reviewer_id":reviewer,"state":"pending","expires_at":expires,
                });
                let target = object("proposal", proposal);
                self.push("task", t, id, "proposals", target, row);
                continue;
            }

            let status = match t["status"].as_str() {
                Some("backlog") => "backlog",
                Some("todo") => "todo",
                Some("doing") => "in_progress",
                Some("review") => "in_review",
                Some("done") => "done",
                Some("trash") => "canceled",
                _ => {
                    self.report
                        .block("task", &id.to_string(), "its status is unknown");
                    continue;
                }
            };
            let trash = t["status"] == "trash";
            issues.insert(id);
            self.done(t, id, assignee.unwrap_or(creator));
            let row = json!({
                "id":id,"created_at":t["created_at"],"updated_at":t["updated_at"],
                "archived_at":if trash { t["trashed_at"].as_str().or(t["updated_at"].as_str()) } else { None },
                "rev":1,"number":number,"title":title,"body":Some(&body).filter(|b| !b.trim().is_empty()),
                "creator_id":creator,"assignee_id":assignee,"project_id":project,"status":status,"priority":priority,
                "scope":"workspace","side":side,"stand":stand,"review_required":false,"due_on":t["due_on"],
                "planned_on":t["planned_on"],"expires_at":if status == "backlog" { Some(expires) } else { None },"position":0,
            });
            self.push("task", t, id, "issues", object("issue", id), row);
            for label in tags {
                let row = json!({"issue_id":id,"label_id":label});
                let target = object("issue", id);
                self.push(
                    "task#labels",
                    t,
                    format!("{id}/{label}"),
                    "issue_labels",
                    target,
                    row,
                );
            }
            if !parts.is_empty() {
                let author = uuid(t, "answer_by")
                    .or(uuid(t, "asked_by"))
                    .filter(|a| self.owners.contains_key(a))
                    .unwrap_or(creator);
                let note = derived(self.workspace, "task-notes", &id.to_string());
                let row = json!({"id":note,"created_at":t["updated_at"],"updated_at":t["updated_at"],"rev":1,"issue_id":id,
                    "author_id":author,"body":parts.join("\n\n")});
                self.push(
                    "task#notes",
                    t,
                    id,
                    "comments",
                    object("comment", note),
                    row,
                );
            }
        }
        // Drafts have no number in v2 until somebody accepts them. Their old ones stay reserved.
        self.report.next_issue_number =
            u32::try_from(numbers + 1).map_err(|_| "the issue numbers are used up".to_owned())?;
        if !drafts.is_empty() {
            self.report.notes.insert(
                "drafts became proposals without a number".into(),
                drafts.len() as u64,
            );
        }

        for (issue, rows) in comments {
            for c in rows {
                let id = key(c)?;
                if !issues.contains(&issue) || !self.known("comment", c, &["author_id"]) {
                    self.report
                        .skip("comment", "comments on rows that were not imported");
                    continue;
                }
                let row = json!({"id":id,"created_at":c["created_at"],"updated_at":c["created_at"],"rev":1,"issue_id":issue,
                    "author_id":c["author_id"],"body":comment(c)});
                self.push("comment", c, id, "comments", object("comment", id), row);
                self.resolved(c, id, issue);
            }
        }
        self.imported.extend(&issues);
        self.links(&issues)
    }

    fn links(&mut self, issues: &HashSet<Id>) -> Result<(), String> {
        let mut blocks: HashMap<Id, Vec<Id>> = HashMap::new();
        let mut related = HashSet::new();
        for l in self.source.rows("task_link") {
            let id = key(l)?;
            let (Some(mut from), Some(mut to)) = (uuid(l, "from_id"), uuid(l, "to_id")) else {
                continue;
            };
            if !issues.contains(&from) || !issues.contains(&to) {
                self.report.skip("task_link", "links that touch a draft");
                continue;
            }
            if l["kind"] == "relates" {
                if from > to {
                    std::mem::swap(&mut from, &mut to);
                }
                if !related.insert((from, to)) {
                    self.report
                        .skip("task_link", "the same relation in both directions");
                    continue;
                }
            } else {
                // `from` may not be reachable from `to`, v2 rejects circular blockers.
                let mut stack = vec![to];
                let mut seen = HashSet::new();
                let mut circular = false;
                while let Some(x) = stack.pop() {
                    circular |= x == from;
                    if seen.insert(x) {
                        stack.extend(blocks.get(&x).into_iter().flatten());
                    }
                }
                if circular {
                    self.report.skip("task_link", "blockers that form a circle");
                    continue;
                }
                blocks.entry(from).or_default().push(to);
            }
            let row = json!({"id":id,"created_at":l["created_at"],"from_id":from,"to_id":to,"relation":l["kind"]});
            let target = object("issue_relation", id);
            self.push("task_link", l, id, "issue_relations", target, row);
        }
        Ok(())
    }

    /// Contacts come last, because their next step is a task that is an issue by now.
    fn contacts(&mut self) -> Result<(), String> {
        let issues: HashMap<Id, (Value, bool)> = self
            .items
            .iter()
            .filter(|i| i.table == "issues")
            .filter_map(|i| {
                let live = i.row["archived_at"].is_null();
                Some((uuid(&i.row, "id")?, (i.row["number"].clone(), live)))
            })
            .collect();
        let mut kept = HashSet::new();
        for c in self.source.rows("crm_contact") {
            let id = key(c)?;
            let creator = uuid(c, "created_by")
                .filter(|a| self.owners.contains_key(a))
                .unwrap_or(self.lead);
            let owner = uuid(c, "owner_id").filter(|a| self.owners.contains_key(a));
            let task = uuid(c, "next_task_id");
            let next = task.filter(|t| issues.get(t).is_some_and(|(_, live)| *live));
            if task.is_some() && next.is_none() {
                self.report
                    .note("next steps that are drafts or in the trash are not carried over");
            }
            let stage = match c["stage"].as_str() {
                Some("lead") => "lead",
                Some("contacted" | "meeting") => "talking",
                Some("proposal") => "offer",
                Some("won") => "won",
                Some("lost") => "lost",
                _ => {
                    self.report
                        .block("crm_contact", &id.to_string(), "its stage is unknown");
                    continue;
                }
            };
            kept.insert(id);
            // What a contact in v2 has no field for, or no room, opens its timeline instead.
            let mut parts = vec![];
            let mut fit = |field: &str, label: &str, most: usize| {
                let full = text(c, field)?.trim();
                if full.chars().count() <= most {
                    return Some(full.to_owned());
                }
                self.report.note(
                    "contact fields that are too long were cut, the full text opens the timeline",
                );
                parts.push(format!("{label}: {full}"));
                Some(cut(full, most).trim_end().to_owned())
            };
            let name = fit("name", "Name", 180);
            let company = fit("company", "Company", 160);
            let email = fit("email", "Email", 254);
            let phone = fit("phone", "Phone", 60);
            let name = name.unwrap_or_else(|| {
                self.report
                    .note("contacts without a name are called by their company, address or number");
                let other = [&company, &email, &phone].into_iter().flatten().next();
                other.map_or_else(|| "Without a name".into(), |o| cut(o, 180))
            });
            let row = json!({
                "id":id,"created_at":c["created_at"],"updated_at":c["updated_at"],"archived_at":c["archived_at"],"rev":1,
                "project_id":c["project_id"],"creator_id":creator,"owner_id":owner,"next_id":next,"scope":"workspace",
                "stage":stage,"name":name,"company":company,"email":email,"phone":phone,
            });
            let target = object("contact", id);
            self.push("crm_contact", c, id, "contacts", target, row);

            if let Some(role) = text(c, "role") {
                parts.push(format!("Role: {role}"));
            }
            if let Some(cents) = c["value_cents"].as_i64().filter(|v| *v > 0) {
                parts.push(format!("Value: {}.{:02}", cents / 100, cents % 100));
            }
            // Beside a task these two are only what was typed before it existed.
            if next.is_none() {
                let step = [text(c, "next_step"), text(c, "next_step_on")];
                let step: Vec<_> = step.into_iter().flatten().collect();
                if !step.is_empty() {
                    parts.push(format!("Next step: {}", step.join(", ")));
                }
            }
            if let Some(notes) = text(c, "notes") {
                parts.push(notes.to_owned());
            }
            if !parts.is_empty() {
                let note = derived(self.workspace, "contact-notes", &id.to_string());
                let row = json!({"id":note,"created_at":c["created_at"],"updated_at":c["created_at"],"rev":1,"contact_id":id,
                    "author_id":creator,"kind":"note","at":c["created_at"],"text":parts.join("\n\n"),"attendees":[]});
                self.said("crm_contact#notes", c, id, row);
            }
        }
        for n in self.source.rows("crm_interaction") {
            let id = key(n)?;
            let Some(contact) = uuid(n, "contact_id").filter(|c| kept.contains(c)) else {
                self.report.skip(
                    "crm_interaction",
                    "interactions of contacts that were not imported",
                );
                continue;
            };
            let author = uuid(n, "actor_id")
                .filter(|a| self.owners.contains_key(a))
                .unwrap_or(self.lead);
            if !n["meeting_id"].is_null() {
                self.report
                    .note("attendees of recorded meetings are not carried over");
            }
            let mut said: Vec<String> = [text(n, "title"), text(n, "summary")]
                .into_iter()
                .flatten()
                .map(|t| t.trim().to_owned())
                .collect();
            if said.is_empty() {
                self.report
                    .note("interactions without a text are called by their kind");
                let kind = match n["kind"].as_str() {
                    Some("meeting") => "Meeting",
                    Some("call") => "Call",
                    Some("email") => "Email",
                    _ => "Note",
                };
                said.push(kind.into());
            }
            if let Some((number, _)) = uuid(n, "task_id").and_then(|t| issues.get(&t)) {
                said.push(format!("[[Z-{number}]]"));
            }
            let kind = match n["kind"].as_str() {
                Some("meeting" | "call") => "meeting",
                _ => "note",
            };
            let row = json!({"id":id,"created_at":n["created_at"],"updated_at":n["created_at"],"rev":1,"contact_id":contact,
                "author_id":author,"kind":kind,"at":n["occurred_at"],"text":said.join("\n\n"),"attendees":[]});
            self.said("crm_interaction", n, id, row);
        }
        Ok(())
    }
    /// One note, or as many as its text needs. The timeline shows the newest first, so each further
    /// piece is a moment older than the one before it.
    fn said(&mut self, source: &'static str, from: &Value, id: Id, row: Value) {
        let texts = pieces(row["text"].as_str().unwrap_or_default());
        if texts.len() > 1 {
            self.report
                .note("notes longer than 20,000 characters were split");
        }
        for (n, text) in texts.into_iter().enumerate() {
            let mut row = row.clone();
            row["text"] = json!(text);
            let mut name = id.to_string();
            if n > 0 {
                name = format!("{name}#{}", n + 1);
                row["id"] = json!(derived(self.workspace, source, &name));
                if let Some(at) = time(&row, "at") {
                    row["at"] = json!(at - Duration::microseconds(n as i64));
                }
            }
            let Some(note) = uuid(&row, "id") else {
                continue;
            };
            let target = object("contact_note", note);
            self.push(source, from, name, "contact_notes", target, row);
        }
    }

    fn files(&mut self) -> Result<(), String> {
        for f in self.source.rows("file") {
            let id = key(f)?;
            if self.known("file", f, &["created_by"]) {
                self.push("file", f, id, "files", object("file", id), f.clone());
            }
        }
        Ok(())
    }

    /// A page that v1 kept elsewhere, private to its owner, with its only version.
    fn page(&mut self, from: &Value, source: &'static str, p: PageRow) {
        let row = json!({"id":p.id,"rev":1,"slug":p.slug,"owner_id":p.owner,"author_id":p.author,"scope":"private",
            "purpose":"knowledge","title":p.title,"markdown":p.markdown});
        self.push(source, from, p.id, "pages", object("page", p.id), row);
        let id = derived(self.workspace, "page-version", &p.id.to_string());
        let row = json!({"id":id,"page_id":p.id,"rev":1,"title":p.title,"slug":p.slug,"markdown":p.markdown,"author_id":p.author});
        self.push(
            "task#text",
            from,
            id,
            "page_versions",
            object("page", p.id),
            row,
        );
    }

    fn docs(&mut self) -> Result<(), String> {
        let mut versions: HashMap<Id, Vec<&Value>> = HashMap::new();
        for v in self.source.rows("doc_version") {
            if let Some(doc) = uuid(v, "doc_id") {
                versions.entry(doc).or_default().push(v);
            }
        }
        // Names of live pages win over aliases, whatever the order.
        let mut slugs = HashMap::new();
        for d in self.source.rows("doc") {
            let id = key(d)?;
            let old = d["slug"].as_str().unwrap_or_default();
            let new = unique(&mut self.pages, slug(old, true, 120), 120);
            if new != old {
                self.report
                    .note("page names were adapted to the new format");
            }
            slugs.insert(id, new);
        }
        let mut pages = HashSet::new();
        for d in self.source.rows("doc") {
            let id = key(d)?;
            if !self.known("doc", d, &["created_by", "updated_by"]) {
                continue;
            }
            // Nobody stands in for the owner of something private.
            let owner = self.human(uuid(d, "owner_id").or(uuid(d, "created_by")));
            if d["draft"] == true && owner.is_none() {
                let why = "it is private and nobody knows whose it is";
                self.report.block("doc", &id.to_string(), why);
                continue;
            }
            let markdown = compile(d);
            let mut history = versions.remove(&id).unwrap_or_default();
            history.sort_by_key(|v| {
                let id = v["id"].as_str().map(str::to_owned);
                (time(v, "at"), time(v, "created_at"), id)
            });
            if markdown.len() > 256 * 1024 || history.iter().any(|v| compile(v).len() > 256 * 1024)
            {
                self.report
                    .block("doc", &id.to_string(), "its text is larger than 256 KiB");
                continue;
            }
            pages.insert(id);
            self.imported.insert(id);
            let name = slugs[&id].clone();
            let title = title(d, &name);
            let owner = owner.unwrap_or(self.lead);
            // v1 stored the current text as its last version too. It is one version, by whoever wrote it.
            let same = history
                .last()
                .filter(|v| self::title(v, &name) == title && compile(v) == markdown)
                .copied();
            let rev = (history.len() - usize::from(same.is_some())) as i64 + 1;
            let row = json!({
                "id":id,"created_at":d["created_at"],"updated_at":d["updated_at"],"archived_at":d["archived_at"],"rev":rev,
                "slug":name,"project_id":d["project_id"],"owner_id":owner,"author_id":d["updated_by"],
                "scope":if d["draft"] == true { "private" } else { "workspace" },
                "purpose":if d["kind"] == "playbook" { "procedure" } else { "knowledge" },
                "title":title,"markdown":markdown,
            });
            self.push("doc", d, id, "pages", object("page", id), row);
            for (n, v) in history.iter().enumerate() {
                let version = key(v)?;
                if !self.known("doc_version", v, &["actor_id"]) {
                    continue;
                }
                let last = n + 1 == history.len();
                if last && same.is_some() {
                    self.report.skip(
                        "doc_version",
                        "last versions that are the current text of their page",
                    );
                    // Not written. The archive compares the row with what the page says instead.
                    let says = json!({"created_at":v["at"],"page_id":id,"title":title,"markdown":markdown,"author_id":v["actor_id"]});
                    self.push("doc_version", v, version, "", object("page", id), says);
                    continue;
                }
                let (was, text) = (self::title(v, &name), compile(v));
                let public = was == title && text == markdown;
                let mut row = json!({"id":version,"created_at":v["at"],"page_id":id,"rev":n + 1,"title":was,
                    "slug":name,"markdown":text,"author_id":v["actor_id"]});
                self.audience(d, &mut row, public, "old versions");
                self.push(
                    "doc_version",
                    v,
                    version,
                    "page_versions",
                    object("page", id),
                    row,
                );
            }
            let current = derived(self.workspace, "page-version", &id.to_string());
            let (since, author) = same
                .filter(|v| uuid(v, "actor_id").is_some_and(|a| self.owners.contains_key(&a)))
                .map_or((&d["updated_at"], &d["updated_by"]), |v| {
                    (&v["at"], &v["actor_id"])
                });
            let row = json!({"id":current,"created_at":since,"page_id":id,"rev":rev,"title":title,"slug":name,
                "markdown":markdown,"author_id":author});
            self.push(
                "doc#current",
                d,
                id,
                "page_versions",
                object("page", id),
                row,
            );
            for alias in list(d, "aliases") {
                let alias = slug(alias, true, 120);
                if self.pages.insert(alias.clone()) {
                    let entry = derived(self.workspace, "page-alias", &alias);
                    let mut row = json!({"id":entry,"slug":alias,"page_id":id});
                    self.audience(d, &mut row, false, "further names");
                    self.push(
                        "doc#aliases",
                        d,
                        entry,
                        "page_aliases",
                        object("page", id),
                        row,
                    );
                }
            }
            self.placed(d, id);
        }
        for _ in versions.values().flatten() {
            self.report
                .skip("doc_version", "versions of pages that were not imported");
        }
        self.suggestions(&pages)?;
        self.facts(&pages)
    }

    /// v1 let pages begin as drafts, and nothing proves which old texts and names were ever published.
    /// Others read what the page says in public now, the rest stays with its owner. Migration 0009 does
    /// the same for earlier imports. A page that is still a draft gives all its rows its own audience.
    fn audience(&mut self, doc: &Value, row: &mut Value, public: bool, what: &str) {
        if doc["draft"] == true || public {
            return;
        }
        row["scope"] = "private".into();
        row["audience_verified"] = false.into();
        self.report
            .note(&format!("{what} that only the owner of their page reads"));
    }

    /// v1 showed the accepted facts of a page, old ones too, to every member and agent who opened it, and
    /// had no mark for one person on a fact. So each has the audience of its page here, and the facts of a
    /// draft stay with the owner of the page.
    fn facts(&mut self, pages: &HashSet<Id>) -> Result<(), String> {
        let rows = self.source.rows("doc_entry");
        let accepted: HashMap<Id, &Value> = rows
            .iter()
            .filter(|e| {
                e["review_state"] == "accepted"
                    && uuid(e, "doc_id").is_some_and(|d| pages.contains(&d))
            })
            .filter_map(|e| Some((uuid(e, "id")?, e)))
            .collect();
        // v2 lets a fact replace one other. The latest predecessor keeps the link.
        let mut latest: HashMap<Id, (Time, Id)> = HashMap::new();
        for (id, e) in &accepted {
            if let (Some(next), Some(at)) = (uuid(e, "superseded_by_id"), time(e, "at"))
                && accepted
                    .get(&next)
                    .is_some_and(|n| n["doc_id"] == e["doc_id"])
            {
                let entry = latest.entry(next).or_insert((at, *id));
                *entry = (*entry).max((at, *id));
            }
        }
        for e in rows {
            let id = key(e)?;
            if !accepted.contains_key(&id) {
                self.report.skip(
                    "doc_entry",
                    "facts that were never accepted or whose page is missing",
                );
                continue;
            }
            if !self.known("doc_entry", e, &["actor_id"]) {
                continue;
            }
            let page = uuid(e, "doc_id").ok_or("a fact has no page")?;
            let from = time(e, "at").ok_or("a fact has no date")?;
            let next = uuid(e, "superseded_by_id");
            let successor = next.and_then(|n| accepted.get(&n));
            let until = successor
                .and_then(|n| time(n, "at"))
                .map(|t| t.max(from + Duration::microseconds(1)));
            if next.is_some() && successor.is_none() {
                self.report
                    .note("facts whose replacement was not accepted stay valid");
            }
            let linked = next.filter(|n| latest.get(n).is_some_and(|(_, last)| *last == id));
            if until.is_some() && linked.is_none() {
                self.report
                    .note("facts that ended without a link to their replacement");
            }
            let origin: Vec<String> = [
                ("Source", text(e, "source")),
                ("Reference", text(e, "source_ref")),
                ("Quote", text(e, "quote")),
                ("Said by", text(e, "said_by")),
            ]
            .into_iter()
            .filter_map(|(name, v)| Some(format!("{name}: {}", v?)))
            .collect();
            let mut body = e["text"].as_str().unwrap_or_default().to_owned();
            if !origin.is_empty() {
                body = format!("{body}\n\n{}", origin.join("\n"));
            }
            let row = json!({"id":id,"created_at":e["created_at"],"updated_at":e["created_at"],"rev":1,"page_id":page,
                "author_id":e["actor_id"],"text":body,"kind":e["kind"],"source_ref":object("page",page),"valid_from":from,
                "valid_until":until,"superseded_by":linked});
            self.push("doc_entry", e, id, "memory_facts", object("fact", id), row);
        }
        Ok(())
    }

    /// Without `keys` nothing is opened. The rows then only serve to be compared.
    fn keys(&mut self, identity: Id, keys: Option<Keys<'_>>) -> Result<(), String> {
        let compared = keys.is_none();
        let (kek, previous) = keys.map_or((None, None), |k| (k.current, k.previous));
        let groups: HashMap<&str, Vec<Id>> = self
            .source
            .rows("key_group")
            .iter()
            .filter_map(|g| {
                let members = list(g, "members").filter_map(|m| m.parse().ok()).collect();
                Some((g["id"].as_str()?, members))
            })
            .collect();
        let roles: Vec<(Id, String)> = self
            .source
            .rows("actor")
            .iter()
            .filter(|a| a["kind"] == "human")
            .filter_map(|a| Some((uuid(a, "id")?, text(a, "role")?.to_owned())))
            .collect();
        let mut taken = HashSet::new();
        let mut bundles = HashSet::new();
        for b in self.source.rows("key_bundle") {
            let id = key(b)?;
            if !self.known("key_bundle", b, &["owner_id"]) {
                continue;
            }
            bundles.insert(id);
            let owner = uuid(b, "owner_id").ok_or("a key bundle has no owner")?;
            let person = self.human(Some(owner));
            let approver = person.unwrap_or(self.lead);
            // A collection belongs to a person. The agent that made it goes on writing.
            let holder = person.filter(|p| self.enabled.contains(p)).unwrap_or(owner);
            // Who could reach a bundle before may see its names now. Access is requested anew.
            let mut visible: BTreeSet<Id> =
                list(b, "standing").filter_map(|m| m.parse().ok()).collect();
            for group in list(b, "groups") {
                visible.extend(groups.get(group).into_iter().flatten());
            }
            for role in list(b, "roles") {
                visible.extend(roles.iter().filter(|(_, r)| r == role).map(|(id, _)| *id));
            }
            visible.retain(|a| self.enabled.contains(a) && *a != owner);
            let old = b["name"].as_str().unwrap_or_default();
            let name = unique(&mut taken, slug(old, false, 120), 120);
            if name != old {
                self.report
                    .note("key collections were renamed to fit the new format");
            }
            let mut purpose = b["purpose"].as_str().unwrap_or_default().to_owned();
            if let Some(url) = text(b, "rotation_url") {
                purpose = format!("{purpose}\nRotate at {url}");
            }
            let row = json!({"id":id,"created_at":b["created_at"],"updated_at":b["created_at"],"archived_at":b["archived_at"],
                "rev":1,"slug":name,"owner_id":holder,"purpose":purpose,"visible_to":visible,"writers":[owner],"approvers":[approver]});
            let target = object("key_collection", id);
            self.push("key_bundle", b, id, "key_collections", target, row);
        }

        let mut names: BTreeMap<(Id, String), Vec<&Value>> = BTreeMap::new();
        for v in self.source.rows("key_version") {
            match (uuid(v, "bundle_id"), v["name"].as_str()) {
                (Some(b), Some(name)) if bundles.contains(&b) => {
                    names.entry((b, name.to_owned())).or_default().push(v);
                }
                _ => self
                    .report
                    .skip("key_version", "keys whose bundle was not imported"),
            }
        }
        let root = kek.map(|k| VaultRoot::new(1, *k));
        for ((bundle, name), versions) in names {
            let id = derived(self.workspace, "secret", &format!("{bundle}/{name}"));
            if format!("x/{name}").parse::<KeyName>().is_err() {
                self.report.block(
                    "key_version",
                    &bundle.to_string(),
                    "a key name does not fit",
                );
                continue;
            }
            let newest = versions.iter().filter_map(|v| v["version"].as_i64()).max();
            let last = versions.iter().filter_map(|v| time(v, "created_at")).max();
            let first = versions.iter().filter_map(|v| time(v, "created_at")).min();
            // The head is part of the fingerprint, so a rotation in v1 is noticed.
            let from = json!([bundle, name, newest]);
            let row = json!({"id":id,"created_at":first,"updated_at":last,"rev":1,"collection_id":bundle,"name":name,"current_version":newest});
            self.push(
                "key_version#names",
                &from,
                id,
                "secrets",
                object("secret", id),
                row,
            );
            for v in versions {
                let source = key(v)?;
                if compared {
                    let target = object("secret", id);
                    self.push("key_version", v, source, "", target, Value::Null);
                    continue;
                }
                let number = v["version"].as_i64().unwrap_or(0);
                let opened = match (kek, i32::try_from(number)) {
                    (Some(kek), Ok(n)) => unseal_v1(
                        kek,
                        previous,
                        identity,
                        bundle,
                        &name,
                        n,
                        v["wrapped"].as_str().unwrap_or_default(),
                        v["ciphertext"].as_str().unwrap_or_default(),
                    )
                    .ok(),
                    _ => None,
                };
                let (Some(value), Some(root)) = (opened, &root) else {
                    self.report.unreadable_key_versions += 1;
                    continue;
                };
                let binding = Binding {
                    workspace: self.workspace,
                    collection: bundle,
                    object: id,
                    name: &name,
                    version: number,
                };
                let sealed = seal(root, &binding, &value).map_err(code("sealing a key"))?;
                self.report.verified_key_versions += 1;
                let bytes = |b: &[u8]| format!("\\x{}", hex::encode(b));
                let row = json!({"id":source,"created_at":v["created_at"],"secret_id":id,"version":number,"key_epoch":sealed.epoch,
                    "salt":bytes(&sealed.salt),"wrapping_nonce":bytes(&sealed.wrapping_nonce),"wrapped_dek":bytes(&sealed.wrapped_dek),
                    "data_nonce":bytes(&sealed.data_nonce),"ciphertext":bytes(&sealed.ciphertext)});
                let target = object("secret", id);
                self.push("key_version", v, source, "secret_versions", target, row);
            }
        }
        if self.report.unreadable_key_versions > 0 {
            let reason = if kek.is_none() {
                "stored keys need the v1 key encryption key"
            } else {
                "some stored keys cannot be opened with the given key encryption keys"
            };
            self.report.block("key_version", "", reason);
        }
        Ok(())
    }
}
struct PageRow {
    id: Id,
    slug: String,
    title: String,
    markdown: String,
    owner: Id,
    author: Id,
}

/// The text with what its v1 kind and suggested fields said.
fn comment(c: &Value) -> String {
    let mut body = c["body"].as_str().unwrap_or_default().to_owned();
    let patch = &c["patch"];
    for (field, name) in [("title", "Title"), ("body", "Text"), ("side", "Side")] {
        if let Some(value) = text(patch, field) {
            body = format!("{body}\n\n{name}: {value}");
        }
    }
    match c["kind"].as_str() {
        Some("blocker") => format!("**Blocker**\n{body}"),
        Some("suggestion") => format!("**Suggestion**\n{body}"),
        Some("answer") => format!("**Answer**\n{body}"),
        _ => body,
    }
}
/// v1 split a page into three texts. v2 has one.
fn compile(d: &Value) -> String {
    let (stand, body, notes) = (
        text(d, "stand_md"),
        text(d, "body_md"),
        text(d, "agent_notes"),
    );
    let mut out = match (stand, body) {
        (Some(s), Some(b)) => format!("{}\n\n## Details\n\n{b}", s.trim_end()),
        (Some(one), None) | (None, Some(one)) => one.to_owned(),
        (None, None) => String::new(),
    };
    if let Some(notes) = notes {
        if !out.is_empty() {
            out = format!("{}\n\n", out.trim_end());
        }
        out.push_str(&format!("## Agent notes\n\n{notes}"));
    }
    out
}
fn title(d: &Value, fallback: &str) -> String {
    text(d, "title").map_or_else(|| fallback.to_owned(), |t| cut(t.trim(), 180))
}

/// Import a v1 database. A dry run needs no target. Without blockers a real run commits once and
/// sets `applied`. With blockers it returns the same report and writes nothing.
pub async fn migrate_v1(
    source_dsn: &str,
    target_pool: Option<&PgPool>,
    dry_run: bool,
    kek: Option<[u8; 32]>,
    prev_kek: Option<[u8; 32]>,
) -> Result<MigrationReport, String> {
    run(source_dsn, target_pool, dry_run, kek, prev_kek, false).await
}

/// Only the contacts of a v1 database, into a workspace that an earlier import already filled.
/// Whatever else changed in v1 since does not stop it. A contact it brought over once is never
/// touched again, so it can run as often as anybody likes.
pub async fn migrate_v1_contacts(
    source_dsn: &str,
    target_pool: Option<&PgPool>,
    dry_run: bool,
) -> Result<MigrationReport, String> {
    run(source_dsn, target_pool, dry_run, None, None, true).await
}

async fn run(
    source_dsn: &str,
    target_pool: Option<&PgPool>,
    dry_run: bool,
    kek: Option<[u8; 32]>,
    prev_kek: Option<[u8; 32]>,
    contacts_only: bool,
) -> Result<MigrationReport, String> {
    let kek = kek.map(zeroize::Zeroizing::new);
    let previous = prev_kek.map(zeroize::Zeroizing::new);
    if !dry_run && target_pool.is_none() {
        return Err("applying the import needs a target database".into());
    }
    let mut connection = connect(source_dsn).await?;
    let mut snapshot = open(&mut connection).await?;
    let mut report = MigrationReport {
        dry_run,
        ..MigrationReport::default()
    };
    let source = read(&mut snapshot, &mut report).await?;
    let keys = Keys {
        current: kek.as_deref(),
        previous: previous.as_deref(),
    };
    let Mapped { items, plan, lead } = map(&source, &mut report, Some(keys), contacts_only)?;
    let workspace = report.workspace;
    report.rest.workspace = Some(workspace);
    report.rest.dry_run = dry_run;
    // Contacts may follow from a newer v1 at any time. They say nothing about the copy of the rest.
    if !contacts_only {
        report.rest.copy = Some(rest::copy(&mut snapshot, &source).await?);
    }

    if let (false, true, Some(pool)) = (dry_run, report.blockers.is_empty(), target_pool) {
        apply(
            pool,
            &mut snapshot,
            &mut report,
            lead,
            items,
            plan,
            contacts_only,
        )
        .await?;
        return Ok(report);
    }
    plan.outline(&mut report.rest);
    match target_pool {
        Some(pool) => {
            let what = "reading earlier imports";
            let mut tx = pool.begin().await.map_err(|e| fail(what, &e))?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ,READ ONLY")
                .execute(&mut *tx)
                .await
                .map_err(|e| fail(what, &e))?;
            scope_tx(&mut tx, workspace, None)
                .await
                .map_err(code(what))?;
            compare(&mut tx, &mut report, items, contacts_only).await?;
        }
        None => {
            for item in items.iter().filter(|i| !i.table.is_empty()) {
                report
                    .tables
                    .entry(item.source.into())
                    .or_default()
                    .imported += 1;
            }
        }
    }
    Ok(report)
}

async fn connect(dsn: &str) -> Result<PgConnection, String> {
    let options = PgConnectOptions::from_str(dsn)
        .map_err(|_| "the v1 connection string is not valid".to_owned())?
        .application_name("zack-migrate-v1")
        .disable_statement_logging();
    PgConnection::connect_with(&options)
        .await
        .map_err(|e| fail("connecting to the v1 database", &e))
}
/// One read-only snapshot for the whole run.
async fn open(connection: &mut PgConnection) -> Result<crate::Tx<'_>, String> {
    let what = "opening the v1 snapshot";
    let mut snapshot = connection.begin().await.map_err(|e| fail(what, &e))?;
    for sql in [
        "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ,READ ONLY",
        "SET LOCAL TIME ZONE 'UTC'",
    ] {
        sqlx::query(sql)
            .execute(&mut *snapshot)
            .await
            .map_err(|e| fail(what, &e))?;
    }
    Ok(snapshot)
}

struct Keys<'a> {
    current: Option<&'a [u8; 32]>,
    previous: Option<&'a [u8; 32]>,
}
struct Mapped<'a> {
    items: Vec<Item>,
    plan: rest::Plan<'a>,
    lead: Id,
}
/// Every v1 row in its v2 form. Without `keys` the stored keys stay closed.
fn map<'a>(
    source: &'a Source,
    report: &mut MigrationReport,
    keys: Option<Keys<'_>>,
    contacts_only: bool,
) -> Result<Mapped<'a>, String> {
    let workspace = source
        .rows("key_workspace")
        .first()
        .and_then(|w| uuid(w, "identity"))
        .ok_or("the v1 database has no workspace identity")?;
    report.workspace = workspace;
    report.source_instance = workspace.to_string();
    let mut mapper = Mapper {
        source,
        report,
        workspace,
        items: vec![],
        owners: HashMap::new(),
        lead: Id::nil(),
        enabled: HashSet::new(),
        handles: HashMap::new(),
        products: HashSet::new(),
        labels: HashMap::new(),
        pages: HashSet::new(),
        imported: HashSet::new(),
        drafts: HashMap::new(),
        extras: vec![],
    };
    mapper.actors()?;
    mapper.projects()?;
    // Pages reserve their names before a long draft may ask for one.
    mapper.docs()?;
    mapper.tasks()?;
    if contacts_only {
        // The rest was only read to know what the contacts refer to.
        let report = &mut *mapper.report;
        report.excluded.clear();
        report.notes.clear();
        report.blockers.clear();
        report.next_issue_number = 0;
        report.tables.retain(|name, _| of_contacts(name));
    } else {
        mapper.requests()?;
        mapper.files()?;
        mapper.keys(workspace, keys)?;
    }
    mapper.contacts()?;
    let mut archive = archive::plan(&mapper, source);
    if contacts_only {
        archive.keep_contacts();
        mapper.items.retain(|i| of_contacts(i.source));
        mapper.extras.clear();
    }
    mapper.report.notes.extend(archive.columns());
    Ok(Mapped {
        lead: mapper.lead,
        items: mapper.items,
        plan: rest::Plan {
            extras: mapper.extras,
            archive,
        },
    })
}

/// Is this one of the v1 tables, or a part of one, that become contacts and their notes?
fn of_contacts(source: &str) -> bool {
    source.starts_with("crm_")
}

/// A key that v1 rotated after its import.
struct Rotation {
    item: Item,
    secret: Id,
    from: i64,
    to: i64,
}

/// Sort the rows into new, known and conflicting ones. An applying run calls this under the lock of
/// the target workspace, so a second import that waited sees everything the first one wrote.
async fn compare(
    tx: &mut crate::Tx<'_>,
    report: &mut MigrationReport,
    items: Vec<Item>,
    contacts_only: bool,
) -> Result<(Vec<Item>, Vec<Rotation>), String> {
    let known: Vec<(String, String, Vec<u8>)> = sqlx::query_as(
        "SELECT source_table,source_id,digest FROM migration_map WHERE workspace_id=$1 AND source_instance=$2",
    )
    .bind(report.workspace)
    .bind(&report.source_instance)
    .fetch_all(&mut **tx)
    .await
    .map_err(|e| fail("reading earlier imports", &e))?;
    let known: HashMap<(String, String), Vec<u8>> =
        known.into_iter().map(|(t, id, d)| ((t, id), d)).collect();
    let (mut fresh, mut rotations) = (vec![], vec![]);
    for item in items {
        let earlier = known.get(&(item.source.to_owned(), item.id.clone()));
        // A note that grew in v1 after it arrived does not send its new end alone.
        let earlier = earlier.or_else(|| {
            let (first, _) = item.id.split_once('#')?;
            known.get(&(item.source.to_owned(), first.to_owned()))
        });
        let entry = report.tables.entry(item.source.into()).or_default();
        match earlier {
            // Counted as skipped already.
            None if item.table.is_empty() => fresh.push(item),
            Some(digest) if item.table.is_empty() && digest[..] == item.digest => {}
            None => {
                entry.imported += 1;
                fresh.push(item);
            }
            Some(digest) if digest[..] == item.digest => entry.unchanged += 1,
            Some(_) if item.table == "secrets" => {
                match rotation(tx, report.workspace, &item).await? {
                    Head::Same => entry.unchanged += 1,
                    Head::Moved { secret, from, to } => {
                        entry.imported += 1;
                        rotations.push(Rotation {
                            item,
                            secret,
                            from,
                            to,
                        });
                    }
                    Head::Conflict => {
                        report.block(item.source, &item.id, "the key was changed in v1 and in v2");
                    }
                }
            }
            // Contacts are worked on in v2 from the day they arrive. Theirs is the newer row.
            Some(_) if matches!(item.table, "contacts" | "contact_notes") => {
                entry.unchanged += 1;
                report.note("contacts that changed in v1 after their import keep what v2 has");
            }
            // Somebody may have worked on the v2 record since, so it is not overwritten.
            Some(_) => report.block(item.source, &item.id, "it changed in v1 after its import"),
        }
    }
    if contacts_only {
        fit(tx, report, &mut fresh).await?;
    }
    Ok((fresh, rotations))
}

/// Contacts that arrive alone refer to what is in v2 by now, not to what v1 still says.
async fn fit(
    tx: &mut crate::Tx<'_>,
    report: &mut MigrationReport,
    fresh: &mut Vec<Item>,
) -> Result<(), String> {
    let mut held: HashMap<&str, HashSet<Id>> = HashMap::new();
    for (name, sql) in [
        ("actor", "SELECT id FROM actors WHERE workspace_id=$1"),
        ("project", "SELECT id FROM projects WHERE workspace_id=$1"),
        (
            "issue",
            "SELECT id FROM issues WHERE workspace_id=$1 AND archived_at IS NULL AND scope='workspace'",
        ),
        ("contact", "SELECT id FROM contacts WHERE workspace_id=$1"),
    ] {
        let ids: Vec<Id> = sqlx::query_scalar(sql)
            .bind(report.workspace)
            .fetch_all(&mut **tx)
            .await
            .map_err(|e| fail("reading what the contacts refer to", &e))?;
        held.insert(name, ids.into_iter().collect());
    }
    // Contacts stand before their notes.
    let mut kept = Vec::with_capacity(fresh.len());
    for mut item in fresh.drain(..) {
        let has = |row: &Value, kind: &str, field: &str| {
            uuid(row, field).is_some_and(|id| held[kind].contains(&id))
        };
        let missing = if item.table == "contacts" {
            [("project", "project_id"), ("actor", "creator_id")]
        } else {
            [("contact", "contact_id"), ("actor", "author_id")]
        }
        .into_iter()
        .find(|(kind, field)| !has(&item.row, kind, field));
        if let Some((kind, _)) = missing {
            let why = format!("its {kind} is not in this workspace");
            report.block(item.source, &item.id, &why);
            continue;
        }
        for (kind, field, reason) in [
            (
                "actor",
                "owner_id",
                "owners that v2 does not know were left out",
            ),
            (
                "issue",
                "next_id",
                "next steps that v2 does not have were left out",
            ),
        ] {
            if !item.row[field].is_null() && !has(&item.row, kind, field) {
                item.row[field] = Value::Null;
                report.note(reason);
            }
        }
        if item.table == "contacts"
            && let Some(id) = uuid(&item.row, "id")
        {
            held.entry("contact").or_default().insert(id);
        }
        kept.push(item);
    }
    *fresh = kept;
    Ok(())
}

enum Head {
    /// Only the fingerprint differs, because an older importer left the version out of it.
    Same,
    Moved {
        secret: Id,
        from: i64,
        to: i64,
    },
    Conflict,
}
/// Compare the v1 head with the newest version that was imported and with the one v2 uses now.
async fn rotation(tx: &mut crate::Tx<'_>, workspace: Id, item: &Item) -> Result<Head, String> {
    let Ref::Object { id: secret, .. } = item.target else {
        return Ok(Head::Conflict);
    };
    let (current, imported): (Option<i64>, Option<i64>) = sqlx::query_as(
        "SELECT (SELECT current_version FROM secrets WHERE workspace_id=$1 AND id=$2 AND archived_at IS NULL),
                (SELECT max(v.version) FROM secret_versions v JOIN migration_map m ON m.workspace_id=v.workspace_id
                   AND m.source_table='key_version' AND m.source_id=v.id::text WHERE v.workspace_id=$1 AND v.secret_id=$2)",
    )
    .bind(workspace)
    .bind(secret)
    .fetch_one(&mut **tx)
    .await
    .map_err(|e| fail("comparing key versions", &e))?;
    Ok(
        match (current, imported, item.row["current_version"].as_i64()) {
            (_, Some(before), Some(now)) if before == now => Head::Same,
            (Some(current), Some(before), Some(now)) if current == before && now > before => {
                Head::Moved {
                    secret,
                    from: before,
                    to: now,
                }
            }
            _ => Head::Conflict,
        },
    )
}
/// Move the head as `key.set` would: whoever still leased the old version has to ask again.
async fn rotate(
    tx: &mut crate::Tx<'_>,
    report: &MigrationReport,
    r: &Rotation,
) -> Result<(), sqlx::Error> {
    let moved = sqlx::query(
        "UPDATE secrets SET current_version=$3,rev=rev+1,updated_at=clock_timestamp()
         WHERE workspace_id=$1 AND id=$2 AND current_version=$4",
    )
    .bind(report.workspace)
    .bind(r.secret)
    .bind(r.to)
    .bind(r.from)
    .execute(&mut **tx)
    .await?;
    if moved.rows_affected() != 1 {
        return Err(sqlx::Error::RowNotFound);
    }
    sqlx::query(
        "UPDATE key_leases l SET state='revoked',revoked_at=clock_timestamp(),updated_at=clock_timestamp(),rev=l.rev+1
         FROM secrets s JOIN key_collections c ON c.workspace_id=s.workspace_id AND c.id=s.collection_id
         WHERE l.workspace_id=$1 AND l.state='active' AND l.revoked_at IS NULL AND s.workspace_id=$1 AND s.id=$2
           AND l.refs @> jsonb_build_array(jsonb_build_object('ref',c.slug||'/'||s.name,'version',$3::text))",
    )
    .bind(report.workspace)
    .bind(r.secret)
    .bind(r.from.to_string())
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE migration_map SET digest=$5,imported_at=now()
         WHERE workspace_id=$1 AND source_instance=$2 AND source_table=$3 AND source_id=$4",
    )
    .bind(report.workspace)
    .bind(&report.source_instance)
    .bind(r.item.source)
    .bind(&r.item.id)
    .bind(r.item.digest.as_slice())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn apply(
    pool: &PgPool,
    snapshot: &mut PgConnection,
    report: &mut MigrationReport,
    lead: Id,
    items: Vec<Item>,
    plan: rest::Plan<'_>,
    contacts_only: bool,
) -> Result<(), String> {
    let workspace = report.workspace;
    let begin = |e: sqlx::Error| fail("preparing the workspace", &e);
    let mut tx = pool.begin().await.map_err(begin)?;
    scope_tx(&mut tx, workspace, None)
        .await
        .map_err(code("preparing the workspace"))?;
    let taken: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT FROM workspaces WHERE slug='zack' AND id<>$1)")
            .bind(workspace)
            .fetch_one(&mut *tx)
            .await
            .map_err(begin)?;
    let name = if taken {
        format!("zack-{}", &workspace.simple().to_string()[..8])
    } else {
        "zack".into()
    };
    sqlx::query("INSERT INTO workspaces(id,slug) VALUES($1,$2) ON CONFLICT(id) DO NOTHING")
        .bind(workspace)
        .bind(name)
        .execute(&mut *tx)
        .await
        .map_err(begin)?;
    // Held to the end, so nothing else allocates numbers or reads half an import.
    sqlx::query(
        "UPDATE workspaces SET next_issue_number=greatest(next_issue_number,$2) WHERE id=$1",
    )
    .bind(workspace)
    .bind(i64::from(report.next_issue_number))
    .execute(&mut *tx)
    .await
    .map_err(begin)?;

    let (items, rotations) = compare(&mut tx, report, items, contacts_only).await?;
    if let Some(copy) = &report.rest.copy {
        let other = rest::another_copy(&mut tx, workspace, copy, &[rest::REPAIR]).await?;
        report.blockers.extend(other);
    }
    if !report.blockers.is_empty() {
        return tx.rollback().await.map_err(begin);
    }
    let instance = report.source_instance.clone();
    put(&mut tx, snapshot, workspace, &instance, &items).await?;
    for r in &rotations {
        rotate(&mut tx, report, r)
            .await
            .map_err(|e| fail(&format!("{} {}", r.item.source, r.item.id), &e))?;
    }
    find(&mut tx, workspace, &items).await?;

    rest::fill(&mut tx, snapshot, workspace, plan, &mut report.rest).await?;
    let rows = (items.len() + rotations.len()) as u64 + report.rest.changes();
    if rows == 0 {
        tx.rollback().await.map_err(begin)?;
    } else {
        if let Some(copy) = &report.rest.copy {
            rest::completed(&mut tx, workspace, copy, rest::IMPORT).await?;
        }
        rest::record(&mut tx, workspace, lead, rows).await?;
        tx.commit()
            .await
            .map_err(|e| fail("recording the import", &e))?;
    }
    report.applied = true;
    report.rest.applied = true;
    Ok(())
}

/// Write the rows, each with the entry that makes a second run leave it alone.
async fn put(
    tx: &mut crate::Tx<'_>,
    snapshot: &mut PgConnection,
    workspace: Id,
    instance: &str,
    items: &[Item],
) -> Result<(), String> {
    for item in items {
        let what = format!("{} {}", item.source, item.id);
        let mut row = item.row.clone();
        row["workspace_id"] = json!(workspace);
        if item.table == "files" {
            let data: Vec<u8> = sqlx::query_scalar("SELECT data FROM file WHERE id=$1::uuid")
                .bind(&item.id)
                .fetch_one(&mut *snapshot)
                .await
                .map_err(|e| fail(&what, &e))?;
            if let Some(fields) = row.as_object_mut() {
                fields.remove("sha");
            }
            insert(tx, item.table, &row, Some(data))
                .await
                .map_err(|e| fail(&what, &e))?;
        } else if !item.table.is_empty() {
            insert(tx, item.table, &row, None)
                .await
                .map_err(|e| fail(&what, &e))?;
        }
        remember(tx, workspace, instance, item)
            .await
            .map_err(|e| fail(&what, &e))?;
    }
    Ok(())
}
/// Bring what was written into the search and the graph.
async fn find(tx: &mut crate::Tx<'_>, workspace: Id, items: &[Item]) -> Result<(), String> {
    // Links resolve against everything that came over, so the index is built last.
    let mut told = HashSet::new();
    for item in items {
        let kind = match item.table {
            "actors" => EntityKind::Actor,
            "projects" => EntityKind::Project,
            "issues" => EntityKind::Issue,
            "comments" => EntityKind::Comment,
            "pages" => EntityKind::Page,
            "memory_facts" => EntityKind::Fact,
            "contacts" | "contact_notes" => EntityKind::Contact,
            _ => continue,
        };
        let Ref::Object { mut id, .. } = item.target else {
            continue;
        };
        // A contact is found by its notes and links what they mention. They may arrive after it.
        if kind == EntityKind::Contact {
            id = uuid(&item.row, "contact_id").unwrap_or(id);
            if !told.insert(id) {
                continue;
            }
        }
        match zack_memory::index::refresh(tx, workspace, kind, id).await {
            // Archived records stay out of search.
            Ok(_) | Err(ErrorCode::NotFound) => {}
            Err(e) => {
                return Err(format!("indexing {} {}: {e:?}", wire(&kind), item.id));
            }
        }
    }
    Ok(())
}

/// The entry that makes a second run leave this row alone.
async fn remember(
    tx: &mut crate::Tx<'_>,
    workspace: Id,
    instance: &str,
    item: &Item,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO migration_map(workspace_id,source_instance,source_table,source_id,target_ref,digest) VALUES($1,$2,$3,$4,$5,$6)",
    )
    .bind(workspace)
    .bind(instance)
    .bind(item.source)
    .bind(&item.id)
    .bind(item.target.to_string())
    .bind(item.digest.as_slice())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Column names come from this file, values travel as one JSON document.
async fn insert(
    tx: &mut crate::Tx<'_>,
    table: &str,
    row: &Value,
    data: Option<Vec<u8>>,
) -> Result<(), sqlx::Error> {
    // A null would override the column default, and every such column is nullable anyway.
    let row: Map<String, Value> = row
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let columns = row.keys().cloned().collect::<Vec<_>>().join(",");
    let (extra, value) = if data.is_some() {
        (",data", ",$2")
    } else {
        ("", "")
    };
    let sql = format!(
        "INSERT INTO {table}({columns}{extra}) SELECT {columns}{value} FROM jsonb_populate_record(NULL::{table},$1)"
    );
    let query = sqlx::query(&sql).bind(Value::Object(row));
    match data {
        Some(data) => query.bind(data),
        None => query,
    }
    .execute(&mut **tx)
    .await?;
    Ok(())
}
