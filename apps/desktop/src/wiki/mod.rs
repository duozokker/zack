//! The wiki client: the page tree with create, move, search and archive; a unified live
//! rich-text document editor (`doc::RichDoc`) with autosave, conflict handling, offline draft
//! recovery, Ctrl/Cmd+S, uploads, versions, backlinks and undo. Writes run on their own thread
//! (`api::Worker`), never blocking the task snapshot.

pub mod api;
pub mod doc;
pub mod edit;
pub mod memory;
pub mod mock;
pub mod model;

use crate::i18n::messages;
use crate::State;
use crate::api::{ApiError, Result};
use crate::state::Screen;
use api::{Backend, Job, Worker};
use doc::{Embed, RichDoc};
use model::{Backlink, DocDetail, DocItem, SearchHit, Target, Version};
use rune::{Block as RichBlock, Key, KeyEvent, Mark, TextEdit, Tx, WakeKey};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

const SAVE_WAKE: WakeKey = WakeKey::new(41);
const TOAST_WAKE: WakeKey = WakeKey::new(42);
const SEARCH_WAKE: WakeKey = WakeKey::new(43);
/// Search runs once typing pauses this long, so writes behind it on the wiki's thread are not
/// kept waiting by every keystroke's query.
const SEARCH_DELAY: f64 = 0.25;
/// Autosave runs this long after the last change, as on the web.
pub const SAVE_DELAY: f64 = 0.7;
/// "Gespeichert" fades after this long.
pub const SAVED_FOR: f64 = 1.8;
/// Closing or signing out waits this long for the network in all; what is not confirmed by
/// then is kept on disk.
const SETTLE_FOR: Duration = Duration::from_secs(3);

/// What the link field reads as an address, not a page to find (the web's `looksLikeUrl`).
pub fn looks_like_url(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    ["http://", "https://", "mailto:", "/", "#"].iter().any(|p| lower.starts_with(p)) || is_domain_path(value)
}

/// `example.com` or `example.com/pfad`.
fn is_domain_path(value: &str) -> bool {
    let (host, path) = value.split_once('/').map_or((value, ""), |(h, p)| (h, p));
    let word = |w: &str| !w.is_empty() && w.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-');
    let labels: Vec<&str> = host.split('.').collect();
    labels.len() >= 2 && labels.iter().all(|l| word(l)) && !path.contains(char::is_whitespace)
}

/// A domain typed without a scheme (`zack.example/docs`): it gets `https://`.
fn is_bare_domain(value: &str) -> bool {
    let first = value.split(['/', '?', '#']).next().unwrap_or("");
    let labels: Vec<&str> = first.split('.').collect();
    !value.contains(':') && labels.len() >= 2 && labels.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-'))
}

/// Keep auto-slug working for untouched titles created in either language.
fn is_placeholder_title(title: &str) -> bool {
    use crate::i18n::Lang;
    [Lang::De, Lang::En].iter().any(|&lang| {
        title == messages::desktop_wiki_core_untitled_in(lang) ||
        title == messages::desktop_wiki_core_legacy_untitled_in(lang)
    })
}

/// The answers the wiki's jobs bring back.
pub enum Reply {
    Docs(Result<Vec<DocItem>>),
    /// `doc.list` with `archived: true`, for "Archiv (n)".
    ArchiveList(Result<Vec<DocItem>>),
    /// An archived page brought back from the archive list.
    Unarchived { result: Result<()> },
    /// An archived page deleted for good from the archive list (`doc.delete`).
    Deleted { message: String, events: Vec<String>, result: Result<()> },
    Doc { slug: String, result: Result<DocDetail> },
    /// The open page as the server has it now, to follow remote edits.
    Fresh(Result<DocDetail>),
    Created(Result<DocDetail>),
    /// `slug` is the slug used to send the request (before any `newSlug` rename);
    /// `body` is what was sent (`None` when only the title changed).
    Saved { slug: String, body: Option<String>, title: String, result: Result<DocDetail>, fresh: Option<DocDetail> },
    Moved { result: Result<()>, undo: Option<UndoAction> },
    Pinned { slug: String, pinned: bool, result: Result<(Option<String>, Vec<String>)> },
    Backlinks { slug: String, result: Result<Vec<Backlink>> },
    Archived { message: String, events: Vec<String>, result: Result<()> },
    Undone { slug: Option<String>, result: Result<()>, remaining: Option<UndoAction> },
    Placed { slug: String, result: Result<DocDetail>, upload: bool },
    Versions { slug: String, result: Result<Vec<Version>> },
    VersionBody { slug: String, version: Version, result: Result<Option<String>> },
    Restored { slug: String, result: Result<(DocDetail, Vec<String>)> },
    Search { query: String, result: Result<Vec<SearchHit>> },
    Nothing,
    /// `cue`: a file from disk (drop or picker) sounds at the result; pasted images do not.
    Uploaded { origin: Origin, result: Result<UploadResult>, cue: bool },
    Downloaded { id: String, purpose: Purpose, result: Result<(String, Vec<u8>)> },
    /// Stand, Verlauf, suggestions and the views behind the tree (`memory`).
    Memory(memory::Reply),
}

/// Result of a file upload: structured metadata plus canonical Markdown for offline/left-page fallback.
#[derive(Clone, Debug)]
pub struct UploadResult {
    pub name: String,
    pub id: String,
    pub image: bool,
    pub markdown: String,
}

/// Where an upload was started: its page slug, and the caret offset in `doc_editor.edit.text` then.
#[derive(Clone, Debug)]
pub struct Origin {
    /// The page's immutable id: a first title save may change its slug while the file uploads.
    pub doc: String,
    pub slug: String,
    pub at: usize,
    pub base: String,
    /// For a file drop, track the start of the next line, which moves past earlier inserts.
    before_line: bool,
}

impl Origin {
    fn insert_at(&self, now: &str) -> usize {
        let at = map_anchor(&self.base, now, self.at);
        if self.before_line {
            return now.get(..at).and_then(|prefix| prefix.rfind('\n')).unwrap_or(at);
        }
        at
    }

    fn set_drop_anchor(&mut self, end: usize) {
        self.before_line = self.base.as_bytes().get(end) == Some(&b'\n');
        self.at = end + usize::from(self.before_line);
    }
}

/// `at` in `base`, moved through the edit that turned `base` into `now`.
fn map_anchor(base: &str, now: &str, at: usize) -> usize {
    let change = edit::diff_splice(base, now, (0, 0));
    if at < change.start {
        at
    } else if at >= change.end {
        at + change.text.len() - (change.end - change.start)
    } else {
        change.start + change.text.len()
    }
    .min(now.len())
}

/// What a downloaded file is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purpose {
    Image,
    Open,
    Save(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Idle,
    Dirty,
    Saving,
    Saved,
    Error,
    Conflict,
    /// The edit cannot be stored without changing text nobody touched (or without losing
    /// some of it): kept as a draft on this device, not sent.
    Refused(Refusal),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Untouched,
    Lossy,
}

impl Refusal {
    pub fn message(self) -> &'static str {
        match self {
            Self::Untouched => messages::desktop_wiki_core_refused_untouched(),
            Self::Lossy => messages::desktop_wiki_core_refused_lossy(),
        }
    }
}

/// A wiki change the shell's undo stack can take back (`crate::api::Undo::Wiki`).
#[derive(Clone, Debug)]
pub enum UndoAction {
    Move(Vec<String>),
    Pin(Vec<String>),
    Archive(Vec<String>),
    Delete(Vec<String>),
    Revert { slug: String, events: Vec<String> },
}

impl UndoAction {
    pub fn forget_event(&mut self, id: &str) -> bool {
        match self {
            Self::Move(events) | Self::Pin(events) | Self::Archive(events) | Self::Delete(events) | Self::Revert { events, .. } => {
                events.retain(|event| event != id);
                !events.is_empty()
            }
        }
    }

    pub fn keep_events_of(&mut self, other: &Self) -> bool {
        let (Self::Move(theirs) | Self::Pin(theirs) | Self::Archive(theirs) | Self::Delete(theirs) | Self::Revert { events: theirs, .. }) = other;
        let (Self::Move(events) | Self::Pin(events) | Self::Archive(events) | Self::Delete(events) | Self::Revert { events, .. }) = self;
        events.retain(|event| theirs.contains(event));
        !events.is_empty()
    }

    fn with_events(&self, events: Vec<String>) -> Self {
        match self {
            Self::Move(_) => Self::Move(events),
            Self::Pin(_) => Self::Pin(events),
            Self::Archive(_) => Self::Archive(events),
            Self::Delete(_) => Self::Delete(events),
            Self::Revert { slug, .. } => Self::Revert { slug: slug.clone(), events },
        }
    }
}

/// The versions sheet.
pub struct History {
    pub versions: Option<Result<Vec<Version>>>,
    pub loading: Option<String>,
    pub selected: usize,
}

/// The `/` or `+` block menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slash {
    /// Byte offset of `/` in `doc_editor.edit.text`, or the caret when opened via `+`.
    pub at: usize,
    pub query: String,
    pub selected: usize,
    /// True when opened from a `+` handle button (no `/` to delete on pick).
    pub from_plus: bool,
}

/// Inline link picker opened by `[[` or `@`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkPicker {
    pub at: usize,
    pub trigger: edit::LinkTrigger,
    pub query: String,
    pub selected: usize,
}

/// One candidate entry in the `[[` / `@` link picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkCandidateKind {
    Page,
    Task,
    Project,
    Person,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkCandidate {
    pub kind: LinkCandidateKind,
    pub title: String,
    pub subtitle: String,
    pub insert_text: String,
    pub insert_url: Option<String>,
}

/// Floating link bar / editor popover (from clicking a web link or pressing `⌘K`).
#[derive(Clone, Debug)]
pub struct LinkBar {
    pub range: (usize, usize),
    pub text: TextEdit,
    pub url: TextEdit,
    /// True when showing the edit inputs; false when showing the compact preview bar (Öffnen / Bearbeiten / Entfernen).
    pub editing: bool,
    pub is_existing: bool,
    initial_text: String,
    initial_url: String,
}

impl LinkBar {
    fn dirty(&self) -> bool {
        self.editing && (self.text.text != self.initial_text || self.url.text != self.initial_url)
    }
}

/// "Verschieben …" picker for moving a page to a project or under another page.
pub struct MovePicker {
    pub slug: String,
    pub title: String,
    pub query: TextEdit,
    pub selected: usize,
}

/// One destination option inside `MovePicker`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveOption {
    pub label: String,
    pub subtitle: String,
    pub target: Target,
    pub depth: usize,
}

/// The open wiki page, directly editable in place.
pub struct Page {
    /// The server version this page is based on.
    pub doc: DocDetail,
    pub title: TextEdit,
    pub doc_editor: RichDoc,
    pub saved_body: String,
    pub saved_title: String,
    /// True right after 1-step creation as `Neue Seite`: first title rename also updates the slug.
    pub auto_slug: bool,
    pub status: Status,
    pub saved_at: f64,
    pub due: Option<f64>,
    pub in_flight: bool,
    pub again: bool,
    /// A conflict or unconfirmed draft waits for a decision: no saves until resolved.
    pub blocked: bool,
    pub conflict: Option<DocDetail>,
    pub uploads: usize,
    pub slash: Option<Slash>,
    pub link_picker: Option<LinkPicker>,
    pub link_bar: Option<LinkBar>,
    /// Whether the `Text ▾` block-converter dropdown inside the floating Formatleiste is open.
    pub format_convert: bool,
    /// Line index whose `⠿` block-actions menu is open.
    pub block_menu: Option<usize>,
    /// Code-block run index whose language selector dropdown is open.
    pub lang_picker: Option<usize>,
    /// Narrow-window "Inhalt" TOC popover.
    pub toc_menu: bool,
    /// Pages linking to this page (`doc.backlinks`).
    pub backlinks: Option<Vec<Backlink>>,
    pub history: Option<History>,
    /// An older version shown read-only, with its body.
    pub preview: Option<(Version, String)>,
    /// The previewed version parsed like the live page, cut into read-only stretches.
    pub preview_parts: Vec<doc::Shown>,
    pub restoring: bool,
    pub restore_after_save: Option<String>,
    /// Recovered draft timestamp, waiting for "Entwurf speichern" / "Verwerfen".
    pub draft: Option<String>,
    /// The body (if any) and title of the save currently in flight.
    sending: Option<(Option<String>, String)>,
    /// A save whose answer never came (timeout, dropped connection): the server may hold it
    /// or not. Kept, and in any draft, until a read shows which.
    unconfirmed: Option<(Option<String>, String)>,
    /// The page's memory: Stand, agent notes, Verlauf, suggestions, playbook.
    pub mem: memory::PageMemory,
}

impl Page {
    fn new(doc: DocDetail) -> Self {
        let doc_memory = doc.memory.clone();
        let title = TextEdit::new(&doc.title);
        let doc_editor = RichDoc::from_markdown(&doc.body_md);
        Self {
            saved_body: doc.body_md.clone(),
            saved_title: doc.title.clone(),
            title,
            doc_editor,
            auto_slug: false,
            doc,
            status: Status::Idle,
            saved_at: 0.0,
            due: None,
            in_flight: false,
            again: false,
            blocked: false,
            conflict: None,
            uploads: 0,
            slash: None,
            link_picker: None,
            link_bar: None,
            format_convert: false,
            block_menu: None,
            lang_picker: None,
            toc_menu: false,
            backlinks: None,
            history: None,
            preview: None,
            preview_parts: Vec::new(),
            restoring: false,
            restore_after_save: None,
            draft: None,
            sending: None,
            unconfirmed: None,
            mem: memory::PageMemory::new(doc_memory),
        }
    }

    pub fn slug(&self) -> &str {
        &self.doc.slug
    }

    /// The Markdown that would be stored now: an untouched document returns the server's bytes;
    /// in an edited one every byte outside the blocks the edit touched stays as stored. `Err`
    /// (with what to tell the person) when that cannot be promised: then nothing is sent.
    pub fn stored(&self) -> std::result::Result<String, Refusal> {
        if !self.doc_editor.dirty {
            return Ok(self.doc_editor.to_markdown());
        }
        let fresh = doc::serialize_checked(&self.doc_editor).ok_or(Refusal::Lossy)?;
        doc::write_back(&self.saved_body, &fresh).ok_or(Refusal::Untouched)
    }

    /// The page as Markdown for copying, downloading and local drafts: what would be stored,
    /// or the editor's own text where storing is refused.
    pub fn markdown(&self) -> String {
        self.stored().unwrap_or_else(|_| self.doc_editor.to_markdown())
    }

    /// Why the edited body cannot be stored, if it cannot.
    pub fn refusal(&self) -> Option<Refusal> {
        if self.body_changed() { self.stored().err() } else { None }
    }

    fn body_changed(&self) -> bool {
        if !self.doc_editor.dirty {
            self.doc_editor.raw_source().unwrap_or("") != self.saved_body
        } else {
            // Edited back to what is stored (even when stored differently written): no change.
            self.doc_editor.to_markdown() != doc::canonical(&self.saved_body)
        }
    }

    fn next_title(&self) -> String {
        let typed = self.title.text.replace('\n', " ");
        let typed = typed.trim();
        if typed.is_empty() { self.saved_title.clone() } else { typed.to_string() }
    }

    /// Changes not on the server yet.
    pub fn pending(&self) -> bool {
        self.body_changed() || self.next_title() != self.saved_title || self.unconfirmed.is_some()
    }

    /// The `doc.update` payload for what changed here, with only the changed fields.
    fn payload(&self, taken_slugs: &HashSet<String>) -> Option<(Value, Option<String>, String)> {
        let title = self.next_title();
        // A refused body is not sent (see `refusal`); a changed title still is.
        let body = if self.body_changed() { self.stored().ok() } else { None };
        if body.is_none() && title == self.saved_title {
            return None;
        }
        let mut payload = json!({ "slug": self.doc.slug, "expectedUpdatedAt": self.doc.updated_at });
        if let Some(body) = &body {
            payload["bodyMd"] = json!(body);
        }
        if title != self.saved_title {
            payload["title"] = json!(title);
            if self.auto_slug && !is_placeholder_title(&title) {
                let candidate = model::free_slug(&title, taken_slugs);
                if candidate != self.doc.slug {
                    payload["newSlug"] = json!(candidate);
                }
            }
        }
        Some((payload, body, title))
    }

    /// Takes the server's version into the fields, preserving the cursor position on remote updates.
    pub(crate) fn apply_server(&mut self, next: DocDetail) {
        self.doc_editor.apply_remote(&next.body_md);
        self.title.replace_text(&next.title);
        self.saved_body = next.body_md.clone();
        self.saved_title = next.title.clone();
        self.doc = next;
    }

    /// Dismisses transient editor popovers (slash menu, link picker/bar, block menu, language picker).
    pub fn close_popovers(&mut self) {
        self.slash = None;
        self.link_picker = None;
        self.link_bar = None;
        self.format_convert = false;
        self.block_menu = None;
        self.lang_picker = None;
        self.toc_menu = false;
    }
}

/// Text that could not be saved when the window closed or the session ended, kept on disk
/// until it is saved or thrown away.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Draft {
    pub server: String,
    pub account: String,
    pub doc: String,
    pub slug: String,
    pub base: String,
    pub title: Option<Field>,
    pub body: Option<Field>,
    pub at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Field {
    pub base: String,
    pub mine: String,
    pub sent: Option<String>,
}

impl Field {
    fn ours(&self, server: &str) -> bool {
        server == self.base || self.sent.as_deref() == Some(server)
    }
}

fn read_drafts(path: &std::path::Path) -> Vec<Draft> {
    std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn write_drafts(path: &std::path::Path, drafts: &[Draft]) -> std::io::Result<()> {
    write_drafts_with(path, drafts, |file, bytes| std::io::Write::write_all(file, bytes))
}

fn write_drafts_with(
    path: &std::path::Path,
    drafts: &[Draft],
    write: impl FnOnce(&mut std::fs::File, &[u8]) -> std::io::Result<()>,
) -> std::io::Result<()> {
    if drafts.is_empty() {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_vec_pretty(drafts).map_err(std::io::Error::other)?;
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&temporary).and_then(|mut file| {
        write(&mut file, &json)?;
        file.sync_all()
    });
    match written.and_then(|_| std::fs::rename(&temporary, path)) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(&temporary);
            Err(error)
        }
    }
}

/// Lays a kept draft over the server's copy of its page.
fn recover(page: &mut Page, draft: Draft) {
    let server = page.doc.clone();
    let mut clash = false;
    if let Some(field) = &draft.body {
        if server.body_md != field.mine {
            page.doc_editor = RichDoc::from_markdown(&field.mine);
            if !field.ours(&server.body_md) {
                clash = true;
                page.saved_body = field.base.clone();
            }
        }
    }
    if let Some(field) = &draft.title {
        if server.title != field.mine {
            page.title.replace_text(field.mine.clone());
            if !field.ours(&server.title) {
                clash = true;
                page.saved_title = field.base.clone();
            }
        }
    }
    if !page.pending() && !clash {
        return;
    }
    page.blocked = true;
    if clash {
        page.conflict = Some(server);
        page.status = Status::Conflict;
    } else {
        page.draft = Some(draft.at);
    }
}

/// Where a dragged page would land in the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Drop {
    Row(String, Zone),
    Section(Option<String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Before,
    Inside,
    After,
}

/// The payload of a page dragged in the tree.
#[derive(Clone, Debug)]
pub struct Dragged(pub String);

pub enum Image {
    Loading,
    Fetched(Vec<u8>),
    Ready(rune::Image),
    Failed(String),
}

enum Link {
    None,
    Mock(Box<mock::Mock>),
    Live { ops: Worker<Reply>, files: Worker<Reply> },
    #[cfg(test)]
    Held { mock: Box<mock::Mock>, jobs: std::collections::VecDeque<Job<Reply>>, replies: std::collections::VecDeque<Reply> },
}

pub struct Wiki {
    /// The page column's text width at the last layout: images never grow past it.
    pub reading_w: std::cell::Cell<f32>,
    pub docs: Option<Result<Vec<DocItem>>>,
    /// Archived pages (`doc.list` with `archived: true`) for "Archiv (n)" under the tree.
    pub archived: Vec<DocItem>,
    /// The archive list is open.
    pub archive_open: bool,
    /// The archived page being brought back ("Stellt her …").
    pub unarchiving: Option<String>,
    /// The archived page whose "Löschen" was pressed once and now asks "Endgültig löschen".
    pub delete_armed: Option<String>,
    /// The archived page being deleted ("Löscht …").
    pub deleting: Option<String>,
    /// A page to archive once the edits on it (and its subpages) are on the server.
    archiving: Option<String>,
    /// A left page stands in as the open one for a moment (`wiki_left_save`).
    standing_in: bool,
    pub page: Option<Page>,
    /// "Ruhend & Verblasst" and "Import-Prüfung" behind the page tree.
    pub views: memory::Views,
    pub opening: Option<String>,
    pub missing: Option<String>,
    pub collapsed: HashSet<String>,
    pub focused: Option<String>,
    /// Whether the user hid the 264 px Seitenbaum on a wide window.
    pub tree_hidden: bool,
    pub search: TextEdit,
    pub search_selected: usize,
    searched: String,
    search_due: Option<f64>,
    search_next: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    search_queued: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub hits: Option<(String, Result<Vec<SearchHit>>)>,
    /// The tree row whose `⋯` menu is open.
    pub menu: Option<String>,
    pub page_menu: bool,
    pub project_menu: bool,
    /// Open "Verschieben …" picker dialog.
    pub moving: Option<MovePicker>,
    pub drop: Option<Drop>,
    /// Pages left with unsaved text or in-flight saves.
    pub left: Vec<Page>,
    pub images: HashMap<String, Image>,
    images_ready: usize,
    cache: Option<rune::ImageCache>,
    /// The tree as a drawer on narrow windows (< 1200 px).
    pub drawer: bool,
    /// Drop target highlight for files over the page.
    pub file_hover: bool,
    /// Fallback field for events arriving after a page or widget closes.
    pub spare: TextEdit,
    link: Link,
    config: Option<crate::config::Config>,
    pub drafts_path: Option<PathBuf>,
    pub drafts: Vec<Draft>,
    drafts_offered: bool,
    server: String,
    account: Option<String>,
    settling: bool,
    uploads: usize,
    upload_exit_blocked: bool,
    allow_exit_without_uploads: bool,
    /// Signing out: no new edits or uploads until the session ends or stays.
    pub locked: bool,
    pub revoked: bool,
    settle_for: Duration,
    /// A section of the page to bring into view once it shows (the digest's "Ansehen" opens a
    /// page at its suggestions, as the web's `#vorschlaege`).
    pub reveal: Option<&'static str>,
}

impl Default for Wiki {
    fn default() -> Self {
        let mut search = TextEdit::default();
        search.set_single_line(true);
        Self {
            reading_w: std::cell::Cell::new(660.0),
            docs: None,
            archived: Vec::new(),
            archive_open: false,
            unarchiving: None,
            delete_armed: None,
            deleting: None,
            archiving: None,
            standing_in: false,
            page: None,
            views: memory::Views::default(),
            opening: None,
            missing: None,
            collapsed: load_collapsed(),
            focused: None,
            tree_hidden: false,
            search,
            search_selected: 0,
            searched: String::new(),
            search_due: None,
            search_next: Default::default(),
            search_queued: Default::default(),
            hits: None,
            menu: None,
            page_menu: false,
            project_menu: false,
            moving: None,
            drop: None,
            left: Vec::new(),
            images: HashMap::new(),
            images_ready: 0,
            cache: None,
            drawer: false,
            file_hover: false,
            spare: TextEdit::default(),
            link: Link::None,
            config: None,
            drafts_path: crate::config::dir().ok().map(|dir| dir.join("desktop-wiki-drafts.json")),
            drafts: Vec::new(),
            drafts_offered: false,
            server: String::new(),
            account: None,
            settling: false,
            uploads: 0,
            upload_exit_blocked: false,
            allow_exit_without_uploads: false,
            locked: false,
            revoked: false,
            settle_for: SETTLE_FOR,
            reveal: None,
        }
    }
}

impl Wiki {
    pub fn mock(main: &crate::mock::Mock, data: Option<&crate::api::Snapshot>) -> Self {
        let seed = main.wiki_seed();
        let projects = data.map(|d| d.projects.iter().map(|p| (p.id.clone(), p.slug.clone())).collect()).unwrap_or_default();
        let me = data.map(|d| (d.me.id.clone(), d.me.handle.clone())).unwrap_or_default();
        let mut wiki = Self { link: Link::Mock(Box::new(mock::Mock::new(seed, projects, me))), ..Self::default() };
        wiki.use_drafts("mock");
        wiki
    }

    pub fn use_drafts(&mut self, server: &str) {
        self.server = server.to_string();
        self.drafts = self.drafts_path.as_deref().map(read_drafts).unwrap_or_default();
    }

    fn own_drafts(&self) -> impl Iterator<Item = &Draft> {
        let account = self.account.clone();
        self.drafts.iter().filter(move |d| d.server == self.server && account.as_deref() == Some(d.account.as_str()))
    }

    fn draft_for(&self, doc: &str) -> Option<&Draft> {
        self.own_drafts().find(|d| d.doc == doc)
    }

    fn keep_draft(&mut self, page: &Page) -> std::io::Result<String> {
        let account = self.account.clone().ok_or_else(|| std::io::Error::other("no account"))?; // i18n-ignore: diagnostic or server error discriminator
        let path = self.drafts_path.clone().ok_or_else(|| std::io::Error::other("no config directory"))?; // i18n-ignore: diagnostic or server error discriminator
        let at = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S%.3f+00").to_string();
        let (sent_body, sent_title) = match page.sending.as_ref().or(page.unconfirmed.as_ref()) {
            Some((body, title)) => (body.clone(), Some(title.clone())),
            None => (None, None),
        };
        let field = |base: &str, mine: String, sent: Option<String>| {
            (mine != base || sent.as_deref().is_some_and(|sent| sent != base)).then(|| Field { base: base.to_string(), mine, sent })
        };
        let draft = Draft {
            server: self.server.clone(),
            account,
            doc: page.doc.id.clone(),
            slug: page.slug().to_string(),
            base: page.doc.updated_at.clone(),
            title: field(&page.saved_title, page.next_title(), sent_title),
            body: field(&page.saved_body, page.markdown(), sent_body),
            at: at.clone(),
        };
        let mut drafts = self.drafts.clone();
        drafts.retain(|d| !(d.server == draft.server && d.account == draft.account && d.doc == draft.doc));
        drafts.push(draft);
        write_drafts(&path, &drafts)?;
        self.drafts = drafts;
        Ok(at)
    }

    fn drop_draft(&mut self, doc: &str) {
        let Some(account) = self.account.clone() else { return };
        let before = self.drafts.len();
        let server = self.server.clone();
        self.drafts.retain(|d| !(d.server == server && d.account == account && d.doc == doc));
        if self.drafts.len() != before {
            if let Some(path) = &self.drafts_path {
                let _ = write_drafts(path, &self.drafts);
            }
        }
    }

