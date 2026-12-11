//! The memory side of the `--mock` wiki (`packages/core/src/ops/memory.ts`): Stand, agent
//! notes, Verlauf, agents' suggestions and drafts, playbooks, import batches with review and
//! revert, sleeping projects and the owner's periods. A child of `mock`, on its documents.

use crate::i18n::messages;
use super::{Doc, Mock, conflict, missing, validation};
use crate::api::Result;
use serde_json::{Value, json};

#[derive(Clone, Debug, Default)]
pub(super) struct Fields {
    kind: Option<&'static str>,
    draft: bool,
    fixed: bool,
    stale: bool,
    faded: bool,
    verified_at: Option<String>,
    stand: Option<String>,
    stand_at: Option<String>,
    sources: usize,
    notes: Option<String>,
    playbook: Option<Value>,
}

#[derive(Clone, Debug)]
struct Entry {
    id: String,
    doc: String,
    at: String,
    kind: String,
    text: String,
    source: String,
    quote: Option<String>,
    said_by: Option<String>,
    actor: String,
    agent: bool,
    /// `accepted`, `pending` (waits in an import review), `rejected` or `reverted`.
    state: &'static str,
    import: Option<String>,
    confidence: Option<f64>,
}

#[derive(Clone, Debug)]
struct Suggestion {
    id: String,
    doc: String,
    stand: Option<String>,
    notes: Option<String>,
    body: Option<String>,
    title: Option<String>,
    reason: Option<String>,
    author: String,
    resolved: Option<&'static str>,
    import: Option<String>,
}

#[derive(Clone, Debug)]
struct Batch {
    id: String,
    label: String,
    actor: String,
    at: String,
    event: String,
    reverted: bool,
    /// Pages the batch created as drafts.
    created: Vec<String>,
    tasks: Vec<(i64, String, &'static str)>,
    sidecar: Vec<Value>,
    filed: i64,
    dropped: i64,
}

#[derive(Clone, Debug)]
struct Project {
    slug: String,
    name: String,
    status: Option<String>,
    dormant_at: Option<String>,
}

#[derive(Default)]
pub(super) struct Store {
    fields: std::collections::HashMap<String, Fields>,
    entries: Vec<Entry>,
    suggestions: Vec<Suggestion>,
    batches: Vec<Batch>,
    projects: Vec<Project>,
    periods: (i64, i64, i64),
    runs: Vec<(String, String)>,
    next: usize,
}

const AGENT: &str = "claude-toni";

fn ago(days: i64) -> String {
    (chrono::Utc::now() - chrono::TimeDelta::days(days)).format("%Y-%m-%d %H:%M:%S%.3f+00").to_string()
}

impl Store {
    fn id(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}-{}", self.next)
    }

    fn fields(&mut self, doc: &str) -> &mut Fields {
        self.fields.entry(doc.to_string()).or_default()
    }

    #[allow(clippy::too_many_arguments)]
    fn entry(&mut self, doc: &str, days: i64, kind: &str, text: &str, source: &str, actor: &str, agent: bool) -> String {
        let id = self.id("entry");
        self.entries.push(Entry {
            id: id.clone(),
            doc: doc.into(),
            at: ago(days),
            kind: kind.into(),
            text: text.into(),
            source: source.into(),
            quote: None,
            said_by: None,
            actor: actor.into(),
            agent,
            state: "accepted",
            import: None,
            confidence: None,
        });
        id
    }
}

