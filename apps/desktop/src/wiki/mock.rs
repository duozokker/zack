//! The wiki of `--mock`: the same operations as the server (`packages/core/src/ops/projects.ts`
//! and `packages/core/src/ops/wiki.ts`), in memory, with pins, backlinks, ordered moves,
//! versions, audit events, undo and files, so every wiki screen and write can be shown and
//! tested without a server.

#[path = "mock_memory.rs"]
mod memory;

use crate::i18n::messages;
use super::api::{Answer, Backend, Uploaded};
use crate::api::{ApiError, Result};
use serde_json::{Value, json};

#[derive(Clone, Debug)]
struct Doc {
    id: String,
    slug: String,
    title: String,
    body: String,
    project: Option<String>,
    parent: Option<String>,
    sort: i64,
    updated_at: String,
    updated_by: String,
    archived: bool,
    /// When it was archived (one stamp for a page and the subpages archived with it).
    archived_at: Option<String>,
}

#[derive(Clone, Debug)]
enum EventKind {
    Doc { before: Option<Doc>, after: Doc },
    Pin { doc_id: String, before: Option<String> },
    /// `doc.delete`: the pages it removed, put back by a revert.
    Deleted { docs: Vec<Doc> },
}

struct Event {
    id: String,
    doc: String,
    at: String,
    kind: EventKind,
}

pub struct Mock {
    docs: Vec<Doc>,
    /// Caller's pins: `(doc_id, pinned_at)`.
    pins: Vec<(String, String)>,
    /// `(doc_id, version_id, title, at, body, actor_handle)`, newest first.
    versions: Vec<(String, String, String, String, String, String)>,
    events: Vec<Event>,
    reverted: Vec<String>,
    files: Vec<(String, String, String, Vec<u8>)>,
    projects: Vec<(String, String)>,
    me: (String, String),
    tick: i64,
    next: usize,
    /// Stand, Verlauf, suggestions, imports, sleeping projects and periods.
    memory: memory::Store,
    #[cfg(test)]
    pub offline: bool,
    #[cfg(test)]
    pub delay: std::time::Duration,
    #[cfg(test)]
    pub calls_left: Option<usize>,
    /// Every op called, with its body, oldest first.
    #[cfg(test)]
    pub calls: Vec<(String, Value)>,
}

fn conflict(message: &str) -> ApiError {
    ApiError { code: "conflict".into(), message: message.into(), hint: None }
}

fn validation(message: &str) -> ApiError {
    ApiError { code: "validation".into(), message: message.into(), hint: None }
}

fn missing(what: &str) -> ApiError {
    ApiError { code: "not_found".into(), message: messages::desktop_mock_wiki_not_found(what), hint: None }
}