    pub fn connect(&mut self, config: &crate::config::Config, waker: &rune::Waker) {
        if matches!(self.link, Link::Mock(_)) {
            return;
        }
        self.config = Some(config.clone());
        self.use_drafts(&config.url);
        self.link = Link::Live {
            ops: Worker::start("zack-wiki", config.clone(), Duration::from_secs(8), waker.clone()),
            files: Worker::start("zack-files", config.clone(), Duration::from_secs(90), waker.clone()),
        };
    }

    pub fn list(&self) -> &[DocItem] {
        match &self.docs {
            Some(Ok(docs)) => docs,
            _ => &[],
        }
    }


    pub fn current(&self) -> Option<&str> {
        self.page.as_ref().map(Page::slug)
    }

    pub fn sections(&self, data: Option<&crate::api::Snapshot>) -> Vec<model::Section> {
        let projects: Vec<(String, String)> =
            data.map(|d| d.projects.iter().map(|p| (p.slug.clone(), p.name.clone())).collect()).unwrap_or_default();
        model::sections(self.list(), &projects)
    }

    /// Unfolds a page AND its ancestors once, when it is opened, so the tree shows where it is.
    /// Folding any of them afterwards is the reader's call, like in Notion: nothing holds them open.
    fn unfold_path(&mut self, id: &str) {
        let parent = self.list().iter().find(|d| d.id == id).and_then(|d| d.parent_id.clone());
        let mut path: Vec<String> = model::ancestors(self.list(), parent.as_deref()).into_iter().map(|d| d.id.clone()).collect();
        path.push(id.to_string());
        let before = self.collapsed.len();
        self.collapsed.retain(|c| !path.contains(c));
        if self.collapsed.len() != before {
            store_collapsed(&self.collapsed);
        }
    }

    /// Pinned pages from the server's doc list, oldest pin first (`Angeheftet` order per `wiki-design.md`).
    pub fn pinned_docs(&self) -> Vec<&DocItem> {
        let mut pinned: Vec<&DocItem> = self.list().iter().filter(|d| d.is_pinned()).collect();
        pinned.sort_by(|a, b| a.pinned_at.cmp(&b.pinned_at).then(a.title.cmp(&b.title)));
        pinned
    }

    /// Direct child pages ("Unterseiten") of `doc_id` in server order.
    pub fn children_of(&self, doc_id: &str) -> Vec<&DocItem> {
        self.list().iter().filter(|d| d.parent_id.as_deref() == Some(doc_id)).collect()
    }

    /// Instant local title matches for the search field (`wiki-design.md`).
    /// Pages the link field offers for what was typed (the web's `LinkEditor`): none for an
    /// address, else up to six whose title matches every word.
    pub fn link_pages(&self, query: &str) -> Vec<(String, String)> {
        let query = query.trim();
        if query.is_empty() || looks_like_url(query) {
            return Vec::new();
        }
        let parts: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_string).collect();
        self.list()
            .iter()
            .filter(|doc| {
                let title = doc.title.to_lowercase();
                let words: Vec<&str> = title.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
                parts.iter().all(|part| words.iter().any(|w| w.starts_with(part.as_str())) || title.contains(part.as_str()))
            })
            .take(6)
            .map(|doc| (doc.slug.clone(), doc.title.clone()))
            .collect()
    }

    pub fn instant_matches(&self) -> Vec<(String, String)> {
        let q = self.search.text.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let mut prefix = Vec::new();
        let mut contains = Vec::new();
        for doc in self.list() {
            let lower = doc.title.to_lowercase();
            if lower.starts_with(&q) {
                prefix.push((doc.slug.clone(), doc.title.clone()));
            } else if lower.contains(&q) || doc.slug.to_lowercase().contains(&q) {
                contains.push((doc.slug.clone(), doc.title.clone()));
            }
        }
        prefix.extend(contains);
        prefix.truncate(12);
        prefix
    }

    /// Combined search results: instant title hits first, then deduplicated "Im Text" hits with snippets.
    pub fn search_results(&self) -> (Vec<(String, String)>, Vec<SearchHit>) {
        let title_hits = self.instant_matches();
        let seen: HashSet<&str> = title_hits.iter().map(|(s, _)| s.as_str()).collect();
        let text_hits = match &self.hits {
            Some((q, Ok(hits))) if q == self.search.text.trim() => hits
                .iter()
                .filter(|h| !seen.contains(h.slug.as_str()))
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        (title_hits, text_hits)
    }

    /// The empty wiki, for its scene.
    pub fn clear_demo(&mut self) {
        if let Link::Mock(mock) = &mut self.link {
            mock.clear();
        }
        self.docs = None;
    }

    pub fn image(&self, id: &str) -> Option<&Image> {
        self.images.get(id)
    }
}

fn collapsed_file() -> Option<PathBuf> {
    crate::config::dir().ok().map(|dir| dir.join("desktop-wiki.json"))
}

fn load_collapsed() -> HashSet<String> {
    collapsed_file()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<Vec<String>>(&bytes).ok())
        .map(|ids| ids.into_iter().collect())
        .unwrap_or_default()
}

fn store_collapsed(collapsed: &HashSet<String>) {
    let Some(path) = collapsed_file() else { return };
    let mut ids: Vec<&String> = collapsed.iter().collect();
    ids.sort();
    if let (Some(dir), Ok(json)) = (path.parent(), serde_json::to_vec(&ids)) {
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(path, json);
    }
}

/// Local wording for the two server move errors.
fn move_error(error: &ApiError) -> String {
    if error.message.starts_with("Move child documents") { // i18n-ignore: diagnostic or server error discriminator
        return messages::desktop_wiki_core_move_children_first().into();
    }
    if error.message.starts_with("A document cannot be moved under itself") || error.message.contains("parent cycle") { // i18n-ignore: diagnostic or server error discriminator
        return messages::desktop_wiki_core_move_under_self().into();
    }
    error.one_line()
}

/// The image ids `![…](/api/v1/files/<id>)` in a Markdown body.
pub fn image_ids(markdown: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut rest = markdown;
    while let Some(at) = rest.find("](/api/v1/files/") {
        let before = &rest[..at];
        let image = before.rfind("![").is_some_and(|open| !before[open..].contains('\n'));
        let tail = &rest[at + "](/api/v1/files/".len()..];
        let end = tail.find(|c: char| c == ')' || c.is_whitespace() || c == '?').unwrap_or(tail.len());
        // The same validated id as live images: nothing else reaches the downloader.
        if image && doc::valid_file_id(&tail[..end]) && !ids.iter().any(|id| id == &tail[..end]) {
            ids.push(tail[..end].to_string());
        }
        rest = &tail[end..];
    }
    ids
}

impl State {
    /// Whether the wiki area is known to be on: a snapshot has arrived and does not switch it
    /// off. Without that, the wiki makes no call at all.
    pub fn wiki_area_confirmed(&self) -> bool {
        self.model.data.is_some() && self.area_on("wiki")
    }

    /// The wiki area was switched off (here or on another device): nothing queued runs any
    /// more, and edits not on the server yet stay on this device as drafts.
    pub fn wiki_area_off(&mut self) {
        self.wiki.search_due = None;
        if let Ok(mut next) = self.wiki.search_next.lock() {
            *next = None;
        }
        self.wiki.opening = None;
        let left = std::mem::take(&mut self.wiki.left);
        let open = self.wiki.page.take();
        for page in left.iter().chain(open.iter()) {
            if page.pending() || page.sending.is_some() {
                let _ = self.wiki.keep_draft(page);
            }
        }
        self.wiki.left = left;
        self.wiki.page = open;
    }

    fn wiki_run(&mut self, job: Job<Reply>, tx: &mut Tx) -> bool {
        if !self.wiki_area_confirmed() {
            return false;
        }
        match &mut self.wiki.link {
            Link::Mock(mock) => {
                let reply = job(mock.as_mut());
                self.wiki_reply(reply, tx);
                true
            }
            Link::Live { ops, .. } => {
                let sent = ops.send(job);
                if !sent {
                    self.error = Some(messages::desktop_wiki_core_offline().into());
                }
                sent
            }
            #[cfg(test)]
            Link::Held { jobs, .. } => {
                jobs.push_back(job);
                true
            }
            Link::None => false,
        }
    }

    fn wiki_files(&mut self, job: Job<Reply>, tx: &mut Tx) -> bool {
        if !self.wiki_area_confirmed() {
            return false;
        }
        match &mut self.wiki.link {
            Link::Mock(mock) => {
                let reply = job(mock.as_mut());
                self.wiki_reply(reply, tx);
                true
            }
            Link::Live { files, .. } => {
                let sent = files.send(job);
                if !sent {
                    self.error = Some(messages::desktop_wiki_core_offline().into());
                }
                sent
            }
            #[cfg(test)]
            Link::Held { jobs, .. } => {
                jobs.push_back(job);
                true
            }
            Link::None => false,
        }
    }

    fn wiki_upload(&mut self, doc: &str, job: Job<Reply>, tx: &mut Tx) {
        self.wiki.allow_exit_without_uploads = false;
        self.wiki.uploads += 1;
        if let Some(page) = self.wiki_page_of(doc) {
            page.uploads += 1;
        }
        if !self.wiki_files(job, tx) {
            self.wiki.uploads -= 1;
            if let Some(page) = self.wiki_page_of(doc) {
                page.uploads -= 1;
            }
        }
    }

    fn wiki_upload_link_finished(&mut self) {
        self.wiki.uploads = self.wiki.uploads.saturating_sub(1);
        if self.wiki.uploads == 0 {
            self.wiki.upload_exit_blocked = false;
            self.wiki.allow_exit_without_uploads = false;
        }
    }

    pub fn wiki_connect(&mut self) {
        if let (Some(config), Some(waker)) = (&self.config, &self.waker) {
            self.wiki.connect(config, waker);
        }
    }

    pub fn wiki_resume(&mut self) {
        let mut tx = Tx::default();
        self.wiki_load_docs(&mut tx);
        if let Some(slug) = self.wiki.opening.take() {
            self.wiki_open(&slug, &mut tx);
        }
    }

    pub fn wiki_poll(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        loop {
            let reply = match &self.wiki.link {
                Link::Live { ops, files } => ops.results.try_recv().ok().or_else(|| files.results.try_recv().ok()),
                _ => None,
            };
            let Some(reply) = reply else { break };
            self.wiki_reply(reply, tx);
            changed = true;
        }
        if let Some(page) = &self.wiki.page {
            if page.due.is_some_and(|due| clock >= due) {
                self.wiki_save(tx);
                changed = true;
            } else if page.status == Status::Saved && clock >= page.saved_at + SAVED_FOR {
                if let Some(page) = &mut self.wiki.page {
                    page.status = Status::Idle;
                }
                changed = true;
            }
        }
        self.wiki_decode();
        let ready = self.wiki.images.values().filter(|i| matches!(i, Image::Ready(image) if image.is_ready())).count();
        if ready != self.wiki.images_ready {
            self.wiki.images_ready = ready;
            changed = true;
        }
        changed |= self.wiki_search(clock, tx);
        changed
    }

    pub fn wiki_show(&mut self, tx: &mut Tx) {
        self.wiki_leave(tx);
        self.wiki.missing = None;
        self.wiki.opening = None;
        self.wiki_load_docs(tx);
    }

    pub fn wiki_load_docs(&mut self, tx: &mut Tx) {
        self.wiki_run(
            Box::new(|api: &mut dyn Backend| Reply::Docs(api::call(api, "doc.list", json!({ "limit": 500 })))),
            tx,
        );
        self.wiki_run(
            Box::new(|api: &mut dyn Backend| {
                Reply::ArchiveList(api::call(api, "doc.list", json!({ "limit": 500, "archived": true })))
            }),
            tx,
        );
        self.memory_reload_views(tx);
    }