impl Mock {
    /// The demo's memory: a knowledge page with Stand, notes, Verlauf and an agent's
    /// suggestion, a playbook that is due, an agent's draft, one import batch and a sleeping
    /// project.
    pub(super) fn seed_memory(&mut self) {
        let id = |mock: &Mock, slug: &str| mock.docs.iter().find(|d| d.slug == slug).map(|d| d.id.clone());
        let mut store = Store { periods: (14, 180, 90), ..Store::default() };
        if let Some(doc) = id(self, "farnquadrat-handbuch") {
            *store.fields(&doc) = Fields {
                kind: Some("entity"),
                verified_at: Some(ago(12)),
                stand: Some(messages::desktop_mock_wiki_shelf_status().into()),
                stand_at: Some(ago(6)),
                sources: 2,
                notes: Some(messages::desktop_mock_wiki_label_notes().into()),
                ..Fields::default()
            };
            store.entry(&doc, 9, "decision", messages::desktop_mock_wiki_sorting_decision(), messages::desktop_mock_wiki_team_meeting(), "jonas", false);
            store.entry(&doc, 6, "learning", messages::desktop_mock_wiki_cooling_tip(), "Z-41", AGENT, true);
            store.entry(&doc, 2, "note", messages::desktop_mock_wiki_shelf_reminder(), messages::desktop_mock_wiki_mail_source(), "mara", false);
            let sug = store.id("sug");
            store.suggestions.push(Suggestion {
                id: sug,
                doc: doc.clone(),
                stand: Some(messages::desktop_mock_wiki_labels_printed().into()),
                notes: None,
                body: None,
                title: None,
                reason: Some(messages::desktop_mock_wiki_label_update().into()),
                author: AGENT.into(),
                resolved: None,
                import: None,
            });
        }
        if let Some(doc) = id(self, "release-prozess") {
            *store.fields(&doc) = Fields {
                kind: Some("playbook"),
                stale: true,
                verified_at: Some(ago(120)),
                playbook: Some(json!({
                    "purpose": messages::desktop_mock_wiki_playbook_purpose(),
                    "whenToUse": messages::desktop_mock_wiki_playbook_when(),
                    "requires": [messages::desktop_mock_wiki_changelog(), messages::desktop_mock_wiki_repository_access()],
                    "steps": [
                        { "title": messages::desktop_mock_wiki_write_changelog(), "body": messages::desktop_mock_wiki_changelog_details() },
                        { "title": messages::desktop_mock_wiki_create_tag(), "requiresApproval": true, "dayOffset": 1 },
                        { "title": messages::desktop_mock_wiki_notify_team(), "dayOffset": 1 },
                    ],
                })),
                ..Fields::default()
            };
            store.entry(&doc, 30, "learning", messages::desktop_mock_wiki_tag_after_checks(), "Z-12", "jonas", false);
        }
        if let Some(doc) = id(self, "bereitschaft") {
            store.fields(&doc).draft = true;
            store.entry(&doc, 1, "note", messages::desktop_mock_wiki_phone_list(), "Z-44", AGENT, true);
        }
        if let (Some(handbook), Some(onboarding)) = (id(self, "farnquadrat-handbuch"), id(self, "onboarding")) {
            let batch = store.id("import");
            let event = store.id("import-event");
            for (doc, text, source, confidence) in [
                (&handbook, messages::desktop_mock_wiki_sorting_session(), "meeting:2026-12-08", 0.92),
                (&handbook, messages::desktop_mock_wiki_broken_tile(), "meeting:2026-12-08", 0.81),
                (&onboarding, messages::desktop_mock_wiki_ticket_access(), "meeting:2026-12-08", 0.88),
            ] {
                let id = store.entry(doc, 1, "note", text, source, AGENT, true);
                if let Some(entry) = store.entries.iter_mut().find(|e| e.id == id) {
                    entry.state = "pending";
                    entry.import = Some(batch.clone());
                    entry.confidence = Some(confidence);
                }
            }
            let sug = store.id("sug");
            store.suggestions.push(Suggestion {
                id: sug,
                doc: onboarding.clone(),
                stand: Some(messages::desktop_mock_wiki_access_status().into()),
                notes: None,
                body: None,
                title: None,
                reason: Some("meeting:2026-12-08".into()),
                author: AGENT.into(),
                resolved: None,
                import: Some(batch.clone()),
            });
            store.batches.push(Batch {
                id: batch,
                label: messages::desktop_mock_wiki_import_meeting().into(),
                actor: AGENT.into(),
                at: ago(1),
                event,
                reverted: false,
                created: Vec::new(),
                tasks: vec![(77, messages::desktop_mock_wiki_add_hotline().into(), "draft")],
                sidecar: vec![json!({ "doc": "onboarding", "title": "Onboarding", "text": messages::desktop_mock_wiki_buddy_programme(), "source": "meeting:2026-12-08", "confidence": 0.4 })], // i18n-ignore: fixture document name
                filed: 3,
                dropped: 1,
            });
        }
        store.projects.push(Project {
            slug: "messestand".into(),
            name: messages::desktop_mock_wiki_trade_show().into(),
            status: Some(messages::desktop_mock_wiki_awaiting_confirmation().into()),
            dormant_at: Some(ago(20)),
        });
        self.memory = store;
    }