impl Mock {
    pub fn new(seed: Vec<(String, String, String)>, projects: Vec<(String, String)>, me: (String, String)) -> Self {
        let mut mock = Self {
            docs: Vec::new(),
            pins: Vec::new(),
            versions: Vec::new(),
            events: Vec::new(),
            reverted: Vec::new(),
            files: vec![
                ("mock-skizze".into(), messages::desktop_mock_wiki_diagram_file().into(), "image/png".into(), crate::theme::ICON_PNG.to_vec()),
                ("mock-lastenheft".into(), messages::desktop_mock_wiki_spec_file().into(), "application/pdf".into(), b"%PDF-1.4\n%mock\n".to_vec()), // i18n-ignore: sample PDF header bytes
            ],
            projects,
            me,
            tick: 0,
            next: 1,
            memory: memory::Store::default(),
            #[cfg(test)]
            offline: false,
            #[cfg(test)]
            delay: std::time::Duration::ZERO,
            #[cfg(test)]
            calls_left: None,
            #[cfg(test)]
            calls: Vec::new(),
        };
        let project = mock.projects.iter().find(|(_, slug)| slug == "farnquadrat").map(|(id, _)| id.clone());
        let add = |mock: &mut Mock, slug: &str, title: &str, body: &str, project: Option<String>, parent: Option<&str>, sort: i64| {
            let parent = parent.and_then(|p| mock.docs.iter().find(|d| d.slug == p)).map(|d| d.id.clone());
            let doc = Doc {
                id: format!("doc-{slug}"),
                slug: slug.into(),
                title: title.into(),
                body: body.into(),
                project,
                parent,
                sort,
                updated_at: mock.stamp(),
                updated_by: "jonas".into(),
                archived: false,
                archived_at: None,
            };
            mock.version(&doc);
            mock.docs.push(doc);
        };
        for (index, (slug, title, body)) in seed.iter().enumerate() {
            add(&mut mock, slug, title, body, None, None, index as i64 * 1024);
        }
        add(&mut mock, "farnquadrat-handbuch", messages::desktop_mock_wiki_handbook(), messages::desktop_mock_wiki_handbook_body(), project.clone(), None, 0);
        add(&mut mock, "architektur", messages::desktop_mock_wiki_architecture(), messages::desktop_mock_wiki_architecture_body(), project.clone(), Some("farnquadrat-handbuch"), 0);
        add(&mut mock, "bereitschaft", messages::desktop_mock_wiki_on_call(), messages::desktop_mock_wiki_on_call_body(), project, Some("farnquadrat-handbuch"), 1024);
        mock.seed_memory();
        mock
    }

    fn stamp(&mut self) -> String {
        self.tick += 1;
        let at = chrono::Utc::now() - chrono::TimeDelta::minutes(90) + chrono::TimeDelta::seconds(self.tick);
        at.format("%Y-%m-%d %H:%M:%S%.3f+00").to_string()
    }

    fn version(&mut self, doc: &Doc) {
        let id = format!("v-{}", self.next);
        self.next += 1;
        self.versions.insert(0, (doc.id.clone(), id, doc.title.clone(), doc.updated_at.clone(), doc.body.clone(), doc.updated_by.clone()));
    }

    fn get(&self, slug: &str) -> Result<&Doc> {
        self.docs.iter().find(|d| d.slug == slug).ok_or_else(|| missing(messages::desktop_mock_wiki_document_entity()))
    }

    fn project_slug(&self, id: &Option<String>) -> Option<String> {
        id.as_ref().and_then(|id| self.projects.iter().find(|(p, _)| p == id).map(|(_, slug)| slug.clone()))
    }

    fn pinned_at(&self, doc_id: &str) -> Option<&str> {
        self.pins.iter().find(|(id, _)| id == doc_id).map(|(_, at)| at.as_str())
    }

    fn detail(&self, doc: &Doc) -> Value {
        json!({
            "id": doc.id, "slug": doc.slug, "title": doc.title, "bodyMd": doc.body,
            "projectId": doc.project, "parentId": doc.parent, "sort": doc.sort,
            "updatedAt": doc.updated_at, "updatedBy": doc.updated_by, "editor": doc.updated_by,
            "pinnedAt": self.pinned_at(&doc.id),
            "archivedAt": if doc.archived { Some(doc.updated_at.clone()) } else { None },
        })
    }

    pub fn edit_as(&mut self, slug: &str, actor: &str, body: &str) {
        let me = std::mem::replace(&mut self.me, (actor.into(), actor.into()));
        let _ = self.write(slug, true, |d| d.body = body.into());
        self.me = me;
    }

    pub fn clear(&mut self) {
        self.docs.clear();
        self.pins.clear();
        self.memory = memory::Store::default();
    }