    /// "Wiederherstellen" in the archive list: the page comes back with the subpages archived
    /// with it (`doc.restore` without a version), as on the web.
    pub fn wiki_unarchive(&mut self, slug: &str, tx: &mut Tx) {
        if self.wiki.locked || self.wiki.unarchiving.is_some() {
            return;
        }
        self.wiki.unarchiving = Some(slug.to_string());
        let slug = slug.to_string();
        let sent = self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                let result = api::call::<Value>(api, "doc.restore", json!({ "slug": slug })).map(|_| ());
                Reply::Unarchived { result }
            }),
            tx,
        );
        if !sent {
            self.wiki.unarchiving = None;
        }
    }

    /// "Löschen" in the archive list: the first press arms the row ("Endgültig löschen"), the
    /// second deletes the page with the subpages archived with it and their versions
    /// (`doc.delete` with `children`), with an undo, as on the web.
    pub fn wiki_delete(&mut self, slug: &str, tx: &mut Tx) {
        if self.wiki.locked || self.wiki.deleting.is_some() || self.wiki.unarchiving.is_some() {
            return;
        }
        if self.wiki.delete_armed.as_deref() != Some(slug) {
            self.wiki.delete_armed = Some(slug.to_string());
            return;
        }
        self.wiki.delete_armed = None;
        self.wiki.deleting = Some(slug.to_string());
        let title = self.wiki.archived.iter().find(|d| d.slug == slug).map(|d| d.title.clone()).unwrap_or_default();
        let message = messages::desktop_wiki_core_deleted(&title);
        let slug = slug.to_string();
        let sent = self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                let mut events = Vec::new();
                let result = api.call("doc.delete", json!({ "slug": slug, "children": true })).map(|(data, ev)| {
                    match data.get("eventId").and_then(Value::as_str) {
                        Some(id) => events.push(id.to_string()),
                        None => events.extend(ev),
                    }
                });
                Reply::Deleted { message, events, result }
            }),
            tx,
        );
        if !sent {
            self.wiki.deleting = None;
        }
    }

    /// Opens a page AND unfolds its children in the tree (`wiki-design.md`).
    pub fn wiki_open(&mut self, slug: &str, tx: &mut Tx) {
        if !self.area_on("wiki") { return; }
        self.model.show(Screen::Wiki);
        if let Some(id) = self.wiki.list().iter().find(|d| d.slug == slug).map(|d| d.id.clone()) {
            self.wiki.unfold_path(&id);
        }
        if self.wiki.current() == Some(slug) {
            self.wiki.drawer = false;
            return;
        }
        self.wiki_leave(tx);
        self.wiki.drawer = false;
        self.wiki.missing = None;
        self.wiki.focused = Some(slug.to_string());
        if self.wiki.docs.is_none() {
            self.wiki_load_docs(tx);
        }
        if let Some(index) = self.wiki.left.iter().position(|p| p.slug() == slug) {
            let page = self.wiki.left.remove(index);
            let images = page.doc_editor.image_ids();
            let open_slug = page.slug().to_string();
            self.wiki.page = Some(page);
            self.wiki_fetch_ids(images, tx);
            self.wiki_load_backlinks(&open_slug, tx);
            return;
        }
        self.wiki.opening = Some(slug.to_string());
        let slug = slug.to_string();
        self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                let result = api::call(api, "doc.get", json!({ "slug": slug }));
                Reply::Doc { slug, result }
            }),
            tx,
        );
    }

    /// Opens a page at one of its sections (`wiki-suggestions`): at once when the page is
    /// already here, else when its read arrives.
    pub fn wiki_open_at(&mut self, slug: &str, key: &'static str, tx: &mut Tx) {
        self.wiki.reveal = Some(key);
        self.wiki_open(slug, tx);
        if self.wiki.opening.is_none() && self.wiki.reveal.take().is_some() {
            tx.scroll_into_view(key);
        }
    }

    /// Leaves the open page: pending edits are saved first, and the page stays in `left` until confirmed.
    pub fn wiki_leave(&mut self, tx: &mut Tx) {
        self.memory_close_view();
        self.wiki.menu = None;
        self.wiki.page_menu = false;
        self.wiki.project_menu = false;
        self.wiki.moving = None;
        let Some(page) = &self.wiki.page else { return };
        let unsaved = page.pending() || page.in_flight || page.blocked || page.uploads > 0;
        if self.area_on("wiki") && page.pending() && !page.blocked {
            self.wiki_save(tx);
        }
        let page = self.wiki.page.take();
        if let (true, Some(mut page)) = (unsaved, page) {
            page.close_popovers();
            page.history = None;
            page.preview = None;
            self.wiki.left.retain(|p| p.slug() != page.slug());
            self.wiki.left.push(page);
        }
    }

    pub fn wiki_flush(&mut self, tx: &mut Tx) {
        if self.wiki.page.as_ref().is_some_and(Page::pending) {
            self.wiki_save(tx);
        }
    }

    /// Creation is 1-step (no unsubmitted sidebar title box).
    pub fn wiki_has_unsubmitted_title(&self) -> bool {
        false
    }

    pub fn wiki_has_unsaved_text(&self) -> bool {
        self.wiki.uploads > 0
            || self
                .wiki
                .page
                .iter()
                .chain(&self.wiki.left)
                .any(|p| p.pending() || p.sending.is_some() || p.in_flight || p.uploads > 0)
    }

    pub fn wiki_sign_out(&mut self) -> bool {
        self.wiki.locked = true;
        for page in self.wiki.page.iter_mut().chain(self.wiki.left.iter_mut()) {
            page.close_popovers();
        }
        if self.wiki_settle() {
            return true;
        }
        self.wiki.locked = false;
        self.error = Some(messages::desktop_wiki_core_sign_out_draft().into());
        false
    }

    pub fn wiki_revoked(&mut self, confirmed: bool) -> bool {
        if self.wiki.revoked && !confirmed {
            return false;
        }
        if self.wiki_sign_out() {
            return true;
        }
        if self.wiki.revoked {
            self.wiki.locked = true;
            return true;
        }
        self.wiki.revoked = true;
        self.error = Some(messages::desktop_wiki_core_signed_out_draft().into());
        false
    }

    pub fn wiki_unlock(&mut self) {
        self.wiki.locked = false;
    }

    pub fn wiki_settle(&mut self) -> bool {
        self.wiki_settle_impl(false, self.wiki.settle_for)
    }

    pub fn wiki_exit_waiting_for_uploads(&self) -> bool {
        self.wiki.upload_exit_blocked && self.wiki.uploads > 0
    }

    pub fn wiki_allow_exit_without_uploads(state: &mut Self, _: &mut Tx) {
        state.wiki.upload_exit_blocked = false;
        state.wiki.allow_exit_without_uploads = true;
        if state.tray_quit.is_none() && state.update.status != crate::update::Status::Restarting {
            state.notice(messages::desktop_wiki_core_file_links_on_exit(), false);
        }
    }

    pub fn wiki_defer_exit_for_uploads(&mut self) -> bool {
        let waiting = self.wiki.uploads > 0 && !self.wiki.allow_exit_without_uploads;
        self.wiki.upload_exit_blocked = waiting;
        waiting
    }

    pub fn wiki_cancel_exit_wait(&mut self) {
        self.wiki.upload_exit_blocked = false;
        self.wiki.allow_exit_without_uploads = false;
    }

    pub fn wiki_exit_save_timeout(&self) -> f64 {
        self.wiki.settle_for.as_secs_f64()
    }

    pub fn wiki_save_in_flight(&self) -> bool {
        self.wiki_busy(true)
    }

    pub fn wiki_settle_for_exit(&mut self) -> bool {
        self.wiki_settle_for_exit_with(self.wiki.settle_for)
    }

    pub fn wiki_settle_locally_for_exit(&mut self) -> bool {
        self.wiki_settle_for_exit_with(Duration::ZERO)
    }

    fn wiki_settle_for_exit_with(&mut self, wait: Duration) -> bool {
        let allow = std::mem::take(&mut self.wiki.allow_exit_without_uploads);
        let safe = self.wiki_settle_impl(allow, wait);
        self.wiki.upload_exit_blocked = !safe && !allow && self.wiki.uploads > 0;
        safe
    }

    fn wiki_settle_impl(&mut self, allow_unfinished_uploads: bool, wait: Duration) -> bool {
        self.wiki_sync_account();
        self.wiki.settling = true;
        let deadline = std::time::Instant::now() + wait;
        while self.wiki_busy(allow_unfinished_uploads) {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let reply = match &mut self.wiki.link {
                Link::Live { ops, files } => ops.results.try_recv().or_else(|_| files.results.try_recv()).ok().or_else(|| {
                    (!left.is_zero()).then(|| ops.results.recv_timeout(left.min(Duration::from_millis(20))).ok()).flatten()
                }),
                #[cfg(test)]
                Link::Held { mock, jobs, replies } => replies.pop_front().or_else(|| {
                    if jobs.is_empty() || mock.delay > left {
                        std::thread::sleep(left.min(mock.delay));
                        return None;
                    }
                    jobs.pop_front().map(|job| job(mock.as_mut()))
                }),
                _ => None,
            };
            match reply {
                Some(reply) => self.wiki_reply(reply, &mut Tx::default()),
                None if std::time::Instant::now() >= deadline => break,
                None if !matches!(self.wiki.link, Link::Live { .. }) => break,
                None => {}
            }
        }
        if self.wiki.uploads > 0 && !allow_unfinished_uploads {
            self.wiki.settling = false;
            return false;
        }
        let taken: HashSet<String> = self.wiki.list().iter().map(|d| d.slug.clone()).collect();
        let mut safe = true;
        let mut pages: Vec<(bool, Page)> = std::mem::take(&mut self.wiki.left).into_iter().map(|p| (false, p)).collect();
        pages.extend(self.wiki.page.take().map(|p| (true, p)));
        for (open, mut page) in pages {
            let mut kept = page.in_flight;
            if !kept && !page.blocked && page.draft.is_none() && !wait.is_zero() {
                if let Some((payload, body, title)) = page.payload(&taken) {
                    page.sending = Some((body.clone(), title));
                    match self.wiki_save_now(payload, deadline) {
                        Ok(saved) => {
                            page.sending = None;
                            if let Some(body) = body {
                                page.saved_body = body.clone();
                                page.doc_editor.mark_saved(body);
                            }
                            page.saved_title = saved.title.clone();
                            page.auto_slug = false;
                            page.doc = saved;
                            page.status = Status::Idle;
                            let doc = page.doc.id.clone();
                            self.wiki.drop_draft(&doc);
                        }
                        Err(_) => kept = true,
                    }
                }
            } else if !kept {
                kept = page.pending() || page.draft.is_some() || page.sending.is_some();
            }
            if kept {
                match self.wiki.keep_draft(&page) {
                    Ok(at) => {
                        page.draft.get_or_insert(at);
                    }
                    Err(_) => safe = false,
                }
                page.blocked = true;
            }
            page.in_flight = false;
            page.again = false;
            if open {
                self.wiki.page = Some(page);
            } else if kept || page.uploads > 0 {
                self.wiki.left.push(page);
            }
        }
        self.wiki.settling = false;
        safe
    }

    fn wiki_busy(&self, allow_unfinished_uploads: bool) -> bool {
        (!allow_unfinished_uploads && self.wiki.uploads > 0)
            || self.wiki.page.iter().chain(&self.wiki.left).any(|p| p.in_flight)
    }

    fn wiki_sync_account(&mut self) {
        if let Some(data) = &self.model.data {
            if self.wiki.account.as_deref() != Some(data.me.id.as_str()) {
                self.wiki.account = Some(data.me.id.clone());
            }
        }
    }

    fn wiki_save_now(&mut self, payload: Value, deadline: std::time::Instant) -> Result<DocDetail> {
        if !self.wiki_area_confirmed() {
            return Err(ApiError::local(messages::desktop_wiki_core_wiki_off()));
        }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(ApiError::local(messages::desktop_wiki_core_timeout()));
        }
        match (&mut self.wiki.link, &self.wiki.config) {
            (Link::Mock(mock), _) => api::call(mock.as_mut(), "doc.update", payload),
            #[cfg(test)]
            (Link::Held { mock, .. }, _) => {
                if mock.delay > left {
                    std::thread::sleep(left);
                    return Err(ApiError::local(messages::desktop_wiki_core_timeout()));
                }
                api::call(mock.as_mut(), "doc.update", payload)
            }
            (Link::Live { .. }, Some(config)) => api::save_blocking(config, payload, left),
            _ => Err(ApiError::offline()),
        }
    }

    pub fn wiki_keep_draft(&mut self, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        let Some(page) = self.wiki.page.as_mut().filter(|p| p.draft.is_some()) else { return };
        page.draft = None;
        page.blocked = false;
        page.status = Status::Dirty;
        self.wiki_save(tx);
    }

    pub fn wiki_discard_draft(&mut self) {
        let Some(page) = self.wiki.page.as_mut().filter(|p| p.draft.is_some()) else { return };
        page.draft = None;
        page.blocked = false;
        page.status = Status::Idle;
        let doc = page.doc.clone();
        page.apply_server(doc);
        let doc = page.doc.id.clone();
        self.wiki.drop_draft(&doc);
    }

    /// Selection changed in `wiki-body`.
    pub fn wiki_selection(&mut self, _: &mut Tx) {
        let Some(page) = &mut self.wiki.page else { return };
        let (a, b) = page.doc_editor.edit.range();
        if a == b {
            page.format_convert = false;
        }
        if let Some(bar) = &page.link_bar {
            if !bar.editing && (a < bar.range.0 || b > bar.range.1) {
                page.link_bar = None;
            }
        }
        update_slash_and_links(page);
    }

    /// The conflict scene: someone else saves while this page has unsaved text.
    pub fn wiki_conflict_demo(&mut self, tx: &mut Tx) {
        let Some(slug) = self.wiki.current().map(str::to_string) else { return };
        if let Link::Mock(mock) = &mut self.wiki.link {
            mock.edit_as(&slug, "jonas", messages::desktop_wiki_core_mock_other_edit());
        }
        if let Some(page) = &mut self.wiki.page {
            let end = page.doc_editor.edit.text.len();
            page.doc_editor.edit.set_caret(end);
            page.doc_editor.edit.insert(messages::desktop_wiki_core_mock_my_edit());
            page.doc_editor.mark_dirty();
        }
        self.wiki_save(tx);
    }

    /// Text changed in the title field.
    pub fn wiki_title_changed(&mut self, tx: &mut Tx) {
        let Some(page) = &mut self.wiki.page else { return };
        if page.title.text.contains(['\n', '\r']) {
            let (anchor, focus) = page.title.range();
            page.title.replace_text(page.title.text.replace(['\n', '\r'], " "));
            page.title.set_selection(anchor.min(page.title.text.len()), focus.min(page.title.text.len()));
        }
        self.wiki_schedule_save(tx);
    }

    /// Text changed in `wiki-body`: runs live Markdown input rules, updates menus, schedules save.
    pub fn wiki_changed(&mut self, tx: &mut Tx) {
        let new_images = {
            let Some(page) = &mut self.wiki.page else { return };
            if page.title.text.contains(['\n', '\r']) {
                let (anchor, focus) = page.title.range();
                page.title.replace_text(page.title.text.replace(['\n', '\r'], " "));
                page.title.set_selection(anchor.min(page.title.text.len()), focus.min(page.title.text.len()));
            }
            page.doc_editor.mark_dirty();
            let _ = page.doc_editor.apply_input_rules();
            update_slash_and_links(page);
            page.doc_editor
                .image_ids()
                .into_iter()
                .filter(|id| !self.wiki.images.contains_key(id))
                .collect::<Vec<_>>()
        };
        self.wiki_schedule_save(tx);
        self.wiki_fetch_ids(new_images, tx);
    }

    /// Marks the page dirty and schedules autosave (for programmatic mutations like embeds/marks).
    pub fn wiki_schedule_save(&mut self, tx: &mut Tx) {
        let Some(page) = &mut self.wiki.page else { return };
        if !page.blocked {
            if page.status != Status::Conflict {
                page.status = Status::Dirty;
            }
            let due = tx.clock() + SAVE_DELAY;
            page.due = Some(due);
            tx.wake_at_key(SAVE_WAKE, due);
        }
    }

    /// `doc.update` with the page's pending edits, unless nothing changed or a conflict waits.
    pub fn wiki_save(&mut self, tx: &mut Tx) {
        if !self.wiki_area_confirmed() {
            if let Some(page) = &mut self.wiki.page {
                page.due = None;
            }
            self.wiki_area_off();
            return;
        }
        // An edit that cannot be stored stays on this device as a draft and is not sent.
        if let Some(page) = self.wiki.page.take() {
            let refused = if page.blocked { None } else { page.refusal() };
            if refused.is_some() {
                let _ = self.wiki.keep_draft(&page);
            }
            self.wiki.page = Some(page);
            if let (Some(why), Some(page)) = (refused, self.wiki.page.as_mut()) {
                page.status = Status::Refused(why);
            }
        }
        let settling = self.wiki.settling;
        let taken: HashSet<String> = self.wiki.list().iter().map(|d| d.slug.clone()).collect();
        let Some(page) = &mut self.wiki.page else { return };
        page.due = None;
        if page.blocked || settling {
            return;
        }
        if page.in_flight {
            page.again = true;
            return;
        }
        if page.unconfirmed.is_some() {
            // First learn whether the unanswered save arrived (see `wiki_fresh`).
            page.status = Status::Saving;
            let slug = page.doc.slug.clone();
            self.wiki_run(Box::new(move |api: &mut dyn Backend| Reply::Fresh(api::call(api, "doc.get", json!({ "slug": slug })))), tx);
            return;
        }
        let Some((body, markdown, title)) = page.payload(&taken) else {
            if matches!(page.status, Status::Dirty | Status::Saving) {
                page.status = Status::Saved;
                page.saved_at = tx.clock();
            }
            return;
        };
        page.status = Status::Saving;
        page.in_flight = true;
        page.sending = Some((markdown.clone(), title.clone()));
        let slug = page.doc.slug.clone();
        self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                let result = api::call::<DocDetail>(api, "doc.update", body);
                let fresh = match &result {
                    Err(error) if error.code == "conflict" => api::call(api, "doc.get", json!({ "slug": slug })).ok(),
                    _ => None,
                };
                Reply::Saved { slug, body: markdown, title, result, fresh }
            }),
            tx,
        );
    }

    /// "Neue Fassung laden": take theirs and drop any kept draft.
    pub fn wiki_take_theirs(&mut self, tx: &mut Tx) {
        let Some(page) = &mut self.wiki.page else { return };
        if let Some(theirs) = page.conflict.take() {
            page.apply_server(theirs);
        }
        page.blocked = false;
        page.draft = None;
        page.status = Status::Idle;
        let images = page.doc_editor.image_ids();
        let doc = page.doc.id.clone();
        self.wiki.drop_draft(&doc);
        self.wiki_fetch_ids(images, tx);
    }

    /// "Meine behalten": save only the fields changed here over theirs.
    pub fn wiki_keep_mine(&mut self, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        let Some(page) = &mut self.wiki.page else { return };
        if let Some(theirs) = page.conflict.take() {
            if !page.body_changed() {
                page.doc_editor.apply_remote(&theirs.body_md);
            }
            if page.next_title() == page.saved_title {
                page.title.replace_text(&theirs.title);
            }
            page.saved_body = theirs.body_md.clone();
            page.saved_title = theirs.title.clone();
            page.doc = theirs;
        }
        page.blocked = false;
        page.status = Status::Dirty;
        let images = page.doc_editor.image_ids();
        self.wiki_fetch_ids(images, tx);
        self.wiki_save(tx);
    }

    /// After SSE or poll refresh: follow remote changes in place while keeping cursor stable.
    pub fn wiki_load_backlinks(&mut self, slug: &str, tx: &mut Tx) {
        let slug = slug.to_string();
        self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                let result = api::call(api, "doc.backlinks", json!({ "slug": slug }));
                Reply::Backlinks { slug, result }
            }),
            tx,
        );
    }

    pub fn wiki_refresh(&mut self) {
        if !self.wiki_area_confirmed() {
            self.wiki_area_off();
            return;
        }
        if self.model.screen != Screen::Wiki || matches!(self.wiki.link, Link::Mock(_)) {
            return;
        }
        let mut tx = Tx::default();
        self.wiki_load_docs(&mut tx);
        if let Some(page) = self.wiki.page.as_ref().filter(|p| !p.in_flight) {
            let slug = page.slug().to_string();
            let fetch_slug = slug.clone();
            self.wiki_run(
                Box::new(move |api: &mut dyn Backend| Reply::Fresh(api::call(api, "doc.get", json!({ "slug": fetch_slug })))),
                &mut tx,
            );
            self.wiki_load_backlinks(&slug, &mut tx);
        }
    }

    fn wiki_fresh(&mut self, doc: DocDetail, tx: &mut Tx) {
        let Some(page) = self.wiki.page.as_mut().filter(|p| p.doc.slug == doc.slug || p.doc.id == doc.id) else { return };
        page.mem.take(&doc.memory);
        // A save that got no answer: this read tells whether the server stored it.
        if let Some((sent_body, sent_title)) = page.unconfirmed.clone().filter(|_| !page.in_flight) {
            page.unconfirmed = None;
            let moved = doc.updated_at != page.doc.updated_at;
            let ours = sent_body.as_ref().is_none_or(|b| *b == doc.body_md) && sent_title == doc.title;
            if moved && ours {
                // It did: what the server holds is what was sent, and the editor (an undo may
                // have changed it since) is saved over it.
                if sent_body.is_some() {
                    page.saved_body = doc.body_md.clone();
                }
                page.saved_title = doc.title.clone();
                page.doc = doc.clone();
            }
            if !moved || ours {
                if page.pending() {
                    page.status = Status::Dirty;
                    self.wiki_save(tx);
                } else {
                    page.status = Status::Saved;
                    page.saved_at = tx.clock();
                }
                return;
            }
            // Someone else wrote since: as with any newer version below.
        }
        if doc.updated_at == page.doc.updated_at {
            return;
        }
        if doc.body_md == page.doc.body_md && doc.title == page.doc.title {
            page.doc = doc;
            return;
        }
        if page.in_flight || page.blocked {
            return;
        }
        if page.pending() {
            page.blocked = true;
            page.due = None;
            page.conflict = Some(doc);
            page.status = Status::Conflict;
        } else {
            page.apply_server(doc);
            let images = page.doc_editor.image_ids();
            self.wiki_fetch_ids(images, tx);
        }
    }

    fn wiki_reply(&mut self, reply: Reply, tx: &mut Tx) {
        self.wiki_sync_account();
        match reply {
            Reply::Docs(result) => {
                if result.is_ok() || self.wiki.docs.is_none() {
                    self.wiki.docs = Some(result);
                }
                self.wiki_offer_drafts();
            }
            Reply::ArchiveList(result) => {
                if let Ok(list) = result {
                    self.wiki.archived = list.into_iter().filter(|d| d.archived_at.is_some()).collect();
                    if self.wiki.archived.is_empty() {
                        self.wiki.archive_open = false;
                    }
                }
            }
            Reply::Deleted { message, events, result } => {
                self.wiki.deleting = None;
                match result {
                    Ok(()) => self.wiki_offer(&message, (!events.is_empty()).then(|| UndoAction::Delete(events)), tx),
                    Err(error) => self.error = Some(error.one_line()),
                }
                self.wiki_load_docs(tx);
            }
            Reply::Unarchived { result } => {
                self.wiki.unarchiving = None;
                match result {
                    Ok(()) => self.notice(messages::desktop_wiki_core_restored(), false),
                    Err(error) => self.error = Some(error.one_line()),
                }
                self.wiki_load_docs(tx);
            }
            Reply::Doc { slug, result } => {
                if self.wiki.opening.as_deref() != Some(slug.as_str()) {
                    return;
                }
                self.wiki.opening = None;
                match result {
                    Ok(doc) => {
                        let mut page = Page::new(doc);
                        if let Some(draft) = self.wiki.draft_for(&page.doc.id).cloned() {
                            recover(&mut page, draft);
                            if !page.blocked {
                                let doc = page.doc.id.clone();
                                self.wiki.drop_draft(&doc);
                            }
                        }
                        let images = page.doc_editor.image_ids();
                        let id = page.doc.id.clone();
                        let open_slug = page.slug().to_string();
                        self.wiki.unfold_path(&id);
                        self.wiki.page = Some(page);
                        self.wiki_fetch_ids(images, tx);
                        self.wiki_load_backlinks(&open_slug, tx);
                        if let Some(key) = self.wiki.reveal.take() {
                            tx.scroll_into_view(key);
                        }
                    }
                    Err(error) if error.code == "not_found" => self.wiki.missing = Some(slug),
                    Err(error) => self.error = Some(error.one_line()),
                }
            }
            Reply::Fresh(Ok(doc)) => self.wiki_fresh(doc, tx),
            Reply::Memory(reply) => self.memory_reply(reply, tx),
            Reply::Fresh(Err(_)) => {
                // The read that was to settle an unanswered save failed too: still unsaved.
                if let Some(page) = self.wiki.page.as_mut().filter(|p| p.unconfirmed.is_some() && p.status == Status::Saving) {
                    page.status = Status::Error;
                }
            }
            Reply::Created(result) => match result {
                Ok(doc) => {
                    self.wiki_load_docs(tx);
                    self.wiki_leave(tx);
                    self.wiki.opening = None;
                    self.wiki.missing = None;
                    self.wiki.drawer = false;
                    self.wiki.focused = Some(doc.slug.clone());
                    let placeholder = is_placeholder_title(&doc.title);
                    let mut page = Page::new(doc);
                    page.auto_slug = placeholder;
                    self.wiki.page = Some(page);
                    self.model.show(Screen::Wiki);
                    if placeholder {
                        if let Some(page) = &mut self.wiki.page {
                            let end = page.title.text.len();
                            page.title.set_selection(0, end);
                        }
                        tx.focus_when_shown("wiki-title", true);
                    } else {
                        tx.focus_when_shown("wiki-body", true);
                    }
                }
                Err(error) => self.error = Some(move_error(&error)),
            },
            Reply::Saved { slug, body, title, result, fresh } => self.wiki_saved(slug, body, title, result, fresh, tx),
            Reply::Moved { result, undo } => {
                match result {
                    Ok(()) => {
                        if let Some(action) = undo {
                            self.wiki_offer(messages::desktop_wiki_core_moved(), Some(action), tx);
                        }
                    }
                    Err(error) => {
                        self.error = Some(move_error(&error));
                        if let Some(action) = undo {
                            self.wiki_offer(messages::desktop_wiki_core_partly_moved(), Some(action), tx);
                        }
                    }
                }
                self.wiki_load_docs(tx);
                self.wiki_refetch_page(tx);
            }
            Reply::Pinned { slug, pinned, result } => {
                match result {
                    Ok((pinned_at, events)) => {
                        if let Some(page) = self.wiki.page.as_mut().filter(|p| p.doc.slug == slug) {
                            page.doc.pinned_at = pinned_at.clone();
                        }
                        if let Some(Ok(docs)) = &mut self.wiki.docs {
                            if let Some(doc) = docs.iter_mut().find(|d| d.slug == slug) {
                                doc.pinned_at = pinned_at;
                            }
                        }
                        if !pinned {
                            let action = (!events.is_empty()).then(|| UndoAction::Pin(events));
                            self.wiki_offer(messages::desktop_wiki_core_unpinned(), action, tx);
                        }
                    }
                    Err(error) => self.error = Some(error.one_line()),
                }
                self.wiki_load_docs(tx);
            }
            Reply::Backlinks { slug, result } => {
                if let Some(page) = self.wiki.page.as_mut().filter(|p| p.doc.slug == slug) {
                    if let Ok(links) = result {
                        page.backlinks = Some(links);
                    }
                }
            }
            Reply::Archived { message, events, result } => {
                let action = (!events.is_empty()).then(|| UndoAction::Archive(events));
                match result {
                    Ok(()) => self.wiki_offer(&message, action, tx),
                    Err(error) => {
                        self.error = Some(move_error(&error));
                        if action.is_some() {
                            self.wiki_offer(messages::desktop_wiki_core_partly_archived(), action, tx);
                        }
                    }
                }
                self.wiki_load_docs(tx);
            }
            Reply::Placed { slug, result, upload } => {
                if upload {
                    self.wiki_upload_link_finished();
                }
                match result {
                    Ok(doc) => {
                        if self.wiki.current() == Some(slug.as_str()) {
                            self.wiki_fresh(doc, tx);
                        }
                    }
                    Err(error) => self.error = Some(move_error(&error)),
                }
                self.wiki_load_docs(tx);
            }
            Reply::Versions { slug, result } => {
                if let Some(history) = self.wiki.page.as_mut().filter(|p| p.doc.slug == slug).and_then(|p| p.history.as_mut()) {
                    history.versions = Some(result);
                }
            }
            Reply::VersionBody { slug, version, result } => {
                let Some(page) = self.wiki.page.as_mut().filter(|p| p.doc.slug == slug) else { return };
                if let Some(history) = &mut page.history {
                    history.loading = None;
                }
                match result {
                    Ok(Some(body)) => {
                        page.history = None;
                        page.close_popovers();
                        page.preview_parts = RichDoc::from_markdown(&body).shown();
                        page.preview = Some((version, body.clone()));
                        self.wiki_fetch_images(&body, tx);
                    }
                    Ok(None) => self.error = Some(messages::desktop_wiki_core_cannot_show_version().into()),
                    Err(error) => self.error = Some(error.one_line()),
                }
            }
            Reply::Restored { slug, result } => {
                for page in self.wiki.page.iter_mut().chain(self.wiki.left.iter_mut()).filter(|p| p.doc.slug == slug) {
                    page.restoring = false;
                }
                match result {
                    Ok((doc, events)) => {
                        if let Some(page) = self.wiki.page.as_mut().filter(|p| p.doc.slug == slug) {
                            page.apply_server(doc);
                            page.preview = None;
                            page.status = Status::Idle;
                            let images = page.doc_editor.image_ids();
                            self.wiki_fetch_ids(images, tx);
                        }
                        let action = (!events.is_empty()).then(|| UndoAction::Revert { slug: slug.clone(), events });
                        self.wiki_offer(messages::desktop_wiki_core_version_restored(), action, tx);
                        self.wiki_load_docs(tx);
                    }
                    Err(error) => self.error = Some(error.one_line()),
                }
            }
            Reply::Undone { slug, result, remaining } => {
                match result {
                    Ok(()) => self.finish_undo(None),
                    Err(error) => {
                        self.error = Some(move_error(&error));
                        self.abandon_undo(remaining.map(crate::api::Undo::Wiki));
                    }
                }
                if slug.is_none() || self.wiki.current() == slug.as_deref() {
                    self.wiki_refetch_page(tx);
                }
                self.wiki_load_docs(tx);
            }
            Reply::Nothing => {}
            Reply::Search { query, result } => {
                if self.wiki.search.text.trim() == query {
                    self.wiki.hits = Some((query, result));
                }
            }
            Reply::Uploaded { origin, result, cue } => {
                if cue {
                    self.play_user_sound(if result.is_ok() {
                        crate::preferences::Sound::Drop
                    } else {
                        crate::preferences::Sound::Error
                    });
                }
                // Found by id: the page may have a new slug since the upload began.
                let listed = self.wiki.list().iter().find(|d| d.id == origin.doc).map(|d| d.slug.clone());
                let mut slug = listed.unwrap_or_else(|| origin.slug.clone());
                let page = match self.wiki.page.as_mut().filter(|p| p.doc.id == origin.doc) {
                    Some(page) => Some(page),
                    None => self.wiki.left.iter_mut().find(|p| p.doc.id == origin.doc),
                };
                if let Some(page) = &page {
                    slug = page.doc.slug.clone();
                }
                let Some(page) = page else {
                    match result {
                        Ok(uploaded) => {
                            if !self.wiki_append(slug, uploaded.markdown, tx) {
                                self.wiki_upload_link_finished();
                            }
                        }
                        Err(error) => {
                            self.wiki_upload_link_finished();
                            self.error = Some(error.one_line());
                        }
                    }
                    return;
                };
                page.uploads = page.uploads.saturating_sub(1);
                match result {
                    Ok(uploaded) => {
                        let at = origin.insert_at(&page.doc_editor.edit.text);
                        let (prev_a, prev_b) = page.doc_editor.edit.range();
                        let prev_text = page.doc_editor.edit.text.clone();
                        let src = format!("/api/v1/files/{}", uploaded.id);
                        let embed = if uploaded.image {
                            Embed::Image { alt: uploaded.name.clone(), src, width: None }
                        } else {
                            Embed::File { name: uploaded.name.clone(), src }
                        };
                        page.doc_editor.edit.set_caret(at);
                        page.doc_editor.insert_embed(embed, None);
                        // Restore user's caret if they had moved away while the upload ran.
                        let new_a = map_anchor(&prev_text, &page.doc_editor.edit.text, prev_a);
                        let new_b = map_anchor(&prev_text, &page.doc_editor.edit.text, prev_b);
                        page.doc_editor.edit.set_selection(new_a, new_b);
                        let current = self.wiki.current() == Some(slug.as_str());
                        let fetch_id = uploaded.image.then_some(uploaded.id);
                        if current {
                            if let Some(id) = fetch_id {
                                self.wiki_fetch_ids(vec![id], tx);
                            }
                            self.wiki_schedule_save(tx);
                            if self.tray_quit.is_some() || self.update.status == crate::update::Status::Restarting {
                                self.wiki_flush(tx);
                            }
                        } else {
                            self.wiki_left_save(&slug, tx);
                        }
                    }
                    Err(error) => self.error = Some(error.one_line()),
                }
                self.wiki_upload_link_finished();
                self.wiki_restore_when_ready(&slug, tx);
            }
            Reply::Downloaded { id, purpose, result } => match (purpose, result) {
                (Purpose::Image, Ok((_, bytes))) => {
                    self.wiki.images.insert(id, Image::Fetched(bytes));
                    self.wiki_decode();
                }
                (Purpose::Image, Err(error)) => {
                    self.wiki.images.insert(id, Image::Failed(error.one_line()));
                }
                (Purpose::Open, Ok((name, bytes))) => {
                    let dir = std::env::temp_dir().join("zack-files").join(&id);
                    let path = dir.join(safe_name(&name));
                    let written = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, &bytes));
                    if written.is_err() || tx.open_path(&path).is_err() {
                        self.error = Some(messages::desktop_wiki_core_open_failed().into());
                    }
                }
                (Purpose::Save(path), Ok((_, bytes))) => {
                    if std::fs::write(&path, &bytes).is_err() {
                        self.error = Some(messages::desktop_wiki_core_save_failed().into());
                    }
                }
                (_, Err(error)) => self.error = Some(error.one_line()),
            },
        }
    }

    fn wiki_saved(&mut self, slug: String, body: Option<String>, title: String, result: Result<DocDetail>, fresh: Option<DocDetail>, tx: &mut Tx) {
        let current = self.wiki.current() == Some(slug.as_str());
        let Some(page) = (if current { self.wiki.page.as_mut() } else { self.wiki.left.iter_mut().find(|p| p.doc.slug == slug) }) else {
            return;
        };
        page.in_flight = false;
        let sent = page.sending.take();
        let mut renamed = false;
        let mut new_slug = slug.clone();
        match result {
            Ok(saved) => {
                page.unconfirmed = None;
                renamed = saved.title != page.saved_title || saved.slug != slug;
                new_slug = saved.slug.clone();
                if saved.title != title && page.next_title() == title {
                    page.title.replace_text(&saved.title);
                }
                if let Some(body) = body {
                    page.saved_body = body.clone();
                    if !page.body_changed() {
                        page.doc_editor.mark_saved(body);
                    }
                }
                if !is_placeholder_title(&saved.title) {
                    page.auto_slug = false;
                }
                page.saved_title = saved.title.clone();
                page.doc = saved;
                page.blocked = false;
                page.status = Status::Saved;
                page.saved_at = tx.clock();
                page.again |= page.pending();
                tx.wake_at_key(TOAST_WAKE, tx.clock() + SAVED_FOR + 0.05);
            }
            Err(error) => match fresh {
                // Only the memory moved (a Stand, a confirmation): the body and title this save
                // was based on are still the server's, so it goes again on the newer version.
                Some(theirs)
                    if error.code == "conflict" && theirs.body_md == page.doc.body_md && theirs.title == page.doc.title =>
                {
                    page.mem.take(&theirs.memory);
                    page.doc = theirs;
                    page.status = Status::Dirty;
                    page.again = true;
                }
                Some(theirs) if error.code == "conflict" => {
                    page.blocked = true;
                    page.conflict = Some(theirs);
                    page.status = Status::Conflict;
                    page.again = false;
                    page.restoring = false;
                    page.restore_after_save = None;
                }
                _ => {
                    // No answer from the server (a timeout, a dropped connection): it may have
                    // stored what was sent. Keep that until a read tells.
                    if error.code == "desktop" || error.outcome_unknown() {
                        page.unconfirmed = sent.or(page.unconfirmed.take());
                    }
                    page.status = Status::Error;
                    page.again = false;
                    page.restoring = false;
                    page.restore_after_save = None;
                    if !current {
                        self.error = Some(messages::desktop_wiki_core_unsaved_with_reason(error.one_line(), page.next_title()));
                    }
                }
            },
        }
        let again = std::mem::take(&mut page.again);
        let settled = !page.in_flight && page.status == Status::Saved && !page.pending() && page.uploads == 0;
        let restore = if settled { page.restore_after_save.take() } else { None };
        let doc_id = page.doc.id.clone();
        if new_slug != slug && self.wiki.focused.as_deref() == Some(slug.as_str()) {
            self.wiki.focused = Some(new_slug.clone());
        }
        if settled {
            self.wiki.drop_draft(&doc_id);
        }
        if !current && settled {
            self.wiki.left.retain(|p| p.doc.slug != new_slug && p.doc.slug != slug);
        }
        if renamed {
            self.wiki_load_docs(tx);
        }
        if current && again {
            self.wiki_save(tx);
        } else if !current && again {
            self.wiki_left_save(&new_slug, tx);
        }
        if let Some(version) = restore {
            self.wiki_restore_doc(new_slug, version, tx);
        }
        self.wiki_archive_when_ready(tx);
    }

    fn wiki_restore_when_ready(&mut self, slug: &str, tx: &mut Tx) {
        let current = self.wiki.current() == Some(slug);
        let page = if current { self.wiki.page.as_mut() } else { self.wiki.left.iter_mut().find(|p| p.doc.slug == slug) };
        let Some(page) = page.filter(|p| p.uploads == 0 && !p.in_flight && p.restore_after_save.is_some()) else { return };
        if page.blocked {
            page.restore_after_save = None;
            page.restoring = false;
        } else if page.pending() {
            if current {
                self.wiki_save(tx);
            } else {
                self.wiki_left_save(slug, tx);
            }
        } else if let Some(version) = page.restore_after_save.take() {
            self.wiki_restore_doc(slug.to_string(), version, tx);
        }
    }

    fn wiki_left_save(&mut self, slug: &str, tx: &mut Tx) {
        let Some(index) = self.wiki.left.iter().position(|p| p.doc.slug == slug) else { return };
        let page = self.wiki.left.remove(index);
        let open = self.wiki.page.replace(page);
        self.wiki.standing_in = true;
        self.wiki_save(tx);
        self.wiki.standing_in = false;
        let page = std::mem::replace(&mut self.wiki.page, open);
        if let Some(page) = page {
            self.wiki.left.push(page);
        }
    }

    fn wiki_append(&mut self, slug: String, markdown: String, tx: &mut Tx) -> bool {
        self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                let result = api::call::<DocDetail>(api, "doc.get", json!({ "slug": slug })).and_then(|doc| {
                    let gap = match doc.body_md.as_str() {
                        "" => "",
                        body if body.ends_with("\n\n") => "",
                        body if body.ends_with('\n') => "\n",
                        _ => "\n\n",
                    };
                    let body = format!("{}{gap}{markdown}", doc.body_md);
                    api::call(api, "doc.update", json!({ "slug": slug, "bodyMd": body, "expectedUpdatedAt": doc.updated_at }))
                });
                Reply::Placed { slug, result, upload: true }
            }),
            tx,
        )
    }

    fn wiki_refetch_page(&mut self, tx: &mut Tx) {
        if let Some(slug) = self.wiki.current().map(str::to_string) {
            self.wiki_run(
                Box::new(move |api: &mut dyn Backend| Reply::Fresh(api::call(api, "doc.get", json!({ "slug": slug })))),
                tx,
            );
        }
    }

    fn wiki_offer_drafts(&mut self) {
        self.wiki_sync_account();
        if self.wiki.drafts_offered || self.wiki.account.is_none() || !matches!(self.wiki.docs, Some(Ok(_))) {
            return;
        }
        self.wiki.drafts_offered = true;
        let docs = self.wiki.list();
        let Some((slug, title)) = self
            .wiki
            .own_drafts()
            .find_map(|d| docs.iter().find(|doc| doc.id == d.doc).map(|doc| (doc.slug.clone(), doc.title.clone())))
        else {
            return;
        };
        if self.wiki.current() == Some(slug.as_str()) {
            return;
        }
        self.notice(messages::desktop_wiki_core_unsaved_draft(title), false);
    }

    fn wiki_offer(&mut self, message: &str, action: Option<UndoAction>, _: &mut Tx) {
        match action {
            Some(action) => self.record_undo(crate::api::Undo::Wiki(action), Some(message.into())),
            None => self.notice(message, false),
        }
    }

    pub fn wiki_undo(&mut self, action: UndoAction, tx: &mut Tx) -> bool {
        let slug = match &action {
            UndoAction::Revert { slug, .. } => Some(slug.clone()),
            UndoAction::Move(_) | UndoAction::Pin(_) | UndoAction::Archive(_) | UndoAction::Delete(_) => None,
        };
        let job: Job<Reply> = Box::new(move |api: &mut dyn Backend| {
            let (UndoAction::Move(events) | UndoAction::Pin(events) | UndoAction::Archive(events) | UndoAction::Delete(events) | UndoAction::Revert { events, .. }) = &action;
            let mut left = events.len();
            let result = events.iter().rev().try_for_each(|id| {
                match api.call("history.revert", json!({ "id": id })) {
                    Ok(_) => {}
                    Err(error) if error.code == "conflict" && error.message.starts_with("This event has already been reverted") => {} // i18n-ignore: diagnostic or server error discriminator
                    Err(error) => return Err(error),
                }
                left -= 1;
                Ok(())
            });
            let remaining = (result.is_err() && left < events.len()).then(|| action.with_events(events[..left].to_vec()));
            Reply::Undone { slug, result, remaining }
        });
        self.wiki_run(job, tx)
    }

    /// 1-step "Neue Seite" (`N`, button, palette): creates in the open page's project (or Allgemein),
    /// opens immediately with the title selected, and lets the first title rename update the URL slug.
    pub fn wiki_new(&mut self, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        if !self.area_on("wiki") {
            return;
        }
        self.model.show(Screen::Wiki);
        self.close_overlays(tx);
        self.wiki.menu = None;
        self.wiki.page_menu = false;
        let project = self
            .wiki
            .current()
            .and_then(|slug| self.wiki.list().iter().find(|d| d.slug == slug))
            .and_then(|d| d.project.clone());
        if self.wiki.docs.is_none() {
            self.wiki_load_docs(tx);
        }
        self.wiki_create(messages::desktop_wiki_core_untitled_in(self.workspace_language()).into(), None, project, tx);
    }

    /// 1-step "Neue Seite" in a specific project (from section header `+` or context menu).
    pub fn wiki_new_in_project(&mut self, project: Option<String>, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        self.wiki.menu = None;
        self.wiki.page_menu = false;
        self.wiki_create(messages::desktop_wiki_core_untitled_in(self.workspace_language()).into(), None, project, tx);
    }

    /// 1-step "Neue Unterseite" (tree `+`, page and row menus, the block menu): creates under `parent`, unfolds parent, opens.
    pub fn wiki_new_subpage(&mut self, parent: String, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        self.wiki.menu = None;
        self.wiki.page_menu = false;
        if let Some(doc) = self.wiki.list().iter().find(|d| d.slug == parent) {
            let id = doc.id.clone();
            if self.wiki.collapsed.remove(&id) {
                store_collapsed(&self.wiki.collapsed);
            }
        }
        self.wiki_create(messages::desktop_wiki_core_untitled_in(self.workspace_language()).into(), Some(parent), None, tx);
    }

    /// `doc.create` with a free slug, retried with a random suffix on a conflict.
    pub fn wiki_create(&mut self, title: String, parent: Option<String>, project: Option<String>, tx: &mut Tx) {
        // The wiki area is off: nothing creates a page (as on the web, its controls are gone).
        if !self.area_on("wiki") {
            return;
        }
        let docs = self.wiki.list().to_vec();
        let parent_id = parent.as_ref().and_then(|slug| docs.iter().find(|d| &d.slug == slug)).map(|d| d.id.clone());
        let sort = docs
            .iter()
            .filter(|d| d.parent_id == parent_id)
            .map(|d| d.sort + 1024)
            .max()
            .unwrap_or(0)
            .max(0);
        let mut taken: HashSet<String> = docs.iter().map(|d| d.slug.clone()).collect();
        let seed = tx.clock().to_bits();
        self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                let mut last = ApiError::local(messages::desktop_wiki_core_create_failed());
                for attempt in 0..4u64 {
                    let base = model::free_slug(&title, &taken);
                    let slug = if attempt == 0 {
                        base
                    } else {
                        let suffix = (seed.wrapping_mul(6364136223846793005).wrapping_add(attempt * 1442695040888963407) >> 40) % 1_679_616;
                        format!("{base}-{}", radix36(suffix))
                    };
                    let mut body = json!({ "slug": slug, "title": title, "bodyMd": "", "parent": parent, "sort": sort });
                    if parent.is_none() {
                        body["project"] = json!(project);
                    }
                    match api::call::<DocDetail>(api, "doc.create", body) {
                        Ok(doc) => return Reply::Created(Ok(doc)),
                        Err(error) if error.code == "conflict" => {
                            taken.insert(slug);
                            last = error;
                        }
                        Err(error) => return Reply::Created(Err(error)),
                    }
                }
                Reply::Created(Err(last))
            }),
            tx,
        );
    }

    /// Moves a page in the tree, optimistically, with an undo toast.
    pub fn wiki_move(&mut self, slug: &str, target: Target, tx: &mut Tx) {
        let sections = self.wiki.sections(self.model.data.as_ref());
        let Some(plan) = model::plan_move(&sections, slug, &target) else { return };
        if !self.wiki.list().iter().any(|d| d.slug == slug) {
            return;
        }
        if let Target::Inside(parent) = &target {
            if let Some(id) = self.wiki.list().iter().find(|d| &d.slug == parent).map(|d| d.id.clone()) {
                if self.wiki.collapsed.remove(&id) {
                    store_collapsed(&self.wiki.collapsed);
                }
            }
        }
        let parent_id = plan.parent.as_ref().and_then(|p| self.wiki.list().iter().find(|d| &d.slug == p)).map(|d| d.id.clone());
        if let Some(Ok(docs)) = &mut self.wiki.docs {
            for doc in docs.iter_mut() {
                if let Some((_, sort)) = plan.changes.iter().find(|(s, _)| *s == doc.slug) {
                    doc.sort = *sort;
                }
                if doc.slug == slug {
                    doc.parent_id = parent_id.clone();
                    doc.project = plan.project.clone();
                }
            }
            docs.sort_by(|a, b| a.sort.cmp(&b.sort).then(a.title.cmp(&b.title)));
        }
        let slug = slug.to_string();
        let body = match &target {
            Target::Before { sibling, .. } => json!({ "slug": slug, "before": sibling }),
            Target::After { sibling, .. } => json!({ "slug": slug, "after": sibling }),
            Target::Inside(parent) => json!({ "slug": slug, "parent": parent }),
            Target::Section(project) => json!({ "slug": slug, "project": project, "parent": null }),
        };
        self.wiki_run(
            Box::new(move |api: &mut dyn Backend| match api.call("doc.move", body) {
                Ok((_, events)) => {
                    let undo = (!events.is_empty()).then_some(UndoAction::Move(events));
                    Reply::Moved { result: Ok(()), undo }
                }
                Err(error) => Reply::Moved { result: Err(error), undo: None },
            }),
            tx,
        );
    }

    /// Opens the "Verschieben …" picker for `slug`.
    pub fn wiki_open_move(&mut self, slug: &str, tx: &mut Tx) {
        self.wiki.menu = None;
        self.wiki.page_menu = false;
        let title = self
            .wiki
            .list()
            .iter()
            .find(|d| d.slug == slug)
            .map(|d| d.title.clone())
            .unwrap_or_else(|| slug.to_string());
        let mut query = TextEdit::default();
        query.set_single_line(true);
        self.wiki.moving = Some(MovePicker { slug: slug.to_string(), title, query, selected: 0 });
        tx.focus_when_shown("wiki-move-query", true);
    }

    /// Destination options for `MovePicker` (projects at top level + non-descendant pages).
    pub fn wiki_move_options(&self, slug: &str, query: &str) -> Vec<MoveOption> {
        let sections = self.wiki.sections(self.model.data.as_ref());
        let forbidden: HashSet<String> = model::find(&sections, slug)
            .map(|node| model::subtree(node).into_iter().map(|n| n.doc.id.clone()).collect())
            .unwrap_or_default();
        let q = query.trim().to_lowercase();
        let mut out = Vec::new();
        let matches = |label: &str, sub: &str| {
            q.is_empty() || label.to_lowercase().contains(&q) || sub.to_lowercase().contains(&q)
        };
        if matches(messages::desktop_wiki_core_general(), messages::desktop_wiki_core_top_level()) {
            out.push(MoveOption {
                label: messages::desktop_wiki_core_general().into(),
                subtitle: messages::desktop_wiki_core_top_level().into(),
                target: Target::Section(None),
                depth: 0,
            });
        }
        if let Some(data) = &self.model.data {
            for project in &data.projects {
                if matches(&project.name, messages::desktop_wiki_core_project_top_level()) {
                    out.push(MoveOption {
                        label: project.name.clone(),
                        subtitle: messages::desktop_wiki_core_project_top_level().into(),
                        target: Target::Section(Some(project.slug.clone())),
                        depth: 0,
                    });
                }
            }
        }
        let all_open = HashSet::new();
        for row in model::visible_rows(&sections, &all_open) {
            if forbidden.contains(&row.node.doc.id) {
                continue;
            }
            let section_label = sections.get(row.section).map_or(messages::desktop_wiki_core_general(), |s| s.label.as_str());
            if matches(&row.node.doc.title, section_label) {
                out.push(MoveOption {
                    label: row.node.doc.title.clone(),
                    subtitle: messages::desktop_wiki_core_subpage_in(section_label),
                    target: Target::Inside(row.node.doc.slug.clone()),
                    depth: row.depth + 1,
                });
            }
        }
        out
    }

    pub fn wiki_submit_move(&mut self, target: Target, tx: &mut Tx) {
        let Some(picker) = self.wiki.moving.take() else { return };
        self.wiki_move(&picker.slug, target, tx);
    }

    /// Archives a page and its subpages, with an undo toast.
    /// Archives a page with its subpages — only once their edits are on the server (as the
    /// web's `leaveOpenPage`): a save that fails or conflicts stops the archive, and the page
    /// stays open with the error.
    pub fn wiki_archive(&mut self, slug: &str, tx: &mut Tx) {
        self.wiki.menu = None;
        self.wiki.page_menu = false;
        self.wiki.archiving = Some(slug.to_string());
        let slugs = self.wiki_subtree_slugs(slug);
        if self.wiki.page.as_ref().is_some_and(|p| slugs.contains(p.slug())) {
            self.wiki_flush(tx);
        }
        let left: Vec<String> = self
            .wiki
            .left
            .iter()
            .filter(|p| slugs.contains(p.slug()) && p.pending() && !p.in_flight && !p.blocked)
            .map(|p| p.slug().to_string())
            .collect();
        for slug in left {
            self.wiki_left_save(&slug, tx);
        }
        self.wiki_archive_when_ready(tx);
    }

    fn wiki_subtree_slugs(&self, slug: &str) -> HashSet<String> {
        let sections = self.wiki.sections(self.model.data.as_ref());
        model::find(&sections, slug).map(|node| model::subtree(node).iter().map(|n| n.doc.slug.clone()).collect()).unwrap_or_else(|| HashSet::from([slug.to_string()]))
    }

    /// Goes on with a waiting archive when nothing on its pages is unsaved any more, or stops it
    /// when a save of them failed.
    fn wiki_archive_when_ready(&mut self, tx: &mut Tx) {
        let Some(slug) = self.wiki.archiving.clone().filter(|_| !self.wiki.standing_in) else { return };
        let slugs = self.wiki_subtree_slugs(&slug);
        let pages: Vec<&Page> = self.wiki.page.iter().chain(&self.wiki.left).filter(|p| slugs.contains(p.slug())).collect();
        let failed = pages.iter().find(|p| p.pending() && !p.in_flight && (p.blocked || matches!(p.status, Status::Error | Status::Conflict | Status::Refused(_))));
        if let Some(page) = failed {
            let title = page.next_title();
            self.wiki.archiving = None;
            self.error = Some(messages::desktop_wiki_core_archive_refused(title));
            return;
        }
        if pages.iter().any(|p| p.pending() || p.in_flight || p.uploads > 0) {
            return;
        }
        self.wiki.archiving = None;
        self.wiki_archive_now(&slug, tx);
    }

    fn wiki_archive_now(&mut self, slug: &str, tx: &mut Tx) {
        let sections = self.wiki.sections(self.model.data.as_ref());
        let Some(node) = model::find(&sections, slug) else { return };
        let docs: Vec<(String, String)> = model::subtree(node).iter().map(|n| (n.doc.id.clone(), n.doc.slug.clone())).collect();
        let message = messages::desktop_wiki_core_archived(docs.len().saturating_sub(1) as i64, &node.doc.title);
        let ids: HashSet<String> = docs.iter().map(|(id, _)| id.clone()).collect();
        if self.wiki.current().is_some_and(|current| docs.iter().any(|(_, s)| s == current)) {
            self.wiki_leave(tx);
        }
        if let Some(Ok(list)) = &mut self.wiki.docs {
            list.retain(|d| !ids.contains(&d.id));
        }
        let root_slug = slug.to_string();
        self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                let mut events = Vec::new();
                let result = api
                    .call("doc.archive", json!({ "slug": root_slug, "children": true }))
                    .map(|(_, ev)| events.extend(ev));
                Reply::Archived { message, events, result }
            }),
            tx,
        );
    }

    pub fn wiki_set_project(&mut self, project: Option<String>, tx: &mut Tx) {
        self.wiki.project_menu = false;
        let Some(slug) = self.wiki.current().map(str::to_string) else { return };
        self.wiki_flush(tx);
        self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                let result = api::call(api, "doc.move", json!({ "slug": slug, "project": project, "parent": null }));
                Reply::Placed { slug, result, upload: false }
            }),
            tx,
        );
    }

    /// Pins or unpins a page on the server (`doc.pin`, `pinned: false` unpins), synced across web, desktop, and agents.
    pub fn wiki_toggle_pin(&mut self, slug: &str, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        self.wiki.menu = None;
        self.wiki.page_menu = false;
        let currently_pinned = self
            .wiki
            .page
            .as_ref()
            .filter(|p| p.doc.slug == slug)
            .map(|p| p.doc.is_pinned())
            .or_else(|| self.wiki.list().iter().find(|d| d.slug == slug).map(DocItem::is_pinned))
            .unwrap_or(false);
        let want_pinned = !currently_pinned;
        // Optimistic update for snappy feedback.
        let optimistic = want_pinned.then(|| chrono::Utc::now().format("%Y-%m-%d %H:%M:%S%.3f+00").to_string());
        if let Some(page) = self.wiki.page.as_mut().filter(|p| p.doc.slug == slug) {
            page.doc.pinned_at = optimistic.clone();
        }
        if let Some(Ok(docs)) = &mut self.wiki.docs {
            if let Some(doc) = docs.iter_mut().find(|d| d.slug == slug) {
                doc.pinned_at = optimistic;
            }
        }
                let slug_s = slug.to_string();
        self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                #[derive(serde::Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct PinReply {
                    #[serde(default)]
                    pinned_at: Option<String>,
                }
                let result = api::audited::<PinReply>(api, "doc.pin", json!({ "slug": slug_s, "pinned": want_pinned }))
                    .map(|(data, events)| (data.pinned_at, events));
                Reply::Pinned { slug: slug_s, pinned: want_pinned, result }
            }),
            tx,
        );
    }

    /// Copies the link to a wiki page to the clipboard.
    pub fn wiki_copy_link(&mut self, slug: &str, tx: &mut Tx) {
        self.wiki.menu = None;
        self.wiki.page_menu = false;
        let url = match self.origin() {
            Some(origin) => format!("{origin}/wiki/{slug}"),
            None => format!("/wiki/{slug}"),
        };
        tx.copy_then(url, |s: &mut State, result, _| {
            if result.is_ok() {
                s.play_user_sound(crate::preferences::Sound::Copy);
                s.notice(messages::desktop_wiki_core_link_copied(), false);
            } else {
                s.play_user_sound(crate::preferences::Sound::Error);
                s.error = Some(messages::desktop_app_clipboard_failed().into());
            }
        });
    }

    /// Copies the open page's canonical Markdown to the clipboard.
    pub fn wiki_copy_markdown(&mut self, tx: &mut Tx) {
        self.wiki.page_menu = false;
        let Some(page) = &self.wiki.page else { return };
        let md = page.markdown();
        tx.copy_then(md, |s: &mut State, result, _| {
            if result.is_ok() {
                s.play_user_sound(crate::preferences::Sound::Copy);
                s.notice(messages::desktop_wiki_core_markdown_copied(), false);
            } else {
                s.play_user_sound(crate::preferences::Sound::Error);
                s.error = Some(messages::desktop_app_clipboard_failed().into());
            }
        });
    }

    /// Saves the open page's Markdown to a `.md` file chosen by the user.
    pub fn wiki_download_markdown(&mut self, tx: &mut Tx) {
        self.wiki.page_menu = false;
        let Some(page) = &self.wiki.page else { return };
        let filename = format!("{}.md", safe_name(page.slug()));
        let md = page.markdown();
        let options = rune::FileDialogOptions { title: messages::desktop_wiki_core_download_markdown().into(), file_name: Some(filename), ..Default::default() };
        tx.save_file(options, move |s: &mut State, result, _| match result {
            Ok(Some(path)) => {
                if std::fs::write(&path, md.as_bytes()).is_err() {
                    s.error = Some(messages::desktop_wiki_core_save_failed().into());
                } else {
                    s.notice(messages::desktop_wiki_core_markdown_saved(), false);
                }
            }
            Ok(None) => {}
            Err(_) => s.error = Some(messages::desktop_wiki_core_dialog_failed().into()),
        });
    }

    pub fn wiki_toggle(&mut self, id: &str, expand: Option<bool>) {
        let collapsed = self.wiki.collapsed.contains(id);
        if expand.unwrap_or(collapsed) {
            self.wiki.collapsed.remove(id);
        } else {
            self.wiki.collapsed.insert(id.to_string());
        }
        store_collapsed(&self.wiki.collapsed);
    }

    pub fn wiki_history(&mut self, tx: &mut Tx) {
        self.wiki.page_menu = false;
        self.wiki_flush(tx);
        let Some(page) = &mut self.wiki.page else { return };
        page.close_popovers();
        page.history = Some(History { versions: None, loading: None, selected: 1 });
        let slug = page.doc.slug.clone();
        tx.focus("wiki-versions", false);
        self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                let result = api::call(api, "doc.history", json!({ "slug": slug, "limit": 50 }));
                Reply::Versions { slug, result }
            }),
            tx,
        );
    }

    pub fn wiki_preview(&mut self, index: usize, tx: &mut Tx) {
        let Some(page) = &mut self.wiki.page else { return };
        let Some(history) = &mut page.history else { return };
        let Some(Ok(versions)) = &history.versions else { return };
        if index == 0 || history.loading.is_some() {
            return;
        }
        let Some(version) = versions.get(index).cloned() else { return };
        history.loading = Some(version.id.clone());
        let slug = page.doc.slug.clone();
        let vid = version.id.clone();
        self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                #[derive(serde::Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct VersionDetail {
                    body_md: String,
                }
                let result = api::call::<VersionDetail>(api, "doc.version", json!({ "slug": slug, "version": vid }))
                    .map(|v| Some(v.body_md));
                Reply::VersionBody { slug, version, result }
            }),
            tx,
        );
    }

    pub fn wiki_restore(&mut self, version: String, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        let Some(page) = &mut self.wiki.page else { return };
        if page.blocked {
            self.error = Some(messages::desktop_wiki_core_resolve_before_restore().into());
            return;
        }
        if page.pending() || page.in_flight || page.uploads > 0 {
            page.restore_after_save = Some(version);
            page.restoring = true;
            self.wiki_save(tx);
            return;
        }
        page.restoring = true;
        let slug = page.doc.slug.clone();
        self.wiki_restore_doc(slug, version, tx);
    }

    fn wiki_restore_doc(&mut self, slug: String, version: String, tx: &mut Tx) {
        self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                let result = api::audited::<DocDetail>(api, "doc.restore", json!({ "slug": slug, "version": version }));
                Reply::Restored { slug, result }
            }),
            tx,
        );
    }

    /// Toggles a checklist box inside the live rich editor and saves immediately.
    pub fn wiki_toggle_check_pill(&mut self, pill_id: &str, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        let Some(page) = &mut self.wiki.page else { return };
        if page.preview.is_some() {
            return;
        }
        if page.doc_editor.toggle_check_pill(pill_id) {
            self.wiki_schedule_save(tx);
            self.wiki_save(tx);
        }
    }

    /// Legacy raw-line checkbox toggle (kept for read-only markdown view compatibility).
    pub fn wiki_check(&mut self, line: usize, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        let Some(page) = &mut self.wiki.page else { return };
        if page.preview.is_some() {
            return;
        }
        if let Some(pid) = page
            .doc_editor
            .checklist_on_line(line)
            .and_then(|(range, _)| {
                page.doc_editor
                    .edit
                    .pills()
                    .find(|(r, _)| *r == range)
                    .map(|(_, id)| id.to_string())
            })
        {
            self.wiki_toggle_check_pill(&pid, tx);
        }
    }

    /// Jumps caret and focus to a heading in `wiki-body` (from TOC / "Inhalt").
    pub fn wiki_jump_heading(&mut self, offset: usize, tx: &mut Tx) {
        let Some(page) = &mut self.wiki.page else { return };
        page.toc_menu = false;
        let clamped = offset.min(page.doc_editor.edit.text.len());
        page.doc_editor.edit.set_caret(clamped);
        tx.focus("wiki-body", true);
    }

    /// Opens the `+` block menu at the current line (or a specific line).
    pub fn wiki_open_plus_menu(&mut self, line: Option<usize>, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        let Some(page) = &mut self.wiki.page else { return };
        page.close_popovers();
        if let Some(line) = line {
            if let Some(p) = page.doc_editor.edit.paragraphs().get(line) {
                page.doc_editor.edit.set_caret(p.range.end);
            }
        }
        let at = page.doc_editor.edit.range().1;
        page.slash = Some(Slash { at, query: String::new(), selected: 0, from_plus: true });
        tx.focus("wiki-body", true);
    }

    /// Runs a block-menu or Formatleiste block command at the caret.
    pub fn wiki_block(&mut self, block: edit::Block, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        if block == edit::Block::NewSubpage {
            let Some(parent) = self.wiki.current().map(str::to_string) else { return };
            if let Some(page) = &mut self.wiki.page {
                if let Some(s) = page.slash.take().filter(|s| !s.from_plus) {
                    let end = (s.at + 1 + s.query.len()).min(page.doc_editor.edit.text.len());
                    page.doc_editor.edit.set_selection(s.at, end);
                    page.doc_editor.edit.insert("");
                    page.doc_editor.mark_dirty();
                }
            }
            self.wiki_new_subpage(parent, tx);
            return;
        }
        let language = self.workspace_language();
        let Some(page) = &mut self.wiki.page else { return };
        let remove = page.slash.take().and_then(|s| {
            (!s.from_plus).then(|| {
                let end = (s.at + 1 + s.query.len()).min(page.doc_editor.edit.text.len());
                (s.at, end)
            })
        });
        page.format_convert = false;
        page.block_menu = None;

        if block == edit::Block::Upload {
            if let Some((a, b)) = remove {
                page.doc_editor.edit.set_selection(a, b);
                page.doc_editor.edit.insert("");
                page.doc_editor.mark_dirty();
            }
            self.wiki_schedule_save(tx);
            self.wiki_pick_files(tx);
            return;
        }

        if block == edit::Block::LinkPage {
            if let Some((a, b)) = remove {
                page.doc_editor.edit.set_selection(a, b);
                page.doc_editor.edit.insert("[[");
            } else {
                page.doc_editor.edit.insert("[[");
            }
            page.doc_editor.mark_dirty();
            update_slash_and_links(page);
            tx.focus("wiki-body", true);
            self.wiki_schedule_save(tx);
            return;
        }

        // Remove typed `/query` before changing a line block.
        let remove_for_line = |doc: &mut RichDoc, rm: Option<(usize, usize)>| {
            if let Some((a, b)) = rm {
                doc.edit.set_selection(a, b);
                doc.edit.insert("");
                doc.mark_dirty();
            }
        };

        let mut focus_key: Option<String> = Some("wiki-body".into());

        match block {
            edit::Block::Text => {
                remove_for_line(&mut page.doc_editor, remove);
                page.doc_editor.set_line_block(RichBlock::Paragraph);
            }
            edit::Block::Heading(lvl) => {
                remove_for_line(&mut page.doc_editor, remove);
                page.doc_editor.set_line_block(RichBlock::Heading(lvl));
            }
            edit::Block::Bullets => {
                remove_for_line(&mut page.doc_editor, remove);
                page.doc_editor.set_line_block(RichBlock::Bullet(0));
            }
            edit::Block::Numbers => {
                remove_for_line(&mut page.doc_editor, remove);
                page.doc_editor.set_line_block(RichBlock::Numbered(0));
            }
            edit::Block::Checklist => {
                remove_for_line(&mut page.doc_editor, remove);
                page.doc_editor.toggle_checklist_current_line();
            }
            edit::Block::Quote => {
                remove_for_line(&mut page.doc_editor, remove);
                page.doc_editor.set_line_block(RichBlock::Quote);
            }
            edit::Block::Code => {
                remove_for_line(&mut page.doc_editor, remove);
                page.doc_editor.set_line_block(RichBlock::Code);
            }
            edit::Block::Rule => {
                remove_for_line(&mut page.doc_editor, remove);
                page.doc_editor.edit.undo_group(|e| {
                    e.set_block(RichBlock::Rule);
                    e.insert("\n");
                    e.set_block(RichBlock::Paragraph);
                });
                page.doc_editor.mark_dirty();
            }
            edit::Block::Callout(kind) => {
                let id = page.doc_editor.insert_embed(Embed::Callout { kind, body: String::new() }, remove);
                page.doc_editor.field_edit_mut(id, 0, false);
                focus_key = Some(format!("wiki-field-{id}-0"));
            }
            edit::Block::Toggle => {
                let id = page.doc_editor.insert_embed(
                    Embed::Toggle { summary: messages::desktop_wiki_core_toggle_in(language).into(), body: String::new(), open: true },
                    remove,
                );
                let ed = page.doc_editor.field_edit_mut(id, 0, true);
                let len = ed.text.len();
                ed.set_selection(0, len);
                focus_key = Some(format!("wiki-field-{id}-0"));
            }
            edit::Block::Table => {
                let id = page.doc_editor.insert_embed(
                    Embed::Table {
                        rows: vec![
                            vec![messages::desktop_wiki_core_column_one_in(language).into(), messages::desktop_wiki_core_column_two_in(language).into(), messages::desktop_wiki_core_column_three_in(language).into()],
                            vec![String::new(), String::new(), String::new()],
                            vec![String::new(), String::new(), String::new()],
                        ],
                        has_header: true,
                        align: Vec::new(),
                    },
                    remove,
                );
                page.doc_editor.active_cell = Some((id, 0, 0));
                let ed = page.doc_editor.cell_edit_mut(id, 0, 0);
                let len = ed.text.len();
                ed.set_selection(0, len);
                focus_key = Some(format!("wiki-cell-{id}-0-0"));
            }
            edit::Block::Mermaid => {
                let id = page.doc_editor.insert_embed(Embed::Mermaid { code: messages::desktop_wiki_core_mermaid_template_in(language).into() }, remove);
                page.doc_editor.editing_source = Some(id);
                page.doc_editor.field_edit_mut(id, 0, false);
                focus_key = Some(format!("wiki-field-{id}-0"));
            }
            edit::Block::Artifact => {
                let id = page.doc_editor.insert_embed(Embed::Artifact { code: messages::desktop_wiki_core_artifact_template_in(language).into() }, remove);
                page.doc_editor.editing_source = Some(id);
                page.doc_editor.field_edit_mut(id, 0, false);
                focus_key = Some(format!("wiki-field-{id}-0"));
            }
            edit::Block::Upload | edit::Block::LinkPage | edit::Block::NewSubpage => {}
        }

        if let Some(key) = focus_key {
            tx.focus_when_shown(key, true);
        }
        self.wiki_schedule_save(tx);
    }

    /// Toggles an inline mark (`bold`, `italic`, `strike`, `code`, `highlight`, `link`) on the selection.
    pub fn wiki_mark(&mut self, mark: &str, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        if mark == "link" {
            self.wiki_open_link_bar(tx);
            return;
        }
        let Some(page) = &mut self.wiki.page else { return };
        match mark {
            "**" | "bold" => page.doc_editor.edit.toggle_mark(Mark::Bold),
            "*" | "italic" => page.doc_editor.edit.toggle_mark(Mark::Italic),
            "~~" | "strike" => page.doc_editor.edit.toggle_mark(Mark::Strike),
            "`" | "code" => page.doc_editor.edit.toggle_mark(Mark::Code),
            "==" | "highlight" => page.doc_editor.toggle_highlight(),
            _ => return,
        }
        page.doc_editor.mark_dirty();
        tx.focus("wiki-body", true);
        self.wiki_schedule_save(tx);
    }

    /// Opens the floating Link editor (`⌘K` or Formatleiste Link button).
    pub fn wiki_open_link_bar(&mut self, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        let Some(page) = &mut self.wiki.page else { return };
        page.format_convert = false;
        page.slash = None;
        page.link_picker = None;
        let (a, b) = page.doc_editor.edit.range();
        // If caret is inside an existing link mark, expand to that link's range!
        let existing = page
            .doc_editor
            .edit
            .marks()
            .iter()
            .find_map(|m| {
                if let Mark::Link(url) = &m.mark {
                    if a >= m.start && b <= m.end {
                        return Some(((m.start, m.end), url.clone()));
                    }
                }
                None
            });
        let (range, initial_url, is_existing) = match existing {
            Some((r, url)) => (r, url, true),
            None => ((a, b), String::new(), false),
        };
        let selected_text = page.doc_editor.edit.text.get(range.0..range.1).unwrap_or("").to_string();
        let mut text_edit = TextEdit::new(selected_text);
        text_edit.set_single_line(true);
        let mut url_edit = TextEdit::new(initial_url);
        url_edit.set_single_line(true);
        let url_len = url_edit.text.len();
        url_edit.set_selection(0, url_len);
        page.link_bar = Some(LinkBar {
            range,
            initial_text: text_edit.text.clone(),
            initial_url: url_edit.text.clone(),
            text: text_edit,
            url: url_edit,
            editing: true,
            is_existing,
        });
        tx.focus_when_shown("wiki-link-url", true);
    }

    /// Applies the LinkBar's text and URL into `doc_editor`.
    pub fn wiki_apply_link_bar(&mut self, tx: &mut Tx) {
        let Some(page) = &mut self.wiki.page else { return };
        let Some(bar) = page.link_bar.take() else { return };
        let raw_url = bar.url.text.trim().to_string();
        if raw_url.is_empty() {
            // Empty URL removes link formatting from the range.
            let (s, e) = (bar.range.0.min(page.doc_editor.edit.text.len()), bar.range.1.min(page.doc_editor.edit.text.len()));
            page.doc_editor.edit.set_selection(s, e);
            for m in page.doc_editor.edit.marks().to_vec() {
                if matches!(m.mark, Mark::Link(_)) && m.start < e && m.end > s {
                    page.doc_editor.edit.remove_mark(&m.mark);
                }
            }
            page.doc_editor.mark_dirty();
            tx.focus("wiki-body", true);
            self.wiki_schedule_save(tx);
            return;
        }
        // A page whose title matches what was typed wins (as on the web); a bare domain gets https://.
        let page_hit = self.wiki.link_pages(&raw_url).into_iter().next();
        let Some(page) = &mut self.wiki.page else { return };
        let (url, fallback) = match page_hit {
            Some((slug, title)) => (format!("/wiki/{slug}"), title),
            None if is_bare_domain(&raw_url) => (format!("https://{raw_url}"), format!("https://{raw_url}")),
            None => (raw_url.clone(), raw_url),
        };
        let label = {
            let t = bar.text.text.trim();
            if t.is_empty() { fallback } else { t.to_string() }
        };
        let (s, e) = (bar.range.0.min(page.doc_editor.edit.text.len()), bar.range.1.min(page.doc_editor.edit.text.len()));
        page.doc_editor.edit.undo_group(|ed| {
            ed.set_selection(s, e);
            ed.insert(&label);
            ed.set_selection(s, s + label.len());
            ed.set_mark(Mark::Link(url));
            ed.set_caret(s + label.len());
        });
        page.doc_editor.mark_dirty();
        tx.focus("wiki-body", true);
        self.wiki_schedule_save(tx);
    }

    /// Removes the link mark covered by the active LinkBar while keeping its text.
    pub fn wiki_remove_link_bar(&mut self, tx: &mut Tx) {
        let Some(page) = &mut self.wiki.page else { return };
        let Some(bar) = page.link_bar.take() else { return };
        let (s, e) = (bar.range.0.min(page.doc_editor.edit.text.len()), bar.range.1.min(page.doc_editor.edit.text.len()));
        let existing: Vec<Mark> = page
            .doc_editor
            .edit
            .marks()
            .iter()
            .filter(|m| matches!(m.mark, Mark::Link(_)) && m.start < e && m.end > s)
            .map(|m| m.mark.clone())
            .collect();
        page.doc_editor.edit.undo_group(|ed| {
            ed.set_selection(s, e);
            for m in existing {
                ed.remove_mark(&m);
            }
            ed.set_caret(e);
        });
        page.doc_editor.mark_dirty();
        tx.focus("wiki-body", true);
        self.wiki_schedule_save(tx);
    }

    /// Handles clicking a link inside `wiki-body` (or read-only preview).
    pub fn wiki_follow_link(&mut self, target: &str, force_open: bool, range: Option<(usize, usize)>, tx: &mut Tx) {
        if let Some(slug) = target.strip_prefix("/wiki/") {
            let slug = slug.trim_end_matches('/').split(['#', '?']).next().unwrap_or_default();
            if !slug.is_empty() {
                self.wiki_open(slug, tx);
            }
            return;
        }
        if let Some(slug) = target.strip_prefix("/projekte/").or_else(|| target.strip_prefix("/projects/")) {
            let slug = slug.trim_end_matches('/').split(['#', '?']).next().unwrap_or_default();
            if !slug.is_empty() {
                self.show_project(slug, tx);
            }
            return;
        }
        if target == "/ideen" || target.starts_with("/ideen/") || target.starts_with("/ideen?") {
            let seg = target.trim_start_matches("/ideen").trim_start_matches('/');
            let seg = seg.trim_end_matches('/').split(['#', '?', '/']).next().unwrap_or_default();
            match crate::desktop::parse_idea_num(seg) {
                Some(num) => self.open_idea(num, tx),
                None => self.show(Screen::Ideen, tx),
            }
            return;
        }
        if let Some(num) = target
            .strip_prefix("/?t=")
            .or_else(|| target.strip_prefix("/tasks/"))
            .and_then(|s| s.split(['&', '#', '/']).next())
            .and_then(|s| s.parse::<u32>().ok())
        {
            self.open_task(num, tx);
            return;
        }
        if target == "/?routinen=true" {
            self.show_heute_routines(tx);
            return;
        }
        if target == "/asse" || target.starts_with("/asse?") {
            let query = target.split_once('?').map_or("", |(_, q)| q);
            let (mut tab, mut asset, mut win) = (None, None, None);
            for (key, value) in query.split('&').filter_map(|part| part.split_once('=')) {
                match key {
                    "tab" => tab = crate::views::asse::Tab::from_key(value),
                    "ass" if !value.is_empty() => asset = Some(value.to_string()),
                    "erfolg" if !value.is_empty() => win = Some(value.to_string()),
                    _ => {}
                }
            }
            self.open_asse_deep(tab, asset, win, tx);
            return;
        }
        if target.starts_with("/api/v1/files/") {
            match doc::file_id(target) {
                Some(id) => self.wiki_open_file(id, tx),
                None => self.error = Some(messages::desktop_wiki_core_invalid_file_url().into()),
            }
            return;
        }
        if target.starts_with("zack://") {
            State::follow_link(self, target, tx);
            return;
        }
        // Web link: show compact link bar on plain click inside the editor; open directly on Ctrl/Cmd+click.
        if !force_open {
            if let (Some(range), Some(page)) = (range, self.wiki.page.as_mut()) {
                let text = page.doc_editor.edit.text.get(range.0..range.1).unwrap_or("").to_string();
                let mut text_edit = TextEdit::new(text);
                text_edit.set_single_line(true);
                let mut url_edit = TextEdit::new(target.to_string());
                url_edit.set_single_line(true);
                page.link_bar = Some(LinkBar {
                    range,
                    initial_text: text_edit.text.clone(),
                    initial_url: url_edit.text.clone(),
                    text: text_edit,
                    url: url_edit,
                    editing: false,
                    is_existing: true,
                });
                return;
            }
        }
        // One rule for every way a link opens (a click, Öffnen): a `javascript:` link never does.
        if !doc::allowed_href(target) {
            return;
        }
        let lower = target.trim_start().to_ascii_lowercase();
        if ["https://", "http://", "mailto:", "tel:"].iter().any(|scheme| lower.starts_with(scheme)) {
            self.open_url(target.trim(), tx);
        } else if let Some(origin) = self.origin().filter(|_| target.starts_with('/')) {
            self.open_url(&format!("{origin}{target}"), tx);
        }
    }

    /// Builds candidates for the `[[` / `@` link picker (`wiki-design.md`).
    pub fn wiki_link_candidates(&self, trigger: edit::LinkTrigger, query: &str) -> Vec<LinkCandidate> {
        let q = query.trim().to_lowercase();
        let mut people = Vec::new();
        let mut pages = Vec::new();
        let mut tasks = Vec::new();
        let mut projects = Vec::new();

        if let Some(data) = &self.model.data {
            for actor in &data.actors {
                if q.is_empty() || actor.name.to_lowercase().contains(&q) || actor.handle.to_lowercase().contains(&q) {
                    people.push(LinkCandidate {
                        kind: LinkCandidateKind::Person,
                        title: actor.name.clone(),
                        subtitle: format!("@{}", actor.handle),
                        insert_text: format!("@{}", actor.handle),
                        insert_url: None,
                    });
                }
            }
            for project in &data.projects {
                if q.is_empty() || project.name.to_lowercase().contains(&q) || project.slug.to_lowercase().contains(&q) {
                    projects.push(LinkCandidate {
                        kind: LinkCandidateKind::Project,
                        title: project.name.clone(),
                        subtitle: messages::labels_field_project().into(),
                        insert_text: project.name.clone(),
                        insert_url: Some(format!("/projekte/{}", project.slug)),
                    });
                }
            }
            for task in data.tasks.iter().chain(&data.done) {
                let code = format!("Z-{}", task.num);
                if q.is_empty()
                    || task.title.to_lowercase().contains(&q)
                    || code.to_lowercase().contains(&q)
                    || task.num.to_string().starts_with(&q)
                {
                    tasks.push(LinkCandidate {
                        kind: LinkCandidateKind::Task,
                        title: format!("{code} {}", task.title),
                        subtitle: messages::desktop_wiki_core_task().into(),
                        insert_text: format!("{code} {}", task.title),
                        insert_url: Some(format!("/?t={}", task.num)),
                    });
                    if tasks.len() >= 6 {
                        break;
                    }
                }
            }
        }
        for doc in self.wiki.list() {
            if q.is_empty() || doc.title.to_lowercase().contains(&q) || doc.slug.to_lowercase().contains(&q) {
                pages.push(LinkCandidate {
                    kind: LinkCandidateKind::Page,
                    title: doc.title.clone(),
                    subtitle: doc.project.clone().unwrap_or_else(|| messages::desktop_wiki_core_general().into()),
                    insert_text: doc.title.clone(),
                    insert_url: Some(format!("/wiki/{}", doc.slug)),
                });
                if pages.len() >= 8 {
                    break;
                }
            }
        }
        people.truncate(6);
        projects.truncate(6);

        let mut out = Vec::new();
        match trigger {
            edit::LinkTrigger::Mention => {
                out.extend(people);
                out.extend(pages);
                out.extend(tasks);
                out.extend(projects);
            }
            edit::LinkTrigger::Bracket => {
                out.extend(pages);
                out.extend(tasks);
                out.extend(projects);
                out.extend(people);
            }
        }
        out.truncate(12);
        out
    }

    /// Inserts the selected candidate from `link_picker` into `doc_editor`.
    pub fn wiki_pick_link(&mut self, index: usize, tx: &mut Tx) {
        let Some((at, trigger, query)) = self
            .wiki
            .page
            .as_ref()
            .and_then(|p| p.link_picker.as_ref())
            .map(|lp| (lp.at, lp.trigger, lp.query.clone()))
        else {
            return;
        };
        let candidates = self.wiki_link_candidates(trigger, &query);
        let Some(chosen) = candidates.get(index).cloned() else { return };
        let Some(page) = &mut self.wiki.page else { return };
        page.link_picker = None;
        let trigger_len = match trigger {
            edit::LinkTrigger::Bracket => 2,
            edit::LinkTrigger::Mention => 1,
        };
        let end = (at + trigger_len + query.len()).min(page.doc_editor.edit.text.len());
        page.doc_editor.edit.undo_group(|ed| {
            ed.set_selection(at, end);
            ed.insert(&chosen.insert_text);
            let after = at + chosen.insert_text.len();
            if let Some(url) = chosen.insert_url {
                ed.set_selection(at, after);
                ed.set_mark(Mark::Link(url));
                ed.set_caret(after);
            }
            ed.insert(" ");
        });
        page.doc_editor.mark_dirty();
        tx.focus("wiki-body", true);
        self.wiki_schedule_save(tx);
    }

    /// True whenever the open page is editable (not locked for sign-out and not previewing an old version).
    pub fn wiki_editing(&self) -> bool {
        !self.wiki.locked && self.wiki.page.as_ref().is_some_and(|p| p.preview.is_none())
    }

    /// Keys in `wiki-body` before `TextEdit` handles them (`wiki-design.md` shortcuts).
    pub fn wiki_body_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.wiki.locked {
            return true;
        }
        let ctrl = event.mods.ctrl || event.mods.cmd || event.mods.logo;

        // 1. Slash menu navigation.
        if let Some(slash) = self.wiki.page.as_mut().and_then(|p| p.slash.as_mut()) {
            let count = edit::filter(&slash.query).len();
            match event.key {
                Key::Down => {
                    slash.selected = (slash.selected + 1) % count.max(1);
                    return true;
                }
                Key::Up => {
                    slash.selected = (slash.selected + count.max(1) - 1) % count.max(1);
                    return true;
                }
                Key::Enter | Key::Tab if !ctrl => {
                    let block = edit::filter(&slash.query).get(slash.selected).map(|i| i.block);
                    if let Some(block) = block {
                        self.wiki_block(block, tx);
                    }
                    return true;
                }
                Key::Escape => {
                    if let Some(page) = &mut self.wiki.page {
                        page.slash = None;
                    }
                    return true;
                }
                _ => {}
            }
        }

        // 2. Link picker (`[[` / `@`) navigation.
        if let Some((trigger, query, selected)) = self
            .wiki
            .page
            .as_ref()
            .and_then(|p| p.link_picker.as_ref())
            .map(|lp| (lp.trigger, lp.query.clone(), lp.selected))
        {
            let count = self.wiki_link_candidates(trigger, &query).len();
            match event.key {
                Key::Down => {
                    if let Some(lp) = self.wiki.page.as_mut().and_then(|p| p.link_picker.as_mut()) {
                        lp.selected = (selected + 1) % count.max(1);
                    }
                    return true;
                }
                Key::Up => {
                    if let Some(lp) = self.wiki.page.as_mut().and_then(|p| p.link_picker.as_mut()) {
                        lp.selected = (selected + count.max(1) - 1) % count.max(1);
                    }
                    return true;
                }
                Key::Enter | Key::Tab if !ctrl => {
                    self.wiki_pick_link(selected, tx);
                    return true;
                }
                Key::Escape => {
                    if let Some(page) = &mut self.wiki.page {
                        page.link_picker = None;
                    }
                    return true;
                }
                _ => {}
            }
        }

        // 3. `↑` on the first line jumps into the title (`wiki-design.md`).
        if event.key == Key::Up && !ctrl && !event.mods.alt && !event.mods.shift {
            if let Some(page) = &mut self.wiki.page {
                let (a, b) = page.doc_editor.edit.range();
                if a == b && page.doc_editor.line_of_offset(a) == 0 {
                    let end = page.title.text.len();
                    page.title.set_caret(end);
                    tx.focus("wiki-title", true);
                    return true;
                }
            }
        }

        // 4. Modifier shortcuts (`⌘` = Ctrl on Windows/Linux), the `text.*` rows of the table.
        if ctrl {
            let delta = if crate::keys::hit(self, event, tx, "text.blockUp") { -1 } else if crate::keys::hit(self, event, tx, "text.blockDown") { 1 } else { 0 };
            if delta != 0 {
                if let Some(page) = &mut self.wiki.page {
                    if page.doc_editor.move_current_block(delta) {
                        self.wiki_schedule_save(tx);
                    }
                }
                return true;
            }
            let heading = crate::keys::which(self, event, tx, "text.heading");
            let block = if crate::keys::hit(self, event, tx, "text.paragraph") {
                Some(RichBlock::Paragraph)
            } else if let Some(level) = heading {
                Some(RichBlock::Heading(level as u8 + 1))
            } else if crate::keys::hit(self, event, tx, "text.codeBlock") {
                Some(RichBlock::Code)
            } else if crate::keys::hit(self, event, tx, "text.quote") {
                Some(RichBlock::Quote)
            } else if crate::keys::hit(self, event, tx, "text.numbered") {
                Some(RichBlock::Numbered(0))
            } else if crate::keys::hit(self, event, tx, "text.bullet") {
                Some(RichBlock::Bullet(0))
            } else {
                None
            };
            if let Some(block) = block {
                if let Some(page) = &mut self.wiki.page {
                    page.doc_editor.set_line_block(block);
                    self.wiki_schedule_save(tx);
                }
                return true;
            }
            if crate::keys::hit(self, event, tx, "text.checklist") {
                if let Some(page) = &mut self.wiki.page {
                    page.doc_editor.toggle_checklist_current_line();
                    self.wiki_schedule_save(tx);
                }
                return true;
            }
            let mark = if crate::keys::hit(self, event, tx, "text.bold") {
                Some("bold")
            } else if crate::keys::hit(self, event, tx, "text.italic") {
                Some("italic")
            } else if crate::keys::hit(self, event, tx, "text.strike") {
                Some("strike")
            } else if crate::keys::hit(self, event, tx, "text.code") {
                Some("code")
            } else if crate::keys::hit(self, event, tx, "text.highlight") {
                Some("highlight")
            } else {
                None
            };
            if let Some(mark) = mark {
                self.wiki_mark(mark, tx);
                return true;
            }
            if crate::keys::hit(self, event, tx, "text.link") {
                self.wiki_open_link_bar(tx);
                return true;
            }
            return false;
        }

        let language = self.workspace_language();
        // 5. Structural Enter, Tab, Backspace inside `RichDoc`.
        let handled = match event.key {
            Key::Enter if !event.mods.alt => {
                self.wiki.page.as_mut().is_some_and(|p| p.doc_editor.handle_enter(event.mods.shift, language))
            }
            _ if crate::keys::hit(self, event, tx, "text.indent") || crate::keys::hit(self, event, tx, "text.outdent") => {
                let outdent = crate::keys::hit(self, event, tx, "text.outdent");
                self.wiki.page.as_mut().is_some_and(|p| p.doc_editor.handle_tab(outdent))
            }
            Key::Backspace if !event.mods.alt && !event.mods.shift => {
                self.wiki.page.as_mut().is_some_and(|p| p.doc_editor.handle_backspace())
            }
            _ => false,
        };
        if handled {
            if let Some(page) = &mut self.wiki.page {
                update_slash_and_links(page);
            }
            self.wiki_schedule_save(tx);
            return true;
        }
        false
    }

    /// Pastes into `wiki-body`: files/images upload; URLs over selection link; HTML & Markdown arrive formatted.
    pub fn wiki_paste(&mut self, content: &rune::ClipboardContent, tx: &mut Tx) -> bool {
        if self.wiki.locked {
            return true;
        }
        if !content.files().is_empty() {
            let paths = content.files().to_vec();
            self.wiki_upload_paths(&paths, tx);
            return true;
        }
        if let Some(png) = content.image().map(|image| image.png().to_vec()).filter(|png| !png.is_empty()) {
            self.wiki_upload_bytes("Bild.png".into(), png, tx);
            return true;
        }
        let pasted = self.wiki.page.as_mut().is_some_and(|p| p.doc_editor.paste_clipboard(content));
        if pasted {
            let new_images = self
                .wiki
                .page
                .as_ref()
                .map(|p| p.doc_editor.image_ids().into_iter().filter(|id| !self.wiki.images.contains_key(id)).collect())
                .unwrap_or_default();
            if let Some(page) = &mut self.wiki.page {
                update_slash_and_links(page);
            }
            self.wiki_schedule_save(tx);
            self.wiki_fetch_ids(new_images, tx);
            return true;
        }
        false
    }

    /// Copies the current selection as canonical Markdown + HTML.
    pub fn wiki_copy(&self) -> Option<rune::ClipboardContent> {
        self.wiki.page.as_ref().and_then(|p| p.doc_editor.copy_selection())
    }

    fn wiki_origin(&self) -> Option<Origin> {
        let page = self.wiki.page.as_ref()?;
        Some(Origin {
            doc: page.doc.id.clone(),
            slug: page.doc.slug.clone(),
            at: page.doc_editor.edit.range().1,
            base: page.doc_editor.edit.text.clone(),
            before_line: false,
        })
    }

    pub fn wiki_pick_files(&mut self, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        let Some(origin) = self.wiki_origin() else { return };
        let options = rune::FileDialogOptions { title: messages::desktop_wiki_core_insert_file().into(), ..Default::default() };
        tx.open_files(options, move |s: &mut State, result, tx| {
            match result {
                Ok(Some(paths)) => s.wiki_upload_paths_to(origin.clone(), &paths, tx),
                Ok(None) => {}
                Err(_) => s.error = Some(messages::desktop_wiki_core_dialog_failed().into()),
            }
        });
    }

    pub fn wiki_drop_files(&mut self, paths: &[PathBuf], tx: &mut Tx) {
        let Some(mut origin) = self.wiki_origin() else { return };
        let Some(point) = tx.drop_point() else {
            self.wiki_upload_paths_to(origin, paths, tx);
            return;
        };
        let paths = paths.to_vec();
        tx.text_offset_at("wiki-body", point.window_x, point.window_y, move |s: &mut State, offset, tx| {
            if let (Some(at), Some(page)) = (offset, s.wiki.page.as_ref()) {
                origin.set_drop_anchor(page.doc_editor.file_drop_anchor(at));
            }
            s.wiki_upload_paths_to(origin, &paths, tx);
        });
    }

    fn wiki_upload_paths(&mut self, paths: &[PathBuf], tx: &mut Tx) {
        if let Some(origin) = self.wiki_origin() {
            self.wiki_upload_paths_to(origin, paths, tx);
        }
    }

    /// The open or left page with this document id.
    fn wiki_page_of(&mut self, doc: &str) -> Option<&mut Page> {
        match self.wiki.page.as_mut().filter(|p| p.doc.id == doc) {
            Some(page) => Some(page),
            None => self.wiki.left.iter_mut().find(|p| p.doc.id == doc),
        }
    }

    pub fn wiki_upload_paths_to(&mut self, origin: Origin, paths: &[PathBuf], tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        self.wiki.file_hover = false;
        let language = self.workspace_language();
        for path in paths.iter().filter(|p| p.is_file()).cloned() {
            let doc = origin.doc.clone();
            let origin = origin.clone();
            self.wiki_upload(
                &doc,
                Box::new(move |api: &mut dyn Backend| {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| messages::desktop_wiki_core_file_in(language).into());
                    let result = (|| {
                        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                        if size > 10 * 1024 * 1024 {
                            return Err(ApiError::local(messages::desktop_wiki_core_file_too_large()));
                        }
                        let bytes = std::fs::read(&path).map_err(|_| ApiError::local(messages::desktop_wiki_core_read_file_failed(&name)))?;
                        upload(api, &name, bytes)
                    })();
                    Reply::Uploaded { origin, result, cue: true }
                }),
                tx,
            );
        }
    }

    fn wiki_upload_bytes(&mut self, name: String, bytes: Vec<u8>, tx: &mut Tx) {
        if self.wiki.locked {
            return;
        }
        let Some(origin) = self.wiki_origin() else { return };
        let doc = origin.doc.clone();
        self.wiki_upload(
            &doc,
            Box::new(move |api: &mut dyn Backend| {
                let result = if bytes.len() > 10 * 1024 * 1024 {
                    Err(ApiError::local(messages::desktop_wiki_core_file_too_large()))
                } else {
                    upload(api, &name, bytes)
                };
                Reply::Uploaded { origin, result, cue: false }
            }),
            tx,
        );
    }

    fn wiki_decode(&mut self) {
        if self.wiki.cache.is_none() {
            self.wiki.cache = self.waker.clone().map(rune::ImageCache::new);
        }
        let Some(cache) = &self.wiki.cache else { return };
        for image in self.wiki.images.values_mut() {
            if let Image::Fetched(bytes) = image {
                *image = Image::Ready(cache.load(std::mem::take(bytes)));
            }
        }
    }

    pub fn wiki_fetch_images(&mut self, markdown: &str, tx: &mut Tx) {
        self.wiki_fetch_ids(image_ids(markdown), tx);
    }

    fn wiki_fetch_ids(&mut self, ids: Vec<String>, tx: &mut Tx) {
        for id in ids {
            if self.wiki.images.contains_key(&id) {
                continue;
            }
            self.wiki.images.insert(id.clone(), Image::Loading);
            self.wiki_files(
                Box::new(move |api: &mut dyn Backend| {
                    let result = api.download(&id);
                    Reply::Downloaded { id, purpose: Purpose::Image, result }
                }),
                tx,
            );
        }
    }

    pub fn wiki_open_file(&mut self, id: &str, tx: &mut Tx) {
        let id = id.to_string();
        self.wiki_files(
            Box::new(move |api: &mut dyn Backend| {
                let result = api.download(&id);
                Reply::Downloaded { id, purpose: Purpose::Open, result }
            }),
            tx,
        );
    }

    pub fn wiki_save_file(&mut self, id: &str, name: &str, tx: &mut Tx) {
        let id = id.to_string();
        let options = rune::FileDialogOptions { title: messages::desktop_wiki_core_save_file().into(), file_name: Some(safe_name(name)), ..Default::default() };
        tx.save_file(options, move |s: &mut State, result, tx| match result {
            Ok(Some(path)) => {
                let id = id.clone();
                s.wiki_files(
                    Box::new(move |api: &mut dyn Backend| {
                        let result = api.download(&id);
                        Reply::Downloaded { id, purpose: Purpose::Save(path), result }
                    }),
                    tx,
                );
            }
            Ok(None) => {}
            Err(_) => s.error = Some(messages::desktop_wiki_core_dialog_failed().into()),
        });
    }

    fn wiki_search(&mut self, clock: f64, tx: &mut Tx) -> bool {
        use std::sync::atomic::Ordering;
        if !self.wiki_area_confirmed() {
            self.wiki.search_due = None;
            return false;
        }
        let query = self.wiki.search.text.trim().to_string();
        if query != self.wiki.searched {
            self.wiki.searched.clone_from(&query);
            self.wiki.search_selected = 0;
            if query.is_empty() {
                self.wiki.search_due = None;
                self.wiki.hits = None;
                return true;
            }
            let due = clock + SEARCH_DELAY;
            self.wiki.search_due = Some(due);
            tx.wake_at_key(SEARCH_WAKE, due);
            return false;
        }
        if !self.wiki.search_due.is_some_and(|due| clock >= due) {
            return false;
        }
        self.wiki.search_due = None;
        if let Ok(mut next) = self.wiki.search_next.lock() {
            *next = Some(query);
        }
        if self.wiki.search_queued.swap(true, Ordering::SeqCst) {
            return false;
        }
        let (next, queued) = (self.wiki.search_next.clone(), self.wiki.search_queued.clone());
        let sent = self.wiki_run(
            Box::new(move |api: &mut dyn Backend| {
                queued.store(false, Ordering::SeqCst);
                let Some(query) = next.lock().ok().and_then(|mut next| next.take()) else { return Reply::Nothing };
                #[derive(serde::Deserialize)]
                struct Hits {
                    #[serde(default)]
                    docs: Vec<SearchHit>,
                }
                let result = api::call::<Hits>(api, "search", json!({ "query": query, "limit": 20 }))
                    .map(|hits| hits.docs);
                Reply::Search { query, result }
            }),
            tx,
        );
        if !sent {
            self.wiki.search_queued.store(false, Ordering::SeqCst);
        }
        true
    }

    fn wiki_rows(&self) -> Vec<(String, String, Option<String>, bool)> {
        let sections = self.wiki.sections(self.model.data.as_ref());
        model::visible_rows(&sections, &self.wiki.collapsed)
            .into_iter()
            .map(|r| (r.node.doc.slug.clone(), r.node.doc.id.clone(), r.parent.map(|p| p.doc.slug.clone()), !r.node.children.is_empty()))
            .collect()
    }
}