    /// An agent writes a fact on a page (`doc.remember` with an agent token).
    #[cfg(test)]
    pub fn agent_remembers(&mut self, slug: &str, text: &str, source: &str) {
        let Ok(doc) = self.get(slug).map(|d| d.id.clone()) else { return };
        self.memory.entry(&doc, 0, "note", text, source, AGENT, true);
    }

    /// An agent's change to a published page's Stand waits as a suggestion.
    #[cfg(test)]
    pub fn agent_suggests(&mut self, slug: &str, stand: Option<&str>, body: Option<&str>, reason: &str) -> String {
        let doc = self.get(slug).map(|d| d.id.clone()).unwrap_or_default();
        let id = self.memory.id("sug");
        self.memory.suggestions.push(Suggestion {
            id: id.clone(),
            doc,
            stand: stand.map(Into::into),
            notes: None,
            body: body.map(Into::into),
            title: None,
            reason: Some(reason.into()),
            author: AGENT.into(),
            resolved: None,
            import: None,
        });
        id
    }

    /// The Stand as stored, for tests.
    #[cfg(test)]
    pub fn stand_of(&self, slug: &str) -> Option<String> {
        let doc = self.get(slug).ok()?;
        self.memory.fields.get(&doc.id).and_then(|f| f.stand.clone())
    }

    /// The Verlauf texts a page shows, newest first, for tests.
    #[cfg(test)]
    pub fn verlauf_of(&self, slug: &str) -> Vec<String> {
        let Ok(doc) = self.get(slug) else { return Vec::new() };
        let mut list: Vec<&Entry> = self.memory.entries.iter().filter(|e| e.doc == doc.id && e.state == "accepted").collect();
        list.sort_by(|a, b| b.at.cmp(&a.at));
        list.iter().map(|e| e.text.clone()).collect()
    }

    #[cfg(test)]
    pub fn import_reverted(&self) -> bool {
        self.memory.batches.iter().any(|b| b.reverted)
    }