    /// Writes `change` over `slug`. `content_change`: true bumps `updated_at` & creates a version;
    /// false (moves) preserves `updated_at` and writes no text version, matching server `doc.move`.
    fn write(&mut self, slug: &str, content_change: bool, change: impl FnOnce(&mut Doc)) -> Answer {
        let before = self.get(slug)?.clone();
        let mut after = before.clone();
        change(&mut after);
        if content_change {
            after.updated_at = self.stamp();
            after.updated_by = self.me.0.clone();
            self.version(&after);
        }
        let event = format!("e-{}", self.next);
        self.next += 1;
        let at = if content_change { after.updated_at.clone() } else { self.stamp() };
        self.events.push(Event {
            id: event.clone(),
            doc: after.id.clone(),
            at,
            kind: EventKind::Doc { before: Some(before), after: after.clone() },
        });
        let data = self.detail(&after);
        if let Some(doc) = self.docs.iter_mut().find(|d| d.slug == slug) {
            *doc = after;
        }
        Ok((data, vec![event]))
    }

    fn placement(&self, doc: Option<&Doc>, body: &Value) -> Result<(Option<String>, Option<String>)> {
        let parent_doc = match body.get("parent") {
            Some(Value::String(slug)) => Some(self.get(slug)?.clone()),
            _ => None,
        };
        let project = match body.get("project") {
            None => parent_doc.as_ref().and_then(|p| p.project.clone()).or_else(|| doc.and_then(|d| d.project.clone())),
            Some(Value::String(slug)) => Some(
                self.projects
                    .iter()
                    .find(|(_, s)| s == slug)
                    .map(|(id, _)| id.clone())
                    .ok_or_else(|| missing(messages::desktop_mock_wiki_project_entity()))?,
            ),
            Some(_) => None,
        };
        let parent = match body.get("parent") {
            None => doc.and_then(|d| d.parent.clone()),
            Some(_) => parent_doc.as_ref().map(|p| p.id.clone()),
        };
        let mut ancestor = parent.clone();
        let mut seen = vec![doc.map(|d| d.id.clone()).unwrap_or_default()];
        while let Some(id) = ancestor {
            if seen.contains(&id) {
                return Err(validation(messages::desktop_mock_wiki_move_under_itself()));
            }
            seen.push(id.clone());
            let found = self.docs.iter().find(|d| d.id == id).ok_or_else(|| missing(messages::desktop_mock_wiki_document_entity()))?;
            if Some(&id) == parent.as_ref() && found.project != project {
                return Err(validation(messages::desktop_mock_wiki_parent_project()));
            }
            ancestor = found.parent.clone();
        }
        if let Some(doc) = doc {
            if doc.project != project && self.docs.iter().any(|d| d.parent.as_deref() == Some(&doc.id) && d.project != project) {
                return Err(validation(messages::desktop_mock_wiki_move_children_before_project()));
            }
        }
        Ok((project, parent))
    }

    fn check_cycle_and_children(&self, doc: &Doc, project: &Option<String>, parent: &Option<String>) -> Result<()> {
        let mut ancestor = parent.clone();
        let mut seen = vec![doc.id.clone()];
        while let Some(id) = ancestor {
            if seen.contains(&id) {
                return Err(validation(messages::desktop_mock_wiki_move_under_itself()));
            }
            seen.push(id.clone());
            let found = self.docs.iter().find(|d| d.id == id).ok_or_else(|| missing(messages::desktop_mock_wiki_document_entity()))?;
            ancestor = found.parent.clone();
        }
        if doc.project != *project && self.docs.iter().any(|d| d.parent.as_deref() == Some(&doc.id) && d.project != *project) {
            return Err(validation(messages::desktop_mock_wiki_move_children_before_project()));
        }
        Ok(())
    }
}

fn body_links_to(body: &str, slug: &str) -> bool {
    let needle = format!("/wiki/{slug}");
    let mut rest = body;
    while let Some(at) = rest.find(&needle) {
        let after = &rest[at + needle.len()..];
        let boundary = after
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '-' && c != '_');
        if boundary {
            return true;
        }
        rest = after;
    }
    false
}

