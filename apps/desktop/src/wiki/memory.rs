//! The wiki as the team's memory (`docs/memory.md`): a page's Stand, agent notes, dated
//! Verlauf, agents' suggestions and drafts, playbooks, and behind the page tree the archive of
//! sleeping and faded pages and the import review. Every write is one of the server's
//! operations, with the web's words (`apps/web/src/wiki/DocMemory.tsx`, `MemoryArchive.tsx`,
//! `MemoryPeriods.tsx`, `ImportReview.tsx`).
//!
//! None of these writes sends a body: a Stand or note edit is `doc.update` with that one field,
//! so the text of the page stays exactly as stored.

use crate::i18n::messages;
use super::api::{self, Backend};
use super::model::{DocDetail, DocItem};
use super::Reply as WikiReply;
use crate::State;
use crate::api::Result;
use rune::{TextEdit, Tx};
use serde::Deserialize;
use serde_json::{Value, json};

/// The memory half of `doc.get` (flattened into `DocDetail`). Fields only `doc.get` returns
/// (`verlauf`, `suggestions`) are `None` in what a write returns, so a page knows which
/// answers carry the whole memory.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Memory {
    pub kind: Option<String>,
    pub entity_type: Option<String>,
    pub draft: bool,
    /// A person marked the page fixed: agents only propose changes to it.
    pub fixed: bool,
    pub stale: bool,
    pub faded: bool,
    pub verified_at: Option<String>,
    pub aliases: Option<Vec<String>>,
    pub stand_md: Option<String>,
    pub stand_updated_at: Option<String>,
    pub stand_sources: Option<Vec<String>>,
    pub agent_notes: Option<String>,
    pub playbook: Option<Playbook>,
    pub project: Option<String>,
    pub verlauf: Option<Vec<Entry>>,
    pub older_verlauf_count: i64,
    pub suggestions: Option<Vec<Suggestion>>,
    /// Open suggestions that wait on someone else, counted per recipient: only that person
    /// sees and decides them.
    pub suggestions_waiting: Option<Vec<Waiting>>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Waiting {
    pub recipient: String,
    pub count: i64,
}

impl Memory {
    /// Whether this answer is a whole read (`doc.get`), not a write's summary.
    pub fn whole(&self) -> bool {
        self.verlauf.is_some()
    }

    pub fn kind(&self) -> &str {
        self.kind.as_deref().unwrap_or("note")
    }

    pub fn suggestions(&self) -> &[Suggestion] {
        self.suggestions.as_deref().unwrap_or_default()
    }

    pub fn suggestions_waiting(&self) -> &[Waiting] {
        self.suggestions_waiting.as_deref().unwrap_or_default()
    }

    pub fn verlauf(&self) -> &[Entry] {
        self.verlauf.as_deref().unwrap_or_default()
    }

    /// The web's `showStructured`: a plain note without memory shows no Stand block.
    pub fn structured(&self) -> bool {
        self.kind() != "note"
            || self.stand_md.as_deref().is_some_and(|s| !s.is_empty())
            || self.agent_notes.as_deref().is_some_and(|s| !s.is_empty())
            || !self.suggestions().is_empty()
            || !self.suggestions_waiting().is_empty()
            || self.draft
            || self.stale
            || self.faded
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Playbook {
    pub purpose: String,
    pub when_to_use: String,
    pub requires: Vec<String>,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Step {
    pub title: String,
    pub body: Option<String>,
    pub day_offset: Option<i64>,
    pub requires_approval: Option<bool>,
}

/// One Verlauf entry, newest first.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Entry {
    pub id: String,
    pub at: String,
    pub kind: String,
    pub text: String,
    pub source: String,
    pub quote: Option<String>,
    pub said_by: Option<String>,
    pub status: Option<String>,
    /// The handle of who wrote it, person or agent.
    pub actor: Option<String>,
    pub actor_kind: Option<String>,
}

/// An agent's open change to a published page, decided here.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Suggestion {
    pub id: String,
    pub title: Option<String>,
    pub stand_md: Option<String>,
    pub agent_notes: Option<String>,
    pub body_md: Option<String>,
    pub kind: Option<String>,
    pub playbook: Option<Playbook>,
    pub reason: Option<String>,
    pub author: String,
}

/// The kinds of Verlauf entries, in the web's order, with its words.
pub fn entry_kinds() -> [(&'static str, &'static str); 4] {
    [
        ("note", messages::desktop_wiki_core_note()),
        ("decision", messages::desktop_wiki_core_decision()),
        ("learning", messages::desktop_wiki_core_insight()),
        ("correction", messages::desktop_wiki_core_correction()),
    ]
}

pub fn entry_kind_label(kind: &str) -> &str {
    entry_kinds().iter().find(|(k, _)| *k == kind).map_or(kind, |(_, label)| *label)
}

pub fn doc_kind_label(kind: &str) -> &str {
    match kind {
        "note" => messages::desktop_wiki_core_note(),
        "entity" => messages::desktop_wiki_core_knowledge_page(),
        "playbook" => messages::desktop_wiki_core_playbook(),
        other => other,
    }
}

/// `08.12.2026` in local time, as the web's `shortDate`; the value itself when it is no date.
pub fn short_date(value: &str) -> String {
    if let Some(at) = super::model::parse_time(value) {
        return at.with_timezone(&chrono::Local).format(messages::desktop_dates_numeric_date()).to_string();
    }
    match chrono::NaiveDate::parse_from_str(value.get(..10).unwrap_or(value), "%Y-%m-%d") {
        Ok(day) => day.format(messages::desktop_dates_numeric_date()).to_string(),
        Err(_) => value.to_string(),
    }
}

/// A suggested body against the page's: only the lines that change, `-` then `+`.
pub fn changed_lines(before: &str, after: &str) -> (Vec<String>, Vec<String>) {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    let gone = old[head..old.len() - tail].iter().map(|s| s.to_string()).collect();
    let came = new[head..new.len() - tail].iter().map(|s| s.to_string()).collect();
    (gone, came)
}

// ── Behind the page tree ─────────────────────────────────────────────────────────────────────

/// A project as `project.list` with `dormant` and `archived` returns it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectRow {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub status_text: Option<String>,
    pub dormant_at: Option<String>,
    pub archived_at: Option<String>,
}