    /// `doc.get`'s memory half for `doc`.
    pub(super) fn memory_detail(&self, doc: &Doc, all: bool, data: &mut Value) {
        let f = self.memory.fields.get(&doc.id).cloned().unwrap_or_default();
        let mut verlauf: Vec<&Entry> = self.memory.entries.iter().filter(|e| e.doc == doc.id && e.state == "accepted").collect();
        verlauf.sort_by(|a, b| b.at.cmp(&a.at));
        let total = verlauf.len();
        verlauf.truncate(if all { 500 } else { 10 });
        let older = total - verlauf.len();
        let verlauf: Vec<Value> = verlauf
            .iter()
            .map(|e| json!({
                "id": e.id, "at": e.at, "kind": e.kind, "text": e.text, "source": e.source,
                "quote": e.quote, "saidBy": e.said_by, "status": null, "actor": e.actor,
                "actorKind": if e.agent { "agent" } else { "human" }, "reviewState": e.state,
            }))
            .collect();
        let suggestions: Vec<Value> = self
            .memory
            .suggestions
            .iter()
            .filter(|s| s.doc == doc.id && s.resolved.is_none())
            .map(|s| json!({
                "id": s.id, "title": s.title, "standMd": s.stand, "agentNotes": s.notes, "bodyMd": s.body,
                "kind": null, "playbook": null, "reason": s.reason, "author": s.author, "authorKind": "agent",
            }))
            .collect();
        let extra = json!({
            "kind": f.kind.unwrap_or("note"), "draft": f.draft, "fixed": f.fixed, "stale": f.stale, "faded": f.faded,
            "verifiedAt": f.verified_at, "aliases": [], "standMd": f.stand, "standUpdatedAt": f.stand_at,
            "standSources": (0..f.sources).map(|n| format!("entry-{n}")).collect::<Vec<_>>(),
            "agentNotes": f.notes, "playbook": f.playbook, "project": self.project_slug(&doc.project),
            "verlauf": verlauf, "olderVerlaufCount": older, "suggestions": suggestions,
        });
        if let (Value::Object(data), Value::Object(extra)) = (data, extra) {
            data.extend(extra);
        }
    }

    /// `doc.list`'s memory flags for `doc`.
    pub(super) fn memory_flags(&self, doc: &Doc, data: &mut Value) {
        let f = self.memory.fields.get(&doc.id).cloned().unwrap_or_default();
        data["kind"] = json!(f.kind.unwrap_or("note"));
        data["draft"] = json!(f.draft);
        data["stale"] = json!(f.stale);
        data["faded"] = json!(f.faded);
    }

    /// A person's `doc.update` of the Stand or the agent notes, after the write.
    pub(super) fn memory_update(&mut self, slug: &str, body: &Value) {
        let Ok(doc) = self.get(slug).map(|d| d.id.clone()) else { return };
        let now = self.stamp();
        let f = self.memory.fields(&doc);
        if let Some(stand) = body.get("standMd") {
            f.stand = stand.as_str().map(Into::into);
            f.stand_at = Some(now);
            f.stale = false;
            f.faded = false;
        }
        if let Some(notes) = body.get("agentNotes") {
            f.notes = notes.as_str().map(Into::into);
        }
        if let Some(fixed) = body.get("fixed").and_then(Value::as_bool) {
            f.fixed = fixed;
        }
    }