/// Updates `page.slash` and `page.link_picker` from the caret in `doc_editor`.
fn update_slash_and_links(page: &mut Page) {
    let (a, b) = page.doc_editor.edit.range();
    let in_code = page.doc_editor.edit.active_block() == RichBlock::Code;
    if a != b || page.preview.is_some() {
        page.slash = None;
        page.link_picker = None;
        return;
    }
    if let Some((at, trigger, query)) = edit::link_trigger_at(&page.doc_editor.edit.text, b, in_code) {
        let selected = page
            .link_picker
            .as_ref()
            .filter(|lp| lp.at == at && lp.trigger == trigger)
            .map_or(0, |lp| lp.selected);
        page.link_picker = Some(LinkPicker { at, trigger, query, selected });
        page.slash = None;
        return;
    }
    page.link_picker = None;

    // Keep an explicitly opened `+` menu open until dismissed or picked.
    if page.slash.as_ref().is_some_and(|s| s.from_plus && s.at == b) {
        return;
    }
    page.slash = edit::slash_at(&page.doc_editor.edit.text, b, in_code).and_then(|(at, query)| {
        let selected = page.slash.as_ref().filter(|s| !s.from_plus && s.at == at).map_or(0, |s| s.selected);
        let count = edit::filter(&query).len();
        (count > 0).then(|| Slash { at, query, selected: selected.min(count - 1), from_plus: false })
    });
}