fn make_snippet(body: &str, needle: &str) -> Option<String> {
    let lower = body.to_lowercase();
    let idx = lower.find(needle)?;
    let start_byte = body[..idx].char_indices().rev().nth(40).map_or(0, |(i, _)| i);
    let end_byte = body[idx..].char_indices().nth(120).map_or(body.len(), |(i, _)| idx + i);
    let raw = body[start_byte..end_byte].replace('\n', " ");
    let clean: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(if start_byte > 0 { format!("… {clean}") } else { clean })
}

impl Backend for Mock {
    fn call(&mut self, op: &str, body: Value) -> Answer {
        #[cfg(test)]
        std::thread::sleep(self.delay);
        #[cfg(test)]
        if self.calls_left == Some(0) {
            self.offline = true;
        }
        #[cfg(test)]
        if let Some(left) = &mut self.calls_left {
            *left = left.saturating_sub(1);
        }
        #[cfg(test)]
        if self.offline {
            return Err(ApiError::offline());
        }
        #[cfg(test)]
        self.calls.push((op.to_string(), body.clone()));
        if let Some(answer) = self.memory_call(op, &body) {
            return answer;
        }
        let text = |key: &str| body.get(key).and_then(Value::as_str).map(str::to_string);
        let slug = text("slug").unwrap_or_default();
        match op {
            "doc.list" => {
                let pinned_only = body.get("pinned").and_then(Value::as_bool).unwrap_or(false);
                let with_archived = body.get("archived").and_then(Value::as_bool).unwrap_or(false);
                let mut docs: Vec<&Doc> = self
                    .docs
                    .iter()
                    .filter(|d| (with_archived || !d.archived) && (!pinned_only || self.pinned_at(&d.id).is_some()))
                    .collect();
                if pinned_only {
                    docs.sort_by(|a, b| self.pinned_at(&a.id).cmp(&self.pinned_at(&b.id)));
                } else {
                    docs.sort_by(|a, b| a.sort.cmp(&b.sort).then(a.title.cmp(&b.title)));
                }
                let list: Vec<Value> = docs
                    .iter()
                    .map(|d| {
                        let mut row = json!({
                            "id": d.id, "slug": d.slug, "title": d.title, "parentId": d.parent,
                            "project": self.project_slug(&d.project), "sort": d.sort,
                            "updatedAt": d.updated_at, "editor": d.updated_by,
                            "pinnedAt": self.pinned_at(&d.id), "archivedAt": d.archived_at,
                        });
                        self.memory_flags(d, &mut row);
                        row
                    })
                    .collect();
                Ok((Value::Array(list), vec![]))
            }
            "doc.get" => {
                let doc = self.get(&slug)?;
                let mut data = self.detail(doc);
                self.memory_detail(doc, body.get("allVerlauf").and_then(Value::as_bool) == Some(true), &mut data);
                Ok((data, vec![]))
            }
            "doc.create" => {
                if self.docs.iter().any(|d| d.slug == slug) {
                    return Err(conflict(messages::desktop_mock_wiki_existing_slug()));
                }
                let (project, parent) = self.placement(None, &body)?;
                let doc = Doc {
                    id: format!("doc-{slug}"),
                    slug: slug.clone(),
                    title: text("title").unwrap_or_default(),
                    body: text("bodyMd").unwrap_or_default(),
                    project,
                    parent,
                    sort: body.get("sort").and_then(Value::as_i64).unwrap_or(0),
                    updated_at: self.stamp(),
                    updated_by: self.me.0.clone(),
                    archived: false,
                    archived_at: None,
                };
                self.version(&doc);
                let event = format!("e-{}", self.next);
                self.next += 1;
                self.events.push(Event {
                    id: event.clone(),
                    doc: doc.id.clone(),
                    at: doc.updated_at.clone(),
                    kind: EventKind::Doc { before: None, after: doc.clone() },
                });
                let data = self.detail(&doc);
                self.docs.push(doc);
                Ok((data, vec![event]))
            }
            "doc.update" => {
                let doc = self.get(&slug)?;
                if text("expectedUpdatedAt").is_some_and(|at| at != doc.updated_at) {
                    return Err(conflict(messages::desktop_mock_wiki_changed_since_read()));
                }
                let new_slug = text("newSlug").filter(|s| !s.is_empty() && s != &slug);
                if let Some(ns) = &new_slug {
                    if self.docs.iter().any(|d| &d.slug == ns) {
                        return Err(conflict(messages::desktop_mock_wiki_existing_slug()));
                    }
                }
                let (title, md) = (text("title"), text("bodyMd"));
                let answer = self.write(&slug, true, |d| {
                    if let Some(ns) = new_slug {
                        d.slug = ns;
                    }
                    if let Some(title) = title {
                        d.title = title;
                    }
                    if let Some(md) = md {
                        d.body = md;
                    }
                })?;
                let now = answer.0.get("slug").and_then(Value::as_str).unwrap_or(&slug).to_string();
                self.memory_update(&now, &body);
                Ok(answer)
            }
            "doc.move" => {
                let doc = self.get(&slug)?.clone();
                let before_slug = text("before");
                let after_slug = text("after");
                if before_slug.is_some() && after_slug.is_some() {
                    return Err(validation(messages::desktop_mock_wiki_one_destination()));
                }
                if let Some(anchor_slug) = before_slug.as_ref().or(after_slug.as_ref()) {
                    let anchor = self.get(anchor_slug)?.clone();
                    if anchor.id == doc.id {
                        return Err(validation(messages::desktop_mock_wiki_not_adjacent_to_itself()));
                    }
                    let (project, parent) = (anchor.project.clone(), anchor.parent.clone());
                    self.check_cycle_and_children(&doc, &project, &parent)?;
                    let mut siblings: Vec<Doc> = self
                        .docs
                        .iter()
                        .filter(|d| !d.archived && d.parent == parent && d.project == project && d.id != doc.id)
                        .cloned()
                        .collect();
                    siblings.sort_by(|a, b| a.sort.cmp(&b.sort).then(a.title.cmp(&b.title)));
                    let pos = siblings.iter().position(|d| d.id == anchor.id).unwrap_or(siblings.len());
                    let insert_at = if before_slug.is_some() { pos } else { pos + 1 };
                    siblings.insert(insert_at, doc.clone());
                    let mut events = Vec::new();
                    let moved_sort = (insert_at as i64) * 10 + 10;
                    let (data, ev) = self.write(&slug, false, |d| {
                        d.project = project.clone();
                        d.parent = parent.clone();
                        d.sort = moved_sort;
                    })?;
                    events.extend(ev);
                    for (idx, sib) in siblings.iter().enumerate() {
                        let desired = (idx as i64) * 10 + 10;
                        if sib.id != doc.id && sib.sort != desired {
                            let (_, ev) = self.write(&sib.slug, false, |d| d.sort = desired)?;
                            events.extend(ev);
                        }
                    }
                    return Ok((data, events));
                }
                let (project, parent) = self.placement(Some(&doc), &body)?;
                let mut sort = body.get("sort").and_then(Value::as_i64);
                if sort.is_none() && (parent != doc.parent || project != doc.project) {
                    let last = self
                        .docs
                        .iter()
                        .filter(|d| !d.archived && d.parent == parent && d.project == project && d.id != doc.id)
                        .map(|d| d.sort)
                        .max();
                    sort = Some(last.map_or(0, |s| s + 10));
                }
                self.write(&slug, false, |d| {
                    d.project = project;
                    d.parent = parent;
                    if let Some(sort) = sort {
                        d.sort = sort;
                    }
                })
            }
            "doc.pin" if body.get("pinned").and_then(Value::as_bool) == Some(false) => {
                let doc = self.get(&slug)?.clone();
                let Some(pos) = self.pins.iter().position(|(id, _)| id == &doc.id) else {
                    return Ok((json!({ "slug": doc.slug, "pinnedAt": null }), vec![]));
                };
                let (_, prev_at) = self.pins.remove(pos);
                let event = format!("e-{}", self.next);
                self.next += 1;
                let now = self.stamp();
                self.events.push(Event {
                    id: event.clone(),
                    doc: doc.id.clone(),
                    at: now,
                    kind: EventKind::Pin { doc_id: doc.id, before: Some(prev_at) },
                });
                Ok((json!({ "slug": doc.slug, "pinnedAt": null }), vec![event]))
            }
            "doc.pin" => {
                let doc = self.get(&slug)?.clone();
                if let Some(at) = self.pinned_at(&doc.id).map(str::to_string) {
                    return Ok((json!({ "slug": doc.slug, "pinnedAt": at }), vec![]));
                }
                let at = self.stamp();
                self.pins.push((doc.id.clone(), at.clone()));
                let event = format!("e-{}", self.next);
                self.next += 1;
                self.events.push(Event {
                    id: event.clone(),
                    doc: doc.id.clone(),
                    at: at.clone(),
                    kind: EventKind::Pin { doc_id: doc.id, before: None },
                });
                Ok((json!({ "slug": doc.slug, "pinnedAt": at }), vec![event]))
            }
            "doc.backlinks" => {
                let target = self.get(&slug)?.clone();
                let mut rows: Vec<&Doc> = self
                    .docs
                    .iter()
                    .filter(|d| !d.archived && d.id != target.id && body_links_to(&d.body, &target.slug))
                    .collect();
                rows.sort_by(|a, b| a.title.cmp(&b.title).then(a.slug.cmp(&b.slug)));
                let list: Vec<Value> = rows
                    .into_iter()
                    .map(|d| json!({
                        "slug": d.slug, "title": d.title,
                        "project": self.project_slug(&d.project), "updatedAt": d.updated_at,
                    }))
                    .collect();
                Ok((Value::Array(list), vec![]))
            }
            "doc.version" => {
                let id = self.get(&slug)?.id.clone();
                let vid = text("version").unwrap_or_default();
                let (_, v, title, at, md, actor) = self
                    .versions
                    .iter()
                    .find(|(doc, v, ..)| *doc == id && *v == vid)
                    .cloned()
                    .ok_or_else(|| missing(messages::desktop_mock_wiki_document_version()))?;
                Ok((json!({ "id": v, "title": title, "bodyMd": md, "at": at, "actor": actor }), vec![]))
            }
            "doc.archive" => {
                let root = self.get(&slug)?.clone();
                if root.archived {
                    return Ok((self.detail(&root), vec![]));
                }
                let children = body.get("children").and_then(Value::as_bool).unwrap_or(false);
                let mut targets = vec![root.slug.clone()];
                if children {
                    let mut queue = vec![root.id.clone()];
                    let mut seen: std::collections::HashSet<String> = [root.id.clone()].into_iter().collect();
                    while !queue.is_empty() {
                        let parents = std::mem::take(&mut queue);
                        for d in &self.docs {
                            if !d.archived
                                && d.parent.as_deref().is_some_and(|p| parents.iter().any(|x| x == p))
                                && seen.insert(d.id.clone())
                            {
                                targets.push(d.slug.clone());
                                queue.push(d.id.clone());
                            }
                        }
                    }
                }
                let mut events = Vec::new();
                let at = self.stamp();
                let mark = |d: &mut Doc| {
                    d.archived = true;
                    d.archived_at = Some(at.clone());
                };
                let (val, ev) = self.write(&targets[0], true, mark)?;
                events.extend(ev);
                for child_slug in &targets[1..] {
                    let (_, ev) = self.write(child_slug, true, mark)?;
                    events.extend(ev);
                }
                Ok((val, events))
            }
            "doc.delete" => {
                let root = self.get(&slug)?.clone();
                if !root.archived {
                    return Err(conflict(messages::desktop_mock_wiki_archive_before_delete()));
                }
                let mut ids = vec![root.id.clone()];
                let mut index = 0;
                while index < ids.len() {
                    let parent = ids[index].clone();
                    ids.extend(self.docs.iter().filter(|d| d.parent.as_deref() == Some(parent.as_str())).map(|d| d.id.clone()));
                    index += 1;
                }
                let gone: Vec<Doc> = self.docs.iter().filter(|d| ids.contains(&d.id)).cloned().collect();
                self.docs.retain(|d| !ids.contains(&d.id));
                let event = format!("e-{}", self.next);
                self.next += 1;
                let at = self.stamp();
                self.events.push(Event { id: event.clone(), doc: root.id.clone(), at, kind: EventKind::Deleted { docs: gone } });
                Ok((json!({ "deleted": ids.len(), "eventId": event }), vec![event]))
            }
            "doc.restore" => match text("version") {
                None => {
                    let root = self.get(&slug)?.clone();
                    if !root.archived {
                        return Ok((self.detail(&root), vec![]));
                    }
                    let clear_parent = root.parent.as_deref().is_some_and(|pid| {
                        self.docs.iter().find(|d| d.id == pid).is_none_or(|p| p.archived)
                    });
                    let mut events = Vec::new();
                    let (val, ev) = self.write(&slug, true, |d| {
                        d.archived = false;
                        d.archived_at = None;
                        if clear_parent {
                            d.parent = None;
                        }
                    })?;
                    events.extend(ev);
                    let mut queue = vec![root.id.clone()];
                    let mut seen: std::collections::HashSet<String> = [root.id.clone()].into_iter().collect();
                    while !queue.is_empty() {
                        let parents = std::mem::take(&mut queue);
                        let next: Vec<(String, String)> = self
                            .docs
                            .iter()
                            .filter(|d| d.archived && d.parent.as_deref().is_some_and(|p| parents.iter().any(|x| x == p)))
                            .map(|d| (d.id.clone(), d.slug.clone()))
                            .collect();
                        for (cid, cslug) in next {
                            if seen.insert(cid.clone()) {
                                let (_, ev) = self.write(&cslug, true, |d| {
                                    d.archived = false;
                                    d.archived_at = None;
                                })?;
                                events.extend(ev);
                                queue.push(cid);
                            }
                        }
                    }
                    Ok((val, events))
                }
                Some(version) => {
                    let id = self.get(&slug)?.id.clone();
                    let (_, _, title, _, md, _) = self
                        .versions
                        .iter()
                        .find(|(doc, v, ..)| *doc == id && *v == version)
                        .cloned()
                        .ok_or_else(|| missing(messages::desktop_mock_wiki_document_version()))?;
                    self.write(&slug, true, |d| {
                        d.title = title;
                        d.body = md;
                    })
                }
            },
            "doc.history" => {
                let id = self.get(&slug)?.id.clone();
                let list: Vec<Value> = self
                    .versions
                    .iter()
                    .filter(|(doc, ..)| *doc == id)
                    .map(|(_, v, title, at, _, actor)| json!({ "id": v, "title": title, "at": at, "actor": actor }))
                    .take(50)
                    .collect();
                Ok((Value::Array(list), vec![]))
            }
            "history.list" => {
                let id = text("entityId").unwrap_or_default();
                let list: Vec<Value> = self
                    .events
                    .iter()
                    .rev()
                    .filter(|e| e.doc == id)
                    .filter_map(|e| match &e.kind {
                        EventKind::Doc { after, .. } => Some(json!({
                            "id": e.id, "at": e.at, "op": "doc.update", "entity": "doc",
                            "after": { "bodyMd": after.body, "title": after.title },
                        })),
                        EventKind::Pin { .. } | EventKind::Deleted { .. } => None,
                    })
                    .collect();
                let seeded: Vec<Value> = self
                    .versions
                    .iter()
                    .filter(|(doc, ..)| *doc == id)
                    .filter(|(_, _, _, at, ..)| !self.events.iter().any(|e| &e.at == at))
                    .map(|(_, v, title, at, md, _)| json!({ "id": format!("seed-{v}"), "at": at, "op": "doc.create", "entity": "doc", "after": { "bodyMd": md, "title": title } }))
                    .collect();
                Ok((Value::Array(list.into_iter().chain(seeded).collect()), vec![]))
            }
            "history.revert" => {
                let id = text("id").unwrap_or_default();
                if self.reverted.contains(&id) {
                    return Err(conflict(messages::desktop_mock_wiki_already_reverted()));
                }
                let kind = self.events.iter().find(|e| e.id == id).ok_or_else(|| missing(messages::desktop_mock_wiki_event_entity()))?.kind.clone();
                self.reverted.push(id);
                match kind {
                    EventKind::Pin { doc_id, before } => {
                        self.pins.retain(|(p, _)| p != &doc_id);
                        if let Some(at) = before {
                            self.pins.push((doc_id, at));
                        }
                        Ok((json!({ "ok": true }), vec![]))
                    }
                    EventKind::Deleted { docs } => {
                        self.docs.extend(docs);
                        Ok((json!({ "ok": true }), vec![]))
                    }
                    EventKind::Doc { before, after } => {
                        let target = after.slug.clone();
                        match before {
                            Some(before) => {
                                let content_changed = before.title != after.title || before.body != after.body || before.archived != after.archived;
                                self.write(&target, content_changed, |d| {
                                    if before.title != after.title {
                                        d.title = before.title;
                                    }
                                    if before.body != after.body {
                                        d.body = before.body;
                                    }
                                    if before.project != after.project {
                                        d.project = before.project;
                                    }
                                    if before.parent != after.parent {
                                        d.parent = before.parent;
                                    }
                                    if before.sort != after.sort {
                                        d.sort = before.sort;
                                    }
                                    if before.archived != after.archived {
                                        d.archived = before.archived;
                                        d.archived_at = before.archived_at.clone();
                                    }
                                })
                            }
                            None => {
                                let at = self.stamp();
                                self.write(&target, true, |d| {
                                    d.archived = true;
                                    d.archived_at = Some(at.clone());
                                })
                            }
                        }
                    }
                }
            }
            "search" => {
                let needle = text("query").unwrap_or_default().to_lowercase();
                let docs: Vec<Value> = self
                    .docs
                    .iter()
                    .filter(|d| !d.archived && (d.title.to_lowercase().contains(&needle) || d.body.to_lowercase().contains(&needle)))
                    .take(20)
                    .map(|d| {
                        let snippet = make_snippet(&d.body, &needle);
                        json!({ "slug": d.slug, "title": d.title, "snippet": snippet })
                    })
                    .collect();
                Ok((json!({ "tasks": [], "projects": [], "docs": docs }), vec![]))
            }
            _ => Err(ApiError::local(messages::desktop_mock_wiki_unknown_operation(op))),
        }
    }

    fn upload(&mut self, name: &str, mime: &str, bytes: Vec<u8>) -> Result<Uploaded> {
        #[cfg(test)]
        if self.offline {
            return Err(ApiError::offline());
        }
        if bytes.len() > 10 * 1024 * 1024 {
            return Err(validation(messages::desktop_mock_wiki_file_too_large()));
        }
        let id = format!("mock-file-{}", self.next);
        self.next += 1;
        self.files.push((id.clone(), name.into(), mime.into(), bytes));
        Ok(Uploaded { id, mime: mime.into() })
    }

    fn download(&mut self, id: &str) -> Result<(String, Vec<u8>)> {
        let id = super::api::checked_file_id(id)?;
        self.files
            .iter()
            .find(|(f, ..)| f == id)
            .map(|(_, name, _, bytes)| (name.clone(), bytes.clone()))
            .ok_or_else(|| ApiError::local(messages::desktop_mock_wiki_file_gone()))
    }
}