    /// The memory operations; `None` for any other.
    pub(super) fn memory_call(&mut self, op: &str, body: &Value) -> Option<Result<(Value, Vec<String>)>> {
        let text = |key: &str| body.get(key).and_then(Value::as_str).map(str::to_string);
        Some(match op {
            "doc.remember" => (|| {
                let slug = text("doc").ok_or_else(|| validation(messages::desktop_mock_wiki_doc_required()))?;
                let doc = self.get(&slug)?.id.clone();
                let (Some(fact), Some(source)) = (text("text"), text("source")) else {
                    return Err(validation(messages::desktop_mock_wiki_text_source_required()));
                };
                let me = self.me.1.clone();
                let id = self.memory.entry(&doc, 0, &text("kind").unwrap_or("note".into()), &fact, &source, &me, false);
                Ok((json!({ "outcome": "verlauf", "entryId": id, "doc": slug }), vec![]))
            })(),
            "doc.verify" => (|| {
                let slug = text("slug").unwrap_or_default();
                let doc = self.get(&slug)?.id.clone();
                let now = self.stamp();
                let f = self.memory.fields(&doc);
                f.draft = false;
                f.stale = false;
                f.faded = false;
                f.verified_at = Some(now);
                let data = self.detail(self.get(&slug)?);
                Ok((data, vec![]))
            })(),
            "suggestion.apply" | "suggestion.dismiss" => (|| {
                let id = text("id").unwrap_or_default();
                let sug = self.memory.suggestions.iter().find(|s| s.id == id).cloned().ok_or_else(|| missing(messages::desktop_mock_wiki_suggestion_entity()))?;
                if sug.resolved.is_some() {
                    return Err(conflict(messages::desktop_mock_wiki_resolved()));
                }
                let apply = op == "suggestion.apply";
                if apply {
                    let slug = self.docs.iter().find(|d| d.id == sug.doc).map(|d| d.slug.clone()).ok_or_else(|| missing(messages::desktop_mock_wiki_document_entity()))?;
                    if sug.body.is_some() || sug.title.is_some() {
                        let (body, title) = (sug.body.clone(), sug.title.clone());
                        self.write(&slug, true, |d| {
                            if let Some(body) = body {
                                d.body = body;
                            }
                            if let Some(title) = title {
                                d.title = title;
                            }
                        })?;
                    }
                    let now = self.stamp();
                    let f = self.memory.fields(&sug.doc);
                    if let Some(stand) = sug.stand {
                        f.stand = Some(stand);
                        f.stand_at = Some(now);
                    }
                    if let Some(notes) = sug.notes {
                        f.notes = Some(notes);
                    }
                }
                if let Some(s) = self.memory.suggestions.iter_mut().find(|s| s.id == id) {
                    s.resolved = Some(if apply { "applied" } else { "dismissed" });
                }
                Ok((json!({ "id": id, "resolution": if apply { "applied" } else { "dismissed" } }), vec![]))
            })(),
            "doc.playbook" => (|| {
                let slug = text("slug").unwrap_or_default();
                self.get(&slug)?;
                let project = text("project").ok_or_else(|| validation(messages::desktop_mock_wiki_playbook_input()))?;
                self.memory.runs.push((slug, project.clone()));
                Ok((json!({ "run": { "project": project, "tasks": [] } }), vec![]))
            })(),
            "doc.settings" => {
                let p = &mut self.memory.periods;
                if let Some(n) = body.get("projectDormantDays").and_then(Value::as_i64) {
                    p.0 = n;
                }
                if let Some(n) = body.get("pageVerifyDays").and_then(Value::as_i64) {
                    p.1 = n;
                }
                if let Some(n) = body.get("playbookVerifyDays").and_then(Value::as_i64) {
                    p.2 = n;
                }
                Ok((json!({ "projectDormantDays": p.0, "pageVerifyDays": p.1, "playbookVerifyDays": p.2 }), vec![]))
            }
            "project.list" => {
                let list: Vec<Value> = self
                    .memory
                    .projects
                    .iter()
                    .map(|p| json!({ "id": p.slug, "slug": p.slug, "name": p.name, "statusText": p.status, "dormantAt": p.dormant_at, "archivedAt": null }))
                    .collect();
                Ok((Value::Array(list), vec![]))
            }
            "project.restore" => (|| {
                let slug = text("slug").unwrap_or_default();
                let p = self.memory.projects.iter_mut().find(|p| p.slug == slug).ok_or_else(|| missing(messages::desktop_mock_wiki_project_entity()))?;
                p.dormant_at = None;
                Ok((json!({ "slug": slug }), vec![]))
            })(),
            "doc.import_list" => Ok((self.import_list(), vec![])),
            "doc.import_review" => self.import_review(body),
            "history.revert" if self.memory.batches.iter().any(|b| Some(b.event.as_str()) == body.get("id").and_then(Value::as_str)) => {
                self.revert_batch(&text("id").unwrap_or_default())
            }
            _ => return None,
        })
    }