/// The fade and sleep periods (`doc.settings`), only for the owner.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Periods {
    pub project_dormant_days: i64,
    pub page_verify_days: i64,
    pub playbook_verify_days: i64,
}

/// One import batch (`doc.import_list`), page by page.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Batch {
    pub id: String,
    pub created_at: String,
    pub label: String,
    /// The batch's import event: reverting it undoes the whole batch.
    pub event_id: Option<String>,
    pub actor: String,
    pub stats: Stats,
    pub sidecar: Vec<SidecarItem>,
    pub pending_total: i64,
    pub pages: Vec<ImportPage>,
    pub tasks: Vec<ImportTask>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Stats {
    pub filed: i64,
    pub dropped_duplicates: i64,
    pub low_confidence: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SidecarItem {
    pub doc: Option<String>,
    pub title: Option<String>,
    pub text: String,
    pub source: String,
    pub confidence: f64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ImportPage {
    pub slug: String,
    pub title: String,
    pub draft: bool,
    pub entries: Vec<ImportEntry>,
    pub suggestions: Vec<ImportSuggestion>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ImportEntry {
    pub id: String,
    pub text: String,
    pub source: String,
    pub quote: Option<String>,
    pub said_by: Option<String>,
    pub confidence: Option<f64>,
    pub review_state: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ImportSuggestion {
    pub id: String,
    pub stand_md: Option<String>,
    pub reason: Option<String>,
    pub resolved_at: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ImportTask {
    pub num: i64,
    pub title: String,
    pub status: String,
}

/// The two quiet views behind the page tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// "Ruhend & Verblasst": sleeping projects, faded, due and draft pages, the periods.
    Archive,
    /// "Import-Prüfung": batches page by page.
    Import,
}

/// What the archive view lists.
#[derive(Clone, Debug, Default)]
pub struct ArchiveData {
    pub projects: Vec<ProjectRow>,
    pub docs: Vec<DocItem>,
}

/// The state of the quiet views (on `Wiki`).
#[derive(Default)]
pub struct Views {
    pub open: Option<View>,
    pub archive: Option<ArchiveData>,
    /// The latest batches (`doc.import_list`, 20): the link counts what is open in them.
    pub imports: Option<Vec<Batch>>,
    pub batch: Option<String>,
    /// The imported fact being edited before it is taken: `(entry id, page slug, text)`.
    pub editing: Option<(String, String, TextEdit)>,
    pub periods: Option<Periods>,
    pub period_fields: [TextEdit; 3],
    pub busy: Option<String>,
    /// The low-confidence list of the batch is unfolded.
    pub sidecar_open: bool,
}

impl Views {
    /// What the "Import-Prüfung (n)" link counts: open items in the latest ten batches.
    pub fn pending_imports(&self) -> Option<i64> {
        let batches = self.imports.as_ref().filter(|b| !b.is_empty())?;
        Some(batches.iter().take(10).map(|b| b.pending_total).sum())
    }

    pub fn active_batch(&self) -> Option<&Batch> {
        let batches = self.imports.as_ref()?;
        batches.iter().find(|b| Some(&b.id) == self.batch.as_ref()).or_else(|| batches.first())
    }

    /// The archive's page list: faded, due and draft pages that are not archived.
    pub fn fading(&self) -> Vec<&DocItem> {
        self.archive.as_ref().map_or_else(Vec::new, |a| {
            a.docs.iter().filter(|d| d.archived_at.is_none() && (d.faded || d.stale || d.draft)).collect()
        })
    }
}

// ── On a page ────────────────────────────────────────────────────────────────────────────────

/// A new Verlauf entry being written.
#[derive(Default)]
pub struct EntryForm {
    pub kind: usize,
    pub source: TextEdit,
    pub text: TextEdit,
}

/// The memory of the open page and what is being edited in it (on `Page`).
#[derive(Default)]
pub struct PageMemory {
    /// From the last whole read of the page.
    pub data: Memory,
    pub stand: Option<TextEdit>,
    pub notes: Option<TextEdit>,
    pub notes_open: bool,
    pub entry: Option<EntryForm>,
    /// The project a playbook runs for, and whether its list is open.
    pub run_project: Option<String>,
    pub project_menu: bool,
    pub busy: Option<String>,
}

impl PageMemory {
    pub fn new(data: Memory) -> Self {
        Self { data, ..Self::default() }
    }

    /// Takes a whole read; an editor stays open with what was typed in it.
    pub fn take(&mut self, data: &Memory) {
        if data.whole() {
            self.data = data.clone();
        }
    }
}

/// One memory write, run on the wiki's thread: the operation is named where it is sent.
type Send = Box<dyn FnOnce(&mut dyn Backend) -> Result<Value> + std::marker::Send>;

/// What a memory write leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    /// Read the page again.
    Refresh,
    /// The page is gone from view (a rejected draft): back to the start.
    Leave,
}

/// Answers to memory calls.
pub enum Reply {
    /// A write on the open page, and the page read after it.
    Page { slug: String, key: String, message: String, after: After, result: Result<DocDetail> },
    /// The archive view's lists, and the owner's periods.
    Archive { result: Result<(Vec<ProjectRow>, Vec<DocItem>)>, periods: Option<Result<Periods>> },
    Imports(Result<Vec<Batch>>),
    /// A write from a quiet view.
    Views { key: String, message: String, result: Result<()> },
}

fn trimmed(text: &str) -> Value {
    let text = text.trim();
    if text.is_empty() { Value::Null } else { json!(text) }
}

/// The number typed into a period field, else its default, never below the floor.
fn days(text: &str, default: i64, floor: i64) -> i64 {
    text.trim().parse::<i64>().ok().filter(|n| *n != 0).unwrap_or(default).max(floor)
}

impl State {
    fn memory_page_slug(&self) -> Option<String> {
        self.wiki.page.as_ref().map(|p| p.slug().to_string())
    }

    /// One write on the open page: the op, then the page read again, so the Stand, the
    /// Verlauf and the suggestions shown are the server's.
    fn memory_write(&mut self, key: &str, send: Send, message: String, after: After, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        let Some(slug) = self.memory_page_slug() else { return };
        let Some(page) = self.wiki.page.as_mut() else { return };
        if page.mem.busy.is_some() {
            return;
        }
        page.mem.busy = Some(key.to_string());
        let key = key.to_string();
        let sent = self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                let result = send(api).and_then(|_| match after {
                    After::Refresh => api::call::<DocDetail>(api, "doc.get", json!({ "slug": slug })),
                    After::Leave => Ok(DocDetail { slug: slug.clone(), ..DocDetail::default() }),
                });
                WikiReply::Memory(Reply::Page { slug, key, message, after, result })
            }),
            tx,
        );
        if !sent {
            if let Some(page) = self.wiki.page.as_mut() {
                page.mem.busy = None;
            }
        }
    }

    pub fn memory_edit_stand(&mut self) {
        if let Some(page) = self.wiki.page.as_mut().filter(|_| !self.wiki.locked) {
            let mut edit = TextEdit::new(page.mem.data.stand_md.clone().unwrap_or_default());
            edit.focused = true;
            page.mem.stand = Some(edit);
        }
    }

    pub fn memory_edit_notes(&mut self) {
        if let Some(page) = self.wiki.page.as_mut().filter(|_| !self.wiki.locked) {
            let mut edit = TextEdit::new(page.mem.data.agent_notes.clone().unwrap_or_default());
            edit.focused = true;
            page.mem.notes = Some(edit);
            page.mem.notes_open = true;
        }
    }

    /// "Speichern" under the Stand: `doc.update` with the Stand alone (empty clears it).
    pub fn memory_save_stand(&mut self, tx: &mut Tx) {
        let Some(page) = &self.wiki.page else { return };
        let Some(edit) = &page.mem.stand else { return };
        let body = json!({ "slug": page.slug(), "standMd": trimmed(&edit.text) });
        self.memory_write("stand", Box::new(move |api: &mut dyn Backend| api::call(api, "doc.update", body)), messages::desktop_wiki_core_status_saved().into(), After::Refresh, tx);
    }

    /// "Speichern" under the agent notes: `doc.update` with the notes alone.
    pub fn memory_save_notes(&mut self, tx: &mut Tx) {
        let Some(page) = &self.wiki.page else { return };
        let Some(edit) = &page.mem.notes else { return };
        let body = json!({ "slug": page.slug(), "agentNotes": trimmed(&edit.text) });
        self.memory_write("notes", Box::new(move |api: &mut dyn Backend| api::call(api, "doc.update", body)), messages::desktop_wiki_core_agent_notes_saved().into(), After::Refresh, tx);
    }

    /// "Stimmt noch", "Wieder einblenden" and "Freigeben": `doc.verify`.
    pub fn memory_verify(&mut self, key: &str, tx: &mut Tx) {
        let Some(page) = &self.wiki.page else { return };
        let data = &page.mem.data;
        let message = if data.draft {
            messages::desktop_wiki_core_page_approved()
        } else if data.faded {
            messages::desktop_wiki_core_shown_again()
        } else {
            messages::desktop_wiki_core_status_confirmed()
        };
        let body = json!({ "slug": page.slug() });
        self.memory_write(key, Box::new(move |api: &mut dyn Backend| api::call(api, "doc.verify", body)), message.into(), After::Refresh, tx);
    }

    /// "Festhalten" / "Lösen": `doc.update` with `fixed` alone (human-only on the server).
    pub fn memory_toggle_fixed(&mut self, tx: &mut Tx) {
        let Some(page) = &self.wiki.page else { return };
        let fixed = !page.mem.data.fixed;
        let body = json!({ "slug": page.slug(), "fixed": fixed });
        let message = if fixed {
            messages::desktop_wiki_core_page_locked()
        } else {
            messages::desktop_wiki_core_page_unlocked()
        };
        self.memory_write("fixed", Box::new(move |api: &mut dyn Backend| api::call(api, "doc.update", body)), message.into(), After::Refresh, tx);
    }

    /// "Verwerfen" on an agent's draft: the page is archived, nothing deleted.
    pub fn memory_reject_draft(&mut self, tx: &mut Tx) {
        let Some(page) = &self.wiki.page else { return };
        let body = json!({ "slug": page.slug() });
        self.memory_write("reject", Box::new(move |api: &mut dyn Backend| api::call(api, "doc.archive", body)), messages::desktop_wiki_core_draft_discarded().into(), After::Leave, tx);
    }

    pub fn memory_resolve(&mut self, id: &str, apply: bool, tx: &mut Tx) {
        let body = json!({ "id": id });
        let (key, send, message): (String, Send, &str) = if apply {
            (format!("apply:{id}"), Box::new(move |api: &mut dyn Backend| api::call(api, "suggestion.apply", body)), messages::desktop_wiki_core_proposal_applied())
        } else {
            (format!("dismiss:{id}"), Box::new(move |api: &mut dyn Backend| api::call(api, "suggestion.dismiss", body)), messages::desktop_wiki_core_proposal_discarded())
        };
        self.memory_write(&key, send, message.into(), After::Refresh, tx);
    }

    pub fn memory_open_entry(&mut self) {
        if let Some(page) = self.wiki.page.as_mut().filter(|_| !self.wiki.locked) {
            if page.mem.entry.take().is_none() {
                let mut form = EntryForm::default();
                form.source.set_single_line(true);
                form.source.focused = true;
                page.mem.entry = Some(form);
            }
        }
    }

    /// "Speichern" under a new Verlauf entry: `doc.remember` as this person, with a source.
    pub fn memory_save_entry(&mut self, tx: &mut Tx) {
        let Some(page) = &self.wiki.page else { return };
        let Some(form) = &page.mem.entry else { return };
        let (text, source) = (form.text.text.trim().to_string(), form.source.text.trim().to_string());
        if text.is_empty() || source.is_empty() {
            return;
        }
        let kinds = entry_kinds();
        let kind = kinds[form.kind.min(kinds.len() - 1)].0;
        let body = json!({ "doc": page.slug(), "kind": kind, "text": text, "source": source });
        self.memory_write("entry", Box::new(move |api: &mut dyn Backend| api::call(api, "doc.remember", body)), messages::desktop_wiki_core_recorded().into(), After::Refresh, tx);
    }

    /// "n ältere Einträge anzeigen": the page read with its whole Verlauf.
    pub fn memory_all_verlauf(&mut self, tx: &mut Tx) {
        let Some(slug) = self.memory_page_slug() else { return };
        let Some(page) = self.wiki.page.as_mut() else { return };
        if page.mem.busy.is_some() {
            return;
        }
        page.mem.busy = Some("older".into());
        let sent = self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                let result = api::call::<DocDetail>(api, "doc.get", json!({ "slug": slug, "allVerlauf": true }));
                WikiReply::Memory(Reply::Page { slug, key: "older".into(), message: String::new(), after: After::Refresh, result })
            }),
            tx,
        );
        if !sent {
            if let Some(page) = self.wiki.page.as_mut() {
                page.mem.busy = None;
            }
        }
    }

    /// The project a playbook would run for: the chosen one, else the page's, else the first.
    pub fn memory_run_project(&self) -> Option<(String, String)> {
        let page = self.wiki.page.as_ref()?;
        let projects: Vec<&crate::api::Project> = self
            .model
            .data
            .as_ref()
            .map(|d| d.projects.iter().filter(|p| p.archived_at.is_none()).collect())
            .unwrap_or_default();
        let wanted = page.mem.run_project.clone().or_else(|| page.mem.data.project.clone());
        let pick = wanted.and_then(|slug| projects.iter().find(|p| p.slug == slug).copied()).or(projects.first().copied())?;
        Some((pick.slug.clone(), pick.name.clone()))
    }

    /// "Playbook starten": `doc.playbook` with a project makes one task per step.
    pub fn memory_run_playbook(&mut self, tx: &mut Tx) {
        let Some((project, _)) = self.memory_run_project() else { return };
        let Some(slug) = self.memory_page_slug() else { return };
        let message = messages::desktop_wiki_core_playbook_started(&project);
        self.memory_write("run-playbook", Box::new(move |api: &mut dyn Backend| api::call(api, "doc.playbook", json!({ "slug": slug, "project": project }))), message, After::Refresh, tx);
    }

    pub(super) fn memory_reply(&mut self, reply: Reply, tx: &mut Tx) {
        match reply {
            Reply::Page { slug, key, message, after, result } => {
                let page = self.wiki.page.as_mut().filter(|p| p.slug() == slug);
                if let Some(page) = page {
                    page.mem.busy = None;
                }
                match result {
                    Ok(doc) => {
                        if after == After::Leave {
                            if self.wiki.current() == Some(slug.as_str()) {
                                let id = self.wiki.page.as_ref().map(|p| p.doc.id.clone()).unwrap_or_default();
                                self.wiki.page = None;
                                self.wiki.drop_draft(&id);
                            }
                            self.wiki_load_docs(tx);
                        } else {
                            if let Some(page) = self.wiki.page.as_mut().filter(|p| p.slug() == slug || p.doc.id == doc.id) {
                                page.mem.take(&doc.memory);
                                match key.as_str() {
                                    "stand" => page.mem.stand = None,
                                    "notes" => page.mem.notes = None,
                                    "entry" => page.mem.entry = None,
                                    _ => {}
                                }
                            }
                            // The body and title as any newer read: kept when only the memory moved.
                            self.wiki_fresh(doc, tx);
                            if key != "older" {
                                self.wiki_load_docs(tx);
                            }
                        }
                        if !message.is_empty() {
                            self.notice(message, false);
                        }
                    }
                    Err(error) => self.error = Some(error.one_line()),
                }
            }
            Reply::Archive { result, periods } => {
                match result {
                    Ok((projects, docs)) => self.wiki.views.archive = Some(ArchiveData { projects, docs }),
                    Err(error) => self.error = Some(error.one_line()),
                }
                if let Some(Ok(periods)) = periods {
                    let fields = [periods.project_dormant_days, periods.page_verify_days, periods.playbook_verify_days];
                    for (field, value) in self.wiki.views.period_fields.iter_mut().zip(fields) {
                        if !field.focused {
                            *field = TextEdit::new(value.to_string());
                            field.set_single_line(true);
                        }
                    }
                    self.wiki.views.periods = Some(periods);
                }
            }
            Reply::Imports(result) => match result {
                Ok(batches) => self.wiki.views.imports = Some(batches),
                Err(error) => {
                    if self.wiki.views.open == Some(View::Import) {
                        self.error = Some(error.one_line());
                    }
                }
            },
            Reply::Views { key, message, result } => {
                self.wiki.views.busy = None;
                match result {
                    Ok(()) => {
                        if key.starts_with("edit:") {
                            self.wiki.views.editing = None;
                        }
                        self.notice(message, false);
                        self.wiki_load_docs(tx);
                        // A page open behind the view shows what changed on it.
                        self.wiki_refetch_open(tx);
                    }
                    Err(error) => self.error = Some(error.one_line()),
                }
            }
        }
    }

    fn wiki_refetch_open(&mut self, tx: &mut Tx) {
        if let Some(slug) = self.wiki.page.as_ref().filter(|p| !p.in_flight).map(|p| p.slug().to_string()) {
            self.wiki_run(Box::new(move |api: &mut dyn Backend| WikiReply::Fresh(api::call(api, "doc.get", json!({ "slug": slug })))), tx);
        }
    }

    // ── Behind the page tree ─────────────────────────────────────────────────────────────

    /// Opens "Ruhend & Verblasst" or "Import-Prüfung" in place of the page.
    pub fn memory_show(&mut self, view: View, tx: &mut Tx) {
        if !self.area_on("wiki") {
            return;
        }
        self.model.show(crate::state::Screen::Wiki);
        self.wiki_leave(tx);
        self.wiki.opening = None;
        self.wiki.missing = None;
        self.wiki.drawer = false;
        self.wiki.views.open = Some(view);
        self.memory_reload_views(tx);
    }

    pub fn memory_close_view(&mut self) {
        self.wiki.views.open = None;
        self.wiki.views.editing = None;
    }

    /// Reads what the quiet views show: the batches always (the link counts them), the
    /// archive lists while that view is open.
    pub fn memory_reload_views(&mut self, tx: &mut Tx) {
        self.wiki_run(
            Box::new(|api: &mut dyn Backend| WikiReply::Memory(Reply::Imports(api::call(api, "doc.import_list", json!({ "limit": 20 }))))),
            tx,
        );
        if self.wiki.views.open != Some(View::Archive) {
            return;
        }
        let owner = self.model.data.as_ref().is_some_and(|d| d.me.role == "owner");
        self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                let projects = api::call::<Vec<ProjectRow>>(api, "project.list", json!({ "dormant": true, "archived": true }));
                let docs = api::call::<Vec<DocItem>>(api, "doc.list", json!({ "archived": true, "limit": 200 }));
                let periods = owner.then(|| api::call::<Periods>(api, "doc.settings", json!({})));
                WikiReply::Memory(Reply::Archive { result: projects.and_then(|p| docs.map(|d| (p, d))), periods })
            }),
            tx,
        );
    }

    /// One write from a quiet view, then the views and the tree read again.
    fn memory_views_write(&mut self, key: String, send: Send, message: String, tx: &mut Tx) {
        if self.wiki.locked || self.wiki.views.busy.is_some() {
            return;
        }
        self.wiki.views.busy = Some(key.clone());
        let sent = self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                let result = send(api).map(|_| ());
                WikiReply::Memory(Reply::Views { key, message, result })
            }),
            tx,
        );
        if !sent {
            self.wiki.views.busy = None;
        }
    }

    /// "Aufwecken": a sleeping project wakes (`project.restore`).
    pub fn memory_wake(&mut self, slug: &str, name: &str, tx: &mut Tx) {
        let body = json!({ "slug": slug });
        self.memory_views_write(format!("wake:{slug}"), Box::new(move |api: &mut dyn Backend| api::call(api, "project.restore", body)), messages::desktop_wiki_core_woken_again(name), tx);
    }

    /// "Freigeben", "Stimmt noch" and "Wieder einblenden" in the archive list.
    pub fn memory_verify_listed(&mut self, slug: &str, tx: &mut Tx) {
        let doc = self.wiki.views.archive.as_ref().and_then(|a| a.docs.iter().find(|d| d.slug == slug));
        let (key, message) = match doc {
            Some(d) if d.draft => (format!("approve:{slug}"), messages::desktop_wiki_core_page_approved()),
            Some(d) if d.faded => (format!("verify:{slug}"), messages::desktop_wiki_core_shown_again()),
            _ => (format!("verify:{slug}"), messages::desktop_wiki_core_status_confirmed()),
        };
        let body = json!({ "slug": slug });
        self.memory_views_write(key, Box::new(move |api: &mut dyn Backend| api::call(api, "doc.verify", body)), message.into(), tx);
    }

    /// "Verwerfen" on a draft in the archive list.
    pub fn memory_reject_listed(&mut self, slug: &str, tx: &mut Tx) {
        let body = json!({ "slug": slug });
        self.memory_views_write(format!("reject:{slug}"), Box::new(move |api: &mut dyn Backend| api::call(api, "doc.archive", body)), messages::desktop_wiki_core_draft_discarded().into(), tx);
    }

    /// "Fristen speichern" (owner only): the web's floors and defaults.
    pub fn memory_save_periods(&mut self, tx: &mut Tx) {
        let [dormant, pages, playbooks] = &self.wiki.views.period_fields;
        let body = json!({
            "projectDormantDays": days(&dormant.text, 14, 1),
            "pageVerifyDays": days(&pages.text, 180, 7),
            "playbookVerifyDays": days(&playbooks.text, 90, 7),
        });
        for field in &mut self.wiki.views.period_fields {
            field.focused = false;
        }
        self.memory_views_write("periods".into(), Box::new(move |api: &mut dyn Backend| api::call(api, "doc.settings", body)), messages::desktop_wiki_core_memory_settings_saved().into(), tx);
    }

    pub fn memory_pick_batch(&mut self, id: &str) {
        self.wiki.views.batch = Some(id.to_string());
        self.wiki.views.editing = None;
    }

    /// One decision in the import review (`doc.import_review`).
    pub fn memory_review(&mut self, page: &str, decision: &'static str, entry: Option<&str>, tx: &mut Tx) {
        let Some(batch) = self.wiki.views.active_batch() else { return };
        let title = batch.pages.iter().find(|p| p.slug == page).map(|p| p.title.clone()).unwrap_or_default();
        let mut body = json!({ "importId": batch.id, "doc": page, "decision": decision });
        let message = match decision {
            "accept_all" => messages::desktop_wiki_core_all_applied(title),
            "reject_all" => messages::desktop_wiki_core_all_discarded(title),
            "accept" => messages::desktop_wiki_core_applied().into(),
            "reject" => messages::desktop_wiki_core_discarded().into(),
            _ => messages::desktop_wiki_core_edited_and_applied().into(),
        };
        if let Some(entry) = entry {
            body["entryId"] = json!(entry);
        }
        let key = format!("{decision}:{}", entry.unwrap_or(page));
        if decision == "edit" {
            let Some((id, _, text)) = &self.wiki.views.editing else { return };
            if Some(id.as_str()) != entry || text.text.trim().is_empty() {
                return;
            }
            body["text"] = json!(text.text.trim());
            let key = format!("edit:{id}");
            self.memory_views_write(key, Box::new(move |api: &mut dyn Backend| api::call(api, "doc.import_review", body)), message, tx);
            return;
        }
        self.memory_views_write(key, Box::new(move |api: &mut dyn Backend| api::call(api, "doc.import_review", body)), message, tx);
    }

    pub fn memory_edit_imported(&mut self, entry: &str, page: &str) {
        let text = self
            .wiki
            .views
            .active_batch()
            .and_then(|b| b.pages.iter().flat_map(|p| &p.entries).find(|e| e.id == entry))
            .map(|e| e.text.clone())
            .unwrap_or_default();
        let mut edit = TextEdit::new(text);
        edit.focused = true;
        self.wiki.views.editing = Some((entry.to_string(), page.to_string(), edit));
    }

    /// "Übernehmen" / "Verwerfen" on a Stand suggestion of the batch.
    pub fn memory_resolve_imported(&mut self, id: &str, apply: bool, tx: &mut Tx) {
        let body = json!({ "id": id });
        let (send, message): (Send, &str) = if apply {
            (Box::new(move |api: &mut dyn Backend| api::call(api, "suggestion.apply", body)), messages::desktop_wiki_core_status_proposal_applied())
        } else {
            (Box::new(move |api: &mut dyn Backend| api::call(api, "suggestion.dismiss", body)), messages::desktop_wiki_core_status_proposal_discarded())
        };
        let key = format!("{}:{id}", if apply { "sug-apply" } else { "sug-dismiss" });
        self.memory_views_write(key, send, message.into(), tx);
    }

    /// "Ganzen Import rückgängig machen": `history.revert` on the batch's import event.
    pub fn memory_revert_batch(&mut self, tx: &mut Tx) {
        let Some(batch) = self.wiki.views.active_batch() else { return };
        let Some(event) = batch.event_id.clone() else { return };
        let key = format!("revert:{}", batch.id);
        self.memory_views_write(key, Box::new(move |api: &mut dyn Backend| api::call(api, "history.revert", json!({ "id": event }))), messages::desktop_wiki_core_import_reverted().into(), tx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wiki::tests::{deliver, held, mock, open, queued, run_job, save, server, settle, switch_wiki, type_body};
    use crate::wiki::Status;

    fn tx() -> Tx {
        Tx::default()
    }

    fn notice(state: &State) -> Option<String> {
        state.activity.notice.as_ref().map(|(text, _)| text.clone())
    }

    fn calls(state: &mut State, op: &str) -> Vec<Value> {
        mock(state).calls.iter().filter(|(name, _)| name == op).map(|(_, body)| body.clone()).collect()
    }

    fn mem(state: &State) -> &Memory {
        &state.wiki.page.as_ref().expect("open page").mem.data
    }

    fn type_into(edit: Option<&mut TextEdit>, text: &str) {
        edit.expect("field open").replace_text(text.to_string());
    }

    #[test]
    fn a_stand_or_note_edit_sends_only_that_field_and_leaves_the_body_byte_for_byte() {
        let mut state = held();
        let slug = "farnquadrat-handbuch";
        open(&mut state, slug);
        let before = server(&mut state, slug).body_md;
        state.memory_edit_stand();
        type_into(state.wiki.page.as_mut().unwrap().mem.stand.as_mut(), "  Läuft. Zertifikat ist erneuert.  ");
        state.memory_save_stand(&mut tx());
        settle(&mut state);
        assert_eq!(notice(&state).as_deref(), Some("Stand gespeichert."));
        state.memory_edit_notes();
        type_into(state.wiki.page.as_mut().unwrap().mem.notes.as_mut(), "Glasurregal: Fach B");
        state.memory_save_notes(&mut tx());
        settle(&mut state);
        assert_eq!(notice(&state).as_deref(), Some("Agenten-Notizen gespeichert."));
        assert_eq!(
            calls(&mut state, "doc.update"),
            vec![
                json!({ "slug": slug, "standMd": "Läuft. Zertifikat ist erneuert." }),
                json!({ "slug": slug, "agentNotes": "Glasurregal: Fach B" }),
            ],
            "no body, no title, no version check: only the field"
        );
        assert_eq!(server(&mut state, slug).body_md, before);
        assert_eq!(mock(&mut state).stand_of(slug).as_deref(), Some("Läuft. Zertifikat ist erneuert."));
        let page = state.wiki.page.as_ref().unwrap();
        assert!(page.mem.stand.is_none() && page.mem.notes.is_none());
        assert_eq!(page.mem.data.stand_md.as_deref(), Some("Läuft. Zertifikat ist erneuert."));
        assert_eq!(page.mem.data.agent_notes.as_deref(), Some("Glasurregal: Fach B"));
        assert!(!page.pending() && page.conflict.is_none() && page.saved_body == before);
        // Emptying the Stand clears it, as on the web.
        state.memory_edit_stand();
        type_into(state.wiki.page.as_mut().unwrap().mem.stand.as_mut(), "   ");
        state.memory_save_stand(&mut tx());
        settle(&mut state);
        assert_eq!(calls(&mut state, "doc.update").last(), Some(&json!({ "slug": slug, "standMd": null })));
    }

    #[test]
    fn a_body_edit_saved_after_a_stand_edit_goes_through_without_a_conflict() {
        let mut state = held();
        let slug = "farnquadrat-handbuch";
        open(&mut state, slug);
        let stored = server(&mut state, slug).body_md;
        type_body(&mut state, &format!("{stored}\n\nNeuer Absatz von mir."));
        let expect = state.wiki.page.as_ref().unwrap().stored().unwrap();
        // The Stand edit is queued first and moves the page's version; the body save was read
        // against the older one.
        state.memory_edit_stand();
        type_into(state.wiki.page.as_mut().unwrap().mem.stand.as_mut(), "Neu.");
        state.memory_save_stand(&mut tx());
        save(&mut state);
        while run_job(&mut state) {}
        while deliver(&mut state) {}
        settle(&mut state);
        let page = state.wiki.page.as_ref().unwrap();
        assert_eq!(page.status, Status::Saved);
        assert!(page.conflict.is_none() && !page.blocked && !page.pending());
        let doc = server(&mut state, slug);
        assert_eq!(doc.body_md, expect);
        assert_eq!(mock(&mut state).stand_of(slug).as_deref(), Some("Neu."));
        let bodies: Vec<Value> = calls(&mut state, "doc.update");
        assert!(bodies.iter().all(|b| b.get("standMd").is_none() || (b.get("bodyMd").is_none() && b.get("title").is_none())));
        assert_eq!(bodies.iter().filter(|b| b.get("bodyMd").is_some()).count(), 2, "the save went again on the newer version");
    }

    #[test]
    fn an_agents_fact_and_suggestions_show_on_the_page_and_a_person_decides_them() {
        let mut state = held();
        let slug = "onboarding";
        mock(&mut state).agent_remembers(slug, "Zugänge kommen jetzt per Ticket.", "Z-50");
        let take = mock(&mut state).agent_suggests(slug, Some("Zugänge kommen per Ticket."), None, "Z-50");
        let drop = mock(&mut state).agent_suggests(slug, Some("Etwas anderes."), None, "Z-51");
        open(&mut state, slug);
        let body = server(&mut state, slug).body_md;
        let first = &mem(&state).verlauf()[0];
        assert_eq!((first.text.as_str(), first.source.as_str()), ("Zugänge kommen jetzt per Ticket.", "Z-50"));
        assert_eq!((first.actor.as_deref(), first.actor_kind.as_deref()), (Some("claude-toni"), Some("agent")));
        assert!(mem(&state).suggestions().iter().any(|s| s.id == take));
        state.memory_resolve(&take, true, &mut tx());
        settle(&mut state);
        assert_eq!(notice(&state).as_deref(), Some("Vorschlag übernommen."));
        assert_eq!(mock(&mut state).stand_of(slug).as_deref(), Some("Zugänge kommen per Ticket."));
        assert_eq!(mem(&state).stand_md.as_deref(), Some("Zugänge kommen per Ticket."));
        state.memory_resolve(&drop, false, &mut tx());
        settle(&mut state);
        assert_eq!(notice(&state).as_deref(), Some("Vorschlag verworfen."));
        assert!(!mem(&state).suggestions().iter().any(|s| s.id == take || s.id == drop));
        assert_eq!(mock(&mut state).stand_of(slug).as_deref(), Some("Zugänge kommen per Ticket."));
        assert_eq!(server(&mut state, slug).body_md, body);
        assert_eq!(state.wiki.page.as_ref().unwrap().saved_body, body);
    }

    #[test]
    fn taking_an_agents_body_change_over_unsaved_text_asks_and_keeps_the_text() {
        let mut state = held();
        let slug = "onboarding";
        let id = mock(&mut state).agent_suggests(slug, None, Some("# Onboarding\n\nNeu vom Agenten.\n"), "Umbau");
        open(&mut state, slug);
        let page = state.wiki.page.as_ref().unwrap();
        let sug = page.mem.data.suggestions().iter().find(|s| s.id == id).unwrap();
        let (gone, came) = changed_lines(&page.saved_body, sug.body_md.as_deref().unwrap());
        assert!(came.contains(&"Neu vom Agenten.".to_string()) && !gone.is_empty());
        type_body(&mut state, "# Onboarding\n\nMeine Änderung.\n");
        state.memory_resolve(&id, true, &mut tx());
        settle(&mut state);
        let page = state.wiki.page.as_ref().unwrap();
        assert_eq!(page.status, Status::Conflict);
        assert!(page.blocked && page.pending());
        assert!(page.doc_editor.edit.text.contains("Meine Änderung."));
        assert_eq!(page.conflict.as_ref().unwrap().body_md, "# Onboarding\n\nNeu vom Agenten.\n");
        assert!(calls(&mut state, "doc.update").is_empty(), "nothing of mine was sent over it");
    }

    #[test]
    fn confirming_a_due_page_publishing_a_draft_and_rejecting_one() {
        let mut state = held();
        open(&mut state, "release-prozess");
        assert!(mem(&state).stale && mem(&state).structured());
        state.memory_verify("verify", &mut tx());
        settle(&mut state);
        assert!(!mem(&state).stale && mem(&state).verified_at.is_some());
        assert_eq!(notice(&state).as_deref(), Some("Stand bestätigt."));
        open(&mut state, "bereitschaft");
        assert!(mem(&state).draft);
        state.memory_verify("approve", &mut tx());
        settle(&mut state);
        assert!(!mem(&state).draft);
        assert_eq!(notice(&state).as_deref(), Some("Seite freigegeben."));
        mock(&mut state).agent_imports("Call 09.12.", &[], Some(("wartung", "Wartung")));
        open(&mut state, "wartung");
        assert!(mem(&state).draft);
        state.memory_reject_draft(&mut tx());
        settle(&mut state);
        assert!(state.wiki.page.is_none());
        assert_eq!(notice(&state).as_deref(), Some("Entwurf verworfen."));
        assert_eq!(calls(&mut state, "doc.archive"), vec![json!({ "slug": "wartung" })]);
        assert!(state.wiki.archived.iter().any(|d| d.slug == "wartung"));
    }

    #[test]
    fn a_person_adds_a_verlauf_entry_with_its_kind_and_source() {
        let mut state = held();
        open(&mut state, "onboarding");
        state.memory_open_entry();
        {
            let form = state.wiki.page.as_mut().unwrap().mem.entry.as_mut().unwrap();
            form.kind = 1;
            form.text.replace_text("Neue Leute starten montags.".to_string());
        }
        state.memory_save_entry(&mut tx());
        assert!(calls(&mut state, "doc.remember").is_empty(), "no source, no entry");
        state.wiki.page.as_mut().unwrap().mem.entry.as_mut().unwrap().source.replace_text(" Teamrunde 09.12. ".to_string());
        state.memory_save_entry(&mut tx());
        settle(&mut state);
        assert_eq!(
            calls(&mut state, "doc.remember"),
            vec![json!({ "doc": "onboarding", "kind": "decision", "text": "Neue Leute starten montags.", "source": "Teamrunde 09.12." })]
        );
        assert_eq!(notice(&state).as_deref(), Some("Im Verlauf festgehalten."));
        assert!(state.wiki.page.as_ref().unwrap().mem.entry.is_none());
        let first = &mem(&state).verlauf()[0];
        assert_eq!((first.kind.as_str(), first.text.as_str(), first.actor.as_deref()), ("decision", "Neue Leute starten montags.", Some("toni")));
    }

    #[test]
    fn older_entries_load_on_request() {
        let mut state = held();
        for n in 0..12 {
            mock(&mut state).agent_remembers("onboarding", &format!("Fakt {n}"), "Z-1");
        }
        open(&mut state, "onboarding");
        assert_eq!(mem(&state).verlauf().len(), 10);
        assert!(mem(&state).older_verlauf_count >= 2);
        state.memory_all_verlauf(&mut tx());
        settle(&mut state);
        assert_eq!(mem(&state).older_verlauf_count, 0);
        assert!(mem(&state).verlauf().len() >= 12);
    }

    #[test]
    fn a_playbook_runs_for_the_project_picked() {
        let mut state = held();
        open(&mut state, "release-prozess");
        assert_eq!(mem(&state).playbook.as_ref().map(|p| p.steps.len()), Some(3));
        assert!(state.memory_run_project().is_some());
        state.wiki.page.as_mut().unwrap().mem.run_project = Some("glutbogen".into());
        assert_eq!(state.memory_run_project(), Some(("glutbogen".into(), "Glutbogen".into())));
        state.memory_run_playbook(&mut tx());
        settle(&mut state);
        assert_eq!(calls(&mut state, "doc.playbook"), vec![json!({ "slug": "release-prozess", "project": "glutbogen" })]);
        assert_eq!(notice(&state).as_deref(), Some("Playbook für glutbogen gestartet."));
    }

    #[test]
    fn the_import_review_takes_one_fact_declines_one_edits_one_and_reverts_the_batch() {
        let mut state = held();
        mock(&mut state).agent_imports("Call 09.12.", &[("onboarding", "Fakt A"), ("onboarding", "Fakt B"), ("onboarding", "Fakt C")], Some(("wartung", "Wartung")));
        state.memory_show(View::Import, &mut tx());
        settle(&mut state);
        assert!(state.wiki.views.pending_imports().unwrap() >= 4);
        let batch = state.wiki.views.active_batch().unwrap().clone();
        assert_eq!(batch.label, "Call 09.12.");
        let page = batch.pages.iter().find(|p| p.slug == "onboarding").unwrap();
        let id = |text: &str| page.entries.iter().find(|e| e.text == text).unwrap().id.clone();
        let (a, b, c) = (id("Fakt A"), id("Fakt B"), id("Fakt C"));
        state.memory_review("onboarding", "accept", Some(&a), &mut tx());
        settle(&mut state);
        state.memory_review("onboarding", "reject", Some(&b), &mut tx());
        settle(&mut state);
        state.memory_edit_imported(&c, "onboarding");
        state.wiki.views.editing.as_mut().unwrap().2.replace_text("Fakt C, genauer".to_string());
        state.memory_review("onboarding", "edit", Some(&c), &mut tx());
        settle(&mut state);
        assert!(state.wiki.views.editing.is_none());
        assert_eq!(notice(&state).as_deref(), Some("Bearbeitet und übernommen."));
        let verlauf = mock(&mut state).verlauf_of("onboarding");
        assert!(verlauf.contains(&"Fakt A".to_string()) && verlauf.contains(&"Fakt C, genauer".to_string()));
        assert!(!verlauf.contains(&"Fakt B".to_string()));
        let reviews = calls(&mut state, "doc.import_review");
        assert_eq!(reviews[2]["text"], json!("Fakt C, genauer"));
        state.memory_revert_batch(&mut tx());
        settle(&mut state);
        assert_eq!(notice(&state).as_deref(), Some("Ganzen Import rückgängig gemacht."));
        assert_eq!(calls(&mut state, "history.revert"), vec![json!({ "id": batch.event_id.clone().unwrap() })]);
        assert!(mock(&mut state).import_reverted());
        let verlauf = mock(&mut state).verlauf_of("onboarding");
        assert!(!verlauf.iter().any(|t| t.starts_with("Fakt")), "the batch's facts are reverted: {verlauf:?}");
        assert!(state.wiki.archived.iter().any(|d| d.slug == "wartung"), "its new page is archived, not deleted");
        assert!(state.wiki.views.imports.as_ref().unwrap().iter().all(|b| b.id != batch.id));
    }

    #[test]
    fn the_archive_wakes_a_sleeping_project_and_only_the_owner_sets_the_periods() {
        let mut state = held();
        state.memory_show(View::Archive, &mut tx());
        settle(&mut state);
        let data = state.wiki.views.archive.clone().unwrap();
        assert!(data.projects.iter().any(|p| p.slug == "messestand" && p.dormant_at.is_some()));
        let fading: Vec<String> = state.wiki.views.fading().iter().map(|d| d.slug.clone()).collect();
        assert!(fading.contains(&"bereitschaft".into()) && fading.contains(&"release-prozess".into()));
        assert_eq!(state.wiki.views.period_fields[1].text, "180");
        state.memory_wake("messestand", "Messestand", &mut tx());
        settle(&mut state);
        assert_eq!(notice(&state).as_deref(), Some("Messestand wieder aufgeweckt."));
        assert!(state.wiki.views.archive.as_ref().unwrap().projects.iter().all(|p| p.dormant_at.is_none()));
        state.memory_verify_listed("release-prozess", &mut tx());
        settle(&mut state);
        assert!(!state.wiki.views.fading().iter().any(|d| d.slug == "release-prozess"));
        state.wiki.views.period_fields[0].replace_text("21".to_string());
        state.wiki.views.period_fields[2].replace_text("3".to_string());
        state.memory_save_periods(&mut tx());
        settle(&mut state);
        assert_eq!(
            calls(&mut state, "doc.settings").into_iter().find(|b| b != &json!({})).as_ref(),
            Some(&json!({ "projectDormantDays": 21, "pageVerifyDays": 180, "playbookVerifyDays": 7 }))
        );
        assert_eq!(notice(&state).as_deref(), Some("Gedächtnis-Einstellungen gespeichert."));

        let mut member = held();
        member.model.data.as_mut().unwrap().me.role = "member".into();
        member.memory_show(View::Archive, &mut tx());
        settle(&mut member);
        assert!(member.wiki.views.archive.is_some() && member.wiki.views.periods.is_none());
        assert!(calls(&mut member, "doc.settings").is_empty());
    }

    #[test]
    fn with_the_wiki_switched_off_no_memory_write_is_sent() {
        let mut state = held();
        open(&mut state, "farnquadrat-handbuch");
        state.memory_edit_stand();
        switch_wiki(&mut state, false);
        state.memory_save_stand(&mut tx());
        state.memory_verify("verify", &mut tx());
        state.memory_show(View::Import, &mut tx());
        state.memory_wake("messestand", "Messestand", &mut tx());
        assert_eq!(queued(&state), 0);
        let page = state.wiki.page.as_ref().unwrap();
        assert!(page.mem.busy.is_none() && page.mem.stand.is_some(), "the Stand stays open with what was typed");
    }


    #[test]
    fn only_changed_lines_are_shown_for_a_suggested_body() {
        let (gone, came) = changed_lines("# A\n\nalt\n\nEnde", "# A\n\nneu\nmehr\n\nEnde");
        assert_eq!(gone, vec!["alt"]);
        assert_eq!(came, vec!["neu", "mehr"]);
    }

    #[test]
    fn periods_keep_the_web_floors_and_defaults() {
        assert_eq!(days("", 14, 1), 14);
        assert_eq!(days("0", 180, 7), 180);
        assert_eq!(days("3", 180, 7), 7);
        assert_eq!(days("45", 90, 7), 45);
    }

    #[test]
    fn dates_read_as_the_web_shows_them() {
        assert_eq!(short_date("2026-12-08"), "08.12.2026");
        assert_eq!(short_date("kein Datum"), "kein Datum");
    }
}