fn upload(api: &mut dyn Backend, name: &str, bytes: Vec<u8>) -> Result<UploadResult> {
    let mime = edit::mime_for(name);
    let uploaded = api.upload(name, mime, bytes)?;
    let shown = if uploaded.mime.is_empty() { mime } else { uploaded.mime.as_str() };
    let image = edit::showable(shown);
    let markdown = edit::file_markdown(name, &uploaded.id, image);
    Ok(UploadResult { name: name.to_string(), id: uploaded.id, image, markdown })
}

fn radix36(mut n: u64) -> String {
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    loop {
        out.push(digits[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    while out.len() < 4 {
        out.push(b'0');
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

fn safe_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '\0') { '_' } else { c }).collect();
    let cleaned = cleaned.trim().trim_start_matches('.').to_string();
    if cleaned.is_empty() { messages::desktop_wiki_core_file().into() } else { cleaned }
}

impl State {
    pub fn dismiss_wiki_move(&mut self, tx: &mut Tx) {
        if self.wiki.moving.as_ref().is_some_and(|picker| picker.query.text.is_empty()) {
            self.wiki.moving = None;
        }
        tx.blur();
    }

    pub fn dismiss_wiki_archive(&mut self, tx: &mut Tx) {
        self.wiki.archive_open = false;
        self.wiki.delete_armed = None;
        tx.blur();
    }

    pub fn dismiss_wiki_versions(&mut self, tx: &mut Tx) {
        if let Some(page) = &mut self.wiki.page {
            page.history = None;
        }
        tx.blur();
    }

    pub fn dismiss_wiki_drawer(&mut self, tx: &mut Tx) {
        self.wiki.drawer = false;
        tx.blur();
    }
}

/// The wiki's keys, ahead of the app's: `⌘S`, `⌘K` (inside body), `N` / `⇧N`, `/`, tree arrows,
/// MovePicker, Versions sheet, and `Esc`.
pub fn capture(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let ctrl = event.mods.ctrl || event.mods.cmd || event.mods.logo;
    let focused_key = tx.focused();

    if crate::keys::hit(state, event, tx, "wiki.save") {
        state.wiki_flush(tx);
        if let Some(page) = state.wiki.page.as_mut().filter(|p| p.status == Status::Error) {
            page.status = Status::Dirty;
            state.wiki_save(tx);
        }
        return true;
    }
    if state.panel.is_some() || state.composer || state.palette.is_some() || state.picker.is_some() {
        return false;
    }

    // Intercept `⌘K` when editing inside `wiki-body` so it opens the Link editor instead of the global palette.
    if crate::keys::hit(state, event, tx, "text.link") && focused_key.as_deref() == Some("wiki-body") && state.wiki_editing() {
        state.wiki_open_link_bar(tx);
        return true;
    }

    // MovePicker dialog keys.
    if state.wiki.moving.is_some() {
        let (slug, query, selected) = {
            let m = state.wiki.moving.as_ref().unwrap();
            (m.slug.clone(), m.query.text.clone(), m.selected)
        };
        let options = state.wiki_move_options(&slug, &query);
        let count = options.len();
        match event.key {
            Key::Escape => {
                state.dismiss_wiki_move(tx);
                return true;
            }
            Key::Down => {
                if let Some(m) = &mut state.wiki.moving {
                    m.selected = (selected + 1) % count.max(1);
                }
                return true;
            }
            Key::Up => {
                if let Some(m) = &mut state.wiki.moving {
                    m.selected = (selected + count.max(1) - 1) % count.max(1);
                }
                return true;
            }
            Key::Enter => {
                if let Some(opt) = options.get(selected.min(count.saturating_sub(1))) {
                    state.wiki_submit_move(opt.target.clone(), tx);
                }
                return true;
            }
            _ => return false,
        }
    }

    // The archive list closes with Esc.
    if state.wiki.archive_open {
        if event.key == Key::Escape {
            state.dismiss_wiki_archive(tx);
            return true;
        }
        return false;
    }

    // Versions sheet keys.
    if let Some(history) = state.wiki.page.as_mut().and_then(|p| p.history.as_mut()) {
        let count = match &history.versions {
            Some(Ok(v)) => v.len(),
            _ => 0,
        };
        match event.key {
            Key::Escape => state.dismiss_wiki_versions(tx),
            Key::Down => history.selected = (history.selected + 1).min(count.saturating_sub(1)).max(1.min(count.saturating_sub(1))),
            Key::Up => history.selected = history.selected.saturating_sub(1).max(1),
            Key::Enter => {
                let index = history.selected;
                state.wiki_preview(index, tx);
            }
            _ => return false,
        }
        return true;
    }

    // Search box keyboard navigation (`↑↓ Enter Esc`).
    if focused_key.as_deref() == Some("wiki-search") {
        let (title_hits, text_hits) = state.wiki.search_results();
        let all: Vec<String> = title_hits
            .into_iter()
            .map(|(s, _)| s)
            .chain(text_hits.into_iter().map(|h| h.slug))
            .collect();
        match event.key {
            Key::Escape => {
                state.wiki.search.clear();
                state.wiki.hits = None;
                state.wiki.search_selected = 0;
                tx.blur();
                return true;
            }
            Key::Down if !all.is_empty() => {
                state.wiki.search_selected = (state.wiki.search_selected + 1) % all.len();
                return true;
            }
            Key::Up if !all.is_empty() => {
                state.wiki.search_selected = (state.wiki.search_selected + all.len() - 1) % all.len();
                return true;
            }
            Key::Enter if !all.is_empty() => {
                let idx = state.wiki.search_selected.min(all.len() - 1);
                let slug = all[idx].clone();
                state.wiki.search.clear();
                state.wiki.hits = None;
                state.wiki.search_selected = 0;
                state.wiki_open(&slug, tx);
                return true;
            }
            _ => {}
        }
    }

    if event.key == Key::Escape {
        if state.wiki.menu.take().is_some()
            || std::mem::take(&mut state.wiki.page_menu)
            || std::mem::take(&mut state.wiki.project_menu)
        {
            return true;
        }
        if let Some(page) = &mut state.wiki.page {
            if page.slash.take().is_some() || page.link_picker.take().is_some() {
                return true;
            }
            if let Some(link) = &page.link_bar {
                if link.dirty() {
                    tx.blur();
                } else {
                    page.link_bar = None;
                }
                return true;
            }
            if std::mem::take(&mut page.format_convert)
                || page.block_menu.take().is_some()
                || page.lang_picker.take().is_some()
                || std::mem::take(&mut page.toc_menu)
            {
                return true;
            }
            if page.preview.is_some() && !page.restoring {
                page.preview = None;
                return true;
            }
            if matches!(focused_key.as_deref(), Some("wiki-body" | "wiki-title"))
                || focused_key.as_deref().is_some_and(|k| k.starts_with("wiki-cell-") || k.starts_with("wiki-field-"))
            {
                state.wiki_flush(tx);
                tx.blur();
                return true;
            }
        }
        if state.wiki.drawer {
            state.dismiss_wiki_drawer(tx);
            return true;
        }
        return false;
    }

    // `⌘⇧↑↓←→` move a tree row when not editing inside `wiki-body`.
    if crate::keys::hit(state, event, tx, "wiki.move") {
        let focused = focused_key.as_deref().and_then(|k| k.strip_prefix("doc-").map(str::to_string));
        let Some(slug) = focused.or_else(|| (!tx.text_focused()).then(|| state.wiki.current().map(str::to_string)).flatten()) else {
            return false;
        };
        let sections = state.wiki.sections(state.model.data.as_ref());
        if let Some(target) = model::keyboard_target(&sections, &slug, event.key.clone()) {
            state.wiki_move(&slug, target, tx);
            tx.focus(&format!("doc-{slug}"), false);
        }
        return true;
    }

    if tx.text_focused() || ctrl || event.mods.alt {
        return false;
    }

    // `search` (`/`): the wiki's own search field, as the web's `WikiLayout` takes the key.
    if crate::keys::hit(state, event, tx, "search") {
        if state.wiki.tree_hidden {
            state.wiki.tree_hidden = false;
        }
        tx.focus_when_shown("wiki-search", true);
        return true;
    }
    if event.mods.shift {
        return false;
    }

    // Tree navigation while a row has focus.
    if let Some(slug) = focused_key.as_deref().and_then(|k| k.strip_prefix("doc-").map(str::to_string)) {
        let rows = state.wiki_rows();
        let index = rows.iter().position(|r| r.0 == slug);
        let go = |tx: &mut Tx, state: &mut State, to: Option<&String>| {
            if let Some(to) = to {
                state.wiki.focused = Some(to.clone());
                tx.focus(&format!("doc-{to}"), false);
                tx.scroll_into_view(format!("doc-{to}"));
            }
        };
        match (event.key.clone(), index) {
            (Key::Down, Some(i)) => {
                go(tx, state, rows.get(i + 1).map(|r| &r.0));
                return true;
            }
            (Key::Up, Some(i)) => {
                go(tx, state, i.checked_sub(1).and_then(|i| rows.get(i)).map(|r| &r.0));
                return true;
            }
            (Key::Home, _) => {
                go(tx, state, rows.first().map(|r| &r.0));
                return true;
            }
            (Key::End, _) => {
                go(tx, state, rows.last().map(|r| &r.0));
                return true;
            }
            (Key::Right, Some(i)) => {
                let (_, id, _, kids) = rows[i].clone();
                if kids && state.wiki.collapsed.contains(&id) {
                    state.wiki_toggle(&id, Some(true));
                } else if kids {
                    go(tx, state, rows.get(i + 1).map(|r| &r.0));
                }
                return true;
            }
            (Key::Left, Some(i)) => {
                let (_, id, parent, kids) = rows[i].clone();
                if kids && !state.wiki.collapsed.contains(&id) {
                    state.wiki_toggle(&id, Some(false));
                } else if let Some(parent) = parent {
                    go(tx, state, Some(&parent));
                }
                return true;
            }
            _ => {}
        }
    }

    // `wiki.new`: a new page in the open page's project (as on the web; "Neue Unterseite" is in the menus).
    if crate::keys::hit(state, event, tx, "wiki.new") {
        state.wiki_new(tx);
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_image_ids_but_not_file_links() {
        let body = "![Plan](/api/v1/files/a1)\n\n[Lastenheft.pdf](/api/v1/files/b2)\n\n![x](/api/v1/files/a1) ![y](https://example.com/y.png)";
        assert_eq!(image_ids(body), vec!["a1".to_string()]);
    }

    #[test]
    fn a_version_preview_never_fetches_an_address_that_is_not_one_file_id() {
        // the preview scanner, the live page and the file links share one validated parser.
        let body = "![a](/api/v1/files/../users/me)\n![b](/api/v1/files/a%2Fb)\n![c](/api/v1/files/https://example.com/x)\n![d](/api/v1/files/ok-1)";
        assert_eq!(image_ids(body), vec!["ok-1".to_string()]);
        let mut state = held();
        open(&mut state, "onboarding");
        state.wiki_follow_link("/api/v1/files/../users/me", true, None, &mut Tx::default());
        assert_eq!(state.error.as_deref(), Some("Diese Datei-Adresse ist ungültig."));
        let doc = RichDoc::from_markdown("![x](/api/v1/files/..%2Fsecret)\n\n![y](/api/v1/files/good)");
        assert_eq!(doc.image_ids(), vec!["good".to_string()]);
    }

    use std::collections::VecDeque;

    pub(super) fn held() -> State {
        let mut main = crate::mock::Mock::new();
        let data = crate::api::Api::snapshot(&mut main).ok();
        let mut wiki = Wiki::mock(&mut main, data.as_ref());
        let Link::Mock(mock) = std::mem::replace(&mut wiki.link, Link::None) else { panic!("mock link") };
        wiki.link = Link::Held { mock, jobs: VecDeque::new(), replies: VecDeque::new() };
        let mut state = State::new();
        state.model.data = data;
        state.wiki = wiki;
        state.wiki.drafts_path = Some(scratch_file("drafts.json"));
        state.wiki.use_drafts("mock");
        state
    }

    fn scratch_file(name: &str) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("zack-wiki-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    fn offered(state: &State, title: &str) -> bool {
        state.activity.notice.as_ref().is_some_and(|(text, _)| text.starts_with(&format!("„{title}“ hat einen Entwurf")))
    }

    fn body_of(draft: &Draft) -> Option<&str> {
        draft.body.as_ref().map(|field| field.mine.as_str())
    }

    pub(super) fn mock(state: &mut State) -> &mut mock::Mock {
        match &mut state.wiki.link {
            Link::Held { mock, .. } => mock,
            _ => panic!("held link"),
        }
    }

    pub(super) fn run_job(state: &mut State) -> bool {
        let Link::Held { mock, jobs, replies } = &mut state.wiki.link else { panic!("held link") };
        let Some(job) = jobs.pop_front() else { return false };
        replies.push_back(job(mock.as_mut()));
        true
    }

    pub(super) fn deliver(state: &mut State) -> bool {
        let Link::Held { replies, .. } = &mut state.wiki.link else { panic!("held link") };
        let Some(reply) = replies.pop_front() else { return false };
        state.wiki_reply(reply, &mut Tx::default());
        true
    }

    pub(super) fn settle(state: &mut State) {
        while run_job(state) | deliver(state) {}
    }

    pub(super) fn server(state: &mut State, slug: &str) -> DocDetail {
        api::call(mock(state), "doc.get", json!({ "slug": slug })).unwrap()
    }

    pub(super) fn open(state: &mut State, slug: &str) {
        state.wiki_open(slug, &mut Tx::default());
        settle(state);
        assert_eq!(state.wiki.current(), Some(slug));
    }

    pub(super) fn type_body(state: &mut State, markdown: &str) {
        let page = state.wiki.page.as_mut().unwrap();
        page.doc_editor = RichDoc::from_markdown(markdown);
        page.doc_editor.mark_dirty();
        state.wiki_changed(&mut Tx::default());
    }

    pub(super) fn save(state: &mut State) {
        state.wiki_save(&mut Tx::default());
    }

    #[test]
    fn saves_keep_untouched_bytes_and_a_title_edit_leaves_the_body_alone() {
        let mut state = held();
        let raw = "Text  \n\n\n\n<div>\n\n\n</div>\n\n    code\n\n\n\n    mehr\n\n\n";
        api::call::<DocDetail>(mock(&mut state), "doc.create", json!({ "slug": "roh", "title": "Roh", "bodyMd": raw })).unwrap();
        open(&mut state, "roh");
        assert!(!state.wiki.page.as_ref().unwrap().pending());
        state.wiki.page.as_mut().unwrap().title.replace_text("Roh neu");
        let taken = HashSet::new();
        let (payload, body, _) = state.wiki.page.as_ref().unwrap().payload(&taken).unwrap();
        assert!(payload.get("bodyMd").is_none() && body.is_none(), "a title edit sends no body: {payload}");
        save(&mut state);
        settle(&mut state);
        let doc = server(&mut state, "roh");
        assert_eq!((doc.title.as_str(), doc.body_md.as_str()), ("Roh neu", raw));
        type_body(&mut state, "Bearbeiteter Absatz mit **Fett**.");
        save(&mut state);
        settle(&mut state);
        assert_eq!(server(&mut state, "roh").body_md, "Bearbeiteter Absatz mit **Fett**.\n\n\n", "the end of the file stays as stored");
        assert!(!state.wiki.page.as_ref().unwrap().pending());
    }

    #[test]
    fn one_step_new_page_follows_first_title_slug() {
        let mut state = held();
        state.wiki_load_docs(&mut Tx::default());
        settle(&mut state);
        state.wiki_new(&mut Tx::default());
        settle(&mut state);
        let page = state.wiki.page.as_mut().unwrap();
        assert_eq!(page.doc.title, "Neue Seite");
        assert!(page.auto_slug);
        page.title.replace_text("Betriebshandbuch Q4");
        save(&mut state);
        settle(&mut state);
        let page = state.wiki.page.as_ref().unwrap();
        assert_eq!(page.doc.slug, "betriebshandbuch-q4");
        assert!(!page.auto_slug);
        assert_eq!(server(&mut state, "betriebshandbuch-q4").title, "Betriebshandbuch Q4");
    }

    #[test]
    fn page_title_is_saved_and_read_in_the_workspace_language() {
        for (language, title, slug) in [("de", "Neue Seite", "neue-seite"), ("en", "New page", "new-page")] {
            let mut state = held();
            state.model.data.as_mut().unwrap().me.workspace_language = Some(language.into());
            state.wiki_load_docs(&mut Tx::default());
            settle(&mut state);
            state.wiki_new(&mut Tx::default());
            settle(&mut state);
            let page = state.wiki.page.as_ref().unwrap();
            assert_eq!(page.doc.title, title);
            assert_eq!(page.title.text, title);
            assert_eq!(page.doc.slug, slug);
            assert_eq!(server(&mut state, slug).title, title);
        }
    }

    #[test]
    fn an_upload_on_a_new_page_lands_there_after_the_first_title_renames_it() {
        // the upload starts under the placeholder slug, the title save renames the page.
        let mut state = held();
        state.wiki_load_docs(&mut Tx::default());
        settle(&mut state);
        state.wiki_new(&mut Tx::default());
        settle(&mut state);
        let placeholder = state.wiki.page.as_ref().unwrap().doc.slug.clone();
        state.wiki_upload_bytes("Skizze.png".into(), crate::theme::ICON_PNG.to_vec(), &mut Tx::default());
        let Link::Held { jobs, .. } = &mut state.wiki.link else { panic!() };
        let upload = jobs.pop_front().expect("the upload is on its way");
        state.wiki.page.as_mut().unwrap().title.replace_text("Skizzen Q4");
        save(&mut state);
        settle(&mut state);
        assert_eq!(state.wiki.page.as_ref().unwrap().doc.slug, "skizzen-q4");
        assert_ne!(placeholder, "skizzen-q4");
        let Link::Held { jobs, .. } = &mut state.wiki.link else { panic!() };
        jobs.push_back(upload);
        settle(&mut state);
        let page = state.wiki.page.as_ref().unwrap();
        assert_eq!((page.uploads, state.wiki.uploads), (0, 0), "the upload is counted off the renamed page");
        assert!(page.markdown().contains("![Skizze.png](/api/v1/files/"), "{}", page.markdown());
        save(&mut state);
        settle(&mut state);
        assert!(server(&mut state, "skizzen-q4").body_md.contains("![Skizze.png](/api/v1/files/"));
    }

    #[test]
    fn a_version_preview_reads_the_body_like_the_live_page() {
        // reference links resolve, read-only, from the same parser as the live page.
        let mut state = held();
        open(&mut state, "onboarding");
        let version = model::Version { id: "v1".into(), title: "Alt".into(), at: "2026-12-01 10:00:00+00".into(), actor: String::new() };
        let body = "Siehe [x][r].\n\n| a |\n|---|\n| b |\n\n[r]: /wiki/y".to_string();
        state.wiki_reply(Reply::VersionBody { slug: "onboarding".into(), version, result: Ok(Some(body)) }, &mut Tx::default());
        let page = state.wiki.page.as_ref().unwrap();
        assert!(page.preview.is_some());
        let doc::Shown::Text(text) = &page.preview_parts[0] else { panic!("text first") };
        assert_eq!(text.text, "Siehe x.");
        assert!(text.marks().iter().any(|m| m.mark == Mark::Link("/wiki/y".into()) && text.text[m.start..m.end] == *"x"));
        assert!(matches!(&page.preview_parts[1], doc::Shown::Embed(doc::Embed::Table { rows, .. }) if rows.len() == 2));
        assert_eq!(page.preview_parts.len(), 2, "the definition shows nothing");
    }

    fn archived(state: &mut State, slug: &str) -> bool {
        let list: Value = api::call(mock(state), "doc.list", json!({ "limit": 500, "archived": true })).unwrap();
        let docs = list.as_array().cloned().or_else(|| list["docs"].as_array().cloned()).unwrap_or_default();
        docs.iter().any(|d| d["slug"] == slug && !d["archivedAt"].is_null())
    }

    #[test]
    fn an_edit_that_would_not_read_back_is_refused_shown_and_kept() {
        // nothing is saved that failed its own round-trip check; the person is told.
        let mut state = held();
        open(&mut state, "onboarding");
        let before = server(&mut state, "onboarding").body_md;
        type_body(&mut state, "Text\n\n|h|\n|---|");
        let page = state.wiki.page.as_mut().unwrap();
        for embed in page.doc_editor.embeds.values_mut() {
            if let doc::Embed::Table { rows, .. } = embed {
                rows.clear();
            }
        }
        save(&mut state);
        assert_eq!(queued(&state), 0, "nothing is sent");
        let page = state.wiki.page.as_ref().unwrap();
        assert_eq!(page.status, Status::Refused(Refusal::Lossy));
        assert_eq!(page.refusal(), Some(Refusal::Lossy));
        assert!(state.wiki.drafts.iter().any(|d| d.slug == "onboarding"), "kept as a draft on this device");
        assert_eq!(server(&mut state, "onboarding").body_md, before);
    }

    #[test]
    fn archiving_an_edited_page_waits_for_its_save() {
        // the archive goes out only after the edit is on the server.
        let mut state = held();
        state.wiki_load_docs(&mut Tx::default());
        settle(&mut state);
        open(&mut state, "onboarding");
        type_body(&mut state, "Vor dem Archivieren");
        state.wiki_archive("onboarding", &mut Tx::default());
        assert_eq!(queued(&state), 1, "only the save is on its way");
        assert_eq!(state.wiki.current(), Some("onboarding"), "the page stays open until it is saved");
        assert!(run_job(&mut state) && deliver(&mut state));
        assert_eq!(queued(&state), 1, "now the archive");
        settle(&mut state);
        assert!(archived(&mut state, "onboarding"));
        assert!(server(&mut state, "onboarding").body_md.starts_with("Vor dem Archivieren"));
    }

    #[test]
    fn a_failed_save_stops_the_archive_and_the_page_shows_why() {
        let mut state = held();
        state.wiki_load_docs(&mut Tx::default());
        settle(&mut state);
        open(&mut state, "onboarding");
        type_body(&mut state, "Geht nicht raus");
        mock(&mut state).offline = true;
        state.wiki_archive("onboarding", &mut Tx::default());
        settle(&mut state);
        mock(&mut state).offline = false;
        assert!(!archived(&mut state, "onboarding"));
        assert_eq!(state.wiki.current(), Some("onboarding"));
        let page = state.wiki.page.as_ref().unwrap();
        assert_eq!(page.status, Status::Error);
        assert!(state.error.as_deref().is_some_and(|e| e.starts_with("Nicht archiviert")), "{:?}", state.error);

        // A conflict stops it too.
        let mut state = held();
        state.wiki_load_docs(&mut Tx::default());
        settle(&mut state);
        open(&mut state, "onboarding");
        type_body(&mut state, "Meins");
        mock(&mut state).edit_as("onboarding", "jonas", "Von Jonas");
        state.wiki_archive("onboarding", &mut Tx::default());
        settle(&mut state);
        assert!(!archived(&mut state, "onboarding"));
        assert_eq!(state.wiki.page.as_ref().unwrap().status, Status::Conflict);
        assert!(state.error.as_deref().is_some_and(|e| e.starts_with("Nicht archiviert")));
    }

    #[test]
    fn clicking_collapsed_parent_opens_and_unfolds_its_children() {
        let mut state = held();
        state.wiki_load_docs(&mut Tx::default());
        settle(&mut state);
        let parent_id = state.wiki.list().iter().find(|d| d.slug == "farnquadrat-handbuch").unwrap().id.clone();
        state.wiki.collapsed.insert(parent_id.clone());
        open(&mut state, "farnquadrat-handbuch");
        assert!(!state.wiki.collapsed.contains(&parent_id));
    }

    #[test]
    fn the_parent_of_the_open_page_folds_and_unfolds_like_any_other() {
        let mut state = held();
        state.wiki_load_docs(&mut Tx::default());
        settle(&mut state);
        let parent_id = state.wiki.list().iter().find(|d| d.slug == "farnquadrat-handbuch").unwrap().id.clone();
        state.wiki.collapsed.insert(parent_id.clone());
        // Opening a subpage unfolds its parent once, so the tree shows where it is …
        open(&mut state, "architektur");
        assert!(!state.wiki.collapsed.contains(&parent_id));
        let shown = |state: &State| state.wiki_rows().iter().any(|(slug, ..)| slug == "architektur");
        assert!(shown(&state));
        // … but the reader can still fold it while the subpage stays open.
        state.wiki_toggle(&parent_id, None);
        assert!(state.wiki.collapsed.contains(&parent_id));
        assert!(!shown(&state));
        assert_eq!(state.wiki.current(), Some("architektur"));
        state.wiki_toggle(&parent_id, None);
        assert!(shown(&state));
    }

    #[test]
    fn an_edit_undone_while_its_save_runs_is_saved_back_after_leaving() {
        let mut state = held();
        open(&mut state, "onboarding");
        let before = server(&mut state, "onboarding").body_md;
        type_body(&mut state, &format!("{before}\n\nneu"));
        save(&mut state);
        // Undo back to original bytes while save is in flight.
        state.wiki.page.as_mut().unwrap().doc_editor = RichDoc::from_markdown(&before);
        state.wiki_schedule_save(&mut Tx::default());
        state.wiki_open("release-prozess", &mut Tx::default());
        settle(&mut state);
        assert_eq!(server(&mut state, "onboarding").body_md, before, "the undone edit must not stay on the server");
        assert!(state.wiki.left.is_empty());
    }

    #[test]
    fn keeping_mine_keeps_only_the_fields_changed_here() {
        let mut state = held();
        open(&mut state, "onboarding");
        state.wiki.page.as_mut().unwrap().title.replace_text("Onboarding neu");
        mock(&mut state).edit_as("onboarding", "jonas", "Von Jonas");
        save(&mut state);
        settle(&mut state);
        assert_eq!(state.wiki.page.as_ref().unwrap().status, Status::Conflict);
        state.wiki_keep_mine(&mut Tx::default());
        settle(&mut state);
        let doc = server(&mut state, "onboarding");
        assert_eq!((doc.title.as_str(), doc.body_md.as_str()), ("Onboarding neu", "Von Jonas"));
        assert_eq!(state.wiki.page.as_ref().unwrap().markdown(), "Von Jonas");
    }

    #[test]
    fn a_deferred_restore_stays_with_its_document() {
        let mut state = held();
        let original = server(&mut state, "onboarding").body_md;
        let versions: Vec<Version> = api::call(mock(&mut state), "doc.history", json!({ "slug": "onboarding" })).unwrap();
        let other = server(&mut state, "release-prozess").body_md;
        open(&mut state, "onboarding");
        type_body(&mut state, "Ganz anders");
        state.wiki_restore(versions[0].id.clone(), &mut Tx::default());
        state.wiki_open("release-prozess", &mut Tx::default());
        settle(&mut state);
        assert_eq!(server(&mut state, "onboarding").body_md, original);
        assert_eq!(server(&mut state, "release-prozess").body_md, other);
    }

    #[test]
    fn a_failed_save_before_a_restore_clears_the_busy_state() {
        let mut state = held();
        let versions: Vec<Version> = api::call(mock(&mut state), "doc.history", json!({ "slug": "onboarding" })).unwrap();
        open(&mut state, "onboarding");
        type_body(&mut state, "Ganz anders");
        state.wiki_restore(versions[0].id.clone(), &mut Tx::default());
        assert!(state.wiki.page.as_ref().unwrap().restoring);
        mock(&mut state).offline = true;
        settle(&mut state);
        let page = state.wiki.page.as_ref().unwrap();
        assert!(!page.restoring && page.restore_after_save.is_none() && page.status == Status::Error);
    }

    #[test]
    fn closing_waits_for_the_save_on_its_way_and_saves_the_rest_after_it() {
        let mut state = held();
        open(&mut state, "onboarding");
        type_body(&mut state, "Erste Fassung");
        save(&mut state);
        assert!(run_job(&mut state));
        type_body(&mut state, "Letzte Fassung");
        assert_eq!(State::quit_requested(&mut state, &mut Tx::default()), rune::QuitResponse::Quit);
        assert_eq!(server(&mut state, "onboarding").body_md, "Letzte Fassung\n");
        assert!(state.wiki.drafts.is_empty());
    }

    #[test]
    fn text_that_cannot_be_saved_on_close_comes_back_as_a_draft() {
        let mut state = held();
        let path = state.wiki.drafts_path.clone().unwrap();
        open(&mut state, "onboarding");
        let before = server(&mut state, "onboarding").body_md;
        type_body(&mut state, "Offline geschrieben");
        mock(&mut state).offline = true;
        assert_eq!(State::quit_requested(&mut state, &mut Tx::default()), rune::QuitResponse::Quit);
        mock(&mut state).offline = false;
        assert_eq!(server(&mut state, "onboarding").body_md, before);
        assert!(read_drafts(&path).iter().any(|d| d.slug == "onboarding" && body_of(d) == Some("Offline geschrieben\n")));

        let mut next = held();
        next.wiki.drafts_path = Some(path.clone());
        next.wiki.use_drafts("mock");
        next.wiki_load_docs(&mut Tx::default());
        settle(&mut next);
        assert!(offered(&next, "Onboarding"));
        open(&mut next, "onboarding");
        let page = next.wiki.page.as_ref().unwrap();
        assert!(page.draft.is_some() && page.blocked && page.markdown() == "Offline geschrieben\n");
        next.wiki_keep_draft(&mut Tx::default());
        settle(&mut next);
        assert_eq!(server(&mut next, "onboarding").body_md, "Offline geschrieben\n");
        assert!(read_drafts(&path).is_empty());
    }

    #[test]
    fn an_unresolved_conflict_on_close_is_kept_as_a_draft() {
        let mut state = held();
        let path = state.wiki.drafts_path.clone().unwrap();
        open(&mut state, "onboarding");
        type_body(&mut state, "Meins");
        mock(&mut state).edit_as("onboarding", "jonas", "Von Jonas");
        save(&mut state);
        settle(&mut state);
        assert_eq!(state.wiki.page.as_ref().unwrap().status, Status::Conflict);
        assert_eq!(State::quit_requested(&mut state, &mut Tx::default()), rune::QuitResponse::Quit);
        assert_eq!(server(&mut state, "onboarding").body_md, "Von Jonas");
        assert!(read_drafts(&path).iter().any(|d| body_of(d) == Some("Meins\n")));
    }

    #[test]
    fn signing_out_settles_wiki_writes_first() {
        let mut state = held();
        open(&mut state, "onboarding");
        type_body(&mut state, "Vor dem Abmelden");
        save(&mut state);
        state.wiki_open("release-prozess", &mut Tx::default());
        state.sign_out(&mut Tx::default());
        assert_eq!(server(&mut state, "onboarding").body_md, "Vor dem Abmelden\n");
    }

    fn close_offline(state: &mut State) {
        mock(state).offline = true;
        assert_eq!(State::quit_requested(state, &mut Tx::default()), rune::QuitResponse::Quit);
        mock(state).offline = false;
    }

    fn restart(state: &mut State) -> State {
        let path = state.wiki.drafts_path.clone().unwrap();
        let mut next = held();
        let Link::Held { mock: old, .. } = std::mem::replace(&mut state.wiki.link, Link::None) else { panic!("held link") };
        next.wiki.link = Link::Held { mock: old, jobs: VecDeque::new(), replies: VecDeque::new() };
        next.wiki.drafts_path = Some(path);
        next.wiki.use_drafts("mock");
        next
    }

    #[test]
    fn drafts_belong_to_the_account_that_wrote_them() {
        let mut state = held();
        open(&mut state, "onboarding");
        let before = server(&mut state, "onboarding");
        type_body(&mut state, "Privat geschrieben");
        close_offline(&mut state);

        let mut other = restart(&mut state);
        other.model.data.as_mut().unwrap().me.id = "someone-else".into();
        other.wiki_load_docs(&mut Tx::default());
        settle(&mut other);
        assert!(other.activity.notice.is_none());
        open(&mut other, "onboarding");
        let page = other.wiki.page.as_ref().unwrap();
        assert!(page.draft.is_none() && !page.blocked && page.markdown() == before.body_md);
        assert!(other.wiki.own_drafts().next().is_none());

        let mut again = restart(&mut other);
        again.wiki_load_docs(&mut Tx::default());
        settle(&mut again);
        assert!(offered(&again, "Onboarding"));
    }

    #[test]
    fn a_recovered_title_edit_leaves_a_newer_body_alone() {
        let mut state = held();
        open(&mut state, "onboarding");
        state.wiki.page.as_mut().unwrap().title.replace_text("Onboarding offline");
        state.wiki_title_changed(&mut Tx::default());
        close_offline(&mut state);
        mock(&mut state).edit_as("onboarding", "jonas", "Jonas’ neuer Text");

        let mut next = restart(&mut state);
        open(&mut next, "onboarding");
        let page = next.wiki.page.as_ref().unwrap();
        assert!(page.draft.is_some() && page.status != Status::Conflict);
        assert_eq!((page.title.text.as_str(), page.markdown().as_str()), ("Onboarding offline", "Jonas’ neuer Text"));
        next.wiki_keep_draft(&mut Tx::default());
        settle(&mut next);
        let doc = server(&mut next, "onboarding");
        assert_eq!((doc.title.as_str(), doc.body_md.as_str()), ("Onboarding offline", "Jonas’ neuer Text"));
    }

    #[test]
    fn a_field_changed_on_both_sides_since_the_draft_asks_and_taking_theirs_drops_it() {
        let mut state = held();
        let path = state.wiki.drafts_path.clone().unwrap();
        open(&mut state, "onboarding");
        type_body(&mut state, "Meins offline");
        close_offline(&mut state);
        mock(&mut state).edit_as("onboarding", "jonas", "Von Jonas");

        let mut next = restart(&mut state);
        open(&mut next, "onboarding");
        let page = next.wiki.page.as_ref().unwrap();
        assert_eq!(page.status, Status::Conflict);
        assert_eq!(page.conflict.as_ref().unwrap().body_md, "Von Jonas");
        assert_eq!(page.markdown(), "Meins offline\n");
        next.wiki_take_theirs(&mut Tx::default());
        assert!(read_drafts(&path).is_empty());
        assert_eq!(server(&mut next, "onboarding").body_md, "Von Jonas");
    }

    #[test]
    fn taking_theirs_after_a_recovered_save_conflicts_drops_the_draft() {
        let mut state = held();
        let path = state.wiki.drafts_path.clone().unwrap();
        open(&mut state, "onboarding");
        type_body(&mut state, "Offline geschrieben");
        close_offline(&mut state);

        let mut next = restart(&mut state);
        open(&mut next, "onboarding");
        assert!(next.wiki.page.as_ref().unwrap().draft.is_some());
        mock(&mut next).edit_as("onboarding", "jonas", "Von Jonas");
        next.wiki_keep_draft(&mut Tx::default());
        settle(&mut next);
        assert_eq!(next.wiki.page.as_ref().unwrap().status, Status::Conflict);
        next.wiki_take_theirs(&mut Tx::default());
        assert!(read_drafts(&path).is_empty());
    }

    #[test]
    fn a_failed_draft_write_keeps_the_drafts_already_there() {
        let path = scratch_file("drafts.json");
        let first = Draft {
            server: "mock".into(),
            account: "a".into(),
            doc: "d1".into(),
            slug: "eins".into(),
            base: "1".into(),
            title: None,
            body: Some(Field { base: "alt".into(), mine: "neu".into(), sent: None }),
            at: "jetzt".into(),
        };
        write_drafts(&path, std::slice::from_ref(&first)).unwrap();
        let second = Draft { doc: "d2".into(), slug: "zwei".into(), ..first.clone() };
        let failed = write_drafts_with(&path, &[first.clone(), second], |file, bytes| {
            std::io::Write::write_all(file, &bytes[..bytes.len() / 2])?;
            Err(std::io::Error::other("disk full"))
        });
        assert!(failed.is_err());
        assert_eq!(read_drafts(&path), vec![first]);
    }

    #[test]
    fn closing_stays_open_when_text_can_be_kept_nowhere() {
        let mut state = held();
        let blocker = scratch_file("not-a-dir");
        std::fs::write(&blocker, b"").unwrap();
        state.wiki.drafts_path = Some(blocker.join("drafts.json"));
        open(&mut state, "onboarding");
        type_body(&mut state, "Nirgends sicher");
        mock(&mut state).offline = true;
        assert_eq!(State::quit_requested(&mut state, &mut Tx::default()), rune::QuitResponse::Defer);
        assert!(state.error.as_deref().is_some_and(|e| e.contains("weder gesendet noch lokal gesichert")));
        assert_eq!(state.wiki.page.as_ref().unwrap().markdown(), "Nirgends sicher\n");
        assert!(!state.wiki_sign_out());
        assert!(!state.wiki.locked);
        assert_eq!(State::quit_requested(&mut state, &mut Tx::default()), rune::QuitResponse::Defer);
        assert_eq!(state.wiki.page.as_ref().unwrap().markdown(), "Nirgends sicher\n");
    }

    #[test]
    fn a_revoked_device_keeps_text_it_could_save_nowhere_until_signed_out_again() {
        let mut state = held();
        let blocker = scratch_file("not-a-dir");
        std::fs::write(&blocker, b"").unwrap();
        state.wiki.drafts_path = Some(blocker.join("drafts.json"));
        open(&mut state, "onboarding");
        type_body(&mut state, "Nirgends sicher");
        mock(&mut state).offline = true;
        assert!(!state.wiki_revoked(false));
        assert!(state.error.as_deref().is_some_and(|e| e.contains("Kopiere ihn jetzt")));
        assert_eq!(state.wiki.page.as_ref().unwrap().markdown(), "Nirgends sicher\n");
        assert!(!state.wiki.locked);
        assert!(!state.wiki_revoked(false));
        assert!(state.wiki_revoked(true));
        assert!(state.wiki.locked && !state.wiki_editing());
    }

    #[test]
    fn closing_waits_one_short_deadline_for_all_pages_together() {
        let mut state = held();
        // Closing takes the one deadline, 600 ms here; a deadline per page would
        // take a multiple of it. The bound leaves a busy machine 400 ms of slack.
        state.wiki.settle_for = Duration::from_millis(600);
        open(&mut state, "onboarding");
        type_body(&mut state, "Neu in onboarding");
        for slug in ["release-prozess", "architektur"] {
            state.wiki_open(slug, &mut Tx::default());
            let Link::Held { mock, jobs, .. } = &mut state.wiki.link else { panic!() };
            let get = jobs.pop_back().unwrap();
            let reply = get(mock.as_mut());
            state.wiki_reply(reply, &mut Tx::default());
            if slug == "release-prozess" {
                type_body(&mut state, "Neu in release-prozess");
            }
        }
        type_body(&mut state, "Neu in architektur");
        mock(&mut state).delay = Duration::from_millis(400);
        let started = std::time::Instant::now();
        assert_eq!(State::quit_requested(&mut state, &mut Tx::default()), rune::QuitResponse::Quit);
        let took = started.elapsed();
        assert!(took < Duration::from_millis(1000), "closing took {took:?}");
        mock(&mut state).delay = Duration::ZERO;
        let kept: Vec<String> = state.wiki.own_drafts().map(|d| d.slug.clone()).collect();
        assert!(kept.contains(&"architektur".to_string()) && kept.contains(&"release-prozess".to_string()), "kept: {kept:?}");
    }

    #[test]
    fn a_save_never_answered_is_kept_with_the_text_it_should_leave() {
        let mut state = held();
        open(&mut state, "onboarding");
        let original = server(&mut state, "onboarding").body_md;
        type_body(&mut state, "Gleich wieder weg");
        save(&mut state);
        assert!(run_job(&mut state));
        let Link::Held { replies, .. } = &mut state.wiki.link else { panic!() };
        replies.clear();
        state.wiki.page.as_mut().unwrap().doc_editor = RichDoc::from_markdown(&original);
        assert_eq!(State::quit_requested(&mut state, &mut Tx::default()), rune::QuitResponse::Quit);
        assert!(state.wiki.own_drafts().any(|d| body_of(d) == Some(original.as_str())));

        let mut next = restart(&mut state);
        open(&mut next, "onboarding");
        assert!(next.wiki.page.as_ref().unwrap().draft.is_some());
        next.wiki_keep_draft(&mut Tx::default());
        settle(&mut next);
        assert_eq!(server(&mut next, "onboarding").body_md, original);
    }

    #[test]
    fn a_save_never_answered_is_still_known_on_a_second_settle() {
        let mut state = held();
        open(&mut state, "onboarding");
        let original = server(&mut state, "onboarding").body_md;
        type_body(&mut state, "Gleich wieder weg");
        save(&mut state);
        assert!(run_job(&mut state));
        let Link::Held { replies, .. } = &mut state.wiki.link else { panic!() };
        replies.clear();
        state.wiki.page.as_mut().unwrap().doc_editor = RichDoc::from_markdown(&original);
        assert!(state.wiki_settle());
        assert!(state.wiki_settle());
        let sent = |d: &Draft| d.body.as_ref().and_then(|f| f.sent.clone());
        assert!(state.wiki.own_drafts().any(|d| sent(d).as_deref() == Some("Gleich wieder weg\n")));

        let mut next = restart(&mut state);
        open(&mut next, "onboarding");
        next.wiki_keep_draft(&mut Tx::default());
        settle(&mut next);
        assert_eq!(server(&mut next, "onboarding").body_md, original);
    }

    #[test]
    fn an_undo_after_a_save_that_timed_out_but_was_stored_is_not_lost() {
        // the server stores the save, its answer times out, the person has undone the edit.
        let mut state = held();
        open(&mut state, "onboarding");
        let original = server(&mut state, "onboarding").body_md;
        type_body(&mut state, "Gleich wieder weg");
        save(&mut state);
        assert!(run_job(&mut state));
        let Link::Held { replies, .. } = &mut state.wiki.link else { panic!() };
        let Some(Reply::Saved { slug, body, title, fresh, .. }) = replies.pop_front() else { panic!("a save reply") };
        replies.push_back(Reply::Saved { slug, body, title, result: Err(ApiError::offline()), fresh });
        assert!(server(&mut state, "onboarding").body_md.starts_with("Gleich wieder weg"));
        state.wiki.page.as_mut().unwrap().doc_editor = RichDoc::from_markdown(&original);
        assert!(deliver(&mut state));
        let page = state.wiki.page.as_ref().unwrap();
        assert!(page.pending() && page.status == Status::Error, "the unanswered save is still open");

        // A draft written now carries what was sent, so a restart can tell it from the server.
        let page = state.wiki.page.take().unwrap();
        state.wiki.keep_draft(&page).unwrap();
        state.wiki.page = Some(page);
        let field = state.wiki.drafts.last().and_then(|d| d.body.clone()).expect("a body draft");
        assert_eq!(field.mine, original);
        assert!(field.sent.as_deref().is_some_and(|s| s.starts_with("Gleich wieder weg")), "{field:?}");

        // The next read (a refresh) finds the sent text stored and saves the undo over it,
        // instead of loading the sent text over the editor.
        let theirs: DocDetail = api::call(mock(&mut state), "doc.get", json!({ "slug": "onboarding" })).unwrap();
        state.wiki_reply(Reply::Fresh(Ok(theirs)), &mut Tx::default());
        settle(&mut state);
        assert_eq!(server(&mut state, "onboarding").body_md, original);
        let page = state.wiki.page.as_ref().unwrap();
        assert!(!page.pending() && page.status == Status::Saved && page.conflict.is_none());
        assert_eq!(page.markdown(), original);
    }

    #[test]
    fn retrying_a_save_that_got_no_answer_reads_first() {
        let mut state = held();
        open(&mut state, "onboarding");
        let original = server(&mut state, "onboarding").body_md;
        type_body(&mut state, "Zweiter Versuch");
        save(&mut state);
        assert!(run_job(&mut state));
        let Link::Held { replies, .. } = &mut state.wiki.link else { panic!() };
        let Some(Reply::Saved { slug, body, title, fresh, .. }) = replies.pop_front() else { panic!("a save reply") };
        replies.push_back(Reply::Saved { slug, body, title, result: Err(ApiError::offline()), fresh });
        state.wiki.page.as_mut().unwrap().doc_editor = RichDoc::from_markdown(&original);
        assert!(deliver(&mut state));
        // "Nochmal": a read first, then the undo is saved over what arrived.
        state.wiki.page.as_mut().unwrap().status = Status::Dirty;
        save(&mut state);
        settle(&mut state);
        assert_eq!(server(&mut state, "onboarding").body_md, original);
        assert_eq!(state.wiki.page.as_ref().unwrap().status, Status::Saved);
    }

    pub(super) fn switch_wiki(state: &mut State, enabled: bool) {
        let areas = &mut state.model.data.as_mut().unwrap().areas;
        areas.retain(|a| a.id != "wiki");
        areas.push(crate::api::AreaSetting { id: "wiki".into(), name: "Wiki".into(), description: String::new(), hides: String::new(), enabled });
    }

    pub(super) fn queued(state: &State) -> usize {
        let Link::Held { jobs, .. } = &state.wiki.link else { panic!("held link") };
        jobs.len()
    }

    #[test]
    fn a_wiki_switched_off_elsewhere_makes_no_call_and_keeps_the_edit_as_a_draft() {
        // the snapshot that switches the area off, a debounced search, a queued reply.
        let mut state = held();
        open(&mut state, "onboarding");
        state.wiki_open("release-prozess", &mut Tx::default());
        assert!(run_job(&mut state), "a page read is on its way");
        open(&mut state, "onboarding");
        type_body(&mut state, "Noch nicht gesendet");
        state.wiki.search.replace_text("Ablauf".to_string());
        state.wiki_search(0.0, &mut Tx::default());
        while run_job(&mut state) {}
        switch_wiki(&mut state, false);
        state.wiki_refresh();
        assert_eq!(queued(&state), 0);
        let draft = state.wiki.drafts.iter().find(|d| d.slug == "onboarding").expect("the edit is kept as a draft");
        assert!(draft.body.as_ref().is_some_and(|f| f.mine.starts_with("Noch nicht gesendet")));

        let before = server(&mut state, "onboarding").body_md;
        save(&mut state);
        state.wiki_search(SEARCH_DELAY + 1.0, &mut Tx::default());
        while deliver(&mut state) {}
        assert_eq!(queued(&state), 0, "no save, search, page read or backlinks after the switch");
        assert_eq!(server(&mut state, "onboarding").body_md, before);

        // Switched on again, the edit is still there and saves.
        switch_wiki(&mut state, true);
        if let Some(p) = state.wiki.page.as_mut() {
            p.status = Status::Dirty;
        }
        save(&mut state);
        settle(&mut state);
        assert!(server(&mut state, "onboarding").body_md.starts_with("Noch nicht gesendet"));
    }

    #[test]
    fn closing_with_the_wiki_switched_off_sends_nothing_and_keeps_the_draft() {
        let mut state = held();
        open(&mut state, "onboarding");
        let before = server(&mut state, "onboarding").body_md;
        type_body(&mut state, "Beim Beenden");
        switch_wiki(&mut state, false);
        assert!(state.wiki_settle());
        assert_eq!(server(&mut state, "onboarding").body_md, before);
        assert!(state.wiki.drafts.iter().any(|d| d.body.as_ref().is_some_and(|f| f.mine.starts_with("Beim Beenden"))));
    }

    #[test]
    fn a_draft_recovered_during_a_sign_out_is_not_editable() {
        let mut state = held();
        open(&mut state, "onboarding");
        type_body(&mut state, "Vor dem Neustart");
        close_offline(&mut state);
        let mut next = restart(&mut state);
        assert!(next.wiki_sign_out());
        open(&mut next, "onboarding");
        let page = next.wiki.page.as_ref().unwrap();
        assert!(page.draft.is_some());
        assert!(!next.wiki_editing());
        next.wiki_unlock();
        assert!(next.wiki_editing());
    }

    #[test]
    fn a_save_never_answered_blocks_a_second_settle_when_it_can_be_kept_nowhere() {
        let mut state = held();
        let blocker = scratch_file("not-a-dir");
        std::fs::write(&blocker, b"").unwrap();
        state.wiki.drafts_path = Some(blocker.join("drafts.json"));
        open(&mut state, "onboarding");
        let original = server(&mut state, "onboarding").body_md;
        type_body(&mut state, "Gleich wieder weg");
        save(&mut state);
        assert!(run_job(&mut state));
        let Link::Held { replies, .. } = &mut state.wiki.link else { panic!() };
        replies.clear();
        state.wiki.page.as_mut().unwrap().doc_editor = RichDoc::from_markdown(&original);
        assert!(!state.wiki_settle());
        assert!(!state.wiki_settle());
    }

    #[test]
    fn the_link_field_finds_pages_and_reads_addresses_as_the_web_does() {
        let mut state = held();
        open(&mut state, "onboarding");
        assert!(looks_like_url("zack.example/docs") && looks_like_url("/wiki/x") && looks_like_url("HTTPS://x"));
        assert!(!looks_like_url("Onboarding") && !looks_like_url("release prozess"));
        assert!(is_bare_domain("zack.example/docs") && !is_bare_domain("mailto:a@b.example") && !is_bare_domain("Onboarding"));
        assert_eq!(state.wiki.link_pages("onboard").first().map(|(s, _)| s.as_str()), Some("onboarding"));
        assert!(state.wiki.link_pages("zack.example").is_empty());
    }

    #[test]
    fn tray_quit_keeps_the_ui_free_to_receive_a_reopen_during_upload() {
        let mut state = held();
        open(&mut state, "onboarding");
        state.wiki_upload_bytes("Bild.png".into(), crate::theme::ICON_PNG.to_vec(), &mut Tx::default());
        let mut tx = Tx::default();
        state.tray_hidden = true;
        state.begin_tray_quit(&mut tx);
        assert!(state.wiki.uploads > 0);
        assert!(state.poll_tray_quit(0.1, &mut tx));
        assert!(state.wiki_exit_waiting_for_uploads());
        assert!(state.tray_hidden, "waiting revealed the hidden window");
        State::reopened(&mut state, false, &mut tx);
        assert!(state.tray_quit.is_none());

        assert!(state.wiki_settle());
        assert!(!state.poll_tray_quit(10.0, &mut tx));
        assert!(server(&mut state, "onboarding").body_md.contains("/api/v1/files/"));
    }

    #[test]
    fn tray_quit_saves_the_completed_upload_before_exit() {
        let mut state = held();
        open(&mut state, "onboarding");
        let mut tx = Tx::default();
        state.wiki_upload_bytes("Bild.png".into(), crate::theme::ICON_PNG.to_vec(), &mut tx);
        state.begin_tray_quit(&mut tx);
        state.poll_tray_quit(10.0, &mut tx);
        assert!(state.wiki_exit_waiting_for_uploads());
        assert!(run_job(&mut state) && deliver(&mut state));
        assert!(state.wiki_save_in_flight(), "the upload reply left the link waiting for autosave");
        state.poll_tray_quit(11.0, &mut tx);
        assert!(state.tray_quit.is_some(), "exit skipped the link save");
        settle(&mut state);
        state.poll_tray_quit(11.1, &mut tx);
        assert!(state.tray_quit.is_none() && state.error.is_none());
        assert!(server(&mut state, "onboarding").body_md.contains("![Bild.png](/api/v1/files/"));
    }

    #[test]
    fn update_request_waits_for_upload_then_rechecks_drafts() {
        use crate::update::Status as UpdateStatus;

        let mut state = held();
        open(&mut state, "onboarding");
        state.mock = None;
        state.stage_missing_archive_for_test();
        let mut tx = Tx::default();
        state.wiki_upload_bytes("Bild.png".into(), crate::theme::ICON_PNG.to_vec(), &mut tx);
        state.restart_for_update(&mut tx);
        state.wiki.settle_for = Duration::ZERO;
        mock(&mut state).delay = Duration::from_millis(1);
        state.poll_update(4.0, &mut tx);
        assert!(state.update.status == UpdateStatus::Restarting);
        assert!(state.wiki_exit_waiting_for_uploads());

        state.title.text = "Neuer Entwurf".into();
        settle(&mut state);
        state.poll_update(4.1, &mut tx);
        assert!(state.update.status == UpdateStatus::Ready);
        assert_eq!(state.title.text, "Neuer Entwurf");

        state.title.clear();
        state.wiki_upload_bytes("Zweites Bild.png".into(), crate::theme::ICON_PNG.to_vec(), &mut tx);
        state.restart_for_update(&mut tx);
        state.poll_update(5.0, &mut tx);
        assert!(state.update.status == UpdateStatus::Restarting);
        settle(&mut state);
        state.poll_update(5.1, &mut tx);
        assert!(state.update.status == UpdateStatus::Idle && state.update.error.is_some());
    }

    #[test]
    fn quitting_waits_for_upload_links_past_the_settle_deadline() {
        let mut state = held();
        open(&mut state, "onboarding");
        state.wiki_upload_bytes("Bild.png".into(), crate::theme::ICON_PNG.to_vec(), &mut Tx::default());
        let deadline = state.wiki.settle_for;
        state.wiki.settle_for = Duration::ZERO;
        mock(&mut state).delay = Duration::from_millis(1);
        assert_eq!(State::quit_requested(&mut state, &mut Tx::default()), rune::QuitResponse::Defer);
        state.wiki.settle_for = deadline;
        assert_eq!(State::quit_requested(&mut state, &mut Tx::default()), rune::QuitResponse::Quit);
        assert!(server(&mut state, "onboarding").body_md.contains("/api/v1/files/"));
    }

    #[test]
    fn quitting_waits_for_an_upload_to_be_linked_on_a_left_page() {
        let mut state = held();
        open(&mut state, "onboarding");
        let origin = state.wiki_origin().unwrap();
        open(&mut state, "release-prozess");
        assert!(state.wiki_page_of(&origin.doc).is_none());
        let file = scratch_file("upload.png");
        std::fs::write(&file, crate::theme::ICON_PNG).unwrap();

        let mut tx = Tx::default();
        state.wiki_upload_paths_to(origin, &[file], &mut tx);
        assert!(run_job(&mut state));
        let Link::Held { replies, .. } = &mut state.wiki.link else { panic!("held link") };
        let reply = replies.pop_front().unwrap();
        state.wiki_reply(reply, &mut tx);

        let deadline = state.wiki.settle_for;
        state.wiki.settle_for = Duration::ZERO;
        mock(&mut state).delay = Duration::from_millis(1);
        assert_eq!(State::quit_requested(&mut state, &mut tx), rune::QuitResponse::Defer);
        state.wiki.settle_for = deadline;
        assert_eq!(State::quit_requested(&mut state, &mut tx), rune::QuitResponse::Quit);
        assert!(server(&mut state, "onboarding").body_md.contains("/api/v1/files/"));
    }

    #[test]
    fn quitting_without_pending_links_requires_explicit_permission() {
        let mut state = held();
        open(&mut state, "onboarding");
        state.wiki_upload_bytes("Bild.png".into(), crate::theme::ICON_PNG.to_vec(), &mut Tx::default());
        state.wiki.settle_for = Duration::ZERO;
        mock(&mut state).delay = Duration::from_secs(90);
        let mut tx = Tx::default();
        assert_eq!(State::quit_requested(&mut state, &mut tx), rune::QuitResponse::Defer);
        assert!(state.wiki_exit_waiting_for_uploads());
        assert_eq!(State::quit_requested(&mut state, &mut tx), rune::QuitResponse::Defer);
        State::wiki_allow_exit_without_uploads(&mut state, &mut tx);
        assert_eq!(State::quit_requested(&mut state, &mut tx), rune::QuitResponse::Quit);
    }

    #[test]
    fn signing_out_waits_for_uploads_and_then_takes_no_edits() {
        let mut state = held();
        open(&mut state, "onboarding");
        state.wiki_upload_bytes("Bild.png".into(), crate::theme::ICON_PNG.to_vec(), &mut Tx::default());
        type_body(&mut state, "Vor dem Abmelden");
        assert!(state.wiki_sign_out());
        let body = server(&mut state, "onboarding").body_md;
        assert!(body.contains("Vor dem Abmelden") && body.contains("/api/v1/files/"), "{body}");
        assert!(state.wiki.locked);
        assert!(!state.wiki_editing());
        state.wiki_upload_bytes("Noch.png".into(), crate::theme::ICON_PNG.to_vec(), &mut Tx::default());
        assert_eq!(state.wiki.page.as_ref().unwrap().uploads, 0);
    }

    #[test]
    fn a_restore_waiting_for_a_failed_upload_goes_ahead() {
        let mut state = held();
        let versions: Vec<Version> = api::call(mock(&mut state), "doc.history", json!({ "slug": "onboarding" })).unwrap();
        let original = server(&mut state, "onboarding").body_md;
        open(&mut state, "onboarding");
        type_body(&mut state, "Ganz anders");
        state.wiki_restore(versions[0].id.clone(), &mut Tx::default());
        state.wiki_upload_bytes("Bild.png".into(), crate::theme::ICON_PNG.to_vec(), &mut Tx::default());
        assert!(run_job(&mut state) && deliver(&mut state));
        mock(&mut state).offline = true;
        assert!(run_job(&mut state) && deliver(&mut state));
        mock(&mut state).offline = false;
        settle(&mut state);
        let page = state.wiki.page.as_ref().unwrap();
        assert!(!page.restoring && page.restore_after_save.is_none());
        assert_eq!(server(&mut state, "onboarding").body_md, original);
    }

    #[test]
    fn a_restore_on_a_clean_page_waits_for_the_upload_link_to_be_saved() {
        let mut state = held();
        let versions: Vec<Version> = api::call(mock(&mut state), "doc.history", json!({ "slug": "onboarding" })).unwrap();
        open(&mut state, "onboarding");
        state.wiki_upload_bytes("Bild.png".into(), crate::theme::ICON_PNG.to_vec(), &mut Tx::default());
        state.wiki_restore(versions[0].id.clone(), &mut Tx::default());
        settle(&mut state);
        let id = server(&mut state, "onboarding").id;
        let events: Value = api::call(mock(&mut state), "history.list", json!({ "entityId": id })).unwrap();
        assert!(events.to_string().contains("/api/v1/files/"), "the link was saved before the restore: {events}");
        let page = state.wiki.page.as_ref().unwrap();
        assert!(!page.restoring && page.restore_after_save.is_none());
    }

    #[test]
    fn shell_sequences_and_overlays_come_before_wiki_keys() {
        let mut state = held();
        state.mock = Some(crate::mock::Mock::new().into());
        state.model.show(Screen::Wiki);
        open(&mut state, "onboarding");
        let jobs = |state: &State| match &state.wiki.link {
            Link::Held { jobs, .. } => jobs.len(),
            _ => 0,
        };
        let press = |state: &mut State, c: &str| {
            crate::capture(state, &KeyEvent { key: Key::Text(c.into()), mods: Default::default() }, &mut Tx::default());
        };
        press(&mut state, "g");
        press(&mut state, "n");
        assert_eq!(jobs(&state), 0, "G N is the shell's");
        press(&mut state, "g");
        press(&mut state, "e");
        assert!(state.model.screen != Screen::Wiki, "G E is the shell's");
        state.model.show(Screen::Wiki);
        open(&mut state, "onboarding");
        state.shell.help = true;
        press(&mut state, "n");
        assert!(state.shell.help && jobs(&state) == 0, "N leaves the help open");
        state.shell.help = false;
        state.capture.visible = true;
        press(&mut state, "n");
        assert!(state.capture.visible && jobs(&state) == 0);
        state.capture.visible = false;
        // Keys a G sequence cannot take still reach the wiki: Ctrl+S retries a failed save.
        type_body(&mut state, "Neu");
        state.wiki.page.as_mut().unwrap().status = Status::Error;
        press(&mut state, "g");
        let mods = rune::Mods { ctrl: true, cmd: true, ..Default::default() };
        crate::capture(&mut state, &KeyEvent { key: Key::Text("s".into()), mods }, &mut Tx::default());
        assert_ne!(state.wiki.page.as_ref().unwrap().status, Status::Error);
        state.shell.cancel_navigation();
        settle(&mut state);
        press(&mut state, "n");
        assert!(jobs(&state) > 0, "without overlays, N starts 1-step creation");
    }

    #[test]
    fn a_wiki_link_or_notification_opens_the_document_in_the_wiki() {
        let mut state = held();
        state.go_to(crate::desktop::notification_target(Some("zack://wiki/architektur"), None), &mut Tx::default());
        settle(&mut state);
        assert_eq!(state.model.screen, Screen::Wiki);
        assert_eq!(state.wiki.current(), Some("architektur"));
        assert!(state.wiki.page.as_ref().is_some_and(|p| p.markdown().starts_with("# Architektur")));
    }

    #[test]
    fn a_slash_query_without_matches_closes_the_menu() {
        let mut state = held();
        open(&mut state, "onboarding");
        let page = state.wiki.page.as_mut().unwrap();
        page.doc_editor = RichDoc::from_markdown("Text /zzzzq");
        let len = page.doc_editor.edit.text.len();
        page.doc_editor.edit.set_caret(len);
        update_slash_and_links(page);
        assert!(page.slash.is_none());
    }

    #[test]
    fn an_upload_lands_where_it_started_even_after_edits_and_a_switch() {
        let mut state = held();
        open(&mut state, "onboarding");
        let other = server(&mut state, "release-prozess").body_md;
        let page = state.wiki.page.as_mut().unwrap();
        let first = page.doc_editor.edit.text.find('\n').unwrap();
        page.doc_editor.edit.set_caret(first);
        state.wiki_upload_bytes("Bild.png".into(), crate::theme::ICON_PNG.to_vec(), &mut Tx::default());
        // Type before the anchor, move caret away, then open another page.
        let page = state.wiki.page.as_mut().unwrap();
        page.doc_editor.edit.set_caret(0);
        page.doc_editor.edit.insert("Hallo ");
        let end = page.doc_editor.edit.text.len();
        page.doc_editor.edit.set_caret(end);
        state.wiki_changed(&mut Tx::default());
        state.wiki_open("release-prozess", &mut Tx::default());
        settle(&mut state);
        let body = server(&mut state, "onboarding").body_md;
        assert!(body.contains("Hallo ") && body.contains("![Bild.png](/api/v1/files/mock-file-"), "{body}");
        assert_eq!(server(&mut state, "release-prozess").body_md, other);
    }

    #[test]
    fn multiple_files_insert_in_drop_order_after_the_same_block() {
        let mut state = held();
        open(&mut state, "onboarding");
        let mut origin = state.wiki_origin().unwrap();
        let end = origin.base.find('\n').unwrap();
        origin.set_drop_anchor(end);
        let files = tempfile::tempdir().unwrap();
        let paths = ["first.txt", "second.txt"].map(|name| files.path().join(name));
        for file in &paths {
            std::fs::write(file, "fixture").unwrap();
        }
        state.wiki_upload_paths_to(origin, &paths, &mut Tx::default());
        settle(&mut state);
        state.wiki_flush(&mut Tx::default());
        settle(&mut state);
        let body = server(&mut state, "onboarding").body_md;
        assert!(matches!((body.find("[first.txt]"), body.find("[second.txt]")),
            (Some(first), Some(second)) if first < second), "{body}");
    }

    #[test]
    fn a_file_picked_for_a_page_no_longer_open_goes_to_the_end_of_that_page() {
        let mut state = held();
        open(&mut state, "onboarding");
        let before = server(&mut state, "onboarding").body_md;
        let other = server(&mut state, "release-prozess").body_md;
        let origin = state.wiki_origin().unwrap();
        open(&mut state, "release-prozess");
        let file = scratch_file("Notiz.txt");
        std::fs::write(&file, "Notiz").unwrap();
        state.wiki_upload_paths_to(origin, &[file], &mut Tx::default());
        settle(&mut state);
        let body = server(&mut state, "onboarding").body_md;
        assert!(body.starts_with(&before) && body.trim_end().ends_with(")") && body.contains("[Notiz.txt](/api/v1/files/mock-file-"), "{body}");
        assert_eq!(server(&mut state, "release-prozess").body_md, other);
    }

    #[test]
    fn images_load_when_typed_or_taken_from_a_newer_version() {
        let mut state = held();
        open(&mut state, "onboarding");
        let text = state.wiki.page.as_ref().unwrap().markdown();
        type_body(&mut state, &format!("{text}\n\n![Skizze](/api/v1/files/mock-skizze)"));
        assert!(state.wiki.images.contains_key("mock-skizze"));
        save(&mut state);
        settle(&mut state);
        type_body(&mut state, "Meins");
        mock(&mut state).edit_as("onboarding", "jonas", "![Neu](/api/v1/files/mock-neu)");
        save(&mut state);
        settle(&mut state);
        state.wiki_take_theirs(&mut Tx::default());
        assert!(state.wiki.images.contains_key("mock-neu"));
    }

    #[test]
    fn undoing_a_move_puts_back_every_document_it_renumbered() {
        let mut state = held();
        let created = json!({ "slug": "eins", "title": "Eins", "bodyMd": "", "parent": "farnquadrat-handbuch", "sort": 1 });
        api::call::<DocDetail>(mock(&mut state), "doc.create", created).unwrap();
        let placements = |state: &mut State| -> Vec<(String, i64, Option<String>)> {
            let docs: Vec<DocItem> = api::call(mock(state), "doc.list", json!({})).unwrap();
            docs.into_iter().map(|d| (d.slug, d.sort, d.parent_id)).collect()
        };
        state.wiki_load_docs(&mut Tx::default());
        settle(&mut state);
        let before = placements(&mut state);
        let target = Target::After { sibling: "architektur".into(), parent: Some("farnquadrat-handbuch".into()) };
        state.wiki_move("bereitschaft", target, &mut Tx::default());
        settle(&mut state);
        let moved = placements(&mut state);
        assert_ne!(moved, before);
        let sort = |list: &[(String, i64, Option<String>)], slug: &str| list.iter().find(|d| d.0 == slug).map(|d| d.1);
        assert_ne!(sort(&moved, "architektur"), sort(&before, "architektur"));
        assert!(matches!(state.undo, Some(crate::api::Undo::Wiki(UndoAction::Move(_)))));
        state.undo_last(&mut Tx::default());
        settle(&mut state);
        assert_eq!(placements(&mut state), before);
        assert!(state.undo.is_none());
    }

    fn renumbering_move(state: &mut State) -> Vec<(String, i64, Option<String>)> {
        let created = json!({ "slug": "eins", "title": "Eins", "bodyMd": "", "parent": "farnquadrat-handbuch", "sort": 1 });
        api::call::<DocDetail>(mock(state), "doc.create", created).unwrap();
        state.wiki_load_docs(&mut Tx::default());
        settle(state);
        let before = placements(state);
        let target = Target::After { sibling: "architektur".into(), parent: Some("farnquadrat-handbuch".into()) };
        state.wiki_move("bereitschaft", target, &mut Tx::default());
        settle(state);
        assert!(matches!(&state.undo, Some(crate::api::Undo::Wiki(UndoAction::Move(events))) if events.len() > 1));
        before
    }

    fn placements(state: &mut State) -> Vec<(String, i64, Option<String>)> {
        let docs: Vec<DocItem> = api::call(mock(state), "doc.list", json!({})).unwrap();
        docs.into_iter().map(|d| (d.slug, d.sort, d.parent_id)).collect()
    }

    #[test]
    fn a_finished_wiki_undo_settles_its_own_receipt_not_a_newer_one() {
        let mut state = held();
        renumbering_move(&mut state);
        state.undo_last(&mut Tx::default());
        let queued = |state: &State| match &state.wiki.link {
            Link::Held { jobs, .. } => jobs.len(),
            _ => 0,
        };
        assert_eq!(queued(&state), 1);
        state.undo_last(&mut Tx::default());
        assert_eq!(queued(&state), 1);
        state.record_undo(crate::api::Undo::Mock, None);
        settle(&mut state);
        assert!(matches!(state.undo, Some(crate::api::Undo::Mock)));
        state.finish_undo(None);
        assert!(state.undo.is_none());
    }

    #[test]
    fn an_undo_that_fails_halfway_keeps_only_the_events_still_to_revert() {
        let mut state = held();
        let before = renumbering_move(&mut state);
        mock(&mut state).calls_left = Some(1);
        state.undo_last(&mut Tx::default());
        settle(&mut state);
        assert!(state.error.is_some());
        assert!(state.undo.is_some());
        mock(&mut state).calls_left = None;
        mock(&mut state).offline = false;
        state.error = None;
        state.undo_last(&mut Tx::default());
        settle(&mut state);
        assert_eq!(state.error, None);
        assert_eq!(placements(&mut state), before);
        assert!(state.undo.is_none());
    }

    #[test]
    fn an_undo_retry_counts_a_revert_whose_answer_was_lost_as_done() {
        let mut state = held();
        let before = renumbering_move(&mut state);
        let Some(crate::api::Undo::Wiki(UndoAction::Move(events))) = state.undo.clone() else { panic!() };
        api::call::<Value>(mock(&mut state), "history.revert", json!({ "id": events.last().unwrap() })).unwrap();
        state.undo_last(&mut Tx::default());
        settle(&mut state);
        assert_eq!(state.error, None);
        assert_eq!(placements(&mut state), before);
        assert!(state.undo.is_none());
    }

    #[test]
    fn a_partial_undo_does_not_bring_back_an_event_reverted_in_verlauf() {
        let mut state = held();
        renumbering_move(&mut state);
        let Some(crate::api::Undo::Wiki(UndoAction::Move(events))) = state.undo.clone() else { panic!() };
        mock(&mut state).calls_left = Some(1);
        state.undo_last(&mut Tx::default());
        assert!(run_job(&mut state));
        mock(&mut state).calls_left = None;
        mock(&mut state).offline = false;
        api::call::<Value>(mock(&mut state), "history.revert", json!({ "id": events[0] })).unwrap();
        state.forget_reverted_event(&events[0]);
        assert!(deliver(&mut state));
        let still = |state: &State| match &state.wiki.link {
            _ => match &state.undo {
                Some(crate::api::Undo::Wiki(action)) => !action.clone().keep_events_of(&UndoAction::Move(vec![events[0].clone()])),
                _ => true,
            },
        };
        assert!(still(&state));
    }

    #[test]
    fn an_archive_reverted_in_verlauf_leaves_no_receipt_behind() {
        let mut state = held();
        state.wiki_load_docs(&mut Tx::default());
        settle(&mut state);
        state.wiki_archive("bereitschaft", &mut Tx::default());
        settle(&mut state);
        let Some(crate::api::Undo::Wiki(UndoAction::Archive(events))) = state.undo.clone() else { panic!("archive receipt") };
        assert!(!events.is_empty());
        for id in &events {
            api::call::<Value>(mock(&mut state), "history.revert", json!({ "id": id })).unwrap();
            state.forget_reverted_event(id);
        }
        assert!(state.undo.is_none());
        state.wiki_archive("bereitschaft", &mut Tx::default());
        settle(&mut state);
        state.undo_last(&mut Tx::default());
        settle(&mut state);
        assert_eq!(state.error, None);
        assert!(placements(&mut state).iter().any(|d| d.0 == "bereitschaft"));
    }

    #[test]
    fn the_archive_deletes_a_page_only_on_the_second_press_and_undo_brings_it_back() {
        let mut state = held();
        state.wiki_load_docs(&mut Tx::default());
        settle(&mut state);
        state.wiki_archive("bereitschaft", &mut Tx::default());
        settle(&mut state);
        assert!(state.wiki.archived.iter().any(|d| d.slug == "bereitschaft"));
        state.undo = None;

        state.wiki_delete("bereitschaft", &mut Tx::default());
        settle(&mut state);
        assert_eq!(state.wiki.delete_armed.as_deref(), Some("bereitschaft"));
        assert!(mock(&mut state).calls.iter().all(|(op, _)| op != "doc.delete"), "the first press only asks");

        state.wiki_delete("bereitschaft", &mut Tx::default());
        settle(&mut state);
        assert_eq!(state.error, None);
        assert_eq!(state.wiki.delete_armed, None);
        assert_eq!(state.wiki.deleting, None);
        let deletes: Vec<Value> = mock(&mut state).calls.iter().filter(|(op, _)| op == "doc.delete").map(|(_, body)| body.clone()).collect();
        assert_eq!(deletes, vec![json!({ "slug": "bereitschaft", "children": true })]);
        assert!(!state.wiki.archived.iter().any(|d| d.slug == "bereitschaft"), "gone from the archive");
        assert!(matches!(state.undo, Some(crate::api::Undo::Wiki(UndoAction::Delete(_)))));

        state.undo_last(&mut Tx::default());
        settle(&mut state);
        assert_eq!(state.error, None);
        assert!(state.wiki.archived.iter().any(|d| d.slug == "bereitschaft"), "back in the archive");
    }

    #[test]
    fn leaving_the_archive_disarms_its_delete() {
        let mut state = held();
        state.wiki.delete_armed = Some("bereitschaft".into());
        state.dismiss_wiki_archive(&mut Tx::default());
        assert_eq!(state.wiki.delete_armed, None);
    }

    #[test]
    fn search_waits_for_a_pause_and_runs_only_the_newest_query() {
        let mut state = held();
        let jobs = |state: &State| match &state.wiki.link {
            Link::Held { jobs, .. } => jobs.len(),
            _ => 0,
        };
        let mut clock = 0.0;
        for query in ["a", "ar", "arc", "arch"] {
            state.wiki.search.replace_text(query);
            for _ in 0..3 {
                state.wiki_search(clock, &mut Tx::default());
                clock += 0.05;
            }
        }
        assert_eq!(jobs(&state), 0);
        state.wiki_search(clock + SEARCH_DELAY, &mut Tx::default());
        assert_eq!(jobs(&state), 1);
        state.wiki.search.replace_text("archi");
        state.wiki_search(clock + 1.0, &mut Tx::default());
        state.wiki_search(clock + 1.0 + SEARCH_DELAY, &mut Tx::default());
        assert_eq!(jobs(&state), 1);
        settle(&mut state);
        let (query, hits) = state.wiki.hits.as_ref().unwrap();
        assert_eq!(query, "archi");
        assert!(hits.as_ref().unwrap().iter().any(|h| h.slug == "architektur"));
    }

    #[test]
    fn pins_backlinks_version_read_and_search_snippets_use_server_ops() {
        let mut state = held();
        state.wiki_load_docs(&mut Tx::default());
        settle(&mut state);

        // Pin & unpin + undo via history.revert.
        state.wiki_toggle_pin("architektur", &mut Tx::default());
        settle(&mut state);
        assert!(state.wiki.pinned_docs().iter().any(|d| d.slug == "architektur"));
        state.wiki_toggle_pin("architektur", &mut Tx::default());
        settle(&mut state);
        assert!(state.wiki.pinned_docs().is_empty());
        assert!(matches!(state.undo, Some(crate::api::Undo::Wiki(UndoAction::Pin(_)))));
        state.undo_last(&mut Tx::default());
        settle(&mut state);
        assert!(state.wiki.pinned_docs().iter().any(|d| d.slug == "architektur"), "unpin undone");

        // Backlinks: architektur links to /wiki/release-prozess.
        open(&mut state, "release-prozess");
        let links = state.wiki.page.as_ref().unwrap().backlinks.as_ref().unwrap();
        assert!(links.iter().any(|b| b.slug == "architektur"), "backlinks: {links:?}");

        // Direct doc.version read.
        type_body(&mut state, "Neue Fassung für Versionstest");
        save(&mut state);
        settle(&mut state);
        state.wiki_history(&mut Tx::default());
        settle(&mut state);
        state.wiki_preview(1, &mut Tx::default());
        settle(&mut state);
        assert!(state.wiki.page.as_ref().unwrap().preview.is_some());

        // Search snippet for body text hit.
        state.wiki.search.replace_text("mock-skizze");
        state.wiki_search(0.0, &mut Tx::default());
        state.wiki_search(SEARCH_DELAY + 0.1, &mut Tx::default());
        settle(&mut state);
        let (_, hits) = state.wiki.hits.as_ref().unwrap();
        let hit = hits.as_ref().unwrap().iter().find(|h| h.slug == "architektur").unwrap();
        assert!(hit.snippet.as_deref().is_some_and(|s| s.contains("mock-skizze")));
    }

    #[test]
    fn mock_wiki_saves_conflicts_and_restores() {
        let mut main = crate::mock::Mock::new();
        let data = crate::api::Api::snapshot(&mut main).ok();
        let mut wiki = Wiki::mock(&mut main, data.as_ref());
        let Link::Mock(api) = &mut wiki.link else { panic!() };
        let api: &mut dyn Backend = api.as_mut();
        let doc: DocDetail = api::call(api, "doc.get", json!({ "slug": "onboarding" })).unwrap();
        let saved: DocDetail = api::call(api, "doc.update", json!({ "slug": "onboarding", "bodyMd": "neu", "expectedUpdatedAt": doc.updated_at })).unwrap();
        assert_eq!(saved.body_md, "neu");
        let stale = api.call("doc.update", json!({ "slug": "onboarding", "bodyMd": "alt", "expectedUpdatedAt": doc.updated_at }));
        assert_eq!(stale.err().map(|e| e.code), Some("conflict".into()));
        let versions: Vec<Version> = api::call(api, "doc.history", json!({ "slug": "onboarding", "limit": 50 })).unwrap();
        assert_eq!(versions.len(), 2);
        let (restored, events) = api::audited::<DocDetail>(api, "doc.restore", json!({ "slug": "onboarding", "version": versions[1].id })).unwrap();
        assert_eq!(restored.body_md, doc.body_md);
        api.call("history.revert", json!({ "id": events[0] })).unwrap();
        let back: DocDetail = api::call(api, "doc.get", json!({ "slug": "onboarding" })).unwrap();
        assert_eq!(back.body_md, "neu");
        let error = api.call("doc.move", json!({ "slug": "farnquadrat-handbuch", "project": null, "parent": null })).unwrap_err();
        assert_eq!(move_error(&error), "Erst die Unterseiten verschieben, dann das Projekt wechseln.");
    }
}