    fn import_list(&self) -> Value {
        let list: Vec<Value> = self
            .memory
            .batches
            .iter()
            .rev()
            .filter(|b| !b.reverted)
            .map(|b| {
                let mut pages: Vec<(String, Value, i64)> = Vec::new();
                let page = |doc: &str, pages: &mut Vec<(String, Value, i64)>| -> usize {
                    if let Some(at) = pages.iter().position(|(d, ..)| d == doc) {
                        return at;
                    }
                    let d = self.docs.iter().find(|d| d.id == doc);
                    let draft = self.memory.fields.get(doc).is_some_and(|f| f.draft);
                    pages.push((
                        doc.to_string(),
                        json!({
                            "slug": d.map(|d| d.slug.clone()), "title": d.map(|d| d.title.clone()),
                            "draft": draft, "standMd": null, "pendingCount": 0, "entries": [], "suggestions": [],
                        }),
                        0,
                    ));
                    pages.len() - 1
                };
                for e in self.memory.entries.iter().filter(|e| e.import.as_ref() == Some(&b.id)) {
                    let at = page(&e.doc, &mut pages);
                    pages[at].1["entries"].as_array_mut().unwrap().push(json!({
                        "id": e.id, "text": e.text, "source": e.source, "quote": e.quote, "saidBy": e.said_by,
                        "confidence": e.confidence, "reviewState": e.state, "kind": e.kind, "at": e.at,
                    }));
                    if e.state == "pending" {
                        pages[at].2 += 1;
                    }
                }
                for s in self.memory.suggestions.iter().filter(|s| s.import.as_ref() == Some(&b.id)) {
                    let at = page(&s.doc, &mut pages);
                    pages[at].1["suggestions"].as_array_mut().unwrap().push(json!({
                        "id": s.id, "standMd": s.stand, "reason": s.reason,
                        "resolvedAt": s.resolved.map(|_| ago(0)), "resolution": s.resolved,
                    }));
                    if s.resolved.is_none() {
                        pages[at].2 += 1;
                    }
                }
                let pending: i64 = pages.iter().map(|(.., n)| n).sum();
                let pages: Vec<Value> = pages
                    .into_iter()
                    .map(|(_, mut v, n)| {
                        v["pendingCount"] = json!(n);
                        v
                    })
                    .collect();
                json!({
                    "id": b.id, "createdAt": b.at, "label": b.label, "sourceId": null, "eventId": b.event,
                    "actor": b.actor, "revertedAt": null,
                    "stats": { "total": b.filed + b.dropped + b.sidecar.len() as i64, "filed": b.filed, "droppedDuplicates": b.dropped, "lowConfidence": b.sidecar.len() },
                    "sidecar": b.sidecar, "pendingTotal": pending, "pages": pages,
                    "tasks": b.tasks.iter().map(|(num, title, status)| json!({ "num": num, "title": title, "status": status, "project": null })).collect::<Vec<_>>(),
                })
            })
            .collect();
        Value::Array(list)
    }

    fn import_review(&mut self, body: &Value) -> Result<(Value, Vec<String>)> {
        let text = |key: &str| body.get(key).and_then(Value::as_str).map(str::to_string);
        let batch = text("importId").unwrap_or_default();
        match self.memory.batches.iter().find(|b| b.id == batch) {
            None => return Err(missing(messages::desktop_mock_wiki_import_entity())),
            Some(b) if b.reverted => return Err(conflict(messages::desktop_mock_wiki_import_reverted())),
            _ => {}
        }
        let doc = self.get(&text("doc").unwrap_or_default())?.id.clone();
        let decision = text("decision").unwrap_or_default();
        let mine = |e: &Entry| e.import.as_ref() == Some(&batch) && e.doc == doc && e.state == "pending";
        match decision.as_str() {
            "accept_all" | "reject_all" => {
                let state = if decision == "accept_all" { "accepted" } else { "rejected" };
                for e in self.memory.entries.iter_mut().filter(|e| mine(e)) {
                    e.state = state;
                }
                if decision == "accept_all" {
                    self.memory.fields(&doc).draft = false;
                }
            }
            "accept" | "reject" | "edit" => {
                let id = text("entryId").ok_or_else(|| validation(messages::desktop_mock_wiki_entry_id_required()))?;
                let edited = text("text");
                if decision == "edit" && edited.is_none() {
                    return Err(validation(messages::desktop_mock_wiki_text_required()));
                }
                let e = self.memory.entries.iter_mut().find(|e| e.id == id && mine(e)).ok_or_else(|| missing(messages::desktop_mock_wiki_entry_entity()))?;
                e.state = if decision == "reject" { "rejected" } else { "accepted" };
                if let Some(edited) = edited {
                    e.text = edited;
                }
            }
            _ => return Err(validation(messages::desktop_mock_wiki_unknown_decision())),
        }
        Ok((json!({ "ok": true }), vec![]))
    }

    /// Reverting the import event: facts reverted, its draft pages archived, its tasks gone,
    /// its open suggestions closed; nothing deleted.
    fn revert_batch(&mut self, event: &str) -> Result<(Value, Vec<String>)> {
        let Some(batch) = self.memory.batches.iter_mut().find(|b| b.event == event) else { return Err(missing(messages::desktop_mock_wiki_event_entity())) };
        if batch.reverted {
            return Err(conflict(messages::desktop_mock_wiki_already_reverted()));
        }
        batch.reverted = true;
        batch.tasks.clear();
        let (id, created) = (batch.id.clone(), batch.created.clone());
        for e in self.memory.entries.iter_mut().filter(|e| e.import.as_ref() == Some(&id)) {
            e.state = "reverted";
        }
        for s in self.memory.suggestions.iter_mut().filter(|s| s.import.as_ref() == Some(&id) && s.resolved.is_none()) {
            s.resolved = Some("dismissed");
        }
        for slug in created {
            let at = self.stamp();
            self.write(&slug, true, |d| {
                d.archived = true;
                d.archived_at = Some(at.clone());
            })?;
        }
        Ok((json!({ "ok": true }), vec![]))
    }

    /// An agent's batch arrives (`doc.import`): facts pending on existing pages, and a new
    /// page as a draft. Returns the batch's revert event.
    #[cfg(test)]
    pub fn agent_imports(&mut self, label: &str, facts: &[(&str, &str)], new_page: Option<(&str, &str)>) -> String {
        let batch = self.memory.id("import");
        let event = self.memory.id("import-event");
        let mut created = Vec::new();
        let mut filed = 0;
        let mut targets: Vec<(String, String)> = Vec::new();
        for (slug, fact) in facts {
            if let Ok(doc) = self.get(slug) {
                targets.push((doc.id.clone(), fact.to_string()));
            }
        }
        if let Some((slug, title)) = new_page {
            let doc = Doc {
                id: format!("doc-{slug}"),
                slug: slug.into(),
                title: title.into(),
                body: String::new(),
                project: None,
                parent: None,
                sort: 9000,
                updated_at: self.stamp(),
                updated_by: AGENT.into(),
                archived: false,
                archived_at: None,
            };
            self.version(&doc);
            self.memory.fields(&doc.id).draft = true;
            targets.push((doc.id.clone(), format!("{title} ist neu angelegt.")));
            created.push(doc.slug.clone());
            self.docs.push(doc);
        }
        for (doc, fact) in targets {
            let id = self.memory.entry(&doc, 0, "note", &fact, label, AGENT, true);
            if let Some(e) = self.memory.entries.iter_mut().find(|e| e.id == id) {
                e.state = "pending";
                e.import = Some(batch.clone());
                e.confidence = Some(0.9);
            }
            filed += 1;
        }
        let at = self.stamp();
        self.memory.batches.push(Batch {
            id: batch,
            label: label.into(),
            actor: AGENT.into(),
            at,
            event: event.clone(),
            reverted: false,
            created,
            tasks: Vec::new(),
            sidecar: Vec::new(),
            filed,
            dropped: 0,
        });
        event
    }
}
